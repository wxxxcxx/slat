//! Re-present snapshot proxies whose visible-Space cover went missing.
//!
//! `reconcile_standin_spaces` normally inspects only presented stand-ins. A
//! dismissed cover that left its `SnapshotProxy` entry in Layout Memory would
//! otherwise stay a silent hole: the settled pass skips the already-applied
//! effect and no presented stand-in exists to reconcile. This pass queues the
//! existing pending rebuild for the current Visible Spaces only, so recovery
//! keeps the rebuild budget and verification guardrails (ADR-0024 single-Space
//! binding).

use super::EngineHost;
use super::space::PendingRebuild;
use spool_domain::{DiagnosticLevel, LogicalWindowId, SpaceId, WindowId, WindowWriting};
use std::collections::BTreeSet;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: spool_domain::DiagnosticsReporting,
{
    pub(super) fn recover_missing_visible_standins(
        &mut self,
        tiling: &BTreeSet<LogicalWindowId>,
        visible_spaces: &BTreeSet<SpaceId>,
        presented_ids: &BTreeSet<LogicalWindowId>,
    ) {
        for window_id in tiling {
            if presented_ids.contains(window_id)
                || self.standin_space.pending.contains_key(window_id)
            {
                continue;
            }
            let Some(space) = self.spaces.window_space(*window_id) else {
                continue;
            };
            if !visible_spaces.contains(&space) {
                continue;
            }
            let has_proxy = self
                .spaces
                .layout_memory_for_space(space)
                .is_some_and(|memory| memory.has_standin_proxy(*window_id));
            if !has_proxy {
                continue;
            }
            let content = self.standin_content_to_keep(*window_id);
            self.standin_space.pending.insert(
                *window_id,
                PendingRebuild {
                    target_space: space,
                    actual_spaces: Vec::new(),
                    standin_window: WindowId(0),
                    content,
                    awaiting_verification: false,
                    presented: false,
                    rebuilds: 0,
                    failures: 0,
                    abandoned: false,
                    target_visible: true,
                },
            );
            let mut fields = std::collections::BTreeMap::new();
            fields.insert("window".into(), self.window_label(*window_id).to_string());
            fields.insert("expectedSpace".into(), space.0.to_string());
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "stand-in missing for snapshot proxy; rebuild queued in visible Space",
                fields,
            );
        }
    }
}
