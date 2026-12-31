//! Budgeted discovery and AX fact hydration for background `UserDesktop`
//! Spaces (Item 213 ticket 02).
//!
//! Background Spaces never block the active Space: the queue is bounded, each
//! tick processes at most [`BG_DISCOVERY_BUDGET_PER_TICK`] items, any live
//! foreground transition or drag yields the whole tick, and a failed read backs
//! off with an exponential cooldown instead of spinning. Admitted standard
//! windows land only in the background Space's `KnownSpaces` tree — never in
//! `current_space()` — and mark that Space dirty for ticket 03's pre-layout.

pub(in crate::engine_host) use super::bg_async::{
    BackgroundSpaceLookup, classify_background_user_desktop_space,
};
pub(in crate::engine_host) use super::bg_pipeline::BgDiscoveryItem;
use super::bg_pipeline::EnqueueOutcome;
use super::*;
use slat_platform_api::legacy::{OffSpaceWindowFacts, SpaceType};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Enqueue every open window on a non-visible `UserDesktop` Space that is
    /// not yet admitted into that Space's Known Space tree. Fullscreen and
    /// Other Spaces are skipped strictly.
    pub(in crate::engine_host) fn enqueue_background_space_windows(
        &mut self,
        displays: &[DisplayInfo],
        visible: &BTreeSet<SpaceId>,
    ) {
        if !self.desktop_io_enabled || !self.facts.effective_tiling_enabled() {
            return;
        }
        let mut background: BTreeMap<SpaceId, Rect> = BTreeMap::new();
        for display in displays {
            let Some(spaces) = display.spaces.as_ref() else {
                continue;
            };
            for info in spaces {
                if info.kind == SpaceType::UserDesktop && !visible.contains(&info.id) {
                    background.entry(info.id).or_insert(display.visible_frame);
                }
            }
        }
        if background.is_empty() {
            return;
        }
        let windows = match self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error(
                    "background Space window inventory unreadable",
                    error.to_string(),
                );
                return;
            }
        };
        let now = Instant::now();
        for window in windows {
            if window.layer != WindowLayer::Normal
                || self.is_background_window_unmanageable(window.id)
            {
                continue;
            }
            let spaces = match self.desktop.spaces_of_window(window.id) {
                Ok(Some(spaces)) => spaces,
                Ok(None) => continue,
                Err(error) => {
                    self.report_window_error(
                        "background window Space membership unreadable",
                        window.id,
                        error.to_string(),
                    );
                    continue;
                }
            };
            // A window a visible Space currently claims (for example a Space
            // handover source+destination) never joins a background chain.
            if spaces.iter().any(|space| visible.contains(space)) {
                continue;
            }
            for space in spaces {
                let Some(screen_bounds) = background.get(&space).copied() else {
                    continue;
                };
                let logical = self.logical_for_surface(window.id);
                let admitted = logical
                    .is_some_and(|logical| self.spaces.contains_window_in_space(space, logical));
                let ignored = logical.is_some_and(|logical| {
                    self.spaces.rule_class_override(logical) == Some(WindowClass::Ignored)
                });
                if admitted || ignored {
                    continue;
                }
                match self.bg_pipeline.enqueue_if_ready(
                    space,
                    window.id,
                    window.pid,
                    screen_bounds,
                    now,
                ) {
                    EnqueueOutcome::Enqueued => {}
                    EnqueueOutcome::Duplicate => continue,
                    EnqueueOutcome::Full => {
                        let mut fields = BTreeMap::new();
                        fields.insert("window".into(), window.id.0.to_string());
                        fields.insert("space".into(), space.0.to_string());
                        self.desktop_diagnostics.report(DiagnosticEvent::new(
                            slat_platform_api::legacy::DiagnosticLevel::Notice,
                            "background Space discovery queue full",
                            fields,
                            BTreeMap::new(),
                        ));
                        return;
                    }
                }
            }
        }
    }

    /// Mark every non-visible `UserDesktop` Space a batch of windows just left
    /// (global membership reconcile moved or forgot them).
    pub(in crate::engine_host) fn mark_displaced_background_spaces(
        &mut self,
        windows: &[slat_platform_api::legacy::LogicalWindowId],
        keep: SpaceId,
        displays: &[DisplayInfo],
    ) {
        let spaces = windows
            .iter()
            .filter_map(|window_id| self.spaces.window_space(*window_id))
            .filter(|space| *space != keep)
            .collect::<Vec<_>>();
        for space in spaces {
            self.mark_background_space_dirty(space, displays);
        }
    }

    /// Mark `space` dirty for background pre-layout only when it is a
    /// non-visible `UserDesktop` Space in the current display inventory.
    pub(in crate::engine_host) fn mark_background_space_dirty(
        &mut self,
        space: SpaceId,
        displays: &[DisplayInfo],
    ) {
        if matches!(
            classify_background_user_desktop_space(displays, space),
            BackgroundSpaceLookup::Target(_)
        ) {
            self.bg_pipeline.mark_dirty(space);
        }
    }

    /// The foreground always wins: a live transition or either Slat-owned
    /// drag yields the entire background tick.
    pub(super) fn foreground_owns_tick(&self) -> bool {
        !self.presentation.is_idle()
            || self.has_active_stand_in_flights()
            || self.split_handle_drag.is_active()
            || self.slot_drag.is_some()
    }

    /// Apply an off-Space AX hydration result to the background Space tree.
    /// Pure in-memory work: callers obtain `facts` on the worker thread.
    pub(in crate::engine_host) fn apply_background_hydration(
        &mut self,
        item: &BgDiscoveryItem,
        facts: OffSpaceWindowFacts,
    ) -> BackgroundHydration {
        if !facts.is_standard_window() {
            return BackgroundHydration::Rejected;
        }
        if facts.is_minimized
            || facts.is_full_screen
            || self.is_background_window_unmanageable(item.window)
        {
            return BackgroundHydration::Skipped;
        }
        self.spaces.ensure_space(item.space);
        let logical = self.resolve_surface(item.window, item.pid);
        if self.spaces.rule_class_override(logical) == Some(WindowClass::Ignored) {
            return BackgroundHydration::Rejected;
        }
        if !facts.is_tiling_eligible() {
            if !self.spaces.insert_floating_into_space(item.space, logical) {
                return BackgroundHydration::Failed("background Known Space unavailable".into());
            }
            self.bg_pipeline
                .note_admitted(item.space, item.window, None);
            return BackgroundHydration::Admitted;
        }
        if !self
            .spaces
            .insert_into_space(item.space, logical, item.screen_bounds, FocusOwner::None)
        {
            return BackgroundHydration::Failed("background Known Space unavailable".into());
        }
        self.bg_pipeline
            .note_admitted(item.space, item.window, Some(facts));
        BackgroundHydration::Admitted
    }
}

pub(in crate::engine_host) enum BackgroundHydration {
    Admitted,
    Skipped,
    Rejected,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_filter_rejects_dialogs_sheets_and_popovers() {
        let standard = OffSpaceWindowFacts {
            role: Some("AXWindow".into()),
            subrole: Some("AXStandardWindow".into()),
            min_size: None,
            max_size: None,
            title: Some("Main".into()),
            frame: None,
            has_titlebar: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
        };
        assert!(standard.is_standard_window() && standard.is_tiling_eligible());
        for subrole in ["AXDialog", "AXSheet", "AXPopover"] {
            assert!(
                !OffSpaceWindowFacts {
                    subrole: Some(subrole.into()),
                    ..standard.clone()
                }
                .is_standard_window()
            );
        }
        assert!(
            !OffSpaceWindowFacts {
                role: Some("AXButton".into()),
                ..standard.clone()
            }
            .is_standard_window()
        );
        assert!(
            !OffSpaceWindowFacts {
                is_minimized: true,
                ..standard
            }
            .is_tiling_eligible()
        );
    }
}
