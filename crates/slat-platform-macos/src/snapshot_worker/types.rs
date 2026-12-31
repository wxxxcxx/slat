use slat_platform_api::legacy::{SnapshotTarget, WindowId};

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
}

impl RefreshTarget {
    #[cfg(test)]
    pub(crate) fn new(
        window_id: WindowId,
        _proxy_rect: slat_platform_api::legacy::Rect,
        generation: u64,
        best_capture_size: slat_platform_api::legacy::Size,
    ) -> Self {
        let target = SnapshotTarget {
            target_aspect_ratio: if best_capture_size.height > 0.0 {
                best_capture_size.width / best_capture_size.height
            } else {
                1.0
            },
            best_capture_size,
        };
        Self::with_target(window_id, generation, target)
    }

    pub(super) fn with_target(
        window_id: WindowId,
        generation: u64,
        target: SnapshotTarget,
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
        }
    }
}

pub(crate) use slat_platform_api::{ResizeCompletion, SnapshotWorkerEvent};
