//! Push-style system observation ports and value-only event payloads.

use crate::{DirtyReason, PointerEvent, ProcessId, WindowId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFactChange {
    Appeared(WindowId),
    Moved(WindowId),
    Resized(WindowId),
    Minimized(WindowId),
    Restored(WindowId),
    Vanished(WindowId),
}

impl WindowFactChange {
    pub const fn window_id(self) -> WindowId {
        match self {
            Self::Appeared(window_id)
            | Self::Moved(window_id)
            | Self::Resized(window_id)
            | Self::Minimized(window_id)
            | Self::Restored(window_id)
            | Self::Vanished(window_id) => window_id,
        }
    }

    pub const fn dirty_reason(self) -> DirtyReason {
        match self {
            Self::Appeared(_) => DirtyReason::WindowAppeared,
            Self::Moved(_) => DirtyReason::WindowMoved,
            Self::Resized(_) => DirtyReason::WindowResized,
            Self::Minimized(_) => DirtyReason::WindowMinimized,
            Self::Restored(_) => DirtyReason::WindowRestored,
            Self::Vanished(_) => DirtyReason::WindowVanished,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowObservationFailure {
    pub pid: ProcessId,
    pub reason: String,
}

impl WindowObservationFailure {
    pub fn new(pid: ProcessId, reason: impl Into<String>) -> Self {
        Self {
            pid,
            reason: reason.into(),
        }
    }
}

pub trait WindowObserving {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(WindowFactChange)>>);
    fn start(&mut self) -> Vec<WindowObservationFailure>;
    fn stop(&mut self);
    fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure>;
    fn remove_application(&mut self, pid: ProcessId);
    fn observed_application_count(&self) -> usize;

    /// Re-enumerate the windows of every tracked application.
    ///
    /// `AXWindows` only lists the windows on the active Space, so an
    /// application first observed while its windows were elsewhere has no
    /// window notifications registered. The engine calls this when the active
    /// Space changes; implementations must be idempotent and must not add a
    /// notification the observation already holds.
    fn reregister_windows(&mut self) {}

    /// Observe an application named by a launch or activation event.
    ///
    /// Unlike `observe_applications`, which covers applications that already
    /// own managed windows, this is the engine's chance to attach an observer
    /// *before* the application creates its first window. Implementations may
    /// scope it to foreground applications, treat windows that already exist
    /// as `WindowFactChange::Appeared`, and refuse registrations past their
    /// observation budget. Failures are reported like any other registration
    /// failure so the caller can diagnose the polling fallback.
    fn observe_application_event(&mut self, pid: ProcessId) -> Vec<WindowObservationFailure> {
        self.observe_applications(&[pid])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEvent {
    ApplicationActivated(ProcessId),
    ApplicationLaunched(ProcessId),
    ApplicationTerminated(ProcessId),
    ApplicationHidden,
    ApplicationUnhidden,
    SpaceChanged,
    DisplaysChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageManagerObservation {
    Enabled(bool),
    Failed(String),
}

pub trait StageManagerObserving {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(StageManagerObservation)>>);
    fn read(&self) -> Result<bool, String>;
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self);
}

impl SystemEvent {
    pub const fn dirty_reason(self) -> DirtyReason {
        match self {
            Self::ApplicationActivated(_) => DirtyReason::ApplicationActivated,
            Self::ApplicationLaunched(_) => DirtyReason::ApplicationLaunched,
            Self::ApplicationTerminated(_) => DirtyReason::ApplicationTerminated,
            Self::ApplicationHidden => DirtyReason::ApplicationHidden,
            Self::ApplicationUnhidden => DirtyReason::ApplicationUnhidden,
            Self::SpaceChanged => DirtyReason::SpaceChanged,
            Self::DisplaysChanged => DirtyReason::DisplaysChanged,
        }
    }
}

pub trait SystemEventObserving {
    fn set_on_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent)>>);
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self);
}

/// Independent push port for pointer input. Pointer monitoring has a different
/// lifecycle and failure surface from application/Space/display notifications,
/// so consumers must not inherit an empty pointer callback by accident.
pub trait PointerEventObserving {
    fn set_on_pointer_event(&mut self, on_event: Option<Box<dyn FnMut(PointerEvent)>>);
    fn start(&mut self);
    fn stop(&mut self);
}

#[cfg(test)]
mod tests {
    use super::{DirtyReason, WindowFactChange};
    use crate::WindowId;

    #[test]
    fn six_window_fact_changes_map_to_distinct_dirty_reasons() {
        let id = WindowId(42);
        assert_eq!(
            WindowFactChange::Appeared(id).dirty_reason(),
            DirtyReason::WindowAppeared
        );
        assert_eq!(
            WindowFactChange::Moved(id).dirty_reason(),
            DirtyReason::WindowMoved
        );
        assert_eq!(
            WindowFactChange::Resized(id).dirty_reason(),
            DirtyReason::WindowResized
        );
        assert_eq!(
            WindowFactChange::Minimized(id).dirty_reason(),
            DirtyReason::WindowMinimized
        );
        assert_eq!(
            WindowFactChange::Restored(id).dirty_reason(),
            DirtyReason::WindowRestored
        );
        assert_eq!(
            WindowFactChange::Vanished(id).dirty_reason(),
            DirtyReason::WindowVanished
        );
    }
}
