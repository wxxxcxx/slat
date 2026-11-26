//! AX implementation of the task-oriented WindowWriting port.

use spool_domain::{Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WindowWriting};

use super::SystemDesktop;

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWindowWriter;

impl SystemWindowWriter {
    pub const fn new() -> Self {
        Self
    }

    fn window_pid(window_id: WindowId) -> Result<spool_domain::ProcessId, WindowWriteError> {
        super::cg::window_by_id(window_id)
            .map_err(|error| WindowWriteError::Platform(error.to_string()))?
            .map(|window| window.pid)
            .ok_or(WindowWriteError::WindowNotFound(window_id))
    }

    fn element_for_pid(
        pid: spool_domain::ProcessId,
        window_id: WindowId,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        Self::element_for_pid_anywhere(pid, window_id, false)
    }

    /// `AXWindows` is the current Space's on-screen subset, so a window on a
    /// background Space answers `WindowNotFound` there even though it exists.
    /// [`Self::element_for_pid_anywhere`] can instead fall through to the
    /// bounded remote-token scan, which locates an off-Space element without
    /// switching Spaces.
    fn element_for_pid_anywhere(
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        allow_off_space: bool,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        match super::accessibility::locate_window(pid, window_id) {
            Ok(Some(element)) => Ok(element),
            Ok(None) if allow_off_space => super::accessibility::locate_window_remotely(
                pid, window_id,
            )
            .map_err(map_read_error)?
            .ok_or_else(|| {
                // Not `WindowNotFound`: the window may still exist, we just
                // could not reach it through either locator. Reporting "gone"
                // here would hide a failed restore behind a false fact.
                WindowWriteError::Platform(format!(
                    "window #{} could not be located through AXWindows or the off-Space AX token",
                    window_id.0
                ))
            }),
            Ok(None) => Err(WindowWriteError::WindowNotFound(window_id)),
            Err(error) => Err(map_read_error(error)),
        }
    }

    fn element(
        &self,
        window_id: WindowId,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        let pid = Self::window_pid(window_id)?;
        Self::element_for_pid(pid, window_id)
    }

    fn run_protocol(
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        run_frame_protocol(
            frame,
            |size| super::accessibility::set_size(element, "AXSize", size),
            |origin| super::accessibility::set_position(element, "AXPosition", origin),
        )
    }

    /// Run a frame protocol under the animation intent the caller selected.
    /// `guard` is the enhanced-UI suppression scope: park/restore and every
    /// off-screen leg enter it; an on-screen animated write does not. The
    /// `size → position → size` protocol itself is unchanged either way.
    fn apply_animation_intent<T>(
        animated: bool,
        guard: impl FnOnce() -> Result<T, WindowWriteError>,
        write: impl FnOnce() -> Result<T, WindowWriteError>,
    ) -> Result<T, WindowWriteError> {
        if animated { write() } else { guard() }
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
        animated: bool,
    ) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        Self::place_frame_for_pid(pid, window_id, frame, clamping, allow_off_space, animated)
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
        animated: bool,
    ) -> Result<(), WindowWriteError> {
        let element = Self::element_for_pid_anywhere(pid, window_id, allow_off_space)?;
        let target = if clamping {
            let limits = SystemDesktop::new()
                .size_limits(window_id)
                .unwrap_or(WindowLimits::unconstrained());
            Rect::new(
                frame.origin.x,
                frame.origin.y,
                clamp_axis(frame.size.width, limits.min_width, limits.max_width),
                clamp_axis(frame.size.height, limits.min_height, limits.max_height),
            )
        } else {
            frame
        };

        // `AXEnhancedUserInterface` drives the target application's own frame
        // animation. Park/restore and every off-screen leg must suppress it;
        // an on-screen real→real `Animated` write leaves it alone so the
        // application may interpolate the move/resize. The size→position→size
        // protocol itself is unchanged.
        let result = Self::apply_animation_intent(
            animated,
            || {
                super::accessibility::with_enhanced_ui_disabled(pid, || {
                    Self::run_protocol(&element, target)
                })
            },
            || Self::run_protocol(&element, target),
        );
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    /// The pointer path skips readback for latency. `animated` decides whether
    /// the enhanced-UI suppression scope is entered: a proxy reveal or a park
    /// write must pass `false`, while continuous real→real interaction may pass
    /// `true` to let the application interpolate the frame.
    fn place_interactive_frame(
        &self,
        window_id: WindowId,
        frame: Rect,
        animated: bool,
    ) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        let element = Self::element_for_pid(pid, window_id)?;
        let result = Self::apply_animation_intent(
            animated,
            || {
                super::accessibility::with_enhanced_ui_disabled(pid, || {
                    Self::run_protocol(&element, frame)
                })
            },
            || Self::run_protocol(&element, frame),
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
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place_frame(window_id, frame, clamping, false, false)
    }

    fn place_for_pid(
        &self,
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        Self::place_frame_for_pid(pid, window_id, frame, clamping, false, false)
    }

    /// Restore's off-Space path. The ordinary lookup runs first; only when
    /// `AXWindows` cannot name the window does the bounded remote-token scan
    /// run. This is deliberately not part of [`Self::place`] or
    /// [`Self::place_interactive`]: the scan costs 40–60 ms on a hit and up to
    /// [`super::accessibility::REMOTE_SCAN_BUDGET`] on a miss, which the layout
    /// and pointer paths must not pay.
    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place_frame(window_id, frame, clamping, true, false)
    }

    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place_frame(window_id, frame, false, false, true)
    }

    fn place_animated_for_pid(
        &self,
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        Self::place_frame_for_pid(pid, window_id, frame, false, false, true)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_interactive_frame(window_id, frame, true)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        // A proxy reveal still moves a real window across the display. Keep the
        // enhanced-UI no-animation scope so AppKit's automatic animation cannot
        // reintroduce the flicker ADR-0021 forbids.
        self.place_interactive_frame(window_id, frame, false)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::perform_action(&element, "AXRaise");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        if !super::appkit::activate_application(pid.0) {
            return Err(WindowWriteError::Platform(format!(
                "application for window #{} refused activation",
                window_id.0
            )));
        }
        let element = match Self::element_for_pid(pid, window_id) {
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
        let element = self.element(window_id)?;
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
        let element = self.element(window_id)?;
        let result = super::accessibility::press_control_result(&element, "AXMinimizeButton");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::press_window_button(&element, "AXCloseButton");
        // The window leaves the inventory; its absence is only a fact once the
        // whole window list has been read again.
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        // Write request only; the system transition's fact is confirmed by the
        // engine loop, which also owns the bounded button fallback.
        let result = super::accessibility::write_fullscreen(&element);
        // Full screen moves the window to its own Space, which re-scopes what
        // `AXWindows` enumerates.
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::press_control_result(&element, "AXFullScreenButton");
        Self::invalidate_snapshot(super::window_snapshot::InvalidationScope::Inventory);
        result
    }
}

/// One frame-write step, named so tests can assert the protocol order.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum FrameWrite {
    Position(spool_domain::Point),
    Size(spool_domain::Size),
}

/// Writes one frame as `size → position → size`.
///
/// Never reorder this to `position → size`. macOS clamps every `AXSize` write
/// to what fits on the display the window is currently on, so a size written
/// after the move is clamped against the *old* display; the window would land
/// on the new display with a truncated frame. Writing the size first, moving,
/// and writing the same size again gives the window its full size on the
/// display it now occupies. yabai, AeroSpace, Silica, Hammerspoon and
/// Rectangle all use this order for exactly this reason
/// (`.scratch/wm-research/window-management-comparison.md` §3.1).
fn run_frame_protocol(
    frame: Rect,
    mut write_size: impl FnMut(spool_domain::Size) -> Result<(), WindowWriteError>,
    mut write_position: impl FnMut(spool_domain::Point) -> Result<(), WindowWriteError>,
) -> Result<(), WindowWriteError> {
    write_size(frame.size)?;
    write_position(frame.origin)?;
    write_size(frame.size)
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

fn map_read_error(error: spool_domain::ReadError) -> WindowWriteError {
    match error {
        spool_domain::ReadError::AccessibilityDenied => WindowWriteError::AccessibilityDenied,
        other => WindowWriteError::Platform(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameWrite, run_frame_protocol};
    use spool_domain::{Rect, WindowWriteError};
    use std::cell::RefCell;

    /// Records every step the protocol issues, optionally failing the write at
    /// `fail_at` (zero-based) to lock the error semantics.
    fn record(
        frame: Rect,
        fail_at: Option<usize>,
    ) -> (Vec<FrameWrite>, Result<(), WindowWriteError>) {
        let writes = RefCell::new(Vec::new());
        let write = |step: FrameWrite| {
            let mut writes = writes.borrow_mut();
            let index = writes.len();
            writes.push(step);
            if fail_at == Some(index) {
                Err(WindowWriteError::AccessibilityDenied)
            } else {
                Ok(())
            }
        };
        let result = run_frame_protocol(
            frame,
            |size| write(FrameWrite::Size(size)),
            |origin| write(FrameWrite::Position(origin)),
        );
        (writes.into_inner(), result)
    }

    /// macOS clamps a size write to what fits on the display the window is
    /// currently on. The protocol therefore writes size, moves the window, and
    /// writes the same size again so the window reaches its full size on the
    /// display it now occupies (see `run_frame_protocol`).
    #[test]
    fn animation_intent_controls_the_guard_without_changing_the_protocol() {
        let guard = RefCell::new(0);
        let writes = RefCell::new(0);
        let run = |animated: bool| {
            guard.borrow_mut();
            super::SystemWindowWriter::apply_animation_intent(
                animated,
                || {
                    *guard.borrow_mut() += 1;
                    run_frame_protocol(
                        Rect::new(0.0, 0.0, 10.0, 10.0),
                        |_| {
                            *writes.borrow_mut() += 1;
                            Ok(())
                        },
                        |_| Ok(()),
                    )
                },
                || {
                    run_frame_protocol(
                        Rect::new(0.0, 0.0, 10.0, 10.0),
                        |_| {
                            *writes.borrow_mut() += 1;
                            Ok(())
                        },
                        |_| Ok(()),
                    )
                },
            )
            .unwrap()
        };
        run(false);
        assert_eq!(*guard.borrow(), 1, "park/restore enters the guard");
        run(true);
        assert_eq!(
            *guard.borrow(),
            1,
            "on-screen animated write skips the guard"
        );
        assert_eq!(*writes.borrow(), 4, "both paths write size twice");
    }

    #[test]
    fn the_frame_protocol_writes_size_position_size() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, None);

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
        let (writes, result) = record(frame, Some(1));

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
