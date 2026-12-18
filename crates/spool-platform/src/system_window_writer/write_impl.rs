//! `WindowWriting` implementation for the Accessibility window writer.

use super::*;
use spool_domain::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, SpaceId, WindowWriting,
};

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
    /// (Item #164). Only `Park` and `Unpark` suppress
    /// `AXEnhancedUserInterface` for the duration of their write; every
    /// `Place`, whether `Instant` or `Animated`, leaves the attribute alone
    /// (Item #196 ticket 01, `accessibility::enhanced_ui_guard`). For `Place`,
    /// the interactive flag selects the pointer path, which skips clamping,
    /// the landing readback and never pays the off-Space fallback scan;
    /// `Park` and `Unpark` always take the full placement path with the
    /// bounded off-Space locator. `Reach::OffSpace` is the bounded locator for
    /// background-Space placements.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let route = write_route(&intent.kind);
        match intent.kind {
            // A park's geometry is always one whole frame: parking never
            // narrows to a single axis. Park suppresses the application's own
            // animation for this write; `allow_off_space` lets a background
            // Space's landing reach its window through the bounded fallback.
            WriteKind::Park { .. } => self.place_frame(
                window_id,
                intent.frame,
                false,
                true,
                WriteAxes::Full,
                FrameOrder::Park,
                route.suppress,
                route.verify,
            ),
            // An unpark lands a parked window back on its target slot: the
            // placement order, off-Space fallback allowed, and the same
            // suppression contract as the park it undoes.
            WriteKind::Unpark { .. } => self.place_frame(
                window_id,
                intent.frame,
                false,
                true,
                WriteAxes::Full,
                FrameOrder::Placement,
                route.suppress,
                route.verify,
            ),
            WriteKind::Place {
                transition: _,
                reach,
                clamping,
                pid,
                interactive,
                axes,
            } => {
                // Ordinary placements, instant or animated, never turn
                // `AXEnhancedUserInterface` off.
                let suppress = route.suppress;
                let verify = route.verify;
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
                        verify,
                    ),
                    None => self.place_frame(
                        window_id,
                        intent.frame,
                        clamping,
                        allow_off_space,
                        axes,
                        FrameOrder::Placement,
                        suppress,
                        verify,
                    ),
                }
            }
        }
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = crate::accessibility::perform_action(&element, "AXRaise");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let pid = window_pid(window_id)?;
        if !crate::appkit::activate_application(pid.0) {
            return Err(WindowWriteError::Platform(format!(
                "application for window #{} refused activation",
                window_id.0
            )));
        }
        let element = match element_for_pid(pid, window_id) {
            Ok(element) => element,
            Err(error) => {
                Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Application(
                    pid,
                ));
                return Err(error);
            }
        };
        let result = (|| {
            crate::accessibility::perform_action(&element, "AXRaise")?;
            crate::accessibility::set_boolean(&element, "AXMain", true)?;
            crate::accessibility::set_boolean(&element, "AXFocused", true)
        })();
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Application(pid));
        result
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        // Issue the request and return. The `AXMinimized` write is
        // sub-millisecond; the Dock animation and the fact it eventually
        // produces are confirmed by the engine loop, not here. Pressing the
        // title-bar button from this path is what froze the pointer for
        // 552–575 ms and then misread the in-flight animation as a failure.
        let result = crate::accessibility::write_minimize(&element);
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = crate::accessibility::press_control_result(&element, "AXMinimizeButton");
        Self::invalidate_snapshot(Self::window_scope(window_id));
        result
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = crate::accessibility::press_window_button(&element, "AXCloseButton");
        // The window leaves the inventory; its absence is only a fact once the
        // whole window list has been read again.
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        // Write request only; the system transition's fact is confirmed by the
        // engine loop, which also owns the bounded button fallback.
        let result = crate::accessibility::write_fullscreen(&element);
        // Full screen moves the window to its own Space, which re-scopes what
        // `AXWindows` enumerates.
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = crate::accessibility::write_exit_fullscreen(&element);
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = element(window_id)?;
        let result = crate::accessibility::press_control_result(&element, "AXFullScreenButton");
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        let result = crate::appkit::terminate_application(pid);
        Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        result
    }

    fn create_space_on_display(&self, display_id: &DisplayId) -> CreateSpaceOutcome {
        let outcome = crate::skylight::space_lifecycle::create_space_on_display(display_id);
        if matches!(outcome, CreateSpaceOutcome::Created(_)) {
            Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        }
        outcome
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> DestroySpaceOutcome {
        let outcome = crate::skylight::space_lifecycle::destroy_space_on_display(
            display_id,
            space_id,
            space_index,
        );
        if matches!(outcome, DestroySpaceOutcome::Destroyed(_)) {
            Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        }
        outcome
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome {
        let outcome = crate::skylight::space_lifecycle::move_space_on_display(
            display_id,
            space_id,
            target_index,
        );
        if matches!(outcome, MoveSpaceOutcome::Moved { .. }) {
            Self::invalidate_snapshot(crate::window_snapshot::InvalidationScope::Inventory);
        }
        outcome
    }
}
