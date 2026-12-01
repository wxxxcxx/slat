use super::types::{ReadError, WindowWriteError};
use crate::{
    DisplayId, Point, ProcessId, Rect, SpaceId, SpaceSwitchAnimation, SpaceSwitchOutcome, WindowId,
};

pub trait PointerWriting {
    fn warp_pointer(&self, point: Point) -> Result<(), ReadError>;
}

pub trait SpaceSwitching {
    /// Switch `display` to `space` using the configured transition mode and
    /// stretch duration in milliseconds.
    ///
    /// `origin` is the target of this process's own still-unconfirmed
    /// in-flight transition, if one exists (ADR-0039 third revision). The
    /// gesture transport is step-relative: a follow-up gesture must count its
    /// steps from the in-flight transition's target, never from the live
    /// `current_space`, which mid-transition still reads as the
    /// pre-transition Space — counting from there stacks the steps and lands
    /// past the target. `None` means no transition is in flight and the live
    /// current Space is the base.
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSpaceMoveOutcome {
    /// The dispatcher returned; membership still requires readback.
    Dispatched,
    /// No dispatch occurred because the platform capability is unavailable.
    Unsupported,
    /// No dispatch occurred because worker setup or preflight failed.
    Failed,
    /// Dispatch may have started, but its completion is unknown.
    ///
    /// Callers must treat this like [`Self::Dispatched`] and use membership
    /// readback before committing engine state.
    Indeterminate,
}

pub trait WindowSpaceMoving {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome;
}

pub trait WindowWriting {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError>;
    /// Place a window that ordinary AX enumeration cannot locate.
    ///
    /// [`Self::place`] finds the element through `AXWindows`, which lists only
    /// the windows of the Space each display currently shows. A window that
    /// belongs to a background Space is absent from that list even though the
    /// window still exists and accepts a frame write. Restore uses this method
    /// to move such a window back onto its display without changing its Space
    /// membership (measured on macOS 27: CG bounds change, the application's
    /// `NSWindow` follows, Space membership is unchanged, no Space switch).
    ///
    /// The default is ordinary [`Self::place`]: an adapter without a second
    /// locator answers the same way, so a caller never mistakes "not supported"
    /// for a successful write.
    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }
    /// Place a window whose owning process the caller already knows.
    ///
    /// [`Self::place`] has to ask the WindowServer which process owns the
    /// window, and on this platform that question is answered by enumerating
    /// the whole session's window list. A caller that just read the same
    /// window from the WindowServer already has the answer; passing it removes
    /// a redundant full-session enumeration from the latency-critical path.
    ///
    /// The default ignores `pid` and defers to [`Self::place`], so an adapter
    /// without a cheaper lookup changes no behaviour.
    fn place_for_pid(
        &self,
        _pid: ProcessId,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }
    /// Explicit instant write, used by park/restore and other off-screen legs.
    /// Defaults to ordinary `place`, which suppresses application animation.
    fn place_instant(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }

    /// On-screen real→real write that may use the application's own frame
    /// animation. The default falls back to the ordinary instant `place` for
    /// adapters that do not distinguish animation intent; a caller emitting
    /// `Animated` never asks for an off-screen/park write through this method.
    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    /// [`Self::place_animated`] with the owning process already known.
    fn place_animated_for_pid(
        &self,
        _pid: ProcessId,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }
    /// Continuous on-screen real→real write that may use the application's
    /// own frame animation.
    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }
    /// Explicit instant variant of [`Self::place_off_space`], used by restore.
    fn place_off_space_instant(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place_off_space(window_id, frame, clamping)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place_interactive(window_id, frame)
    }
    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    /// Issue the minimize request through the settable window attribute.
    ///
    /// This is a request, not a confirmation: the write is sub-millisecond and
    /// returns without waiting for the Dock animation or even for the attribute
    /// to reflect it. The caller confirms with [`super::WindowReading::control_state`]
    /// on a later engine-loop generation and falls back to
    /// [`Self::press_minimize_button`] only when the fact is still missing.
    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    /// Press the title-bar minimize button, bounded by the adapter's short
    /// control messaging timeout. The engine calls this from its loop, never
    /// from the pointer path.
    fn press_minimize_button(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot press the minimize button".into(),
        ))
    }
    /// Close the real window through its title-bar close button.
    fn close(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot close windows".into(),
        ))
    }
    /// Issue the native full-screen request through the settable window
    /// attribute. Like [`Self::minimize`] this does not wait for the system
    /// transition; the caller confirms later and falls back to
    /// [`Self::press_fullscreen_button`].
    fn enter_fullscreen(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot enter full screen".into(),
        ))
    }
    /// Press the title-bar full-screen button with the short control timeout.
    fn press_fullscreen_button(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot press the fullscreen button".into(),
        ))
    }
}
