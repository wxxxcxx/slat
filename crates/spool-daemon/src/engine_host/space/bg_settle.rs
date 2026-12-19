//! Bounded compositor-frame settle retries for background Space pre-layout.
//!
//! A background window write can return `Ok` while the application silently
//! refuses the position leg (Ghostty off-Space AXPosition, RM-214 round-2
//! evidence / `.scratch/background-space-layout/spec.md`). The CG frame check
//! catches that deviation and re-queues the Space after a short cooldown, at
//! most [`BG_LAYOUT_MAX_SETTLE_RETRIES`] times.

use super::bg_discovery::BackgroundSpaceDiscovery;
use spool_domain::{Rect, SpaceId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(in crate::engine_host) const BG_LAYOUT_MAX_SETTLE_RETRIES: u8 = 2;
pub(in crate::engine_host) const BG_LAYOUT_SETTLE_RETRY_DELAY: Duration =
    Duration::from_millis(150);
/// CG-of-record origin tolerance for the settle check, deliberately wider than
/// `spool_domain::ORIGIN_TOLERANCE` (1.0, AX echo) per RM-214 spec (2.0 pt).
const BG_LAYOUT_ORIGIN_TOLERANCE: f64 = 2.0;

#[derive(Debug)]
struct SettleRetry {
    used: u8,
    ready_at: Instant,
}

/// Per-Space retry count and next-attempt deadline.
#[derive(Debug, Default)]
pub(in crate::engine_host) struct BgLayoutSettleRetries {
    entries: BTreeMap<SpaceId, SettleRetry>,
}

impl BgLayoutSettleRetries {
    pub(in crate::engine_host) fn clear(&mut self, space: SpaceId) {
        self.entries.remove(&space);
    }

    pub(in crate::engine_host) fn is_cooling(&self, space: SpaceId, now: Instant) -> bool {
        self.entries
            .get(&space)
            .is_some_and(|retry| now < retry.ready_at)
    }

    /// Schedule one retry for `space`; false once the bound is exhausted.
    pub(in crate::engine_host) fn schedule(&mut self, space: SpaceId, now: Instant) -> bool {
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

    pub(in crate::engine_host) fn retries_used(&self, space: SpaceId) -> u8 {
        self.entries.get(&space).map_or(0, |retry| retry.used)
    }
}

impl BackgroundSpaceDiscovery {
    /// Take the first dirty background Space that is not cooling down from a
    /// settled-frame retry; cooling Spaces stay marked for a later tick.
    pub(in crate::engine_host) fn take_next_dirty_space(
        &mut self,
        now: Instant,
    ) -> Option<SpaceId> {
        let space = self
            .bg_layout_dirty
            .iter()
            .copied()
            .find(|space| !self.bg_layout_settle.is_cooling(*space, now))?;
        self.bg_layout_dirty.remove(&space);
        Some(space)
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
