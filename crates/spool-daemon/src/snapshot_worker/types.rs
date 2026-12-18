use spool_domain::{CaptureRequest, Rect, SnapshotTarget, WindowId, WindowScreenshot};

#[derive(Debug, Clone)]
pub(crate) struct RefreshTarget {
    pub(super) window_id: WindowId,
    pub(super) target: SnapshotTarget,
    pub(super) generation: u64,
    pub(super) last_captured_ratio: Option<f64>,
    pub(super) resized_ratio: Option<f64>,
    pub(super) resize_requested: bool,
    /// Whether this deferral episode was already diagnosed, so a grace period
    /// spanning several refreshes leaves one record instead of one per tick.
    pub(super) deferred_reported: bool,
    /// The last time this target reported a starved or degraded refresh
    /// (`None` until the first report). One record per interval keeps a window
    /// whose live facts stay unreadable from writing a diagnostic every tick.
    pub(super) last_starvation_report: Option<std::time::Instant>,
    /// The last time this target reported an uncapturable window. A separate
    /// slot, so a just-reported degraded frame read cannot swallow the
    /// `Notice` that says the capture itself failed.
    pub(super) last_unavailable_report: Option<std::time::Instant>,
    pub(super) title: Option<String>,
    /// Configured Resident-mode snapshot blur in points; `0` keeps captures
    /// sharp. Set from the worker configuration, not the main thread.
    pub(super) blur_radius_points: f64,
}

impl RefreshTarget {
    #[cfg(test)]
    pub(crate) fn new(
        window_id: WindowId,
        _proxy_rect: spool_domain::Rect,
        generation: u64,
        best_capture_size: spool_domain::Size,
    ) -> Self {
        let target = SnapshotTarget {
            target_aspect_ratio: if best_capture_size.height > 0.0 {
                best_capture_size.width / best_capture_size.height
            } else {
                1.0
            },
            best_capture_size,
        };
        Self::with_target(window_id, generation, target, 0.0)
    }

    pub(super) fn with_target(
        window_id: WindowId,
        generation: u64,
        target: SnapshotTarget,
        blur_radius_points: f64,
    ) -> Self {
        Self {
            window_id,
            target,
            generation,
            last_captured_ratio: None,
            resized_ratio: None,
            resize_requested: false,
            deferred_reported: false,
            last_starvation_report: None,
            last_unavailable_report: None,
            title: None,
            blur_radius_points,
        }
    }

    /// The capture request this target hands the capture port: the configured
    /// blur in points and the parked window's point width.
    pub(super) fn capture_request(&self) -> CaptureRequest {
        CaptureRequest {
            blur_radius_points: self.blur_radius_points,
            point_width: self.target.best_capture_size.width,
        }
    }
}

/// What happened to a worker's resize request. The engine loop answers every
/// `ResizeRequest` with one of these; a skipped write is never `Completed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResizeCompletion {
    /// The park write was issued; the worker may capture the new geometry.
    Completed,
    /// The window's frame is owned by another action, so nothing was written.
    /// The old ratio stays and the next refresh asks again rather than
    /// treating the skipped write as reached (ADR-0032 constraint 3).
    Deferred,
    /// The park write was issued but the platform refused it.
    Refused(String),
}

#[derive(Debug, Clone)]
pub(crate) enum SnapshotWorkerEvent {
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
    pub(crate) fn window_id(&self) -> WindowId {
        match self {
            Self::ResizeRequest { window_id, .. }
            | Self::Ready { window_id, .. }
            | Self::PermissionDenied { window_id, .. }
            | Self::Unavailable { window_id, .. } => *window_id,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        match self {
            Self::ResizeRequest { generation, .. }
            | Self::Ready { generation, .. }
            | Self::PermissionDenied { generation, .. }
            | Self::Unavailable { generation, .. } => *generation,
        }
    }
}
