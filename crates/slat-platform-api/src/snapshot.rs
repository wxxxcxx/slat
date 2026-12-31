//! Semantic snapshot-worker values and runtime seam shared by the daemon's
//! background capture worker and the implementation-package stand-in host.

use crate::{SnapshotTarget, WindowScreenshot};
use slat_core::{Rect, WindowId};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

/// What happened to a worker's resize request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResizeCompletion {
    /// The park write was issued; the worker may capture the new geometry.
    Completed,
    /// The window's frame is owned by another action, so nothing was written.
    Deferred,
    /// The park write was issued but the platform refused it.
    Refused(String),
}

#[derive(Debug, Clone)]
pub enum SnapshotWorkerEvent {
    ResizeRequest {
        window_id: WindowId,
        generation: u64,
        frame: Rect,
    },
    Ready {
        window_id: WindowId,
        generation: u64,
        screenshot: WindowScreenshot,
    },
    PermissionDenied {
        window_id: WindowId,
        generation: u64,
    },
    Unavailable {
        window_id: WindowId,
        generation: u64,
    },
}

impl SnapshotWorkerEvent {
    pub const fn window_id(&self) -> WindowId {
        match self {
            Self::ResizeRequest { window_id, .. }
            | Self::Ready { window_id, .. }
            | Self::PermissionDenied { window_id, .. }
            | Self::Unavailable { window_id, .. } => *window_id,
        }
    }

    pub const fn generation(&self) -> u64 {
        match self {
            Self::ResizeRequest { generation, .. }
            | Self::Ready { generation, .. }
            | Self::PermissionDenied { generation, .. }
            | Self::Unavailable { generation, .. } => *generation,
        }
    }
}

/// Wake callback the snapshot worker invokes when an event arrives.
pub trait SnapshotWake: Send + Sync {
    fn wake(&self);
}

/// Background snapshot capture runtime injected into the stand-in host.
pub trait SnapshotRuntime {
    fn start(&mut self);
    fn stop(&mut self);
    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget);
    fn unregister(&self, window_id: WindowId);
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion);
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent>;
    fn refresh_if_due(&self, _now: Instant) {}
    fn next_deadline(&self, _now: Instant) -> Option<Instant> {
        None
    }
}

impl<T: SnapshotRuntime> SnapshotRuntime for Rc<RefCell<T>> {
    fn start(&mut self) {
        self.borrow_mut().start();
    }
    fn stop(&mut self) {
        self.borrow_mut().stop();
    }
    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget) {
        self.borrow().register(window_id, generation, target);
    }
    fn unregister(&self, window_id: WindowId) {
        self.borrow().unregister(window_id);
    }
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        self.borrow()
            .resize_completed(window_id, generation, completion);
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        self.borrow().drain_events()
    }
    fn refresh_if_due(&self, now: Instant) {
        self.borrow().refresh_if_due(now);
    }
    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        self.borrow().next_deadline(now)
    }
}
