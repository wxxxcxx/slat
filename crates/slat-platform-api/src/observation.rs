//! Push-style system observation ports and value-only event payloads.

use crate::pointer::PointerEvent;
use slat_core::{ProcessId, SpaceId, SurfaceId, WindowId};
use std::time::Duration;

/// How long a focus notification waits before the system focus fact is read.
///
/// A single `Cmd+Tab` or an App-internal window switch fires several
/// notifications (`AXFocusedWindowChanged`, the workspace activation, sometimes
/// a sheet's focus bounce). Reading once, after this window, names the last
/// window and delivers exactly one `FocusChanged`; it is short enough that the
/// focus ring still feels immediate. The value belongs to the domain for the
/// same reason every other product timing does: the platform maps it to a
/// dispatch deadline and never invents its own rhythm.
pub const FOCUS_CHANGE_DEBOUNCE: Duration = Duration::from_millis(50);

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

    /// Report every Accessibility `AXFocusedWindowChanged` of an observed
    /// application as a bare "focus moved" ping.
    ///
    /// Window observation has no focus fact of its own (a focused window is
    /// not a window fact), and the ping deliberately carries no payload: the
    /// listener reads the system focus fact once, so a burst of callbacks
    /// cannot deliver a stale window identity. The callback runs on the
    /// observation worker's thread, hence the `Send` bound; it must only
    /// enqueue work on the main thread.
    fn set_on_focus_change(&mut self, _on_change: Option<Box<dyn FnMut() + Send>>) {}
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
    /// The system's focused window changed, coalesced by the platform source.
    ///
    /// `Some(id)` is the window the Accessibility focus fact names after the
    /// debounce window; `None` means no window owns focus (the desktop, or an
    /// application whose `AXFocusedWindow` read failed). One App-internal
    /// window switch produces this event: `AXFocusedWindowChanged` fires
    /// without an application activation.
    FocusChanged(Option<WindowId>),
    /// A window surface joined a Space (`1325`). Only paired handovers move
    /// identity; an isolated join means a genuinely new or detached window.
    SpaceSurfaceJoined {
        space: SpaceId,
        surface: SurfaceId,
    },
    /// A window surface left a Space (`1326`). Only paired handovers move
    /// identity; an isolated leave is not a window close.
    SpaceSurfaceLeft {
        space: SpaceId,
        surface: SurfaceId,
    },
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

pub trait SystemEventObserving {
    fn set_on_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent)>>);
    /// Install the thread-safe sink for SkyLight handover events. Adapters
    /// without a handover source keep the default no-op.
    fn set_on_handover_event(&mut self, _on_event: Option<Box<dyn FnMut(SystemEvent) + Send>>) {}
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
