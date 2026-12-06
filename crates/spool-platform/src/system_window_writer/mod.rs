//! AX implementation of the task-oriented WindowWriting port.

use spool_domain::{
    Reach, Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WindowWriting, WriteAxes,
    WriteIntent, WriteKind,
};

use super::SystemDesktop;
use frame_protocol::run_frame_protocol;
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
    ) -> Result<(), WindowWriteError> {
        run_frame_protocol(
            frame,
            axes,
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
    ) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        Self::place_frame_for_pid(pid, window_id, frame, clamping, allow_off_space, axes)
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
    ) -> Result<(), WindowWriteError> {
        let element = element_for_pid_anywhere(pid, window_id, allow_off_space)?;
        // Learn once per application whether its `AXEnhancedUserInterface`
        // can be turned off. The write never waits on the answer: the probe
        // runs before the protocol only so the capability fact is recorded
        // beside the first write, and the protocol is the same either way.
        super::accessibility::probe_enhanced_ui_writable(pid);
        let target = if needs_size_limits(clamping, axes) {
            let limits = SystemDesktop::new()
                .size_limits(window_id)
                .unwrap_or(WindowLimits::unconstrained());
            clamp_frame(frame, limits)
        } else {
            frame
        };

        let result = Self::run_protocol(&element, target, axes);
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    /// The pointer path skips readback and clamping for latency.
    fn place_interactive_frame(
        &self,
        window_id: WindowId,
        frame: Rect,
        axes: WriteAxes,
    ) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        let element = element_for_pid(pid, window_id)?;
        super::accessibility::probe_enhanced_ui_writable(pid);
        let result = Self::run_protocol(&element, frame, axes);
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
    /// same system call as a place — they differ in what the caller records
    /// afterwards. Every transition kind, `Instant` and `Animated` alike,
    /// writes the same `size → position → size` protocol with no dependence
    /// on `AXEnhancedUserInterface` (ADR-0046 §5): that attribute cannot be
    /// turned off on macOS 27, and the protocol's size-before-and-after
    /// order is what keeps a large position jump from being swallowed by the
    /// application's relayout. The interactive flag selects the pointer
    /// path, which skips clamping and never pays the off-Space fallback scan;
    /// `Reach::OffSpace` is the bounded locator for background-Space windows.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        match intent.kind {
            // A park's geometry is always one whole frame: parking never
            // narrows to a single axis.
            WriteKind::Park { .. } => {
                self.place_frame(window_id, intent.frame, false, false, WriteAxes::Full)
            }
            WriteKind::Place {
                reach,
                clamping,
                pid,
                interactive,
                axes,
                ..
            } => {
                if interactive {
                    return self.place_interactive_frame(window_id, intent.frame, axes);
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
                    ),
                    None => {
                        self.place_frame(window_id, intent.frame, clamping, allow_off_space, axes)
                    }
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
