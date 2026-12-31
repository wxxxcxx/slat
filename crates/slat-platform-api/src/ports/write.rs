use super::types::{ReadError, WindowWriteError};
use crate::space_switch::SpaceSwitchAnimation;
use crate::{PlaceKind, PlaceRequest, Reach, WriteAxes};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome, WindowId,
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

#[derive(Debug, Clone, Copy, PartialEq)]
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

/// One layout write: the target frame plus every placement dimension the
/// engine resolved for it.
///
/// A layout write is issued per task, not per system call (ADR-0008):
/// [`WindowWriting::write`] sends the request and returns — it never reads
/// back, retries, or sleeps (ADR-0014 §4). So a write the application refuses
/// is not judged within the same pass; it usually surfaces on a later layout
/// pass that reads the live frame, compares it with the recorded effect, and
/// rewrites (see Unconfirmed Retry).
///
/// The intent is the whole contract: parking geometry, off-Space reachability
/// and container-degradation decisions are engine policy made *before* the
/// write, not parameters the writer may reinterpret.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WriteIntent {
    /// The frame the window should end up at. For [`WriteKind::Park`] this is
    /// the off-screen parking rect; for [`WriteKind::Unpark`] it is the
    /// on-screen target slot the parked window returns to.
    pub frame: Rect,
    pub kind: WriteKind,
}

impl WriteIntent {
    /// A placement that reaches the window through the ordinary on-screen
    /// locator; it never suppresses application animation.
    pub const fn place(frame: Rect, clamping: bool) -> Self {
        Self {
            frame,
            kind: WriteKind::Place {
                reach: Reach::Visible,
                clamping,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        }
    }

    /// Narrow the placement to the axes it actually changes.
    ///
    /// A park is never narrowed: parking geometry is one frame, so a park
    /// keeps [`WriteAxes::Full`] whatever the caller asks for.
    pub fn with_axes(mut self, axes: WriteAxes) -> Self {
        if let WriteKind::Place { axes: current, .. } = &mut self.kind {
            *current = axes;
        }
        self
    }

    /// The axes this intent asks the writer to change.
    pub const fn axes(&self) -> WriteAxes {
        match self.kind {
            WriteKind::Place { axes, .. } => axes,
            WriteKind::Park { .. } | WriteKind::Unpark { .. } => WriteAxes::Full,
        }
    }

    /// A park write: move the real window off screen without treating it as
    /// placed. On this platform a park and a non-animated place are the same
    /// system call; they differ in what the engine records afterwards.
    /// A park write issued through the interactive pass's writer stack: the
    /// same two-leg-begin move, but observers can tell which pass asked.
    pub const fn park_interactive(frame: Rect) -> Self {
        Self {
            frame,
            kind: WriteKind::Park { interactive: true },
        }
    }

    pub const fn park(frame: Rect) -> Self {
        Self {
            frame,
            kind: WriteKind::Park { interactive: false },
        }
    }

    /// An unpark write: move a parked real window back on screen to its target
    /// slot. Shares the park path's suppression contract.
    pub const fn unpark_interactive(frame: Rect) -> Self {
        Self {
            frame,
            kind: WriteKind::Unpark { interactive: true },
        }
    }

    pub const fn unpark(frame: Rect) -> Self {
        Self {
            frame,
            kind: WriteKind::Unpark { interactive: false },
        }
    }

    /// Translate a platform placement request back into the write contract
    /// it carries: ordinary placements keep their axes, reach, clamping,
    /// process hint and interactive flag; park/unpark legs keep only their
    /// interactive flag because their order and suppression are fixed by the
    /// kind.
    pub fn from_place_request(request: &PlaceRequest) -> Self {
        let kind = match request.kind {
            PlaceKind::Place => WriteKind::Place {
                reach: request.reach,
                clamping: request.constrain,
                pid: request.pid,
                interactive: request.interactive,
                axes: request.axes,
            },
            PlaceKind::Park => WriteKind::Park {
                interactive: request.interactive,
            },
            PlaceKind::Unpark => WriteKind::Unpark {
                interactive: request.interactive,
            },
        };
        Self {
            frame: request.frame,
            kind,
        }
    }
}

/// The kind of one layout write.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WriteKind {
    /// Move the real window off screen; the caller records the effect, not
    /// the write, as the window's placement. The interactive pass's
    /// assembly-point policy flips the flag the same way it does for
    /// [`WriteKind::Place`]; the platform adapter parks identically either
    /// way, the flag only carries the issuing pass to observers.
    Park { interactive: bool },
    /// Move a parked real window back on screen to its target slot. The
    /// platform adapter uses the placement order and suppresses the
    /// application's own animation like a park does.
    Unpark { interactive: bool },
    /// Place the window at [`WriteIntent::frame`]. Every former placement
    /// method variant is a field here. No `Place` suppresses
    /// `AXEnhancedUserInterface`; only `Park` and `Unpark` do.
    Place {
        /// Which locator may be used to find the window element.
        reach: Reach,
        /// Clamp the frame to the window's live size limits before writing.
        clamping: bool,
        /// The owning process, when the caller already read it. Saves the
        /// adapter a whole-session window-list enumeration.
        pid: Option<ProcessId>,
        /// The interactive pass's assembly-point policy. The adapter's
        /// interactive path skips clamping and the off-Space fallback; the
        /// pass rewrites this field after assembling its writer stack, never
        /// per call site.
        interactive: bool,
        /// Which axes of the frame this write actually changes. Defaults to
        /// [`WriteAxes::Full`]; narrowing is a caller decision, the writer
        /// never infers it.
        axes: WriteAxes,
    },
}

pub trait WindowWriting {
    /// Issue one layout write and return.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError>;

    /// Issue one write directly to the platform, bypassing any desired-state
    /// capture adapter. Shutdown restore uses this so its readback sees the
    /// restored frame before the process exits.
    fn write_direct(
        &self,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        self.write(window_id, intent)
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
    /// Issue the native full-screen exit request through the settable window
    /// attribute.
    fn exit_fullscreen(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot exit full screen".into(),
        ))
    }
    /// Press the title-bar full-screen button with the short control timeout.
    fn press_fullscreen_button(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot press the fullscreen button".into(),
        ))
    }
    /// Ask the process to quit gracefully through AppKit's
    /// `NSRunningApplication.terminate()`. A refusal or missing application is
    /// a platform error; process-level protection belongs to the caller.
    fn terminate_application(&self, _pid: i32) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot terminate applications".into(),
        ))
    }
    /// Create a desktop Space on `display_id`, confirmed by live readback.
    fn create_space_on_display(&self, _display_id: &DisplayId) -> CreateSpaceOutcome {
        CreateSpaceOutcome::Unsupported
    }
    /// Destroy `space_id` (at 0-based `space_index`) on `display_id`.
    fn destroy_space_on_display(
        &self,
        _display_id: &DisplayId,
        _space_id: SpaceId,
        _space_index: usize,
    ) -> DestroySpaceOutcome {
        DestroySpaceOutcome::Unsupported
    }
    /// Move `space_id` to 0-based `target_index` on `display_id`.
    fn move_space_on_display(
        &self,
        _display_id: &DisplayId,
        _space_id: SpaceId,
        _target_index: usize,
    ) -> MoveSpaceOutcome {
        MoveSpaceOutcome::Unsupported
    }
}

/// Borrowed writers are writers themselves, so the engine's writer-chain
/// wrappers can own their inner writer by value while call sites keep
/// borrowing the platform adapter.
impl<W: WindowWriting + ?Sized> WindowWriting for &W {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        (**self).write(window_id, intent)
    }

    fn write_direct(
        &self,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        (**self).write_direct(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).press_minimize_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).close(window_id)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).enter_fullscreen(window_id)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).exit_fullscreen(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        (**self).press_fullscreen_button(window_id)
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        (**self).terminate_application(pid)
    }

    fn create_space_on_display(&self, display_id: &DisplayId) -> CreateSpaceOutcome {
        (**self).create_space_on_display(display_id)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> DestroySpaceOutcome {
        (**self).destroy_space_on_display(display_id, space_id, space_index)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome {
        (**self).move_space_on_display(display_id, space_id, target_index)
    }
}
