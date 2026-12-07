//! AX implementation of the task-oriented WindowWriting port.

use spool_domain::{
    Reach, Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WindowWriting, WriteAxes,
    WriteIntent, WriteKind,
};

use super::SystemDesktop;
use frame_protocol::FrameOrder;
use locators::{element, element_for_pid, element_for_pid_anywhere, window_pid};

mod frame_protocol;
mod locators;

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWindowWriter;

impl SystemWindowWriter {
    pub const fn new() -> Self {
        Self
    }

    fn run_protocol(
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
        axes: WriteAxes,
        order: FrameOrder,
    ) -> Result<(), WindowWriteError> {
        frame_protocol::run_protocol(
            frame,
            axes,
            order,
            |size| super::accessibility::set_size(element, "AXSize", size),
            |origin| super::accessibility::set_position(element, "AXPosition", origin),
        )
    }

    fn invalidate_snapshot(scope: super::window_snapshot::InvalidationScope) {
        super::window_snapshot::WindowSnapshotCache::shared().invalidate(scope);
    }

    /// A write changed one window's facts, not the window list.
    const fn window_scope(window_id: WindowId) -> super::window_snapshot::InvalidationScope {
        super::window_snapshot::InvalidationScope::Window(window_id)
    }

    fn place_frame(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
        allow_off_space: bool,
        axes: WriteAxes,
        order: FrameOrder,
        suppress: bool,
    ) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        Self::place_frame_for_pid(
            pid,
            window_id,
            frame,
            clamping,
            allow_off_space,
            axes,
            order,
            suppress,
        )
    }

    /// [`Self::place_frame`] with the owning process already known.
    ///
    /// `window_pid` answers from `CGWindowListCopyWindowInfo(OptionAll)`, a
    /// whole-session enumeration that costs 10-30 ms on the reference host.
    /// A caller that just read the window from that same list would otherwise
    /// pay for it twice.
    fn place_frame_for_pid(
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
        allow_off_space: bool,
        axes: WriteAxes,
        order: FrameOrder,
        suppress: bool,
    ) -> Result<(), WindowWriteError> {
        let element = element_for_pid_anywhere(pid, window_id, allow_off_space)?;
        let target = if needs_size_limits(clamping, axes) {
            let limits = SystemDesktop::new()
                .size_limits(window_id)
                .unwrap_or(WindowLimits::unconstrained());
            clamp_frame(frame, limits)
        } else {
            frame
        };

        // A one-off leg turns the application's own animation off for exactly
        // this write and reads the landing back; an `Animated` timeline is
        // already holding the suppression open frame after frame, so it pays
        // neither the toggle nor the per-frame readback (the timeline's own
        // end check judges its landing).
        let result = Self::write_and_verify(
            pid, window_id, &element, target, axes, order, suppress, suppress,
        );
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    /// The measure-write-judge sequence of one placement, with the
    /// application's own animation suppressed when this is a one-off leg.
    ///
    /// Suppression is per write here, not per frame: an `Instant` leg has no
    /// timeline to hold it open, and a timeline-scoped toggle would have to be
    /// released by a caller that does not exist for a single write.
    #[allow(clippy::too_many_arguments)]
    fn write_and_verify(
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        element: &objc2_application_services::AXUIElement,
        target: Rect,
        axes: WriteAxes,
        order: FrameOrder,
        suppress: bool,
        verify: bool,
    ) -> Result<(), WindowWriteError> {
        let body = || {
            Self::run_protocol(element, target, axes, order)?;
            if verify {
                Self::judge_landing(window_id, element, target, axes);
            }
            Ok(())
        };
        if suppress {
            super::accessibility::with_enhanced_ui_suppressed(pid, body)
        } else {
            body()
        }
    }

    /// Read the landed frame back and correct the axes that missed, bounded
    /// by [`frame_protocol::LANDING_VERIFY_ATTEMPTS`].
    ///
    /// `Animated` per-frame writes never reach this: at 60 Hz the readback
    /// would double each frame's Accessibility cost, and the timeline's end
    /// check is the judge of a landing. A divergent one-off frame is reported
    /// once and left to the settle path afterwards.
    fn judge_landing(
        window_id: WindowId,
        element: &objc2_application_services::AXUIElement,
        target: Rect,
        axes: WriteAxes,
    ) {
        let outcome = frame_protocol::verify_landing(
            target,
            axes,
            || super::accessibility::element_frame(element),
            |deviating| Self::run_protocol(element, target, deviating, FrameOrder::Placement),
        );
        if let Some((observed, attempts)) = outcome
            && let Some(reporter) = super::accessibility::enhanced_ui_report::installed()
        {
            reporter.report_frame_unsettled(window_id, target, observed, attempts);
        }
    }

    /// The pointer path skips readback and clamping for latency.
    fn place_interactive_frame(
        &self,
        window_id: WindowId,
        frame: Rect,
        axes: WriteAxes,
        suppress: bool,
    ) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        let element = element_for_pid(pid, window_id)?;
        // The pointer path stays readback-free: a drag frame is judged by the
        // next frame it produces, and a readback here would double the per
        // sample cost. It still suppresses, because a tweening follow is
        // exactly the lag the owner reported.
        let result = Self::write_and_verify(
            pid,
            window_id,
            &element,
            frame,
            axes,
            FrameOrder::Placement,
            suppress,
            false,
        );
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }
}

impl WindowWriting for SystemWindowWriter {
    /// Issue the write request and return. The application decides when (and
    /// whether) the frame lands, so this reports only that the request was made.
    /// A frame the application ignores is found by the next layout pass, which
    /// compares the live frame against the recorded effect (ADR-0014 §4).
    ///
    /// The intent's fields route the write: on this platform a park is the
    /// same system call as a place — they differ in the order the two axes
    /// are written and in what the caller records afterwards. A placement
    /// pays `size → position → size`, whose size-before-and-after order keeps
    /// a large position jump from being swallowed by the application's
    /// relayout. A park pays the reverse arm, `position → size`: it moves the
    /// window off the visible area first and only resizes it there, so a
    /// restore never shows the parked window shrink at its old origin
    /// (Item #164). What `TransitionKind` selects is the application's own
    /// animation: an `Instant` leg suppresses `AXEnhancedUserInterface` for
    /// the duration of this write, while an `Animated` write is one frame of
    /// a timeline that holds that suppression open itself (Item #166,
    /// `accessibility::enhanced_ui_guard`). The interactive flag selects the
    /// pointer path, which skips clamping, the landing readback and never
    /// pays the off-Space fallback scan; `Reach::OffSpace` is the bounded
    /// locator for background-Space windows.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        match intent.kind {
            // A park's geometry is always one whole frame: parking never
            // narrows to a single axis. A park is one of the one-off legs, so
            // it suppresses the application's own animation for this write.
            WriteKind::Park { .. } => self.place_frame(
                window_id,
                intent.frame,
                false,
                false,
                WriteAxes::Full,
                FrameOrder::Park,
                true,
            ),
            WriteKind::Place {
                transition,
                reach,
                clamping,
                pid,
                interactive,
                axes,
            } => {
                // One-off legs suppress around their single write; an
                // `Animated` write is one frame of a timeline that holds the
                // suppression open itself (see `accessibility::enhanced_ui_guard`).
                let suppress = transition == spool_domain::TransitionKind::Instant;
                if interactive {
                    return self.place_interactive_frame(window_id, intent.frame, axes, suppress);
                }
                let allow_off_space = matches!(reach, Reach::OffSpace);
                match pid {
                    Some(pid) => Self::place_frame_for_pid(
                        pid,
                        window_id,
                        intent.frame,
                        clamping,
                        allow_off_space,
                        axes,
                        FrameOrder::Placement,
                        suppress,
                    ),
                    None => self.place_frame(
                        window_id,
                        intent.frame,
                        clamping,
                        allow_off_space,
                        axes,
                        FrameOrder::Placement,
                        suppress,
                    ),
                }
            }
        }
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = super::accessibility::perform_action(&element, "AXRaise");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        if !super::appkit::activate_application(pid.0) {
            return Err(WindowWriteError::Platform(format!(
                "application for window #{} refused activation",
                window_id.0
            )));
        }
        let element = match element_for_pid(pid, window_id) {
            Ok(element) => element,
            Err(error) => {
                Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Application(
                    pid,
                ));
                return Err(error);
            }
        };
        let result = (|| {
            super::accessibility::perform_action(&element, "AXRaise")?;
            super::accessibility::set_boolean(&element, "AXMain", true)?;
            super::accessibility::set_boolean(&element, "AXFocused", true)
        })();
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Application(pid));
        result
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        // Issue the request and return. The `AXMinimized` write is
        // sub-millisecond; the Dock animation and the fact it eventually
        // produces are confirmed by the engine loop, not here. Pressing the
        // title-bar button from this path is what froze the pointer for
        // 552–575 ms and then misread the in-flight animation as a failure.
        let result = super::accessibility::write_minimize(&element);
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = super::accessibility::press_control_result(&element, "AXMinimizeButton");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = super::accessibility::press_window_button(&element, "AXCloseButton");
        // The window leaves the inventory; its absence is only a fact once the
        // whole window list has been read again.
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        // Write request only; the system transition's fact is confirmed by the
        // engine loop, which also owns the bounded button fallback.
        let result = super::accessibility::write_fullscreen(&element);
        // Full screen moves the window to its own Space, which re-scopes what
        // `AXWindows` enumerates.
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = super::accessibility::press_control_result(&element, "AXFullScreenButton");
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }

    /// Hold the target application's own frame animation off for one window's
    /// animation timeline (Item #166).
    ///
    /// The engine opens this when it starts interpolating a window and closes
    /// it on every exit path, so the attribute is toggled once per timeline
    /// instead of once per frame. An unresolvable window is a missing fact: the
    /// timeline still runs, it simply runs with the application's own tween.
    fn begin_frame_timeline(&self, window_id: WindowId) {
        let Ok(pid) = window_pid(window_id) else {
            return;
        };
        super::accessibility::begin_enhanced_ui_timeline(pid, window_id);
    }

    /// Release the hold opened by [`Self::begin_frame_timeline`].
    fn end_frame_timeline(&self, window_id: WindowId) {
        let Ok(pid) = window_pid(window_id) else {
            return;
        };
        super::accessibility::end_enhanced_ui_timeline(pid, window_id);
    }
}

/// A position-only write never touches `AXSize`, so the size limits cannot
/// apply and the AX constraint read they need is pure cost.
const fn needs_size_limits(clamping: bool, axes: WriteAxes) -> bool {
    clamping && !matches!(axes, WriteAxes::PositionOnly)
}

fn clamp_frame(frame: Rect, limits: WindowLimits) -> Rect {
    Rect::new(
        frame.origin.x,
        frame.origin.y,
        clamp_axis(frame.size.width, limits.min_width, limits.max_width),
        clamp_axis(frame.size.height, limits.min_height, limits.max_height),
    )
}

fn clamp_axis(value: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let mut value = value;
    if let Some(minimum) = minimum.filter(|minimum| *minimum > 0.0) {
        value = value.max(minimum);
    }
    if let Some(maximum) = maximum.filter(|maximum| *maximum > 0.0 && *maximum < 50_000.0) {
        value = value.min(maximum);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::frame_protocol::test_support::{FrameWrite, record};
    use spool_domain::{Rect, WindowWriteError, WriteAxes};

    /// Every transition kind issues the same protocol: `Instant` lands on the
    /// `size → position → size` order, not on turning `AXEnhancedUserInterface`
    /// off, which macOS 27 refuses (ADR-0046 §5). A single-axis intent keeps
    /// its one write; the three-step shape is for a whole frame.
    #[test]
    fn an_instant_write_lands_on_the_three_step_protocol() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        for axes in [
            WriteAxes::Full,
            WriteAxes::PositionOnly,
            WriteAxes::SizeOnly,
        ] {
            let (writes, result) = record(frame, axes, None);
            assert!(result.is_ok());
            let expected = match axes {
                WriteAxes::Full => vec![
                    FrameWrite::Size(frame.size),
                    FrameWrite::Position(frame.origin),
                    FrameWrite::Size(frame.size),
                ],
                WriteAxes::PositionOnly => vec![FrameWrite::Position(frame.origin)],
                WriteAxes::SizeOnly => vec![FrameWrite::Size(frame.size)],
            };
            assert_eq!(
                writes, expected,
                "only the requested axes are written, in order"
            );
        }
    }

    /// A position-only write never issues `AXSize`, so its size limits cannot
    /// apply and the AX constraint read behind them is never paid.
    #[test]
    fn a_position_only_write_never_needs_size_limits() {
        assert!(!super::needs_size_limits(true, WriteAxes::PositionOnly));
        assert!(super::needs_size_limits(true, WriteAxes::Full));
        assert!(super::needs_size_limits(true, WriteAxes::SizeOnly));
        assert!(!super::needs_size_limits(false, WriteAxes::Full));
    }

    /// A clamped frame keeps the target origin and clamps only the size.
    #[test]
    fn clamping_keeps_the_origin_and_clamps_the_size() {
        let limits = spool_domain::WindowLimits {
            min_width: Some(200.0),
            min_height: Some(150.0),
            max_width: Some(400.0),
            max_height: Some(300.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        let clamped = super::clamp_frame(Rect::new(10.0, 20.0, 50.0, 900.0), limits);
        assert_eq!(clamped, Rect::new(10.0, 20.0, 200.0, 300.0));
    }

    /// macOS clamps a size write to what fits on the display the window is
    /// currently on. The protocol therefore writes size, moves the window, and
    /// writes the same size again so the window reaches its full size on the
    /// display it now occupies (see `run_frame_protocol`).
    #[test]
    fn the_frame_protocol_writes_size_position_size() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::Full, None);

        assert!(result.is_ok(), "an accepting writer completes the protocol");
        assert_eq!(
            writes,
            vec![
                FrameWrite::Size(frame.size),
                FrameWrite::Position(frame.origin),
                FrameWrite::Size(frame.size),
            ],
            "size is written before and after the move, and both writes carry the same size"
        );
    }

    /// A failing step ends the protocol exactly where it failed: the error is
    /// returned unchanged and nothing later is attempted, matching the
    /// `?`-chained semantics this protocol has always had.
    #[test]
    fn a_failed_write_stops_the_protocol_without_a_retry() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::Full, Some(1));

        assert!(matches!(result, Err(WindowWriteError::AccessibilityDenied)));
        assert_eq!(
            writes,
            vec![
                FrameWrite::Size(frame.size),
                FrameWrite::Position(frame.origin),
            ],
            "no step after the failed position write is attempted"
        );
    }
}
