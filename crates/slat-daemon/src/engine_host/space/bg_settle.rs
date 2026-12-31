//! Bounded compositor-frame settle retries for background Space pre-layout.
//!
//! A background window write can return `Ok` while the application silently
//! refuses the position leg (Ghostty off-Space AXPosition, RM-214 round-2
//! evidence / `.scratch/background-space-layout/spec.md`). The CG frame check
//! catches that deviation and re-queues the Space after a short cooldown, at
//! most [`BG_LAYOUT_MAX_SETTLE_RETRIES`] times.

use slat_platform_api::legacy::{Rect, SpaceId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(in crate::engine_host) const BG_LAYOUT_MAX_SETTLE_RETRIES: u8 = 2;
pub(in crate::engine_host) const BG_LAYOUT_SETTLE_RETRY_DELAY: Duration =
    Duration::from_millis(150);
/// CG-of-record origin tolerance for the settle check, deliberately wider than
/// `slat_platform_api::legacy::ORIGIN_TOLERANCE` (1.0, AX landing) per RM-214 spec (2.0 pt).
const BG_LAYOUT_ORIGIN_TOLERANCE: f64 = 2.0;

#[derive(Debug)]
struct SettleRetry {
    used: u8,
    ready_at: Instant,
}

/// Per-Space retry count and next-attempt deadline.
#[derive(Debug, Default)]
pub(super) struct BgLayoutSettleRetries {
    entries: BTreeMap<SpaceId, SettleRetry>,
}

impl BgLayoutSettleRetries {
    pub(super) fn clear(&mut self, space: SpaceId) {
        self.entries.remove(&space);
    }

    pub(super) fn is_cooling(&self, space: SpaceId, now: Instant) -> bool {
        self.entries
            .get(&space)
            .is_some_and(|retry| now < retry.ready_at)
    }

    /// Schedule one retry for `space`; false once the bound is exhausted.
    pub(super) fn schedule(&mut self, space: SpaceId, now: Instant) -> bool {
        let used = self.retries_used(space);
        if used >= BG_LAYOUT_MAX_SETTLE_RETRIES {
            return false;
        }
        self.entries.insert(
            space,
            SettleRetry {
                used: used + 1,
                ready_at: now + BG_LAYOUT_SETTLE_RETRY_DELAY,
            },
        );
        true
    }

    pub(super) fn retries_used(&self, space: SpaceId) -> u8 {
        self.entries.get(&space).map_or(0, |retry| retry.used)
    }

    /// The earliest retry deadline among Spaces still waiting to be laid out.
    pub(super) fn next_deadline(
        &self,
        dirty: &std::collections::BTreeSet<SpaceId>,
    ) -> Option<Instant> {
        self.entries
            .iter()
            .filter(|(space, _)| dirty.contains(space))
            .map(|(_, retry)| retry.ready_at)
            .min()
    }
}

pub(in crate::engine_host) fn origin_off(target: Rect, observed: Rect) -> bool {
    (target.origin.x - observed.origin.x).abs() > BG_LAYOUT_ORIGIN_TOLERANCE
        || (target.origin.y - observed.origin.y).abs() > BG_LAYOUT_ORIGIN_TOLERANCE
}

pub(in crate::engine_host) fn format_rect(rect: Rect) -> String {
    format!(
        "{:.1},{:.1},{:.1},{:.1}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}
