//! AX implementation of the task-oriented WindowWriting port.

use slat_platform_api::legacy::{
    Reach, Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WriteAxes, WriteIntent,
    WriteKind,
};

use super::SystemDesktop;
use frame_limits::clamp_frame;
use frame_protocol::FrameOrder;
use locators::{element, element_for_pid, element_for_pid_anywhere, window_pid};

mod frame_limits;
mod frame_protocol;
mod locators;
mod write_impl;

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
        verify: bool,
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
            verify,
        )
    }

    /// [`Self::place_frame`] with the owning process already known.
    ///
    /// `window_pid` answers from `CGWindowListCopyWindowInfo(OptionAll)`, a
    /// whole-session enumeration that costs 10-30 ms on the reference host.
    fn place_frame_for_pid(
        pid: slat_platform_api::legacy::ProcessId,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
        allow_off_space: bool,
        axes: WriteAxes,
        order: FrameOrder,
        suppress: bool,
        verify: bool,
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

        // A park/unpark leg turns the application's own animation off for
        // exactly this write; an `Instant` placement keeps the landing
        // readback without touching `AXEnhancedUserInterface`; an `Animated`
        // frame pays neither the toggle nor the per-frame readback.
        let result = Self::write_and_verify(
            pid, window_id, &element, target, axes, order, suppress, verify,
        );
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    /// The measure-write-judge sequence of one placement, with the
    /// application's own animation suppressed only for park/unpark writes.
    #[allow(clippy::too_many_arguments)]
    fn write_and_verify(
        pid: slat_platform_api::legacy::ProcessId,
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
                if let Some(observed) = super::accessibility::element_frame(element) {
                    super::learned_constraints::record(window_id, target, observed);
                }
                Self::judge_landing(window_id, element, target, axes, order);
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
        order: FrameOrder,
    ) {
        let outcome = frame_protocol::verify_landing(
            target,
            axes,
            || super::accessibility::element_frame(element),
            // A corrective rewrite keeps the order of the write it corrects.
            |deviating| Self::run_protocol(element, target, deviating, order),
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
        // sample cost. Whether it suppresses `AXEnhancedUserInterface` is the
        // caller's park/unpark decision, never implied by the interactive path.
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

/// What one write intent asks of the application's own-animation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WriteRoute {
    /// Whether the write wraps itself in `AXEnhancedUserInterface` suppression.
    suppress: bool,
    /// Whether the landed frame is read back and corrected.
    verify: bool,
}

/// Only park and unpark writes suppress `AXEnhancedUserInterface`; every
/// ordinary placement leaves it alone. Every write verifies its landed frame.
fn write_route(kind: &WriteKind) -> WriteRoute {
    match kind {
        WriteKind::Park { .. } | WriteKind::Unpark { .. } => WriteRoute {
            suppress: true,
            verify: true,
        },
        WriteKind::Place { .. } => WriteRoute {
            suppress: false,
            verify: true,
        },
    }
}

/// A position-only write never touches `AXSize`, so the size limits cannot
/// apply and the AX constraint read they need is pure cost.
const fn needs_size_limits(clamping: bool, axes: WriteAxes) -> bool {
    clamping && !matches!(axes, WriteAxes::PositionOnly)
}

#[cfg(test)]
mod tests {
    use super::frame_protocol::test_support::{FrameWrite, record};
    use slat_platform_api::legacy::{Rect, WindowWriteError, WriteAxes};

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

#[cfg(test)]
mod write_route_tests;
