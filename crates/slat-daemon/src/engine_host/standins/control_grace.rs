//! The Control Action Grace fact: which windows a just-dispatched control
//! action may still touch, and the live handle the presentation side asks.
//!
//! The engine's stand-in controls state owns the map; [`ControlGrace`] is the
//! shared handle cloned into the stand-in host and the writers. There is no
//! pushed copy and no sync step.

use slat_core::LogicalWindowId;
use slat_domain::StandInControlAction;
use slat_platform_api::StandInPresentationSuppression;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

/// The engine-side confirmation of one control write and, when needed, its
/// bounded button fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct ControlFallback {
    /// Whether the attribute write was accepted. A refused write presses the
    /// button without waiting for a fact.
    pub(in crate::engine_host) write_accepted: bool,
    /// The first engine-loop tick at or after this instant may confirm and
    /// press.
    pub(in crate::engine_host) at: Instant,
    /// The button fallback already ran; it runs at most once.
    pub(in crate::engine_host) attempted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct PendingControlAction {
    pub(in crate::engine_host) action: StandInControlAction,
    pub(in crate::engine_host) deadline: Instant,
    /// `None` for actions with no button fallback (close). Set right after the
    /// write so the fallback knows whether the write was accepted.
    pub(in crate::engine_host) fallback: Option<ControlFallback>,
}

/// The live handle to the Control Action Grace fact: the pending map itself,
/// shared by handle between the engine (the sole owner, which mutates it
/// through the owner operations below) and the stand-in presentation side
/// (which only asks whether a window is under grace). There is no pushed copy
/// and no sync step: both sides hold the same map, so the fact can never
/// diverge between them.
#[derive(Clone)]
pub(crate) struct ControlGrace {
    pending: Rc<RefCell<BTreeMap<LogicalWindowId, PendingControlAction>>>,
}

impl StandInPresentationSuppression for ControlGrace {
    fn suppresses(&self, window: LogicalWindowId) -> bool {
        self.contains(window)
    }
}

impl ControlGrace {
    pub(crate) fn empty() -> Self {
        Self {
            pending: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }

    /// Whether the window is under a Control Action Grace period. The
    /// presentation side (the stand-in host and [`ControlGraceWriter`]) only
    /// ever asks this; it cannot mutate the fact.
    pub(crate) fn contains(&self, window: LogicalWindowId) -> bool {
        self.pending.borrow().contains_key(&window)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.borrow().is_empty()
    }

    /// Admit a window into its grace period. Owner operation: only the
    /// stand-in controls modules use this.
    pub(in crate::engine_host) fn insert(
        &self,
        window: LogicalWindowId,
        action: PendingControlAction,
    ) {
        self.pending.borrow_mut().insert(window, action);
    }

    pub(in crate::engine_host) fn remove(
        &self,
        window: LogicalWindowId,
    ) -> Option<PendingControlAction> {
        self.pending.borrow_mut().remove(&window)
    }

    pub(in crate::engine_host) fn get(
        &self,
        window: LogicalWindowId,
    ) -> Option<PendingControlAction> {
        self.pending.borrow().get(&window).copied()
    }

    pub(in crate::engine_host) fn clear(&self) {
        self.pending.borrow_mut().clear();
    }

    /// Set (or replace) the button fallback of a pending action.
    pub(in crate::engine_host) fn set_fallback(
        &self,
        window: LogicalWindowId,
        fallback: ControlFallback,
    ) {
        if let Some(pending) = self.pending.borrow_mut().get_mut(&window) {
            pending.fallback = Some(fallback);
        }
    }

    /// Record that a pending action's button fallback has run, so it runs at
    /// most once.
    pub(in crate::engine_host) fn mark_fallback_attempted(&self, window: LogicalWindowId) {
        if let Some(fallback) = self
            .pending
            .borrow_mut()
            .get_mut(&window)
            .and_then(|pending| pending.fallback.as_mut())
        {
            fallback.attempted = true;
        }
    }

    /// The pending actions whose button fallback is due now and has not run
    /// yet, keyed order first.
    pub(in crate::engine_host) fn due_fallbacks(
        &self,
        now: Instant,
    ) -> Vec<(LogicalWindowId, StandInControlAction, ControlFallback)> {
        self.pending
            .borrow()
            .iter()
            .filter_map(|(window, pending)| {
                let fallback = pending.fallback?;
                (!fallback.attempted && now >= fallback.at).then_some((
                    *window,
                    pending.action,
                    fallback,
                ))
            })
            .collect()
    }

    /// The windows under a fullscreen action's grace period that have left
    /// the given layout — the second fullscreen confirmation set.
    pub(in crate::engine_host) fn fullscreen_windows_not_in(
        &self,
        layout: &[LogicalWindowId],
    ) -> Vec<LogicalWindowId> {
        self.pending
            .borrow()
            .iter()
            .filter(|(window, pending)| {
                pending.action == StandInControlAction::Fullscreen && !layout.contains(window)
            })
            .map(|(window, _)| *window)
            .collect()
    }

    /// Forget every window that is no longer presented, so a departed window
    /// does not hold a grace period forever.
    pub(in crate::engine_host) fn retain_presented(&self, presented: &BTreeSet<LogicalWindowId>) {
        self.pending
            .borrow_mut()
            .retain(|window, _| presented.contains(window));
    }

    /// The earliest pending action grace or unattempted fallback deadline.
    pub(in crate::engine_host) fn next_deadline(&self) -> Option<Instant> {
        self.pending
            .borrow()
            .values()
            .flat_map(|pending| {
                let fallback = pending
                    .fallback
                    .filter(|fallback| !fallback.attempted)
                    .map(|fallback| fallback.at);
                std::iter::once(pending.deadline).chain(fallback)
            })
            .min()
    }

    /// The pending actions whose deadline has passed, keyed order first.
    pub(in crate::engine_host) fn expired(
        &self,
        now: Instant,
    ) -> Vec<(LogicalWindowId, StandInControlAction)> {
        self.pending
            .borrow()
            .iter()
            .filter(|(_, pending)| now >= pending.deadline)
            .map(|(window, pending)| (*window, pending.action))
            .collect()
    }

    /// Pin the action deadline so an engine test can reach the confirmation
    /// without waiting the production delay.
    #[cfg(test)]
    pub(in crate::engine_host) fn set_deadline(&self, window: LogicalWindowId, deadline: Instant) {
        if let Some(pending) = self.pending.borrow_mut().get_mut(&window) {
            pending.deadline = deadline;
        }
    }

    /// Pin the fallback deadline so an engine test can reach the engine-side
    /// confirmation without waiting the production delay.
    #[cfg(test)]
    pub(in crate::engine_host) fn set_fallback_deadline(
        &self,
        window: LogicalWindowId,
        at: Instant,
    ) {
        if let Some(fallback) = self
            .pending
            .borrow_mut()
            .get_mut(&window)
            .and_then(|pending| pending.fallback.as_mut())
        {
            fallback.at = at;
        }
    }

    /// Stand-in host tests seed the fact directly: they construct the
    /// presentation side without the engine around it.
    #[cfg(test)]
    pub(crate) fn test_seed(&self, window: LogicalWindowId) {
        self.insert(
            window,
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(60),
                fallback: None,
            },
        );
    }

    /// Mirror of [`Self::test_seed`] for presentation-side tests that clear
    /// the fact.
    #[cfg(test)]
    pub(crate) fn test_clear(&self) {
        self.clear();
    }
}
