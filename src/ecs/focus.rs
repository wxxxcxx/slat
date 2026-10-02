use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::change_detection::DetectChanges as _;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::lifecycle::{Add, Remove};
use bevy::ecs::observer::On;
use bevy::ecs::query::{Added, Has, With};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, Populated, Query, Res, ResMut, Single, SystemParam};
use bevy::prelude::Event as BevyEvent;
use bevy::prelude::Time;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use tracing::{Level, debug, instrument, trace, warn};

use super::{FocusedMarker, MouseHeldMarker, SystemTheme};
use crate::config::Config;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{ActiveDisplay, GlobalState, WindowCtx, Windows};
use crate::ecs::{
    ActiveWorkspaceMarker, RaiseWindow, Scrolling, SendMessageTrigger, SpawnCommandsExt,
    StrayFocusEvent, StripOffset,
};
use crate::events::{Event, FocusObservation};
use crate::manager::{Application, Display, Origin, Window, WindowManager};
use crate::platform::{Pid, WinID, WindowIncarnation, WorkspaceId};
use crate::position::ColumnSlot;

pub(crate) mod activation;
mod stacking;

#[derive(Default)]
struct FocusOrder(Vec<Entity>);

impl FocusOrder {
    fn record(&mut self, entity: Entity) {
        self.0.retain(|candidate| *candidate != entity);
        self.0.push(entity);
    }

    fn last(&self) -> Option<Entity> {
        self.0.last().copied()
    }

    fn newest_matching(&self, mut eligible: impl FnMut(Entity) -> bool) -> Option<Entity> {
        self.0
            .iter()
            .rev()
            .copied()
            .find(|entity| eligible(*entity))
    }

    fn forget(&mut self, entity: Entity) {
        self.0.retain(|candidate| *candidate != entity);
    }
}

#[derive(Default)]
struct TierMemory {
    preference: Option<Entity>,
    selection: Option<Entity>,
    /// The target this Space last yielded to an external focus, with the
    /// activation version that decided it. A decline is a *restoration* veto,
    /// not a navigation or presentation fact: `preference` keeps naming the
    /// authored choice, and only `restoration_entity` consults this.
    declined: Option<(Entity, u64)>,
    any: FocusOrder,
    tiled: FocusOrder,
    floating: FocusOrder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ObservedFocus {
    #[default]
    Unresolved,
    Tracked {
        entity: Entity,
        window_id: WinID,
    },
    Untracked {
        pid: Option<Pid>,
        window_id: Option<WinID>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FocusResolution {
    generation: u64,
    activation_version: u64,
    pid: Option<Pid>,
    candidate: Option<WinID>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FocusRequest {
    pub entity: Entity,
    pub window_id: WinID,
    pub pid: Pid,
    pub incarnation: WindowIncarnation,
    pub workspace: WorkspaceId,
    pub version: u64,
    pub kind: FocusRequestKind,
    pub raise: bool,
    pub allow_native_activation: bool,
    pub execution_grant: Option<u64>,
    pub qualification_generation: Option<u64>,
    pub blocker: Option<&'static str>,
    /// When the request's *current* block started, reported as
    /// `blocked_since_ms` in the activation diagnostics.
    ///
    /// Nothing expires on this clock. A request blocked on an unrealizable
    /// precondition waits until the condition ends, the target's identity is
    /// lost, or a new explicit request replaces it — never until a deadline
    /// passes. A wait whose end the user owns (Mission Control) is not special:
    /// no block has a deadline.
    pub blocked_since: Option<Duration>,
    pub submitted: Option<Duration>,
    pub probes: usize,
    pub conflict: Option<(Pid, WinID, WindowIncarnation, Duration)>,
    pub submission_failed: bool,
    pub outcome: ActivationOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivationOutcome {
    Accepted,
    Blocked,
    Unconfirmed,
    /// The dedicated readback budget is spent with the target still
    /// unconfirmed. Not `Confirmed` (that would forge success) and not
    /// `Yielded` (no stable external competition was ever established): the
    /// evidence is simply unknown and no polling is left to gather it.
    Exhausted,
    Confirmed,
    Yielded,
    Invalidated,
}

impl FocusRequest {
    /// Whether this request is still awaited: it holds back z-order,
    /// restoration, admission and diagnostics that need a settled focus.
    /// An exhausted request is not awaited — it has no polling left and its
    /// unknown evidence must not suppress the rest of the session.
    fn pending(self) -> bool {
        matches!(
            self.outcome,
            ActivationOutcome::Accepted
                | ActivationOutcome::Blocked
                | ActivationOutcome::Unconfirmed
        )
    }

    /// Whether a later observation may still complete this request. Wider than
    /// [`Self::pending`]: an exhausted request stopped being polled, but a
    /// passive observation of its target remains legitimate evidence.
    fn confirmable(self) -> bool {
        self.pending() || self.outcome == ActivationOutcome::Exhausted
    }

    #[cfg(test)]
    fn blocked_since(self) -> Option<Duration> {
        self.blocked_since
    }

    /// Records a block and stamps when *this* wait started, for diagnosis only.
    ///
    /// Nothing expires on this stamp. A request blocked on an unrealizable
    /// precondition waits until the condition ends, the target's identity is
    /// lost, or a new explicit request replaces it — never until a deadline
    /// passes. A wait whose end the user owns (Mission Control) is not special:
    /// no block has a deadline.
    ///
    /// The stamp survives re-entry to the same blocker, because qualification
    /// re-runs every frame and would otherwise restamp the wait to "just now"
    /// on each pass. A *different* blocker is a different wait and restarts it,
    /// so `blocked_since_ms` reports how long the request has been in the wait
    /// it is actually in.
    fn block(&mut self, blocker: &'static str, now: Duration) {
        let continuing =
            self.outcome == ActivationOutcome::Blocked && self.blocker == Some(blocker);
        if !continuing {
            self.blocked_since = Some(now);
        }
        self.outcome = ActivationOutcome::Blocked;
        self.blocker = Some(blocker);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusSnapshot {
    generation: u64,
    observed: ObservedFocus,
    resolving: Option<FocusResolution>,
    requested: Option<FocusRequest>,
}

impl FocusSnapshot {
    pub(crate) fn confirmed_entity(self) -> Option<Entity> {
        match self.observed {
            ObservedFocus::Tracked { entity, .. } => Some(entity),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn confirmed_window_id(self) -> Option<WinID> {
        match self.observed {
            ObservedFocus::Tracked { window_id, .. } => Some(window_id),
            _ => None,
        }
    }

    pub(crate) fn requested_entity(self) -> Option<Entity> {
        self.requested
            .filter(|request| request.pending())
            .map(|request| request.entity)
    }

    /// The awaited request for one Space, if any.
    ///
    /// A request carries the Space it targets, so a call that speaks for one
    /// Space must ask about that Space. Asking [`Self::requested_entity`]
    /// instead would let a request parked in one Space hold back every other
    /// Space's own work.
    pub(crate) fn requested_in_space(self, workspace: WorkspaceId) -> Option<Entity> {
        self.requested
            .filter(|request| request.pending() && request.workspace == workspace)
            .map(|request| request.entity)
    }

    pub(crate) fn needs_revalidation(
        self,
        pid: Pid,
        window_id: WinID,
        tracked_entity: Option<Entity>,
    ) -> bool {
        if tracked_entity.is_some() && self.requested_entity() == tracked_entity {
            return true;
        }

        if self.resolving.is_some_and(|resolution| {
            resolution.pid == Some(pid)
                && resolution
                    .candidate
                    .is_none_or(|candidate_id| candidate_id == window_id)
        }) {
            return false;
        }

        !match self.observed {
            ObservedFocus::Tracked {
                entity,
                window_id: observed_id,
            } => tracked_entity == Some(entity) && observed_id == window_id,
            ObservedFocus::Untracked {
                pid: known_pid,
                window_id: Some(known_window_id),
            } => tracked_entity.is_none() && known_pid == Some(pid) && known_window_id == window_id,
            ObservedFocus::Unresolved | ObservedFocus::Untracked { .. } => false,
        }
    }

    pub(crate) fn needs_resolution(self, pid: Pid) -> bool {
        self.resolving
            .is_none_or(|resolution| resolution.pid != Some(pid))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusSignal {
    Resolve {
        pid: Option<Pid>,
        candidate: Option<WinID>,
    },
    Candidate {
        generation: Option<u64>,
        pid: Option<Pid>,
        window_id: WinID,
    },
    Tracked {
        generation: u64,
        entity: Entity,
        window_id: WinID,
    },
    Untracked {
        generation: Option<u64>,
        pid: Option<Pid>,
        window_id: Option<WinID>,
    },
    Unresolved {
        generation: u64,
    },
    /// A temporary withdrawal: the window left the visible set by being
    /// minimized, hidden, or parked at a screen edge. Its native identity and
    /// its activation record are untouched, so this is deliberately *not*
    /// [`Self::Invalidated`]: a terminal "invalidated" outcome would let a
    /// later automatic restore of the same window be refused for the rest of
    /// the session.
    Withdrawn {
        entity: Entity,
    },
    Invalidated {
        entity: Entity,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusUpdate {
    Started(u64),
    Accepted(u64),
    Stale,
}

impl FocusUpdate {
    pub fn generation(self) -> Option<u64> {
        match self {
            Self::Started(generation) | Self::Accepted(generation) => Some(generation),
            Self::Stale => None,
        }
    }

    pub fn accepted(self) -> bool {
        !matches!(self, Self::Stale)
    }
}

/// Owns the distinction between macOS-confirmed focus, an explicit in-flight
/// request, and the last tracked window used for keyboard navigation.
#[derive(Default, Resource)]
pub struct FocusCoordinator {
    generation: u64,
    activation_version: u64,
    uncertain_effects: HashSet<(Pid, WinID, WindowIncarnation)>,
    observed: ObservedFocus,
    resolving: Option<FocusResolution>,
    requested: Option<FocusRequest>,
    by_workspace: HashMap<WorkspaceId, TierMemory>,
}

impl FocusCoordinator {
    fn next_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1).max(1);
        self.generation
    }

    fn begin_resolution(&mut self, pid: Option<Pid>, candidate: Option<WinID>) -> u64 {
        let generation = self.next_generation();
        self.resolving = Some(FocusResolution {
            generation,
            activation_version: self.activation_version,
            pid,
            candidate,
        });
        self.generation
    }

    fn accepts(&self, generation: u64, pid: Option<Pid>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.resolving.is_some_and(|resolution| {
            resolution.generation == generation
                && (resolution.pid.is_none() || pid.is_none() || resolution.pid == pid)
        })
    }

    pub(super) fn observe(&mut self, signal: FocusSignal) -> FocusUpdate {
        let before = self.snapshot();
        let result = self.apply_signal(signal);
        if before != self.snapshot() {
            debug!(target: "spool::focus_diagnostics", ?signal, ?result, ?before,
                after = ?self.snapshot(), "focus_observation");
        }
        result
    }

    fn apply_signal(&mut self, signal: FocusSignal) -> FocusUpdate {
        match signal {
            FocusSignal::Resolve { pid, candidate } => {
                FocusUpdate::Started(self.begin_resolution(pid, candidate))
            }
            FocusSignal::Candidate {
                generation,
                pid,
                window_id,
            } => {
                let generation =
                    generation.unwrap_or_else(|| self.begin_resolution(pid, Some(window_id)));
                if !self.accepts(generation, pid) {
                    return FocusUpdate::Stale;
                }
                self.resolving = Some(FocusResolution {
                    generation,
                    activation_version: self
                        .resolving
                        .map_or(self.activation_version, |resolution| {
                            resolution.activation_version
                        }),
                    pid,
                    candidate: Some(window_id),
                });
                FocusUpdate::Accepted(generation)
            }
            FocusSignal::Tracked {
                generation,
                entity,
                window_id,
            } => {
                if !self.accepts(generation, None) {
                    return FocusUpdate::Stale;
                }
                self.observed = ObservedFocus::Tracked { entity, window_id };
                if let Some(request) = &mut self.requested
                    && request
                        .conflict
                        .is_some_and(|(_, old_id, _, _)| old_id != window_id)
                {
                    request.conflict = None;
                }
                if let Some(request) = &mut self.requested
                    && request.confirmable()
                    && request.entity == entity
                    && request.window_id == window_id
                    && self
                        .resolving
                        .is_some_and(|resolution| resolution.activation_version == request.version)
                {
                    request.outcome = ActivationOutcome::Confirmed;
                }
                self.resolving = None;
                FocusUpdate::Accepted(generation)
            }
            FocusSignal::Untracked {
                generation,
                pid,
                window_id,
            } => {
                let generation =
                    generation.unwrap_or_else(|| self.begin_resolution(pid, window_id));
                if !self.accepts(generation, pid) {
                    return FocusUpdate::Stale;
                }
                self.observed = ObservedFocus::Untracked { pid, window_id };
                if let Some(request) = &mut self.requested
                    && request.conflict.is_some_and(|(old_pid, old_id, _, _)| {
                        pid != Some(old_pid) || window_id != Some(old_id)
                    })
                {
                    request.conflict = None;
                }
                self.resolving = None;
                FocusUpdate::Accepted(generation)
            }
            FocusSignal::Unresolved { generation } => {
                if !self.accepts(generation, None) {
                    return FocusUpdate::Stale;
                }
                self.observed = ObservedFocus::Unresolved;
                self.resolving = None;
                if let Some(request) = &mut self.requested {
                    request.conflict = None;
                }
                FocusUpdate::Accepted(generation)
            }
            FocusSignal::Invalidated { entity } => self.invalidate(entity),
            FocusSignal::Withdrawn { entity } => self.withdraw(entity),
        }
    }

    fn invalidate(&mut self, entity: Entity) -> FocusUpdate {
        let observed_matches = matches!(
            self.observed,
            ObservedFocus::Tracked {
                entity: focused, ..
            } if focused == entity
        );
        let requested_matches = self
            .requested
            .is_some_and(|request| request.entity == entity);
        if !observed_matches && !requested_matches {
            return FocusUpdate::Stale;
        }
        let generation = self.next_generation();
        self.resolving = None;
        if observed_matches {
            self.observed = ObservedFocus::Unresolved;
        }
        if requested_matches && let Some(request) = &mut self.requested {
            request.outcome = ActivationOutcome::Invalidated;
        }
        FocusUpdate::Accepted(generation)
    }

    /// A temporary removal from the visible set: minimize, hide, or edge
    /// parking. Only observation bookkeeping changes — the activation record
    /// keeps its outcome, so a withdrawn window stays restorable.
    ///
    /// `Invalidated` is terminal and reserved for the loss of the identity
    /// itself (destroyed, replaced incarnation, or left tracking); a
    /// minimize is neither, and treating it as terminal would permanently
    /// disable that window's automatic restoration.
    fn withdraw(&mut self, entity: Entity) -> FocusUpdate {
        let observed_matches = matches!(
            self.observed,
            ObservedFocus::Tracked {
                entity: focused, ..
            } if focused == entity
        );
        let requested_matches = self
            .requested
            .is_some_and(|request| request.entity == entity);
        if !observed_matches && !requested_matches {
            return FocusUpdate::Stale;
        }
        let generation = self.next_generation();
        self.resolving = None;
        if observed_matches {
            self.observed = ObservedFocus::Unresolved;
        }
        FocusUpdate::Accepted(generation)
    }

    #[cfg(test)]
    fn request(&mut self, entity: Entity) -> u64 {
        self.admit(FocusRequest {
            entity,
            window_id: 0,
            pid: 0,
            incarnation: 0,
            workspace: 1,
            version: 0,
            kind: FocusRequestKind::Explicit,
            raise: true,
            allow_native_activation: false,
            execution_grant: None,
            qualification_generation: None,
            blocker: None,
            blocked_since: None,
            submitted: None,
            probes: 0,
            conflict: None,
            submission_failed: false,
            outcome: ActivationOutcome::Accepted,
        })
    }

    fn admit(&mut self, mut request: FocusRequest) -> u64 {
        if let Some(previous) = self
            .requested
            .filter(|previous| previous.submitted.is_some() && previous.pending())
        {
            self.uncertain_effects
                .insert((previous.pid, previous.window_id, previous.incarnation));
        }
        self.activation_version = self.activation_version.wrapping_add(1).max(1);
        request.version = self.activation_version;
        let memory = self.by_workspace.entry(request.workspace).or_default();
        memory.preference = Some(request.entity);
        memory.selection = Some(request.entity);
        memory.declined = None;
        self.requested = Some(request);
        self.activation_version
    }

    /// Losing access is not evidence of destruction and does not cancel intent.
    pub(super) fn suspend(&mut self, entity: Entity) {
        if self.snapshot().confirmed_entity() == Some(entity) {
            self.next_generation();
            self.observed = ObservedFocus::Unresolved;
            self.resolving = None;
        }
    }

    pub(crate) fn snapshot(&self) -> FocusSnapshot {
        FocusSnapshot {
            generation: self.generation,
            observed: self.observed,
            resolving: self.resolving,
            requested: self.requested,
        }
    }

    pub(super) fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    pub(super) fn record_navigation(
        &mut self,
        workspace: WorkspaceId,
        entity: Entity,
        floating: bool,
        visible: bool,
    ) {
        if !visible {
            return;
        }
        let pending_in_space = self
            .requested
            .is_some_and(|request| request.pending() && request.workspace == workspace);
        let memory = self.by_workspace.entry(workspace).or_default();
        if !pending_in_space {
            memory.selection = Some(entity);
        }
        memory.any.record(entity);
        if floating {
            memory.floating.record(entity);
        } else {
            memory.tiled.record(entity);
        }
    }

    pub(crate) fn last_tiled(&self, workspace: WorkspaceId) -> Option<Entity> {
        self.by_workspace
            .get(&workspace)
            .and_then(|memory| memory.tiled.last())
    }

    pub(crate) fn last_tiled_matching(
        &self,
        workspace: WorkspaceId,
        eligible: impl FnMut(Entity) -> bool,
    ) -> Option<Entity> {
        self.by_workspace
            .get(&workspace)?
            .tiled
            .newest_matching(eligible)
    }

    pub(crate) fn last_floating(&self, workspace: WorkspaceId) -> Option<Entity> {
        self.by_workspace
            .get(&workspace)
            .and_then(|memory| memory.floating.last())
    }

    pub(crate) fn space_selection(&self, workspace: WorkspaceId) -> Option<Entity> {
        self.by_workspace.get(&workspace)?.selection
    }

    pub(crate) fn navigation_entity(&self, workspace: WorkspaceId) -> Option<Entity> {
        let memory = self.by_workspace.get(&workspace)?;
        memory.selection.or_else(|| memory.any.last())
    }

    pub(crate) fn restoration_entity(
        &self,
        workspace: WorkspaceId,
        mut eligible: impl FnMut(Entity) -> bool,
    ) -> Option<Entity> {
        let memory = self.by_workspace.get(&workspace)?;
        let declined = memory.declined.map(|(entity, _)| entity);
        let mut eligible = |entity| declined != Some(entity) && eligible(entity);
        memory
            .preference
            .filter(|entity| eligible(*entity))
            .or_else(|| memory.any.newest_matching(eligible))
    }

    pub(super) fn forget(&mut self, entity: Entity) {
        for memory in self.by_workspace.values_mut() {
            if memory.preference == Some(entity) {
                memory.preference = None;
            }
            if memory.selection == Some(entity) {
                memory.selection = None;
            }
            memory.tiled.forget(entity);
            memory.floating.forget(entity);
            memory.any.forget(entity);
        }
    }

    pub(super) fn forget_workspace(&mut self, workspace: WorkspaceId) {
        self.by_workspace.remove(&workspace);
    }
}

pub struct FocusEventsPlugin;

impl Plugin for FocusEventsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FocusCoordinator>();
        app.init_resource::<stacking::TiledStackingState>();
        app.add_systems(
            PostUpdate,
            (
                reconcile_activation,
                activation::verify_activation,
                project_confirmed_focus,
                reconcile_space_selections
                    .before(super::systems::update_overlays)
                    .before(crate::bar::update_bar),
                autocenter_window_on_focus.after(super::systems::animate_resize_entities),
                mouse_follows_focus.after(super::systems::animate_resize_entities),
                stacking::reconcile_tiled_stacking.after(super::systems::commit_window_frame),
            )
                .chain(),
        );
        app.add_observer(dim_remove_window_trigger)
            .add_observer(dim_window_trigger)
            .add_observer(maintain_focus_singleton)
            .add_observer(virtual_strip_activated)
            .add_observer(stray_focus_observer)
            .add_observer(focus_window_trigger)
            .add_observer(raise_window_trigger);
    }
}

#[derive(BevyEvent)]
pub(super) struct FocusWindow {
    pub entity: Entity,
    pub raise: bool,
    pub kind: FocusRequestKind,
    pub allow_native_activation: bool,
    pub native_space: Option<WorkspaceId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusRequestKind {
    Explicit,
    Automatic,
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn maintain_focus_singleton(_trigger: On<Add, FocusedMarker>, mut config: GlobalState) {
    // Check if the reshuffle was caused by a keyboard switch or mouse move.
    // Skip reshuffle if caused by mouse - because then it won't center.
    if config.ffm_flag().is_none() {
        config.set_skip_reshuffle(false);
    }
    config.set_ffm_flag(None);
}

type SelectionWindows<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Window,
        Option<&'static super::WindowVisibility>,
        Option<&'static super::reconcile::WindowUnavailable>,
        Has<super::Floating>,
    ),
>;

/// Lifecycle edits only the local selection; no activation or history writes.
fn reconcile_space_selections(
    mut focus: ResMut<FocusCoordinator>,
    windows: SelectionWindows,
    strips: Query<&LayoutStrip>,
    manager: Res<WindowManager>,
) {
    let mut updates = Vec::new();
    for (&space, memory) in &focus.by_workspace {
        if memory.selection.is_some_and(|entity| {
            windows
                .get(entity)
                .is_ok_and(|(_, _, visibility, _, _)| visibility.is_none())
        }) {
            // A suspended AX endpoint is not proof the retained choice vanished.
            continue;
        }
        let strip = strips.iter().find(|strip| strip.id() == space);
        let mut native = None;
        let next = memory.any.newest_matching(|entity| {
            let Ok((_, window, visibility, unavailable, floating)) = windows.get(entity) else {
                return false;
            };
            if visibility.is_some() || unavailable.is_some() {
                return false;
            }
            if strip.is_some_and(|strip| strip.contains(entity)) {
                return true;
            }
            if !floating {
                return false;
            }
            native
                .get_or_insert_with(|| manager.windows_in_workspace(space).ok())
                .as_ref()
                .is_some_and(|ids| ids.contains(&window.id()))
        });
        if next != memory.selection {
            updates.push((space, next));
        }
    }
    if !updates.is_empty() {
        for (space, next) in updates {
            if let Some(memory) = focus.by_workspace.get_mut(&space) {
                memory.selection = next;
            }
        }
    }
}

pub(crate) fn project_confirmed_focus(
    coordinator: Res<FocusCoordinator>,
    windows: Query<(Entity, Has<FocusedMarker>), With<Window>>,
    mut commands: Commands,
) {
    if !coordinator.is_changed() {
        return;
    }

    let target = coordinator.snapshot().confirmed_entity();
    let mut target_has_marker = false;
    for (entity, focused) in &windows {
        if Some(entity) == target {
            target_has_marker = focused;
        } else if focused && let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<FocusedMarker>();
        }
    }
    if let Some(entity) = target
        && !target_has_marker
        && let Ok(mut entity_commands) = commands.get_entity(entity)
    {
        entity_commands.try_insert(FocusedMarker);
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn autocenter_window_on_focus(
    focused: Single<Entity, Added<FocusedMarker>>,
    mouse_held: Query<&MouseHeldMarker>,
    global_state: GlobalState,
    focus: Res<FocusCoordinator>,
    active_display: ActiveDisplay,
    strips: Query<(Entity, &LayoutStrip, &StripOffset)>,
    mut ctx: WindowCtx,
) {
    let entity = *focused;

    if global_state.skip_reshuffle() || global_state.initializing() || !mouse_held.is_empty() {
        return;
    }
    if active_display.active_strip().tabbed(entity) {
        return;
    }
    // The mode governs a user-initiated focus change — one Spool asked for
    // (`Explicit`) or one the user performed natively and macOS reported. Focus
    // falling to a survivor (a destroyed window's automatic restoration) is
    // continuity instead: the layout change already held its screen position,
    // so it must not move the strip again.
    let automatic = focus.snapshot().requested.is_some_and(|request| {
        request.kind == FocusRequestKind::Automatic && request.entity == entity
    });
    if automatic
        || !ctx
            .windows
            .get_tracked(entity)
            .is_some_and(|(_, _, state)| state.is_tiled() && state.is_visible())
    {
        return;
    }
    let Some((strip_entity, strip, strip_offset)) =
        strips.iter().find(|(_, strip, _)| strip.contains(entity))
    else {
        return;
    };
    let viewport = active_display.actual_bounds(&ctx.config);
    let get_window_frame = |member| ctx.windows.moving_frame(member);
    let mut columns = Vec::new();
    let mut focused_index = None;
    for (column, layout_x) in strip.column_positions(&get_window_frame) {
        let Some(top) = column.top() else {
            continue;
        };
        let Some(width) = ctx.windows.moving_frame(top).map(|frame| frame.width()) else {
            continue;
        };
        if column.window_iter().any(|member| member == entity) {
            focused_index = Some(columns.len());
        }
        columns.push(ColumnSlot { layout_x, width });
    }
    let Some(focused_index) = focused_index else {
        return;
    };
    let Some(offset) = crate::position::placement_offset(
        ctx.config.position_mode(),
        &columns,
        focused_index,
        viewport,
        strip_offset.0.x,
    ) else {
        return;
    };
    if offset != strip_offset.0.x {
        trace!(
            "autocenter_window_on_focus: strip {strip_entity} offset {} -> {offset}",
            strip_offset.0.x
        );
        ctx.commands
            .set_strip_offset(strip_entity, Origin::new(offset, strip_offset.0.y));
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn mouse_follows_focus(
    focused: Single<Entity, Added<FocusedMarker>>,
    windows: Windows,
    global_state: GlobalState,
    config: Res<Config>,
    window_manager: Res<WindowManager>,
    displays: Query<&Display>,
    workspaces: Query<(
        &LayoutStrip,
        &ChildOf,
        Option<&Scrolling>,
        Has<ActiveWorkspaceMarker>,
    )>,
) {
    let entity = *focused;
    let Some(window) = windows.get(entity) else {
        return;
    };
    if workspaces
        .iter()
        .find_map(|(_, _, scrolling, active)| if active { scrolling } else { None })
        .is_some_and(|scrolling| scrolling.is_user_swiping)
    {
        debug!("Suppressing center mouse due to a swipe");
        return;
    }

    trace!(
        "window {}, skip_reshuffle {}, ffm flag {:?}.",
        window.id(),
        global_state.skip_reshuffle(),
        global_state.ffm_flag()
    );
    if config.mouse_follows_focus()
        && !global_state.skip_reshuffle()
        && global_state.ffm_flag().is_none_or(|id| id != window.id())
        && let Some(frame) = windows.moving_frame(entity)
        && let Some(display_bounds) = workspaces
            .into_iter()
            .find_map(|(strip, child, _, _)| strip.contains(entity).then_some(child))
            .and_then(|child| displays.get(child.parent()).ok())
            .map(Display::bounds)
    {
        let visible = display_bounds.intersect(frame);
        // If the overlap is smaller than 50x50, the window is probably hidden
        // off screen, so do not move the mouse.
        if visible.size().length_squared() > 5000 {
            let origin = visible.center();
            debug!("centering on {} {origin}", window.id());
            window_manager.warp_mouse(origin);
        }
    }
}

fn dim_window_trigger(
    trigger: On<Add, FocusedMarker>,
    windows: Windows,
    window_manager: Res<WindowManager>,
    config: Res<Config>,
    theme: Option<Res<SystemTheme>>,
) {
    let Some(window) = windows.get(trigger.event().entity) else {
        return;
    };

    let dark = theme.is_some_and(|theme| theme.is_dark);
    if config.window_dim_ratio(dark).is_some() {
        window_manager.dim_windows(&[window.id()], 0.0);
    }
}

fn dim_remove_window_trigger(
    trigger: On<Remove, FocusedMarker>,
    windows: Windows,
    active_display: ActiveDisplay,
    window_manager: Res<WindowManager>,
    config: Res<Config>,
    theme: Option<Res<SystemTheme>>,
) {
    let Some((window, _, state)) = windows.get_tracked(trigger.event().entity) else {
        return;
    };
    if !state.is_visible() {
        return;
    }

    let active_strip = active_display.active_strip();
    let same_space = if state.is_floating() {
        window_manager
            .windows_in_workspace(active_strip.id())
            .is_ok_and(|ids| ids.contains(&window.id()))
    } else {
        active_strip.contains(trigger.event().entity)
    };
    if !same_space {
        // Do not dim the window losing focus on another display or Space.
        return;
    }

    let dark = theme.is_some_and(|theme| theme.is_dark);
    if let Some(dim_ratio) = config.window_dim_ratio(dark) {
        window_manager.dim_windows(&[window.id()], dim_ratio);
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn virtual_strip_activated(
    trigger: On<Add, FocusedMarker>,
    workspaces: Query<(Entity, &LayoutStrip, Has<ActiveWorkspaceMarker>)>,
    mut commands: Commands,
) {
    let owner_strip = workspaces.into_iter().find_map(|(entity, strip, active)| {
        (strip.contains(trigger.entity) && !active).then_some(entity)
    });
    if let Some(entity) = owner_strip
        && let Ok(mut entity_commands) = commands.get_entity(entity)
    {
        entity_commands.try_insert(ActiveWorkspaceMarker);
    }
}

#[derive(SystemParam)]
struct FocusAdmission<'w, 's> {
    windows: Windows<'w, 's>,
    workspaces: Query<'w, 's, &'static LayoutStrip>,
    apps: Query<'w, 's, &'static Application>,
    manager: Res<'w, WindowManager>,
    topology: ResMut<'w, super::topology::NativeTopology>,
    transactions: ResMut<'w, super::native_space::NativeSpaceTransactions>,
}

fn focus_window_trigger(
    trigger: On<FocusWindow>,
    admission: FocusAdmission,
    mut focus: ResMut<FocusCoordinator>,
    mut commands: Commands,
) {
    let FocusAdmission {
        windows,
        workspaces,
        apps,
        manager,
        mut topology,
        mut transactions,
    } = admission;
    let FocusWindow {
        entity,
        raise,
        kind,
        allow_native_activation,
        native_space,
    } = *trigger.event();
    let Some((window, _, parent)) = windows.get_parent_any(entity) else {
        return;
    };
    let Ok(app) = apps.get(parent) else {
        return;
    };
    let workspace = native_space
        .or_else(|| {
            workspaces
                .iter()
                .find(|strip| strip.contains(entity))
                .map(LayoutStrip::id)
        })
        .or_else(|| topology.observe_visible_window_space(&manager, window.id()));
    let Some(workspace) = workspace else {
        return;
    };
    // Repeated automatic restoration is not new explicit input. In particular,
    // it cannot revive an attempted or terminal activation of this instance.
    //
    // Scoped to the Space being asked for: a settled request in another Space
    // names a different destination, so it does not speak for this one.
    if kind == FocusRequestKind::Automatic
        && let Some(blocker) = focus.requested.filter(|request| {
            request.entity == entity
                && request.incarnation == window.incarnation()
                && request.workspace == workspace
                && request.outcome != ActivationOutcome::Confirmed
        })
    {
        // The caller announced this restoration before it was dropped, so the
        // refusal has to be visible: otherwise the only diagnostic signature
        // for a focus bounce reads "restoring the Space's previous focus" for a
        // restoration that never happened.
        debug!(target: "spool::focus_diagnostics", ?entity, window_id = window.id(),
            incarnation = window.incarnation(), space_id = blocker.workspace,
            outcome = ?blocker.outcome, source = ?blocker.kind,
            "dropped an automatic focus restoration this instance already settled");
        return;
    }
    if kind == FocusRequestKind::Explicit {
        transactions.cancel_pending_follows();
    }
    focus.admit(FocusRequest {
        entity,
        window_id: window.id(),
        pid: app.pid(),
        incarnation: window.incarnation(),
        workspace,
        version: 0,
        kind,
        raise,
        allow_native_activation,
        execution_grant: native_space.map(|_| topology.generation()),
        qualification_generation: None,
        blocker: None,
        blocked_since: None,
        submitted: None,
        probes: 0,
        conflict: None,
        submission_failed: false,
        outcome: ActivationOutcome::Accepted,
    });
    // The same coordinator serves immediate commands and deferred eligibility.
    commands.run_system_cached(reconcile_activation);
}

#[derive(SystemParam)]
pub(crate) struct ActivationEffects<'w, 's> {
    windows: Windows<'w, 's>,
    apps: Query<'w, 's, &'static Application>,
    manager: Res<'w, WindowManager>,
    topology: ResMut<'w, super::topology::NativeTopology>,
    mission_control: Res<'w, super::MissionControlActive>,
    transactions: Res<'w, super::native_space::NativeSpaceTransactions>,
}

pub(crate) fn reconcile_activation(
    mut focus: ResMut<FocusCoordinator>,
    mut effects: ActivationEffects,
    time: Res<Time>,
) {
    let Some(request) = focus.requested.filter(|request| request.pending()) else {
        return;
    };
    let Some((window, _, parent)) = effects.windows.get_parent_any(request.entity) else {
        focus.observe(FocusSignal::Invalidated {
            entity: request.entity,
        });
        return;
    };
    if window.id() != request.window_id || window.incarnation() != request.incarnation {
        focus.observe(FocusSignal::Invalidated {
            entity: request.entity,
        });
        return;
    }
    if request.submitted.is_some() {
        return;
    }
    // One visibility vocabulary across qualification and restoration:
    // `workspace.rs`'s restoration predicate selects through `get_tracked` +
    // `is_visible`, so qualification must answer the same question about the
    // same window. The identity query behind `windows.get` still answers for a
    // minimized, hidden or parked target, which would let qualification and
    // restoration disagree about the same window.
    //
    // A target that is only temporarily out of the visible set is therefore
    // blocked rather than attempted. Nothing here claims that macOS would
    // de-minimize such a target if asked; the point is only that the two paths
    // agree on which windows are eligible.
    let tracked = effects.windows.get_tracked(request.entity);
    let eligible =
        !effects.mission_control.0 && tracked.is_some_and(|(_, _, state)| state.is_visible());
    if !eligible {
        if let Some(current) = &mut focus.requested {
            current.execution_grant = None;
            current.qualification_generation = None;
            if effects.mission_control.0 {
                // Mission Control is a state with an end, and the user owns it:
                // the request waits it out rather than spending its one
                // attempt. Nothing about a clock speaks to when the user closes
                // the overview, and no block here is on a clock anyway.
                current.block("mission_control", time.elapsed());
            } else {
                // A withdrawn target and an untracked one cannot be realized
                // *now*. Both are usually temporary — the window is minimized,
                // hidden, parked, or on a Space that is not being displayed —
                // so the request waits rather than spending its one attempt.
                // The wait ends when the condition does; it never expires on a
                // timer, and it does not cancel a request that was merely
                // deferred.
                let blocker = if tracked.is_some() {
                    // Tracked but not visible: withdrawn, not gone.
                    "window_withdrawn"
                } else {
                    "window_unavailable"
                };
                current.block(blocker, time.elapsed());
            }
        }
        return;
    }
    // Retry qualification on new topology evidence, not once per render frame.
    if request.qualification_generation == Some(effects.topology.generation()) {
        return;
    }
    if !request.allow_native_activation
        && request.execution_grant != Some(effects.topology.generation())
    {
        // Whether a targeted command can be realized is decided by native
        // membership, not by the retained layout, so the answer is asked here.
        // The three answers get three names even though they share one
        // disposition: "the display is showing another Space", "the displayed
        // Space does not list this window" and "the read failed" are three
        // different situations with three different remedies, and one shared
        // `unconfirmed` name told the operator nothing about which one it was.
        let claim = effects.topology.confirm_visible_window_space(
            &effects.manager,
            request.window_id,
            request.workspace,
        );
        if claim != super::topology::SpaceClaim::Confirmed {
            let blocker = match claim {
                super::topology::SpaceClaim::NotVisible => "space_not_displayed",
                super::topology::SpaceClaim::NotMember => "window_not_in_displayed_space",
                _ => "visible_membership_unconfirmed",
            };
            if let Some(current) = &mut focus.requested {
                current.execution_grant = None;
                current.qualification_generation = Some(effects.topology.generation());
                current.block(blocker, time.elapsed());
            }
            return;
        }
    }
    let Ok(app) = effects.apps.get(parent) else {
        // The parent application is gone from tracking. Relaunching or
        // re-adopting it is not something this request controls, so it waits
        // like a withdrawn window rather than spending its one attempt.
        // Clearing the record instead would hand the next targeted command back
        // to the previously confirmed window.
        if let Some(current) = &mut focus.requested {
            current.execution_grant = None;
            current.block("application_unavailable", time.elapsed());
        }
        return;
    };
    // Reserve before the first native effect, including partial failures.
    if let Some(current) = &mut focus.requested {
        current.submitted = Some(time.elapsed());
        current.blocker = None;
        current.blocked_since = None;
        current.outcome = ActivationOutcome::Unconfirmed;
    }
    let psn = app.psn();
    let result = if !request.raise
        && let Some((focused_window, focused_entity)) = effects.windows.focused()
        && let Some((_, _, focused_parent)) = effects.windows.get_parent(focused_entity)
        && let Ok(focused_app) = effects.apps.get(focused_parent)
    {
        window.focus_without_raise(psn, focused_window, focused_app.psn())
    } else {
        window.focus_with_raise(psn)
    };
    if let Err(error) = result {
        warn!(window_id = request.window_id, %error, "activation submission failed; only readback remains");
        if let Some(current) = &mut focus.requested {
            current.submission_failed = true;
        }
    }
}

fn raise_window_trigger(
    trigger: On<RaiseWindow>,
    stacking: stacking::TiledStacking,
    mut state: ResMut<stacking::TiledStackingState>,
) {
    let RaiseWindow { entity, with_strip } = *trigger.event();
    if with_strip {
        stacking.raise_strip(entity, &mut state, true);
    } else {
        stacking.raise_one(entity);
    }
}

pub(super) fn stray_focus_observer(
    trigger: On<Add, Window>,
    focus_events: Populated<(Entity, &StrayFocusEvent)>,
    windows: Windows,
    applications: Query<&Application>,
    mut commands: Commands,
) {
    let entity = trigger.event().entity;
    let Some((window, _, parent)) = windows.get_parent(entity) else {
        return;
    };
    let Ok(app) = applications.get(parent) else {
        return;
    };
    let window_id = window.id();
    let incarnation = window.incarnation();
    let pid = app.pid();

    focus_events
        .iter()
        .filter(|(_, stray_focus)| {
            stray_focus.0.window_id == window_id
                && stray_focus.0.pid.is_none_or(|expected| expected == pid)
                && stray_focus
                    .0
                    .incarnation
                    .is_none_or(|expected| expected == incarnation)
        })
        .for_each(|(timeout_entity, stray_focus)| {
            debug!("Re-queueing lost focus event for window id {window_id}.");
            commands.trigger(SendMessageTrigger(Event::WindowFocused(FocusObservation {
                incarnation: Some(incarnation),
                ..stray_focus.0
            })));
            if let Ok(mut entity_commands) = commands.get_entity(timeout_entity) {
                entity_commands.try_despawn();
            }
        });
}

/// State-only admission: background preference never creates an activation.
pub(crate) fn set_space_preference(
    bevy::prelude::In((workspace, window_id)): bevy::prelude::In<(WorkspaceId, WinID)>,
    workspaces: Query<&LayoutStrip>,
    windows: Query<(
        Entity,
        &Window,
        Has<super::Floating>,
        Option<&super::PreviousTiledStrip>,
    )>,
    manager: Res<WindowManager>,
    mut focus: ResMut<FocusCoordinator>,
) -> crate::errors::Result<()> {
    let strip = workspaces
        .iter()
        .find(|strip| strip.id() == workspace)
        .ok_or_else(|| crate::errors::Error::rejected("space_not_found"))?;
    let mut matches = windows
        .iter()
        .filter(|(_, window, _, _)| window.id() == window_id);
    let (entity, _, floating, previous) = matches
        .next()
        .ok_or_else(|| crate::errors::Error::rejected("window_not_found"))?;
    if matches.next().is_some() {
        return Err(crate::errors::Error::rejected("ambiguous_window_identity"));
    }
    let retained = strip.contains(entity)
        || previous.is_some_and(|previous| previous.workspace_id == workspace);
    if !(retained
        || (floating
            && manager
                .windows_in_workspace(workspace)?
                .contains(&window_id)))
    {
        return Err(crate::errors::Error::rejected("window_not_in_space"));
    }
    let memory = focus.by_workspace.entry(workspace).or_default();
    memory.preference = Some(entity);
    memory.selection = Some(entity);
    memory.declined = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::World;

    #[test]
    fn unresolved_observation_preserves_the_activation_request() {
        let mut world = World::new();
        let target = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.request(target);
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: None,
            })
            .generation()
            .unwrap();
        focus.observe(FocusSignal::Unresolved { generation });
        assert_eq!(focus.snapshot().requested_entity(), Some(target));
    }

    #[test]
    fn newly_tracked_identity_revalidates_previously_untracked_focus() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.observe(FocusSignal::Untracked {
            generation: None,
            pid: Some(836),
            window_id: Some(325),
        });
        assert!(!focus.snapshot().needs_revalidation(836, 325, None));
        assert!(focus.snapshot().needs_revalidation(836, 325, Some(entity)));
    }

    #[test]
    fn record_and_read_per_tier() {
        let mut world = World::new();
        let tiled = world.spawn(()).id();
        let floating = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, tiled, false, true);
        focus.record_navigation(1, floating, true, true);

        assert_eq!(focus.last_tiled(1), Some(tiled));
        assert_eq!(focus.last_floating(1), Some(floating));
    }

    #[test]
    fn record_ignores_minimized_and_hidden() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, entity, false, false);
        focus.record_navigation(1, entity, true, false);

        assert_eq!(focus.last_tiled(1), None);
        assert_eq!(focus.last_floating(1), None);
    }

    #[test]
    fn per_workspace_isolation() {
        let mut world = World::new();
        let a = world.spawn(()).id();
        let b = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, a, false, true);
        focus.record_navigation(2, b, false, true);

        assert_eq!(focus.last_tiled(1), Some(a));
        assert_eq!(focus.last_tiled(2), Some(b));
    }

    #[test]
    fn forget_clears_entity_across_workspaces() {
        let mut world = World::new();
        let target = world.spawn(()).id();
        let other = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, target, false, true);
        focus.record_navigation(2, target, true, true);
        focus.record_navigation(2, other, false, true);

        focus.forget(target);

        assert_eq!(focus.last_tiled(1), None);
        assert_eq!(focus.last_floating(2), None);
        assert_eq!(focus.last_tiled(2), Some(other));
    }

    #[test]
    fn forget_workspace_drops_entry() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, entity, false, true);
        focus.forget_workspace(1);

        assert_eq!(focus.last_tiled(1), None);
    }

    #[test]
    fn invalidating_requested_target_preserves_confirmed_focus() {
        let mut world = World::new();
        let confirmed = world.spawn(()).id();
        let requested = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: Some(10),
            })
            .generation()
            .unwrap();
        focus.observe(FocusSignal::Tracked {
            generation,
            entity: confirmed,
            window_id: 10,
        });
        focus.request(requested);

        focus.observe(FocusSignal::Invalidated { entity: requested });

        assert_eq!(focus.snapshot().confirmed_entity(), Some(confirmed));
        assert_eq!(focus.snapshot().requested_entity(), None);
    }

    #[test]
    fn resolving_a_new_focus_preserves_the_confirmed_window_until_observed() {
        let mut world = World::new();
        let confirmed = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: Some(100),
                candidate: Some(10),
            })
            .generation()
            .unwrap();
        focus.observe(FocusSignal::Tracked {
            generation,
            entity: confirmed,
            window_id: 10,
        });

        focus.observe(FocusSignal::Resolve {
            pid: Some(100),
            candidate: Some(11),
        });

        assert_eq!(
            focus.snapshot().confirmed_entity(),
            Some(confirmed),
            "an in-flight AX query is not evidence that the old confirmed focus disappeared"
        );
        assert_eq!(focus.snapshot().confirmed_window_id(), Some(10));
    }

    #[test]
    fn invalidating_confirmed_focus_preserves_another_request() {
        let mut world = World::new();
        let confirmed = world.spawn(()).id();
        let requested = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: Some(10),
            })
            .generation()
            .unwrap();
        focus.observe(FocusSignal::Tracked {
            generation,
            entity: confirmed,
            window_id: 10,
        });
        focus.request(requested);

        focus.observe(FocusSignal::Invalidated { entity: confirmed });

        assert_eq!(focus.snapshot().confirmed_entity(), None);
        assert_eq!(focus.snapshot().requested_entity(), Some(requested));
    }

    #[test]
    fn withdrawing_keeps_a_confirmed_activation_restorable() {
        let mut world = World::new();
        let window = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: Some(10),
            })
            .generation()
            .unwrap();
        focus.observe(FocusSignal::Tracked {
            generation,
            entity: window,
            window_id: 10,
        });
        focus.request(window);
        focus.requested.as_mut().unwrap().outcome = ActivationOutcome::Confirmed;

        focus.observe(FocusSignal::Withdrawn { entity: window });

        let request = focus.requested.expect("the activation record survives");
        assert_eq!(
            request.outcome,
            ActivationOutcome::Confirmed,
            "a minimize is not the loss of the identity, so it must not overwrite a settled outcome"
        );
        assert_eq!(focus.snapshot().confirmed_entity(), None);
    }

    #[test]
    fn a_declined_target_is_not_restored_but_still_names_the_preference() {
        let mut world = World::new();
        let declined = world.spawn(()).id();
        let next = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.record_navigation(1, declined, false, true);
        focus.record_navigation(1, next, false, true);
        focus.request(declined);
        focus.by_workspace.get_mut(&1).unwrap().declined = Some((declined, 1));

        assert_eq!(focus.preference_entity(1), Some(declined));
        assert_eq!(
            focus.space_selection(1),
            Some(declined),
            "a decline must not touch presentation or navigation"
        );
        assert_eq!(
            focus.restoration_entity(1, |_| true),
            Some(next),
            "restoration falls to the newest eligible history instead of giving up"
        );
        assert_eq!(
            focus.restoration_entity(1, |entity| entity == declined),
            None,
            "the vetoed target is ineligible even as the only candidate"
        );
    }

    #[test]
    fn a_new_explicit_request_lifts_the_decline() {
        let mut world = World::new();
        let target = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.record_navigation(1, target, false, true);
        focus.by_workspace.get_mut(&1).unwrap().declined = Some((target, 1));
        assert_eq!(focus.restoration_entity(1, |_| true), None);

        focus.request(target);

        assert_eq!(
            focus.restoration_entity(1, |_| true),
            Some(target),
            "a new explicit request re-earns restoration eligibility"
        );
    }

    #[test]
    fn a_block_stamp_reports_the_wait_it_is_in_not_the_latest_frame() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.request(entity);

        // Qualification re-runs every frame; the stamp must report when the
        // wait began, not the most recent re-block.
        focus
            .requested
            .as_mut()
            .unwrap()
            .block("window_withdrawn", Duration::ZERO);
        focus
            .requested
            .as_mut()
            .unwrap()
            .block("window_withdrawn", Duration::from_secs(4));
        assert_eq!(
            focus.requested.unwrap().blocked_since(),
            Some(Duration::ZERO),
            "re-entering the same wait must not restamp it to the current frame"
        );

        // A different blocker is a different wait, so its stamp starts now.
        focus
            .requested
            .as_mut()
            .unwrap()
            .block("mission_control", Duration::from_secs(9));
        let request = focus.requested.unwrap();
        assert_eq!(request.blocked_since(), Some(Duration::from_secs(9)));
        assert_eq!(request.blocker, Some("mission_control"));
    }

    #[test]
    fn requested_entity_reports_only_in_flight_requests() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        for (outcome, in_flight) in [
            (ActivationOutcome::Accepted, true),
            (ActivationOutcome::Blocked, true),
            (ActivationOutcome::Unconfirmed, true),
            (ActivationOutcome::Exhausted, false),
            (ActivationOutcome::Confirmed, false),
            (ActivationOutcome::Yielded, false),
            (ActivationOutcome::Invalidated, false),
        ] {
            let mut focus = FocusCoordinator::default();
            focus.request(entity);
            focus.requested.as_mut().unwrap().outcome = outcome;
            assert_eq!(
                focus.snapshot().requested_entity(),
                in_flight.then_some(entity),
                "{outcome:?} is a terminal diagnostic record, not an awaited focus"
            );
        }
    }
}
