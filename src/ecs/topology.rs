//! One observation epoch for display and native Space lifecycle projections.
//! Unknown reads stay unknown; consumers may retain their ECS projection but
//! must not use a previous successful sample as evidence of current membership.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bevy::prelude::*;
use tracing::warn;

use crate::commands::Action;
use crate::errors::{Error, Result};
use crate::events::Event;
use crate::manager::{Display, DisplayObservation, WindowManager};
use crate::platform::{WinID, WorkspaceId};

/// What the window server counts as a window, per this epoch.
#[derive(Debug, Default)]
pub(crate) struct WindowServerWindows {
    /// Windows in a Space's presentation list: ordinary windows that are
    /// currently presented, borderless ones included.
    presented: HashSet<WinID>,
    /// Windows in a Space's own list, which is what still holds a minimized
    /// ordinary window.
    listed: HashSet<WinID>,
    /// The displays this scan covered.
    displays: Vec<IRect>,
}

impl WindowServerWindows {
    /// Whether the scan covered the display this frame overlaps.
    ///
    /// Overlap rather than containment: a window's origin can sit above the
    /// display's own top edge (the menubar inset), and a window may straddle two
    /// displays.
    pub(crate) fn covers(&self, frame: IRect) -> bool {
        self.displays.iter().any(|bounds| {
            bounds.min.x < frame.max.x
                && frame.min.x < bounds.max.x
                && bounds.min.y < frame.max.y
                && frame.min.y < bounds.max.y
        })
    }

    /// Whether the window server presents this window in some Space.
    pub(crate) fn presents(&self, window_id: WinID) -> bool {
        self.presented.contains(&window_id)
    }

    /// Whether some Space still lists this window — true for a minimized
    /// ordinary window, which the presentation list drops.
    pub(crate) fn lists(&self, window_id: WinID) -> bool {
        self.listed.contains(&window_id)
    }
}

/// Membership from one complete scan. Absence and overlapping memberships do
/// not establish a destination; a failed scan never publishes a partial map.
#[derive(Debug)]
pub(crate) struct WindowMemberships {
    by_window: HashMap<WinID, Option<WorkspaceId>>,
    by_space: HashMap<WorkspaceId, Vec<WinID>>,
}

impl WindowMemberships {
    pub(crate) fn unique_space(&self, window_id: WinID) -> Option<WorkspaceId> {
        self.by_window.get(&window_id).copied().flatten()
    }

    /// Every window macOS lists in this Space, including ones another Space
    /// also lists.
    pub(crate) fn listed_in(&self, space: WorkspaceId) -> impl Iterator<Item = WinID> + '_ {
        self.by_space.get(&space).into_iter().flatten().copied()
    }
}

/// Membership answers for one observation epoch, for callers that need a Space
/// at a time rather than the whole map.
///
/// Built from a single complete scan when that scan succeeds, and from a
/// per-Space read otherwise. A failed scan must not degrade an entire
/// projection to retained layout, and answering about one Space does not
/// require reading the others — so which read pays for which answer is decided
/// here rather than at each call site.
pub(crate) struct SpaceMemberships<'a> {
    manager: &'a WindowManager,
    scan: Option<WindowMemberships>,
}

impl SpaceMemberships<'_> {
    /// Windows macOS lists in one Space.
    ///
    /// `Some` may be empty: that is a Space holding no windows. `None` means no
    /// source could answer, which is not an empty Space.
    pub(crate) fn listed_in(&self, space: WorkspaceId) -> Option<HashSet<WinID>> {
        if let Some(scan) = &self.scan {
            return Some(scan.listed_in(space).collect());
        }
        self.manager
            .windows_in_workspace(space)
            .inspect_err(|error| {
                warn!(space_id = space, %error, "unable to observe Space membership");
            })
            .ok()
            .map(|ids| ids.into_iter().collect())
    }
}

/// The answer to a caller's claim that a window sits in a Space that is
/// currently on screen.
///
/// The two negative answers are kept apart because they are answered by
/// different things. `NotVisible` is answered by the Space becoming the one its
/// display shows — which is what the user switching to it does, and also what a
/// switch that is still animating looks like. `NotMember` is answered by a
/// native move settling. Only `Unavailable` means the question could not be
/// asked at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceClaim {
    /// The Space is the one its display is showing, and the window is in it.
    Confirmed,
    /// No single display owns the Space, or the one that does is showing a
    /// different Space. A negative answer, not a failed read: the membership
    /// question was never reached because the Space is not on screen.
    NotVisible,
    /// The Space *is* shown and its membership was read, but the read does not
    /// list this window. The read answered; the answer was no. A native move
    /// for this window that has not settled yet can still turn it into
    /// `Confirmed`.
    NotMember,
    /// An inventory or membership read the answer depends on failed. The full
    /// observation refuses on the same evidence, so there is nothing to fall
    /// back to.
    Unavailable,
}

#[derive(Default, Resource)]
pub(crate) struct NativeTopology {
    generation: u64,
    inventory: Option<Result<Vec<DisplayObservation>>>,
    /// Samples in a row where the display inventory could not be read.
    ///
    /// The read is retried on every sample, so a broken inventory would print a
    /// record per sample — a daemon that cannot see its displays is the case a
    /// reader most needs the log for, and the one where a flood helps least.
    /// The count rides the record instead.
    inventory_failures: u32,
    visible: HashMap<u32, Result<WorkspaceId>>,
    fullscreen: HashSet<WorkspaceId>,
    active_display: Option<u32>,
    explicit_removal: bool,
}

/// A one-frame request to re-read the active display, set by the focus path.
///
/// A focus observation is the only cross-display clue Spool has — `AppKit` posts
/// no notification when the menu-bar display moves — so the focus path asks for a
/// targeted re-read instead of writing the active-Space projection itself. The
/// request is a plain `bool`: repeats within an epoch coalesce, and a read that
/// finds no change bumps nothing.
#[derive(Default, Resource)]
pub(crate) struct ActiveDisplayRecheck {
    requested: bool,
}

impl ActiveDisplayRecheck {
    pub(crate) fn request(&mut self) {
        self.requested = true;
    }

    /// Takes the pending request, clearing it. One epoch consumes it at most
    /// once, so a burst of focus observations costs a single re-read.
    pub(crate) fn take(&mut self) -> bool {
        std::mem::take(&mut self.requested)
    }
}

impl NativeTopology {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Re-reads only the active display id, and, when it changed, the visible
    /// Space of the newly active display.
    ///
    /// This is the cheap, targeted counterpart to [`Self::sample`]: it touches
    /// neither the display inventory, the fullscreen set, nor the audit clock,
    /// and never calls `sample`. A failed read is not evidence of a change, so
    /// it returns `false` without touching the epoch.
    pub(crate) fn resample_active_display(&mut self, manager: &WindowManager) -> bool {
        let Ok(active_display_id) = manager.active_display_id() else {
            return false;
        };
        if Some(active_display_id) == self.active_display {
            return false;
        }
        self.active_display = Some(active_display_id);
        self.visible.insert(
            active_display_id,
            manager.active_display_space(active_display_id),
        );
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub(crate) fn displays(&self) -> Option<&[DisplayObservation]> {
        let displays = self.inventory.as_ref()?.as_ref().ok()?;
        (!displays.is_empty() || self.explicit_removal).then_some(displays.as_slice())
    }

    pub(crate) fn known_displays(&self) -> impl Iterator<Item = (&Display, &[WorkspaceId])> {
        self.displays().into_iter().flatten().filter_map(|entry| {
            entry
                .spaces
                .as_ref()
                .ok()
                .map(|spaces| (&entry.display, spaces.as_slice()))
        })
    }

    /// All physical displays and their Space IDs are known. Visibility is a
    /// separate observation and is not needed for unique membership checks.
    pub(crate) fn is_complete(&self) -> bool {
        self.displays()
            .is_some_and(|displays| displays.iter().all(|entry| entry.spaces.is_ok()))
    }

    /// Membership answers for this epoch, taken once and asked a Space at a
    /// time. The scan is attempted once here; Spaces it could not cover are
    /// read on their own when asked for.
    pub(crate) fn space_memberships<'a>(&self, manager: &'a WindowManager) -> SpaceMemberships<'a> {
        SpaceMemberships {
            manager,
            scan: self.observe_memberships(manager).ok(),
        }
    }

    /// Which surfaces the window server counts as windows, from every Space of
    /// every display this epoch knows.
    ///
    /// Two lists are needed and neither is enough alone: the presentation list
    /// (`options = 0x2`) holds ordinary windows that are currently presented —
    /// borderless ones included — and the Space's window list (`options = 0x7`
    /// plus the attribute/tag filter) holds ordinary windows that are minimized.
    /// A system panel — Spotlight's, Control Center's — is presented in neither
    /// (see `docs/research/window-admission-rule-set-2026-09-18.md` §2.5).
    ///
    /// The answer is only conclusive for windows on the displays the scan
    /// covered, and `None` means a Space could not be read at all: both cases
    /// stay fail-open, because a display that appeared between two observations
    /// is not evidence that its windows are not windows.
    pub(crate) fn window_server_windows(
        &self,
        manager: &WindowManager,
    ) -> Option<WindowServerWindows> {
        if !self.is_complete() {
            return None;
        }
        let mut facts = WindowServerWindows::default();
        for (display, spaces) in self.known_displays() {
            facts.displays.push(display.screen_area());
            for space in spaces {
                facts
                    .presented
                    .extend(manager.presentation_windows_in_workspace(*space).ok()?);
                facts
                    .listed
                    .extend(manager.windows_in_workspace(*space).ok()?);
            }
        }
        Some(facts)
    }

    pub(crate) fn observe_memberships(&self, manager: &WindowManager) -> Result<WindowMemberships> {
        if !self.is_complete() {
            return Err(Error::Generic("native Space topology unavailable".into()));
        }
        let mut spaces = self
            .known_displays()
            .flat_map(|(_, spaces)| spaces.iter().copied())
            .collect::<Vec<_>>();
        spaces.sort_unstable();
        spaces.dedup();
        let mut by_window = HashMap::new();
        let mut by_space = HashMap::<WorkspaceId, Vec<WinID>>::new();
        for space in spaces {
            for window_id in manager.windows_in_workspace(space)? {
                // The per-Space list keeps every Space that lists the window,
                // so a projection can ask what this Space holds; readers that
                // need an unambiguous destination filter it themselves.
                let members = by_space.entry(space).or_default();
                if !members.contains(&window_id) {
                    members.push(window_id);
                }
                by_window
                    .entry(window_id)
                    .and_modify(|previous| {
                        if *previous != Some(space) {
                            *previous = None;
                        }
                    })
                    .or_insert(Some(space));
            }
        }
        Ok(WindowMemberships {
            by_window,
            by_space,
        })
    }

    pub(crate) fn visible_space(&self, display_id: u32) -> Option<WorkspaceId> {
        self.visible.get(&display_id)?.as_ref().ok().copied()
    }

    pub(crate) fn visible_display_for_space(&self, space_id: WorkspaceId) -> Option<u32> {
        if !self.is_complete() {
            return None;
        }
        let (display, _) = self.unique_display_for_space(space_id)?;
        (self.visible_space(display.id()) == Some(space_id)).then_some(display.id())
    }

    /// The one connected display whose Space inventory lists `space_id`.
    ///
    /// `None` means the answer is not positively known: the inventory is
    /// incomplete, no display lists the Space, or more than one does. Unlike
    /// visibility, this says nothing about which Space a display is showing, so
    /// it stays true for a Space the user is not looking at — including one
    /// whose own window made it invisible by going fullscreen.
    pub(crate) fn attached_display_for_space(&self, space_id: WorkspaceId) -> Option<u32> {
        if !self.is_complete() {
            return None;
        }
        self.unique_display_for_space(space_id)
            .map(|(display, _)| display.id())
    }

    fn unique_display_for_space(
        &self,
        space_id: WorkspaceId,
    ) -> Option<(&Display, &[WorkspaceId])> {
        let mut owners = self
            .known_displays()
            .filter(|(_, spaces)| spaces.contains(&space_id));
        let owner = owners.next()?;
        owners.next().is_none().then_some(owner)
    }

    /// Confirms a caller's claim that `window_id` sits in `space_id` and that
    /// macOS is showing that Space.
    ///
    /// The first two steps are the full observation's own: a current display
    /// inventory and the Space's unique visible display. The last step reads
    /// that one Space's membership instead of every Space's, which is what a
    /// Bar click can afford to pay.
    pub(crate) fn confirm_visible_window_space(
        &mut self,
        manager: &WindowManager,
        window_id: WinID,
        space_id: WorkspaceId,
    ) -> SpaceClaim {
        if !self.refresh_for_command(manager) {
            return SpaceClaim::Unavailable;
        }
        if self.visible_display_for_space(space_id).is_none() {
            return SpaceClaim::NotVisible;
        }
        match manager.windows_in_workspace(space_id) {
            Ok(ids) if ids.contains(&window_id) => SpaceClaim::Confirmed,
            Ok(_) => SpaceClaim::NotMember,
            Err(_) => SpaceClaim::Unavailable,
        }
    }

    /// The Space a window sits in, without requiring that Space to be the one
    /// its display currently shows.
    ///
    /// Visibility is not part of the question. A window on a Space the user is
    /// not looking at still has a positively known owner, and an edit to that
    /// Space is realizable on the same AX reference
    /// (`commit_window_frames`'s coordinated write admits it by ownership, not
    /// by the Space being the visible one). Unknown and ambiguous ownership
    /// still answer `None`.
    pub(crate) fn observe_window_space(
        &mut self,
        manager: &WindowManager,
        window_id: WinID,
    ) -> Option<WorkspaceId> {
        self.refresh_for_command(manager);
        self.observe_memberships(manager)
            .ok()?
            .unique_space(window_id)
    }

    /// A preceding command may already have changed native visibility in this batch.
    pub(crate) fn observe_visible_window_space(
        &mut self,
        manager: &WindowManager,
        window_id: WinID,
    ) -> Option<WorkspaceId> {
        let space_id = self.observe_window_space(manager, window_id)?;
        self.visible_display_for_space(space_id)?;
        Some(space_id)
    }

    pub(crate) fn refresh_for_command(&mut self, manager: &WindowManager) -> bool {
        self.sample(manager, false, None);
        self.is_complete()
    }

    pub(crate) fn active_display(&self) -> Option<u32> {
        self.active_display
    }

    pub(crate) fn is_fullscreen(&self, space_id: WorkspaceId) -> bool {
        self.fullscreen.contains(&space_id)
    }

    fn sample(&mut self, manager: &WindowManager, explicit_removal: bool, run_id: Option<&str>) {
        self.generation = self.generation.wrapping_add(1);
        self.explicit_removal = explicit_removal;
        self.visible.clear();
        self.fullscreen.clear();
        self.active_display = manager.active_display_id().ok();
        let observed = manager.observe_displays();
        if let Err(error) = &observed {
            self.inventory_failures = self.inventory_failures.saturating_add(1);
            announce_inventory_failure(
                error,
                self.generation,
                self.inventory_failures,
                run_id.unwrap_or("unattributed"),
            );
        } else {
            self.inventory_failures = 0;
        }
        self.inventory = Some(observed);
        if let Some(Ok(displays)) = &self.inventory {
            for entry in displays {
                self.visible.insert(
                    entry.display.id(),
                    manager.active_display_space(entry.display.id()),
                );
                if let Ok(spaces) = &entry.spaces {
                    self.fullscreen.extend(
                        spaces
                            .iter()
                            .copied()
                            .filter(|id| manager.workspace_is_fullscreen(*id)),
                    );
                }
            }
        }
    }
}

pub(crate) fn invalidates_topology(event: &Event) -> bool {
    matches!(
        event,
        Event::SpaceChanged
            | Event::LayoutSpaceRequested { .. }
            | Event::SpaceCreated { .. }
            | Event::SpaceDestroyed { .. }
            | Event::SystemWoke { .. }
            | Event::DisplayAdded { .. }
            | Event::DisplayRemoved { .. }
            | Event::DisplayMoved { .. }
            | Event::DisplayResized { .. }
            | Event::DisplayConfigured { .. }
            | Event::DisplayChanged
            | Event::ActionRequested {
                action: Action::FocusSpace { .. }
                    | Action::CreateSpace { .. }
                    | Action::DeleteSpace { .. }
                    | Action::MoveWindowToSpace { .. }
                    | Action::MoveColumnToSpace { .. }
            }
    )
}

pub(crate) fn gather_initial_topology(
    manager: Res<WindowManager>,
    mut topology: ResMut<NativeTopology>,
    lifecycle: Option<Res<crate::lifecycle::Lifecycle>>,
) {
    topology.sample(&manager, false, run_id(lifecycle.as_deref()));
}

pub(crate) fn refresh_topology(
    manager: Res<WindowManager>,
    mut topology: ResMut<NativeTopology>,
    lifecycle: Option<Res<crate::lifecycle::Lifecycle>>,
    mut events: MessageReader<Event>,
    mut recheck: ResMut<ActiveDisplayRecheck>,
    time: Res<Time>,
    mut since_audit: Local<Duration>,
) {
    const HEARTBEAT: Duration = Duration::from_secs(1);
    let mut invalidated = false;
    let mut explicit_removal = false;
    for event in events.read() {
        invalidated |= invalidates_topology(event);
        explicit_removal |= matches!(event, Event::DisplayRemoved { .. });
    }
    // A focus-driven recheck is consumed here, before the heartbeat early-out:
    // deferring it to the heartbeat would put the cross-display follow back on
    // the one-second clock. It does not join `invalidated`, which would pay for
    // a full `sample` rather than the one targeted read it asks for, and it does
    // not reset the audit clock.
    if recheck.take() {
        topology.resample_active_display(&manager);
    }
    *since_audit = since_audit.saturating_add(time.delta());
    if topology.generation() != 0 && !invalidated && *since_audit < HEARTBEAT {
        return;
    }
    *since_audit = Duration::ZERO;
    topology.sample(&manager, explicit_removal, run_id(lifecycle.as_deref()));
}

/// Announced when the display inventory could not be read at all.
///
/// The first failure of a streak announces; the next nine stay silent and the
/// count rides each announcement, so a reader sees the sequence
/// 1, 10, 20 … and knows both that it is still broken and how long it has been.
/// Recovery resets the count, so a flapping inventory announces again on its
/// next failure rather than looking like a continuation.
fn announce_inventory_failure(error: &Error, generation: u64, failures: u32, run_id: &str) {
    if failures != 1 && !failures.is_multiple_of(10) {
        return;
    }
    warn!(
        %error,
        run_id,
        generation,
        failures,
        "native topology inventory unavailable"
    );
}

/// The run a topology record belongs to, when the lifecycle is reachable.
///
/// Command-time samples run outside the app's resource set in tests, and the
/// lifecycle is only inserted once the app is built, so the absence is real and
/// not an oversight: the record says so rather than borrowing an empty id.
fn run_id(lifecycle: Option<&crate::lifecycle::Lifecycle>) -> Option<&str> {
    lifecycle.map(|lifecycle| lifecycle.run_id().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::MockState;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    fn membership_fixture(spaces: Vec<WorkspaceId>) -> (NativeTopology, WindowManager, MockState) {
        let mut state = MockState::new();
        state.add_display(1, IRect::new(0, 0, 1000, 800), spaces);
        let manager = WindowManager(Box::new(state.create_window_manager()));
        let mut topology = NativeTopology::default();
        topology.sample(&manager, false, None);
        (topology, manager, state)
    }

    #[test]
    fn membership_scan_deduplicates_spaces_and_keeps_overlap_ambiguous() {
        let (topology, manager, state) = membership_fixture(vec![1, 2, 2, 3]);
        state.script_workspace_membership_queries(1, [Ok(vec![10, 10, 30])]);
        state.script_workspace_membership_queries(2, [Ok(vec![10, 20]), Err(())]);
        state.script_workspace_membership_queries(3, [Ok(vec![10, 40])]);
        let memberships = topology.observe_memberships(&manager).unwrap();
        assert_eq!(memberships.unique_space(10), None);
        assert_eq!(memberships.unique_space(20), Some(2));
        assert_eq!(memberships.unique_space(30), Some(1));
        assert_eq!(memberships.unique_space(40), Some(3));
        assert_eq!(memberships.unique_space(99), None);
        // The raw Space lists keep each Space's own members, duplicates removed.
        assert_eq!(memberships.listed_in(1).collect::<Vec<_>>(), vec![10, 30]);
        assert_eq!(memberships.listed_in(2).collect::<Vec<_>>(), vec![10, 20]);
        assert_eq!(memberships.listed_in(3).collect::<Vec<_>>(), vec![10, 40]);
        assert!(
            manager.windows_in_workspace(2).is_err(),
            "each Space is read only once"
        );
    }

    #[test]
    fn membership_scan_rejects_partial_reads_without_reusing_previous_results() {
        let (topology, manager, state) = membership_fixture(vec![1, 2]);
        state.script_workspace_membership_queries(1, [Ok(vec![10]), Ok(vec![10]), Ok(vec![20])]);
        state.script_workspace_membership_queries(2, [Ok(vec![]), Err(()), Ok(vec![])]);
        assert_eq!(
            topology
                .observe_memberships(&manager)
                .unwrap()
                .unique_space(10),
            Some(1)
        );
        assert!(topology.observe_memberships(&manager).is_err());
        let recovered = topology.observe_memberships(&manager).unwrap();
        assert_eq!(recovered.unique_space(10), None);
        assert_eq!(recovered.unique_space(20), Some(1));
    }

    /// One captured record: its stable name, then its fields.
    type Record = (String, BTreeMap<String, String>);

    #[derive(Clone, Default)]
    struct Records(Arc<Mutex<Vec<Record>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Records {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Fields(BTreeMap<String, String>);
            impl tracing::field::Visit for Fields {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.insert(field.name().to_owned(), format!("{value:?}"));
                }
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.0.insert(field.name().to_owned(), value.to_owned());
                }
            }
            let mut fields = Fields(BTreeMap::new());
            event.record(&mut fields);
            self.0
                .lock()
                .unwrap()
                .push((event.metadata().name().to_owned(), fields.0));
        }
    }

    /// A display inventory that cannot be read is retried on every sample, so
    /// the first failure announces and the count rides the later ones: a daemon
    /// that cannot see its displays is exactly where a per-sample flood helps
    /// least, and the sequence 1, 10, 20 … says both that it is still broken and
    /// for how long.
    #[test]
    fn an_unreadable_inventory_announces_once_and_then_counts_silently() {
        use tracing_subscriber::prelude::*;

        let (mut topology, manager, state) = membership_fixture(vec![1]);
        state.set_display_inventory_available(false);
        let records = Records::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                for _ in 0..12 {
                    topology.sample(&manager, false, Some("run-under-test"));
                }
            },
        );

        let captured = records.0.lock().unwrap();
        assert_eq!(
            captured.len(),
            2,
            "the first failure announces, the tenth renews it, the rest are silent"
        );
        let streaks = captured
            .iter()
            .filter_map(|(_, fields)| fields.get("failures").cloned())
            .collect::<Vec<_>>();
        assert_eq!(
            streaks,
            ["1".to_string(), "10".to_string()],
            "the first failure announces and the tenth renews it"
        );
        for (record, fields) in &*captured {
            assert_eq!(
                fields.get("run_id").map(String::as_str),
                Some("run-under-test"),
                "{record} names the run it belongs to"
            );
            assert!(
                fields.contains_key("generation"),
                "{record} names the epoch"
            );
        }
        assert!(
            !topology.is_complete(),
            "a failed read stays a failed read rather than degrading to complete"
        );
    }

    /// Recovery clears the streak, so a flapping inventory announces again on
    /// its next failure instead of looking like a continuation of the last one.
    #[test]
    fn a_recovered_inventory_announces_again_on_the_next_failure() {
        use tracing_subscriber::prelude::*;

        let (mut topology, manager, state) = membership_fixture(vec![1]);
        let records = Records::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                state.set_display_inventory_available(false);
                topology.sample(&manager, false, None);
                state.set_display_inventory_available(true);
                topology.sample(&manager, false, None);
                state.set_display_inventory_available(false);
                topology.sample(&manager, false, None);
            },
        );

        let captured = records.0.lock().unwrap();
        assert_eq!(
            captured.len(),
            2,
            "one per failure streak, not one per failure"
        );
        for fields in captured.iter().map(|(_, fields)| fields) {
            assert_eq!(fields.get("failures").map(String::as_str), Some("1"));
            assert_eq!(
                fields.get("run_id").map(String::as_str),
                Some("unattributed")
            );
        }
    }

    #[test]
    fn membership_scan_waits_for_complete_topology() {
        let (mut topology, manager, state) = membership_fixture(vec![1]);
        state.script_present_display_topology_queries(1, [Err(())]);
        topology.sample(&manager, false, None);
        state.script_workspace_membership_queries(1, [Ok(vec![10]), Err(())]);
        assert!(topology.observe_memberships(&manager).is_err());
        assert_eq!(manager.windows_in_workspace(1).unwrap(), vec![10]);
        topology.sample(&manager, false, None);
        state.script_workspace_membership_queries(1, [Ok(vec![10])]);
        assert_eq!(
            topology
                .observe_memberships(&manager)
                .unwrap()
                .unique_space(10),
            Some(1)
        );
    }

    /// Interface contract: a Space holding no windows is a successful empty
    /// observation, not a failed read. Only an unreadable Space may make the
    /// membership scan unavailable. This locks both adapters to the same
    /// answer, because a scan that treats an empty Space as a failure aborts
    /// every other Space's membership with it.
    #[test]
    fn empty_space_is_an_observation_not_a_failed_read() {
        let (topology, manager, state) = membership_fixture(vec![1, 2]);
        state.script_workspace_membership_queries(1, [Ok(vec![10])]);
        state.script_workspace_membership_queries(2, [Ok(vec![]), Ok(vec![])]);

        let memberships = topology.observe_memberships(&manager).unwrap();
        assert_eq!(memberships.unique_space(10), Some(1));
        assert_eq!(memberships.listed_in(2).count(), 0);
        let empty = manager
            .windows_in_workspace(2)
            .expect("an empty Space is a successful read, not a failure");
        assert!(empty.is_empty());

        // The same scan still refuses when a read genuinely fails.
        state.script_workspace_membership_queries(1, [Err(())]);
        assert!(topology.observe_memberships(&manager).is_err());
    }

    /// An epoch answers per Space from the one scan it already took, so a
    /// caller asking about a Space the scan covered pays nothing extra.
    #[test]
    fn space_memberships_answers_from_the_scan_without_rereading() {
        let (topology, manager, state) = membership_fixture(vec![1, 2]);
        state.script_workspace_membership_queries(1, [Ok(vec![10])]);
        state.script_workspace_membership_queries(2, [Ok(vec![])]);

        let memberships = topology.space_memberships(&manager);
        let reads_after_scan = state.workspace_membership_query_count();
        assert_eq!(memberships.listed_in(1), Some(HashSet::from([10])));
        assert_eq!(memberships.listed_in(2), Some(HashSet::new()));
        assert_eq!(
            state.workspace_membership_query_count(),
            reads_after_scan,
            "a Space the scan already covered must not be read a second time"
        );
    }

    /// A scan that could not be taken does not make every Space unknown: the
    /// epoch reads the Space it is asked about, and reports `None` only when
    /// that read fails too.
    #[test]
    fn space_memberships_reads_one_space_when_the_scan_fails() {
        let (mut topology, manager, state) = membership_fixture(vec![1, 2]);
        state.script_present_display_topology_queries(1, [Err(())]);
        topology.sample(&manager, false, None);

        state.script_workspace_membership_queries(1, [Ok(vec![10])]);
        state.script_workspace_membership_queries(2, [Err(())]);
        let memberships = topology.space_memberships(&manager);
        assert_eq!(memberships.listed_in(1), Some(HashSet::from([10])));
        assert_eq!(
            memberships.listed_in(2),
            None,
            "an unreadable Space is unknown, not empty"
        );
    }

    /// A display whose current Space could not be read is unknown, never
    /// Space `0`. The platform answers `0` when it cannot name a Space, and no
    /// Space has that id, so treating it as a value would make an unread
    /// display look like one showing a Space that does not exist. This locks
    /// the test double to the same answer production now gives.
    #[test]
    fn an_unresolved_current_space_is_unknown_not_space_zero() {
        let mut state = MockState::new();
        state.add_display(1, IRect::new(0, 0, 1000, 800), vec![]);
        let manager = WindowManager(Box::new(state.create_window_manager()));
        let mut topology = NativeTopology::default();
        topology.sample(&manager, false, None);
        assert_eq!(topology.visible_space(1), None);
    }
}
