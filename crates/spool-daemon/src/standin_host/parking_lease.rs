//! Unified parking-suppression & control-grace query policy inside
//! [`StandInHost`].
//!
//! Four independent sources may hold a stand-in's real window back from
//! resize-parking:
//! - Three push-owned sets ([`ParkingSuppressionOwner::Transition`],
//!   [`ParkingSuppressionOwner::SplitHandleFollow`],
//!   [`ParkingSuppressionOwner::SlotDragFollow`]) whose active holds defer
//!   resize-parking with a `"layoutTransition"` diagnostic notice.
//! - The live [`ControlGrace`] handle shared with `engine_host/standins`,
//!   which defers resize-parking silently and also suppresses `present()`
//!   while a user-initiated Close/Minimize/Fullscreen action settles.

use crate::engine_host::ControlGrace;
use spool_domain::LogicalWindowId;
use std::collections::{BTreeMap, BTreeSet};

/// Independent push-owned parking suppression owners (4th owner is live
/// [`ControlGrace`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ParkingSuppressionOwner {
    Transition,
    SplitHandleFollow,
    SlotDragFollow,
}

/// Decision for one snapshot-worker resize-parking request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeParkingDecision {
    /// No lease or control grace holds the window; park normally.
    Allow,
    /// A transition or pointer-follow lease holds the window; defer and emit
    /// the `"layoutTransition"` notice.
    DeferForTransition,
    /// A control action grace period holds the window; defer silently.
    DeferSilently,
}

/// Single owner of all four resize-parking / presentation suppression inputs
/// inside `StandInHost`.
pub(super) struct ParkingLeases {
    leases: BTreeMap<ParkingSuppressionOwner, BTreeSet<LogicalWindowId>>,
    control_grace: ControlGrace,
}

impl Default for ParkingLeases {
    fn default() -> Self {
        Self {
            leases: BTreeMap::new(),
            control_grace: ControlGrace::empty(),
        }
    }
}

impl ParkingLeases {
    pub(super) fn bind_control_grace(&mut self, grace: ControlGrace) {
        self.control_grace = grace;
    }

    pub(super) fn set(
        &mut self,
        owner: ParkingSuppressionOwner,
        windows: &BTreeSet<LogicalWindowId>,
    ) {
        if windows.is_empty() {
            self.leases.remove(&owner);
        } else {
            self.leases.insert(owner, windows.clone());
        }
    }

    pub(super) fn clear_push_owners(&mut self) {
        self.leases.clear();
    }

    pub(super) fn decide_resize_parking(&self, logical: LogicalWindowId) -> ResizeParkingDecision {
        if self.leases.values().any(|set| set.contains(&logical)) {
            return ResizeParkingDecision::DeferForTransition;
        }
        if self.control_grace.contains(logical) {
            return ResizeParkingDecision::DeferSilently;
        }
        ResizeParkingDecision::Allow
    }

    pub(super) fn suppresses_present(&self, logical: LogicalWindowId) -> bool {
        self.control_grace.contains(logical)
    }

    pub(super) fn has_owner(
        &self,
        owner: ParkingSuppressionOwner,
        logical: LogicalWindowId,
    ) -> bool {
        self.leases
            .get(&owner)
            .is_some_and(|set| set.contains(&logical))
    }

    #[cfg(test)]
    pub(super) fn suppressed_for(
        &self,
        owner: ParkingSuppressionOwner,
    ) -> BTreeSet<LogicalWindowId> {
        self.leases.get(&owner).cloned().unwrap_or_default()
    }
}
