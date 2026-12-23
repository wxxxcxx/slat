//! Scoped zero-flash background-Space stand-in presentation session.
//!
//! Routes `StandInPresenter::present` through `present_on_space` and
//! `register_snapshot` through deferred registration, then automatically
//! queues `PendingRebuild` and emits `standin-space` notices for any failed
//! presentation when the session returns.

use super::host::StandInHost;
use spool_domain::{
    DiagnosticLevel, LogicalWindowId, Rect, SnapshotTarget, SpaceId, StandIn, StandInContent,
    StandInMode, StandInPresenter, WindowId,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Shared presentation outcome map read by `BackgroundWindowWriter` to gate
/// off-Space parking writes until a proxy stand-in actually presented.
pub(crate) type BackgroundPresentationGate = Rc<RefCell<BTreeMap<WindowId, bool>>>;

fn gate_key(logical: LogicalWindowId) -> WindowId {
    WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
}

impl StandInHost {
    /// Run a background-Space layout pass with zero-flash `present_on_space`
    /// routing and deferred snapshot registration. Any window whose background
    /// presentation failed is queued for `PendingRebuild` and diagnosed on
    /// return before control returns to the caller.
    pub(crate) fn with_background_space<R>(
        &mut self,
        target_space: SpaceId,
        existing_proxies: &BTreeSet<LogicalWindowId>,
        gate: BackgroundPresentationGate,
        f: impl FnOnce(&mut dyn StandInPresenter) -> R,
    ) -> R {
        let mut contents = BTreeMap::new();
        for &logical in existing_proxies {
            gate.borrow_mut().insert(gate_key(logical), true);
            contents.insert(logical, self.standin_content_to_keep(logical));
        }
        // Snapshot cached content for any currently presented window as well.
        for (&logical, screenshot) in self.snapshots.cached_screenshots() {
            contents
                .entry(logical)
                .or_insert_with(|| StandInContent::Snapshot(Some(screenshot.clone())));
        }
        let result = {
            let mut session = BackgroundStandInSession {
                host: self,
                target_space,
                presented: Rc::clone(&gate),
                contents: &contents,
            };
            f(&mut session)
        };
        let failed = gate
            .borrow()
            .iter()
            .filter_map(|(window_id, presented)| {
                (!presented).then_some(LogicalWindowId(u64::from(window_id.0)))
            })
            .collect::<Vec<_>>();
        for logical in failed {
            let content = contents
                .get(&logical)
                .cloned()
                .unwrap_or(StandInContent::Snapshot(None));
            self.queue_background_rebuild(logical, target_space, content);
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(logical));
            fields.insert("space".into(), target_space.0.to_string());
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "background stand-in could not be presented on target Space; \
                 real window left in place",
                fields,
            );
        }
        result
    }
}

struct BackgroundStandInSession<'a> {
    host: &'a mut StandInHost,
    target_space: SpaceId,
    presented: BackgroundPresentationGate,
    contents: &'a BTreeMap<LogicalWindowId, StandInContent>,
}

impl StandInPresenter for BackgroundStandInSession<'_> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, _content: StandInContent) {
        let content = self
            .contents
            .get(&stand_in)
            .cloned()
            .unwrap_or(StandInContent::Snapshot(None));
        let presented = StandInPresenter::present_on_space(
            self.host,
            stand_in,
            self.target_space,
            rect,
            StandInMode::Resident,
            content,
        );
        self.presented
            .borrow_mut()
            .insert(gate_key(stand_in), presented);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        if self.presented.borrow().get(&gate_key(stand_in)) == Some(&true) {
            self.host.register_deferred_snapshot(stand_in, target);
        }
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.host.unregister_snapshot(stand_in);
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        if self.presented.borrow().get(&gate_key(stand_in)) == Some(&true) {
            self.host.set_mode(stand_in, mode);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.host.dismiss(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.host.dismiss_with_fade(stand_in, duration_ms);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        self.host.move_to_space(stand_in, target_space)
    }
}
