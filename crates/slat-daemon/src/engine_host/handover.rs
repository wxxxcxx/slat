//! Consumes paired SkyLight Space handovers and folds AX-race logical windows.
//!
//! A paired leave/join names one surface replacing another on the same Space
//! and application. When the replacement surface already owns a temporary
//! logical window (an AX notification beat the handover), the temporary slot
//! is withdrawn without a departure slot or a `WindowGone` reflow, then the
//! replacement is rebound to the original logical window.

use super::*;
use crate::identity::SpaceHandover;
use slat_platform_api::legacy::DiagnosticLevel;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn observe_space_surface_event(
        &mut self,
        joined: bool,
        space: SpaceId,
        surface: SurfaceId,
        now: Instant,
    ) {
        let Some(pid) = self.surface_pid_for_handover(surface) else {
            self.report_handover_skip(
                "space handover surface unresolved",
                format!("space={} surface={}", space.0, surface.0),
            );
            return;
        };
        let handover = if joined {
            self.handover_tracker.record_join(space, pid, surface, now)
        } else {
            self.handover_tracker.record_leave(space, pid, surface, now)
        };
        if let Some(handover) = handover {
            self.apply_space_handover(handover, now);
        }
    }

    pub(in crate::engine_host) fn apply_space_handover(
        &mut self,
        handover: SpaceHandover,
        now: Instant,
    ) {
        let Some(original) = self.identity.logical_id_for_surface(handover.from) else {
            self.report_handover_skip(
                "space handover source unbound",
                format!("from={} to={}", handover.from.0, handover.to.0),
            );
            return;
        };
        let existing = self.identity.logical_id_for_surface(handover.to);
        if existing == Some(original) {
            return;
        }
        let original_tab_group = self
            .identity
            .binding(original)
            .and_then(|binding| binding.tab_group_hash);
        let tab_group_hash = match existing {
            Some(temporary) => {
                self.discard_temporary_handover_window(temporary, handover.to);
                original_tab_group
            }
            None => None,
        };
        if self
            .rebind_native_tab_surface(original, handover.to, tab_group_hash, now)
            .is_none()
        {
            self.report_error(
                "space handover rebind refused",
                format!(
                    "original={} from={} to={}",
                    original.0, handover.from.0, handover.to.0
                ),
            );
        }
    }

    fn report_handover_skip(&self, message: &str, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// Withdraw a temporary logical window created when AX announced the new
    /// surface before the paired handover arrived. No departure slot is
    /// recorded and no `WindowGone` reflow is scheduled: the temporary never
    /// owned a user-visible slot.
    fn discard_temporary_handover_window(
        &mut self,
        temporary: LogicalWindowId,
        surface: SurfaceId,
    ) {
        self.spaces.discard_window(temporary);
        self.rule_ledgers.forget_window(temporary);
        self.standins.retire(temporary);
        self.appeared_write_confirmations.remove(&surface);
        self.forget_frame_animation(surface);
    }

    fn surface_pid_for_handover(&self, surface: SurfaceId) -> Option<ProcessId> {
        if let Some(logical) = self.identity.logical_id_for_surface(surface)
            && let Some(binding) = self.identity.binding(logical)
            && binding.pid != ProcessId(0)
        {
            return Some(binding.pid);
        }
        if let Ok(Some(read)) = self.desktop.live_window_read_now(surface)
            && read.live.window.pid != ProcessId(0)
        {
            return Some(read.live.window.pid);
        }
        if let Ok(Some(live)) = self.desktop.live_window(surface)
            && live.window.pid != ProcessId(0)
        {
            return Some(live.window.pid);
        }
        None
    }
}
