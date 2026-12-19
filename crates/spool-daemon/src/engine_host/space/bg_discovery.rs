//! Budgeted discovery and AX fact hydration for background `UserDesktop`
//! Spaces (Item 213 ticket 02).
//!
//! Background Spaces never block the active Space: the queue is bounded, each
//! tick processes at most [`BG_DISCOVERY_BUDGET_PER_TICK`] items, any live
//! foreground transition or drag yields the whole tick, and a failed read backs
//! off with an exponential cooldown instead of spinning. Admitted standard
//! windows land only in the background Space's `KnownSpaces` tree — never in
//! `current_space()` — and mark that Space dirty for ticket 03's pre-layout.

use super::*;
use spool_domain::{OffSpaceWindowFacts, SpaceType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnqueueOutcome {
    Enqueued,
    Duplicate,
    Full,
}
use std::collections::VecDeque;

/// Maximum background windows processed in one engine tick.
pub(in crate::engine_host) const BG_DISCOVERY_BUDGET_PER_TICK: usize = 2;
/// Maximum pending items in the background discovery queue.
pub(in crate::engine_host) const BG_DISCOVERY_QUEUE_LIMIT: usize = 64;
const BG_DISCOVERY_BASE_COOLDOWN: Duration = Duration::from_secs(1);
const BG_DISCOVERY_MAX_COOLDOWN: Duration = Duration::from_secs(30);
/// Exhausted hydration items stay out of the enqueue path for this long so
/// one unreadable off-Space window cannot refill the worker forever.
const BG_DISCOVERY_EXHAUSTED_COOLDOWN: Duration = Duration::from_secs(60);
pub(super) const BG_DISCOVERY_MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone)]
pub(in crate::engine_host) struct BgDiscoveryItem {
    pub(super) space: SpaceId,
    pub(super) window: WindowId,
    pub(super) pid: ProcessId,
    pub(super) screen_bounds: Rect,
    pub(super) attempts: u32,
    pub(super) not_before: Option<Instant>,
}

/// Bounded queue plus the dirty-Space set Ticket 03 consumes.
#[derive(Debug, Default)]
pub(in crate::engine_host) struct BackgroundSpaceDiscovery {
    pub(in crate::engine_host) queue: VecDeque<BgDiscoveryItem>,
    /// Spaces whose background windows were admitted and await ticket 03's
    /// instant pre-layout pass.
    pub(in crate::engine_host) bg_layout_dirty: BTreeSet<SpaceId>,
    /// Bounded settle retries for background pre-layout (see `bg_settle`).
    pub(in crate::engine_host) bg_layout_settle: super::bg_settle::BgLayoutSettleRetries,
    /// Rejected non-standard `(space, window)` pairs, so a visible-space sync
    /// does not re-enqueue and re-read them every pass.
    rejected: BTreeSet<(SpaceId, WindowId)>,
    /// Exhausted `(space, window)` pairs cooling down until the stored instant.
    exhausted_until: BTreeMap<(SpaceId, WindowId), Instant>,
    /// Hydrated facts retained for ticket 03's instant pre-layout pass.
    pub(in crate::engine_host) hydrated_facts: BTreeMap<(SpaceId, WindowId), OffSpaceWindowFacts>,
    /// Hydration requests currently owned by the background worker.
    pub(in crate::engine_host) in_flight_hydrations: BTreeSet<(SpaceId, WindowId)>,
    /// Spaces whose pre-layout writes are currently owned by the worker.
    pub(in crate::engine_host) in_flight_layouts: BTreeSet<SpaceId>,
    /// Applied-diagnostic candidate (content count) for an in-flight layout.
    pub(in crate::engine_host) pending_bg_layouts: BTreeMap<SpaceId, usize>,
}

impl BackgroundSpaceDiscovery {
    fn contains(&self, space: SpaceId, window: WindowId) -> bool {
        self.queue
            .iter()
            .any(|item| item.space == space && item.window == window)
    }

    fn enqueue(
        &mut self,
        space: SpaceId,
        window: WindowId,
        pid: ProcessId,
        screen_bounds: Rect,
    ) -> EnqueueOutcome {
        if self.contains(space, window)
            || self.in_flight_hydrations.contains(&(space, window))
            || self.rejected.contains(&(space, window))
        {
            return EnqueueOutcome::Duplicate;
        }
        if self.queue.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            return EnqueueOutcome::Full;
        }
        self.queue.push_back(BgDiscoveryItem {
            space,
            window,
            pid,
            screen_bounds,
            attempts: 0,
            not_before: None,
        });
        EnqueueOutcome::Enqueued
    }
    pub(super) fn note_exhausted(&mut self, space: SpaceId, window: WindowId, now: Instant) {
        if self.exhausted_until.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            self.exhausted_until.clear();
        }
        self.exhausted_until
            .insert((space, window), now + BG_DISCOVERY_EXHAUSTED_COOLDOWN);
    }
    pub(super) fn clear_exhausted(&mut self, space: SpaceId, window: WindowId) {
        self.exhausted_until.remove(&(space, window));
    }
    /// True while an exhausted pair cools down; expired entries are pruned.
    pub(super) fn exhausted_cooling(
        &mut self,
        space: SpaceId,
        window: WindowId,
        now: Instant,
    ) -> bool {
        if let Some(&until) = self.exhausted_until.get(&(space, window)) {
            if now < until {
                return true;
            }
            self.exhausted_until.remove(&(space, window));
        }
        false
    }
    pub(super) fn reject(&mut self, space: SpaceId, window: WindowId) {
        self.clear_exhausted(space, window);
        if self.rejected.len() >= BG_DISCOVERY_QUEUE_LIMIT {
            self.rejected.clear();
        }
        self.rejected.insert((space, window));
    }
    pub(super) fn next_ready_index(&self, now: Instant) -> Option<usize> {
        self.queue.iter().position(|item| {
            !self
                .in_flight_hydrations
                .contains(&(item.space, item.window))
                && item.not_before.is_none_or(|deadline| now >= deadline)
        })
    }

    pub(super) fn mark_dirty(&mut self, space: SpaceId) {
        self.bg_layout_settle.clear(space);
        self.bg_layout_dirty.insert(space);
    }

    pub(super) fn cooldown(attempts: u32) -> Duration {
        let shift = attempts.saturating_sub(1).min(4);
        BG_DISCOVERY_BASE_COOLDOWN
            .saturating_mul(1_u32 << shift)
            .min(BG_DISCOVERY_MAX_COOLDOWN)
    }
}

/// Classification of a Space for background pre-layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) enum BackgroundSpaceLookup {
    /// A non-visible `UserDesktop` Space; carries its owner display bounds.
    Target(Rect),
    /// Visible, fullscreen, other, or otherwise not a background desktop.
    Skip,
    /// Not listed in any display's readable Space strip yet.
    Unknown,
}

pub(in crate::engine_host) fn classify_background_user_desktop_space(
    displays: &[DisplayInfo],
    space: SpaceId,
) -> BackgroundSpaceLookup {
    if displays
        .iter()
        .any(|display| display.current_space == Some(space))
    {
        return BackgroundSpaceLookup::Skip;
    }
    let mut bounds = None;
    for display in displays {
        let Some(spaces) = display.spaces.as_ref() else {
            continue;
        };
        for info in spaces {
            if info.id != space {
                continue;
            }
            if info.kind == SpaceType::UserDesktop {
                bounds = Some(display.visible_frame);
            } else {
                return BackgroundSpaceLookup::Skip;
            }
        }
    }
    match bounds {
        Some(bounds) => BackgroundSpaceLookup::Target(bounds),
        None => BackgroundSpaceLookup::Unknown,
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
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
        for window in windows {
            if window.layer != WindowLayer::Normal {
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
                if self.background_space_discovery.exhausted_cooling(
                    space,
                    window.id,
                    Instant::now(),
                ) {
                    continue;
                }
                match self.background_space_discovery.enqueue(
                    space,
                    window.id,
                    window.pid,
                    screen_bounds,
                ) {
                    EnqueueOutcome::Enqueued => {}
                    EnqueueOutcome::Duplicate => continue,
                    EnqueueOutcome::Full => {
                        let mut fields = BTreeMap::new();
                        fields.insert("window".into(), window.id.0.to_string());
                        fields.insert("space".into(), space.0.to_string());
                        self.desktop_diagnostics.report(DiagnosticEvent::new(
                            spool_domain::DiagnosticLevel::Notice,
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
        windows: &[spool_domain::LogicalWindowId],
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
            self.background_space_discovery.mark_dirty(space);
        }
    }

    /// The foreground always wins: a live transition or either Spool-owned
    /// drag yields the entire background tick.
    pub(super) fn foreground_owns_tick(&self) -> bool {
        !self.presentation.is_idle()
            || !self.frame_animator.is_empty()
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
        self.spaces.ensure_space(item.space);
        let logical = self.resolve_surface(item.window, item.pid);
        // Rule-ignored windows are deliberately unmanaged; admitting them
        // would re-insert them into a chain the rules removed them from.
        if self.spaces.rule_class_override(logical) == Some(WindowClass::Ignored) {
            return BackgroundHydration::Rejected;
        }
        if !facts.is_tiling_eligible() {
            // The foreground classifier routes a standard non-tiling window
            // to the Space's Floating Layer, never into the tiling chain.
            if !self.spaces.insert_floating_into_space(item.space, logical) {
                return BackgroundHydration::Failed("background Known Space unavailable".into());
            }
            self.background_space_discovery
                .clear_exhausted(item.space, item.window);
            self.background_space_discovery.mark_dirty(item.space);
            return BackgroundHydration::Admitted;
        }
        if !self
            .spaces
            .insert_into_space(item.space, logical, item.screen_bounds, FocusOwner::None)
        {
            return BackgroundHydration::Failed("background Known Space unavailable".into());
        }
        self.background_space_discovery
            .clear_exhausted(item.space, item.window);
        self.background_space_discovery
            .seed_hydrated_facts(item.space, item.window, facts);
        self.background_space_discovery.mark_dirty(item.space);
        BackgroundHydration::Admitted
    }
}

pub(in crate::engine_host) enum BackgroundHydration {
    Admitted,
    Rejected,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_item_cools_down_before_it_is_ready_again() {
        let mut queue = BackgroundSpaceDiscovery::default();
        assert_eq!(
            queue.enqueue(
                SpaceId(8),
                WindowId(1),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0)
            ),
            EnqueueOutcome::Enqueued
        );
        assert_eq!(
            queue.enqueue(
                SpaceId(8),
                WindowId(1),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0)
            ),
            EnqueueOutcome::Duplicate
        );
        let now = Instant::now();
        let Some(mut failed) = queue.queue.pop_front() else {
            panic!("enqueued item must exist");
        };
        failed.attempts = 1;
        failed.not_before = Some(now + BackgroundSpaceDiscovery::cooldown(1));
        queue.queue.push_back(failed);
        assert!(queue.next_ready_index(now).is_none());
        assert!(
            queue
                .next_ready_index(now + BackgroundSpaceDiscovery::cooldown(1))
                .is_some()
        );
    }

    #[test]
    fn exhausted_item_is_cooled_down_then_allowed_after_60s() {
        let mut queue = BackgroundSpaceDiscovery::default();
        let now = Instant::now();
        queue.note_exhausted(SpaceId(8), WindowId(1), now);
        assert!(queue.exhausted_cooling(SpaceId(8), WindowId(1), now + Duration::from_secs(59)));
        assert!(!queue.exhausted_cooling(
            SpaceId(8),
            WindowId(1),
            now + BG_DISCOVERY_EXHAUSTED_COOLDOWN
        ));
        queue.clear_exhausted(SpaceId(8), WindowId(1));
        assert!(!queue.exhausted_cooling(SpaceId(8), WindowId(1), now));
    }

    #[test]
    fn queue_is_bounded() {
        let mut queue = BackgroundSpaceDiscovery::default();
        for window in 0..(BG_DISCOVERY_QUEUE_LIMIT as u32 + 5) {
            queue.enqueue(
                SpaceId(8),
                WindowId(window),
                ProcessId(9),
                Rect::new(0.0, 0.0, 100.0, 100.0),
            );
        }
        assert_eq!(queue.queue.len(), BG_DISCOVERY_QUEUE_LIMIT);
    }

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
            let nonstandard = OffSpaceWindowFacts {
                subrole: Some(subrole.into()),
                ..standard.clone()
            };
            assert!(!nonstandard.is_standard_window());
        }
        let other_role = OffSpaceWindowFacts {
            role: Some("AXButton".into()),
            ..standard.clone()
        };
        assert!(!other_role.is_standard_window());
        let minimized = OffSpaceWindowFacts {
            is_minimized: true,
            ..standard
        };
        assert!(!minimized.is_tiling_eligible());
    }
}
