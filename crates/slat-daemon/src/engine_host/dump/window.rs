use super::*;
use slat_platform_api::legacy::LayoutMemoryExt;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn dump_window(
        &self,
        space: SpaceId,
        logical: LogicalWindowId,
        window_id: WindowId,
        placement: DumpWindowPlacement<'_>,
        visible_spaces: Option<&BTreeSet<SpaceId>>,
        unreadable_membership: &mut Vec<WindowId>,
    ) -> slat_ipc::DumpWindow {
        let DumpWindowPlacement {
            slot,
            layer,
            layout,
            real_bounds,
            memory,
            focus_owner,
            display_id,
            owner_rule,
        } = placement;
        let cached = self.desktop.recent_window_snapshot(window_id);
        let parked_frame = memory.parked_frame(logical);
        let standin = memory.has_standin_proxy(logical);
        let focused = match focus_owner {
            FocusOwner::Tiling(owner) | FocusOwner::Floating(owner) => *owner == logical,
            FocusOwner::None => false,
        };
        // A resident snapshot proxy's real window is parked; its on-screen
        // fact is the presented cover, not the real window's snapshot. A
        // proxy recorded only in Layout Memory (no presented cover) must not
        // read as on screen.
        let onscreen = if standin {
            self.standins
                .presented(logical)
                .is_some_and(|presented| presented.platform_window.is_some())
        } else {
            !memory.parks_real_window(logical)
                && cached.as_ref().is_some_and(|snapshot| {
                    snapshot.is_on_screen && !snapshot.is_minimized && !snapshot.is_hidden
                })
        };
        // One read answers both the Space-scoped visibility and the live Space
        // attribution. `null` is "unreadable"; an empty list is a readable
        // "no Space claims this window".
        let (space_scope, live_spaces) = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => (
                visible_spaces.map(|visible| spaces.iter().any(|space| visible.contains(space))),
                Some(spaces.into_iter().map(|space| space.0).collect::<Vec<_>>()),
            ),
            Ok(None) => (None, None),
            Err(_) => {
                unreadable_membership.push(window_id);
                (None, None)
            }
        };
        let visible = match space_scope {
            Some(true) => Some(onscreen),
            Some(false) => Some(false),
            None => None,
        };
        let slot_profile = self
            .spaces
            .slot_profile_for_space(space)
            .map(|profile| profile.ratios().to_vec())
            .unwrap_or_default();
        let (rule, rule_application, rule_detail) = match self.rule_ledgers.decisions.get(logical) {
            None => (None, None, None),
            Some(RuleDecision::NoMatch) => (None, Some("noMatch".to_owned()), None),
            Some(RuleDecision::NotAdopted) => (None, Some("notAdopted".to_owned()), None),
            Some(RuleDecision::Undone) => (None, Some("undone".to_owned()), None),
            Some(RuleDecision::Matched {
                rule,
                application,
                detail,
            }) => (
                Some(slat_ipc::DumpRule {
                    index: rule.index,
                    name: rule.name.clone(),
                    action: rule.action.as_str().to_owned(),
                }),
                Some(application.as_str().to_owned()),
                detail.clone(),
            ),
        };
        let rule_source = self.rule_source_label(logical);

        slat_ipc::DumpWindow {
            window_id: window_id.0,
            space_id: space.0,
            display_id: display_id.map(str::to_owned),
            owner_rule,
            live_spaces,
            standin_real_window_id: standin.then_some(window_id.0),
            slot,
            layer,
            app_name: cached
                .as_ref()
                .and_then(|snapshot| snapshot.app_name.clone()),
            pid: cached.as_ref().map(|snapshot| snapshot.pid.0),
            title: cached.as_ref().and_then(|snapshot| snapshot.title.clone()),
            layout: layout.map(dump_rect),
            real: if memory.parks_real_window(logical) {
                parked_frame.or_else(|| cached.as_ref().and_then(|snapshot| snapshot.frame))
            } else {
                real_bounds
                    .or_else(|| cached.as_ref().and_then(|snapshot| snapshot.frame))
                    .or(parked_frame)
            }
            .map(dump_rect),
            parked_frame: parked_frame.map(dump_rect),
            parked: memory.parks_real_window(logical),
            standin,
            onscreen,
            facts_age: cached.as_ref().map(|snapshot| slat_ipc::DumpFactAge {
                generation: snapshot.facts_age.generation(),
                retained: snapshot.facts_age.is_retained(),
            }),
            visible,
            focused,
            slot_ratios: slot_profile,
            ignore_reason: None,
            rule,
            rule_application,
            rule_detail,
            rule_source,
        }
    }
}
