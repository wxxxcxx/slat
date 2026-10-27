use bevy::app::{App, Plugin, PostUpdate};
use bevy::ecs::change_detection::{DetectChanges as _, DetectChangesMut as _};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::lifecycle::{Add, Remove};
use bevy::ecs::observer::On;
use bevy::ecs::query::{Added, Has, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, Local, Populated, Query, Res, ResMut, Single, SystemParam};
use bevy::prelude::Event as BevyEvent;
use bevy::prelude::Time;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use tracing::{Level, debug, instrument, trace, warn};

use super::FocusedMarker;
use crate::config::Config;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{ActiveDisplay, GlobalState, LayoutParticipants, WindowCtx, Windows};
use crate::ecs::tabs_runtime::{
    TabsFocusRequest, TabsOwned, TabsPresentationState, TabsRaisePermit, TabsRaiseState,
    TabsSelectionState,
};
use crate::ecs::workspace::PendingSpaceDestruction;
use crate::ecs::{
    ActiveWorkspaceMarker, RaiseWindow, Scrolling, SendMessageTrigger, StrayFocusEvent, StripOffset,
};
use crate::events::{Event, FocusObservation};
use crate::manager::{Application, Display, Window, WindowManager};
use crate::platform::{Pid, ProcessSerialNumber, WinID, WindowIncarnation, WorkspaceId};

pub(crate) mod activation;
mod stacking;

#[derive(Default)]
struct FocusOrder(Vec<Entity>);

impl FocusOrder {
    fn record(&mut self, entity: Entity) {
        self.0.retain(|candidate| *candidate != entity);
        self.0.push(entity);
    }

    fn newest_matching(&self, mut eligible: impl FnMut(Entity) -> bool) -> Option<Entity> {
        self.0
            .iter()
            .rev()
            .copied()
            .find(|entity| eligible(*entity))
    }

    /// The most recently recorded focus, unfiltered.
    fn newest(&self) -> Option<Entity> {
        self.0.last().copied()
    }

    fn forget(&mut self, entity: Entity) {
        self.0.retain(|candidate| *candidate != entity);
    }
}

#[derive(Default)]
struct TierMemory {
    /// One chronological history of visible focus changes for the Space.
    ///
    /// It deliberately carries no tiled/floating classification: a window can
    /// be toggled between layers after it was focused, so each reader applies
    /// the predicate it actually means instead of the layer it had at focus
    /// time.
    any: FocusOrder,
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
    pub tabs_focus: Option<TabsFocusPath>,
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
pub(super) enum TabsFocusPath {
    OwnedWithoutPermit,
    Raise(TabsRaisePermit),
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

    pub(super) fn requested_outcome(self) -> Option<ActivationOutcome> {
        self.requested.map(|request| request.outcome)
    }

    pub(crate) fn requested_submission_failed(self) -> bool {
        self.requested
            .is_some_and(|request| request.submission_failed)
    }

    #[cfg(test)]
    pub(crate) fn requested_blocker(self) -> Option<&'static str> {
        self.requested.and_then(|request| request.blocker)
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
    pub(super) fn request(&mut self, entity: Entity) -> u64 {
        self.admit(FocusRequest {
            entity,
            window_id: 0,
            pid: 0,
            incarnation: 0,
            workspace: 1,
            version: 0,
            kind: FocusRequestKind::Explicit,
            raise: true,
            tabs_focus: None,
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
        visible: bool,
    ) {
        if !visible {
            return;
        }
        self.by_workspace
            .entry(workspace)
            .or_default()
            .any
            .record(entity);
    }

    /// Newest focus recorded for `workspace` that satisfies `eligible`.
    ///
    /// This is the only read path into the Space's focus history. The history
    /// stores no tiled/floating classification, so a caller that wants the
    /// newest window *currently* in a layer supplies that predicate here.
    pub(crate) fn last_matching(
        &self,
        workspace: WorkspaceId,
        eligible: impl FnMut(Entity) -> bool,
    ) -> Option<Entity> {
        self.by_workspace
            .get(&workspace)?
            .any
            .newest_matching(eligible)
    }

    /// The window this Space focused immediately before `arriving` arrived.
    ///
    /// `current` is the caller's answer to "which window holds focus right now":
    /// the confirmed focus, a pending request, or the projected focus marker.
    /// When that answer names another window, it *is* the window the arriving one
    /// displaced. When it names `arriving` itself, the platform focused the
    /// arriving window before Spool placed it, so the current answer cannot
    /// anchor the placement.
    ///
    /// Focus history resolves that case without guessing. A tiled window is
    /// recorded only once it is in a strip, so a window that is still arriving
    /// has no entry of its own and the newest entry is the window it displaced.
    /// When `arriving` *is* the newest entry it was already the focused window
    /// before it re-entered the strip — a floating window being retiled, a window
    /// restored to the layout — and nothing was displaced to anchor on.
    ///
    /// This reports a window, not a column. Whether that window is a usable anchor
    /// (still in this Space's strip, tiled, not the arriving window itself) is the
    /// caller's question, because only the caller holds the strip.
    pub(crate) fn insertion_anchor(
        &self,
        workspace: WorkspaceId,
        arriving: Entity,
        current: Option<Entity>,
    ) -> Option<Entity> {
        match current {
            Some(candidate) if candidate != arriving => Some(candidate),
            Some(_) => {
                let newest = self.by_workspace.get(&workspace)?.any.newest()?;
                (newest != arriving).then_some(newest)
            }
            None => None,
        }
    }

    /// The newest eligible window in the Space's history.
    ///
    /// This is what a Space-activation restore falls back to. There is no
    /// separate authored preference and no yield veto: restoring re-focuses
    /// whatever the Space last focused that is still eligible.
    pub(crate) fn restoration_entity(
        &self,
        workspace: WorkspaceId,
        eligible: impl FnMut(Entity) -> bool,
    ) -> Option<Entity> {
        self.last_matching(workspace, eligible)
    }

    pub(super) fn forget(&mut self, entity: Entity) {
        for memory in self.by_workspace.values_mut() {
            memory.any.forget(entity);
        }
    }

    pub(super) fn forget_workspace(&mut self, workspace: WorkspaceId) {
        self.by_workspace.remove(&workspace);
    }
}

/// A Space that has just become the active one and is still settling the focus
/// it came back with
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
///
/// The focus a Space arrives with is state, not a reveal request: the user chose
/// the *Space*, not a window, so the strip keeps the offset it was left at
/// instead of scrolling to wherever that Space happens to return focused. The
/// marker is written when `ActiveWorkspaceMarker` moves, and it ends in one of
/// three ways:
///
/// * a reveal intent with no window of its own — a keyboard change or a command
///   — asks for one (`EnsureVisibleMarker`), which is the user choosing a
///   window in that Space;
/// * the window such an intent *did* name is confirmed, in which case that
///   intent owns the target (`target`);
/// * the Space stops being the active one, so the arrival is over either way.
///
/// An ordinary focus change after that reveals as it always did.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ArrivalFocusSettling {
    /// The window the explicit intent that arriving Space was clicked for named,
    /// if any. Its own confirmation ends the arrival; every other confirmation
    /// before it is the Space settling.
    target: Option<Entity>,
}

impl ArrivalFocusSettling {
    /// The arrival state an arriving Space is given together with the active
    /// marker, carrying the window a parked click named, if there was one.
    pub(crate) const fn new(target: Option<Entity>) -> Self {
        Self { target }
    }
}

/// The reveal intent a click recorded for a window in a Space that is not the
/// active one yet ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
///
/// Clicking a window is the clearest reveal intent there is — the user pointed
/// at the column — but the effect belongs to the Space that owns the window, and
/// writing it before that Space is on screen is the defect this ADR removes.
/// The intent is parked on the window's strip and handed to the one shortfall
/// reveal the click already owns (`EnsureVisibleMarker`, ADR 0034) on the first
/// frame that strip is the active one. The newest click wins.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PendingReveal(pub(crate) Entity);

pub struct FocusEventsPlugin;

impl Plugin for FocusEventsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FocusCoordinator>();
        app.init_resource::<stacking::TiledStackingState>();
        app.init_resource::<TabsRaiseState>();
        app.init_resource::<TabsSelectionState>();
        app.init_resource::<crate::ecs::tabs_runtime::TabsPresentationState>();
        app.add_systems(
            PostUpdate,
            (
                reconcile_activation,
                activation::verify_activation,
                project_confirmed_focus,
                crate::ecs::tabs_runtime::maintain_tabs_raise_permit.after(project_confirmed_focus),
                enforce_focus_singleton,
                autocenter_window_on_focus.after(super::systems::animate_resize_entities),
                consume_pending_reveal,
                mouse_follows_focus.after(super::systems::animate_resize_entities),
                stacking::reconcile_tiled_stacking.after(super::systems::commit_window_frame),
            )
                .chain(),
        );
        app.add_observer(clear_arrival_focus_settling);
        app.add_observer(end_arrival_focus_settling);
        app.add_observer(maintain_focus_singleton)
            .add_observer(stray_focus_observer)
            .add_observer(focus_window_trigger)
            .add_observer(raise_window_trigger);
    }
}

#[derive(BevyEvent)]
pub(crate) struct FocusWindow {
    pub entity: Entity,
    pub raise: bool,
    pub kind: FocusRequestKind,
    pub allow_native_activation: bool,
    pub native_space: Option<WorkspaceId>,
    pub tabs_raise: Option<TabsRaisePermit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusRequestKind {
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

pub(crate) fn project_confirmed_focus(
    coordinator: Res<FocusCoordinator>,
    windows: Query<(Entity, Has<FocusedMarker>), With<Window>>,
    mut strips: Query<&mut LayoutStrip, Without<PendingSpaceDestruction>>,
    mut commands: Commands,
    mut last_synced: Local<Option<Entity>>,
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

    // The marker and the group's selection memory share one writer and one
    // frame, but the memory records the *confirmed* selection, so it is only
    // rewritten when that target changes. A coordinator change that leaves
    // `confirmed_entity` untouched — an unconfirmed focus request in flight —
    // must not move `tabs[0]` or bump `structure_revision`, or it would
    // invalidate the Lua/geometry consumers watching the revision for a
    // selection that did not actually change. `last_synced` carries that
    // previous target across frames (a fresh system, as in a one-shot test run,
    // starts from `None` and syncs once).
    if *last_synced != target {
        *last_synced = target;
        if let Some(entity) = target {
            for mut strip in &mut strips {
                if strip.contains(entity)
                    && strip
                        .bypass_change_detection()
                        .sync_selection_memory(Some(entity))
                {
                    strip.set_changed();
                }
            }
        }
    }
}

/// Executes the singleton that `Windows::focused()` relies on.
///
/// `focused()` reads with `single()`, so two holders make it return `None` and
/// every reader would report "no focus" with nothing on screen to explain it.
/// `project_confirmed_focus` is the only writer and already keeps at most one;
/// this runs every frame (the projection itself only runs when the coordinator
/// changed) so a stray second holder is removed and named rather than hidden.
fn enforce_focus_singleton(
    marked: Query<Entity, With<FocusedMarker>>,
    coordinator: Res<FocusCoordinator>,
    mut commands: Commands,
) {
    let holders = marked.iter().collect::<Vec<Entity>>();
    if holders.len() <= 1 {
        return;
    }
    let confirmed = coordinator.snapshot().confirmed_entity();
    // Keep the coordinator's holder whenever it is one of them; fall back to the
    // first so the marker set never empties on a transient mismatch.
    let keep = confirmed
        .filter(|entity| holders.contains(entity))
        .unwrap_or(holders[0]);
    warn!(
        ?confirmed,
        holders = holders.len(),
        "more than one FocusedMarker; keeping the confirmed focus and removing the rest"
    );
    for entity in holders {
        if entity == keep {
            continue;
        }
        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<FocusedMarker>();
        }
    }
}

/// Any observed focus change brings the focused window to place under the
/// configured mode — a click, a keyboard change, a macOS notification, and
/// Spool's own restorations alike. The mode decides even when the window is
/// already fully visible (`center`/`left`/`right` reposition; `visible` leaves
/// it), which is why a manual scroll away from a window is undone when it is
/// next focused.
///
/// The reveal is a native effect, so only the Space the user is looking at
/// answers it: the active display's active strip. A confirmed focus elsewhere
/// still changes state and writes no offset; see
/// [ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md).
#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn autocenter_window_on_focus(
    focused: Single<Entity, Added<FocusedMarker>>,
    global_state: GlobalState,
    active_display: ActiveDisplay,
    strips: Query<(
        Entity,
        &LayoutStrip,
        &StripOffset,
        Option<&ArrivalFocusSettling>,
    )>,
    participants: LayoutParticipants,
    mut ctx: WindowCtx,
) {
    let entity = *focused;

    if global_state.skip_reshuffle() || global_state.initializing() {
        return;
    }
    // A reveal is a native effect, so only the Space the user is looking at may
    // receive one: the active display's active strip. A focus change on a hidden
    // Space still lands in state — the coordinator confirms it, the marker and
    // the selection memory move — it just does not scroll a strip nobody can
    // see. Scrolling there first is what made a Space return twitch: the hidden
    // Space's reveal moved the strip to its own target, and the visible Space's
    // final focus then moved it again.
    //
    // The strip is matched by entity, not by `contains(entity)` over every
    // strip: searching all Spaces for the one holding the window is exactly how
    // a hidden Space answered a focus change it should not have answered.
    let strip_entity = active_display.active_strip_entity();
    let Ok((_, strip, strip_offset, arriving)) = strips.get(strip_entity) else {
        return;
    };
    if !strip.contains(entity) {
        trace!(
            ?entity,
            space_id = ?strip.id(),
            "autocenter skipped: the focused window is not on the active strip"
        );
        return;
    }
    // The confirmation that settles a Space arrival is state, not a reveal
    // request: the user chose the Space, not a window, so the strip keeps the
    // offset it was left at — however many focus confirmations macOS sends for
    // that arrival, and in whatever order. The arrival ends when an intent names
    // a window (`target`), or on the marker's own removal (see
    // `ArrivalFocusSettling`).
    if let Some(settling) = arriving {
        // The window a click named ends the arrival: from here on this Space's
        // ordinary focus changes reveal again. The click's own reveal owns the
        // target, so this confirmation still writes nothing.
        if settling.target == Some(entity)
            && let Ok(mut entity_commands) = ctx.commands.get_entity(strip_entity)
        {
            entity_commands.try_remove::<ArrivalFocusSettling>();
        }
        trace!(
            ?entity,
            space_id = ?strip.id(),
            "autocenter skipped: the Space is still settling the focus it arrived with"
        );
        return;
    }
    if strip.tabbed(entity) {
        return;
    }
    if !ctx
        .windows
        .get_tracked(entity)
        .is_some_and(|(_, _, state)| state.is_tiled() && state.is_visible())
    {
        return;
    }
    // A cross-Space follow owns this Space until its target confirms: scrolling
    // for the arrival flicker of an intermediate focus would move the strip a
    // first time, and the target's own scroll a second time. The prescroll at
    // submit already placed the strip, so skipping here only drops a redundant
    // move; the target's focus event still scrolls (as a no-op) when it lands.
    if ctx.follows.has_pending_follow_for(strip.id()) {
        trace!(?entity, space_id = ?strip.id(), "autocenter deferred to pending follow");
        return;
    }
    let viewport = active_display.viewport(&ctx.config);
    crate::ecs::scroll::scroll_into_view(
        super::scroll::ScrollTarget {
            entity: strip_entity,
            strip,
            mode: ctx.config.position_mode(),
            viewport,
            current: strip_offset.0,
        },
        entity,
        strip_offset.0.y,
        &ctx.windows,
        &participants,
        &mut ctx.commands,
    );
}

/// A Space that stopped being the active one has finished arriving, so its
/// marker goes with the handle
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn clear_arrival_focus_settling(
    trigger: On<Remove, ActiveWorkspaceMarker>,
    mut commands: Commands,
) {
    if let Ok(mut entity_commands) = commands.get_entity(trigger.entity) {
        entity_commands.try_remove::<ArrivalFocusSettling>();
    }
}

/// Ends a Space's arrival state on an explicit reveal intent that names no
/// window of its own.
///
/// `EnsureVisibleMarker` is the one marker a click, a keyboard change and a
/// command all ask for ([ADR 0034](../../docs/adr/0034-click-intent-owns-reveal.md)),
/// so it is the state that says "the user asked to see this window in this
/// Space". A click that crossed Spaces already said so before the Space arrived
/// — its marker is parked and then handed over — and that case ends on the
/// window it named instead, so the arrival's own focus cannot reveal first.
#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
fn end_arrival_focus_settling(
    trigger: On<Add, crate::ecs::EnsureVisibleMarker>,
    strips: Query<(Entity, &LayoutStrip, &ArrivalFocusSettling)>,
    mut commands: Commands,
) {
    for (strip_entity, strip, settling) in &strips {
        if settling.target.is_some() || !strip.contains(trigger.entity) {
            continue;
        }
        if let Ok(mut entity_commands) = commands.get_entity(strip_entity) {
            entity_commands.try_remove::<ArrivalFocusSettling>();
        }
        trace!(
            ?strip_entity,
            space_id = ?strip.id(),
            "an explicit reveal intent ends the Space arrival"
        );
    }
}

/// Hands a parked click intent to the one shortfall reveal a click owns, on the
/// first frame its Space is the active one
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
///
/// The intent is not evaluated here: the reveal is [ADR 0034](../../docs/adr/0034-click-intent-owns-reveal.md)'s
/// shortfall move, so a fully visible column still moves nothing and the
/// position mode keeps its anchor.
fn consume_pending_reveal(
    pending: Query<(Entity, &PendingReveal, Has<ActiveWorkspaceMarker>)>,
    mut commands: Commands,
) {
    for (strip_entity, reveal, active) in &pending {
        if !active {
            continue;
        }
        if let Ok(mut entity_commands) = commands.get_entity(reveal.0) {
            entity_commands.try_insert(crate::ecs::EnsureVisibleMarker);
        }
        if let Ok(mut entity_commands) = commands.get_entity(strip_entity) {
            entity_commands.try_remove::<PendingReveal>();
        }
        trace!(
            ?reveal,
            space_id = ?strip_entity,
            "the parked click intent became revealable"
        );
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
        && let Some(frame) = windows.target_frame(entity)
        && let Some(display_bounds) = workspaces
            .into_iter()
            .find_map(|(strip, child, _, _)| strip.contains(entity).then_some(child))
            .and_then(|child| displays.get(child.parent()).ok())
            .map(Display::screen_area)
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

#[derive(SystemParam)]
struct FocusAdmission<'w, 's> {
    windows: Windows<'w, 's>,
    workspaces: Query<'w, 's, (Entity, &'static LayoutStrip)>,
    apps: Query<'w, 's, &'static Application>,
    manager: Res<'w, WindowManager>,
    topology: ResMut<'w, super::topology::NativeTopology>,
    transactions: ResMut<'w, super::native_space::NativeSpaceTransactions>,
    tabs_owned: Query<'w, 's, &'static TabsOwned>,
    tabs_presentation: Res<'w, TabsPresentationState>,
    tabs_raise: ResMut<'w, TabsRaiseState>,
    tabs_selection: ResMut<'w, TabsSelectionState>,
}

#[allow(
    clippy::too_many_lines,
    reason = "one admission path keeps Tabs authorization, workspace resolution, and focus replacement visibly ordered"
)]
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
        tabs_owned,
        tabs_presentation,
        mut tabs_raise,
        mut tabs_selection,
    } = admission;
    let FocusWindow {
        entity,
        raise: requested_raise,
        kind,
        allow_native_activation,
        native_space,
        tabs_raise: requested_tabs_raise,
    } = *trigger.event();
    let Some((window, _, parent)) = windows.get_parent_any(entity) else {
        return;
    };
    let Ok(app) = apps.get(parent) else {
        return;
    };
    // A Tabs window may only raise through the one-shot permit issued to the
    // activation request. Ordinary focus may still use the safe focus-only
    // path, but it must never fall through to `focus_with_raise`.
    let current_owned = tabs_owned.get(entity).ok().copied();
    if kind == FocusRequestKind::Explicit
        && requested_raise
        && requested_tabs_raise.is_none()
        && let Some(owned) = current_owned
    {
        // Explicit focus is a new Tabs selection intent. Commit it before
        // requesting the grant so the permit binds to the selection revision
        // and presentation generation produced by the next projection.
        let changed =
            tabs_selection
                .bypass_change_detection()
                .set(owned.strip, owned.column, owned.item);
        if changed {
            tabs_selection.set_changed();
        }
        tabs_raise.queue(TabsFocusRequest {
            target: entity,
            owned,
            incarnation: window.incarnation(),
            selection_revision: tabs_selection.revision(),
        });
        return;
    }
    let tabs_raise_authorized = requested_tabs_raise.is_some_and(|permit| {
        requested_raise
            && current_owned == Some(permit.owned)
            && permit.incarnation == window.incarnation()
            && permit.selection_revision == tabs_selection.revision()
            && permit.owned.presentation_generation == tabs_presentation.generation()
            && tabs_raise.register(permit)
    });
    if requested_tabs_raise.is_some() && !tabs_raise_authorized {
        // A stale or replayed token must not create a replacement request. The
        // passive activation record remains untouched.
        return;
    }
    let tabs_owned_request = current_owned.is_some();
    let raise = if tabs_owned_request {
        tabs_raise_authorized
    } else {
        requested_raise
    };
    let blocked_no_raise_path = tabs_owned_request && !tabs_raise_authorized && requested_raise;
    let containing_strip = workspaces.iter().find(|(_, strip)| strip.contains(entity));
    let workspace = native_space
        .or_else(|| containing_strip.map(|(_, strip)| strip.id()))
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
        // Explicit focus is a new user/programmatic intent, not an extension of
        // the manual vertical gesture. Release the target strip's ownership
        // before the resulting FocusedMarker can run reveal. Automatic focus
        // (including scroll inheritance) deliberately leaves it untouched.
        if let Some((strip_entity, _)) = containing_strip
            && let Ok(mut strip) = commands.get_entity(strip_entity)
        {
            strip.try_remove::<super::ColumnScrolling>();
        }
    }
    focus.admit(FocusRequest {
        entity,
        window_id: window.id(),
        pid: app.pid(),
        incarnation: window.incarnation(),
        workspace,
        version: 0,
        kind,
        tabs_focus: tabs_owned_request.then_some(match requested_tabs_raise {
            Some(permit) => TabsFocusPath::Raise(permit),
            None => TabsFocusPath::OwnedWithoutPermit,
        }),
        raise,
        allow_native_activation,
        execution_grant: native_space.map(|_| topology.generation()),
        qualification_generation: None,
        blocker: blocked_no_raise_path.then_some("no_raise_safe_focus_path"),
        blocked_since: None,
        submitted: None,
        probes: 0,
        conflict: None,
        submission_failed: false,
        outcome: if blocked_no_raise_path {
            ActivationOutcome::Blocked
        } else {
            ActivationOutcome::Accepted
        },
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
    tabs_owned: Query<'w, 's, &'static TabsOwned>,
    tabs_selection: Res<'w, TabsSelectionState>,
    tabs_presentation: Res<'w, TabsPresentationState>,
    tabs_raise: ResMut<'w, TabsRaiseState>,
}

fn safe_focus_only_context<'a>(
    effects: &'a ActivationEffects<'_, '_>,
) -> Option<(&'a Window, ProcessSerialNumber)> {
    effects
        .windows
        .focused()
        .and_then(|(focused_window, focused_entity)| {
            let (_, _, focused_parent) = effects.windows.get_parent(focused_entity)?;
            let focused_app = effects.apps.get(focused_parent).ok()?;
            Some((focused_window, focused_app.psn()))
        })
}

fn prepare_tabs_submission(
    request: FocusRequest,
    current_tabs_owned: Option<TabsOwned>,
    window_incarnation: WindowIncarnation,
    tabs: (
        &TabsSelectionState,
        &TabsPresentationState,
        &mut TabsRaiseState,
    ),
    focus: &mut FocusCoordinator,
    safe_focus_context: bool,
    now: Duration,
) -> bool {
    let (tabs_selection, tabs_presentation, tabs_raise) = tabs;
    if let Some(TabsFocusPath::Raise(permit)) = request.tabs_focus {
        let valid = current_tabs_owned == Some(permit.owned)
            && permit.incarnation == window_incarnation
            && permit.selection_revision == tabs_selection.revision()
            && permit.owned.presentation_generation == tabs_presentation.generation()
            && tabs_raise.can_submit(permit);
        if !valid || !tabs_raise.consume_for_submission(permit) {
            tabs_raise.clear();
            if let Some(current) = &mut focus.requested {
                current.execution_grant = None;
                current.block("tabs_raise_stale", now);
            }
            return false;
        }
    }

    let tabs_owned_target = current_tabs_owned.is_some() || request.tabs_focus.is_some();
    if tabs_owned_target
        && request
            .tabs_focus
            .is_none_or(|path| matches!(path, TabsFocusPath::OwnedWithoutPermit))
        && (request.raise || !safe_focus_context)
    {
        if let Some(current) = &mut focus.requested {
            current.execution_grant = None;
            current.block("no_raise_safe_focus_path", now);
        }
        return false;
    }
    true
}

/// Test-only barrier between request admission and the first native write.
///
/// Production does not insert this resource. Queue-focused regressions use it
/// to mutate the permit's prerequisites while the real activation request is
/// waiting, then resume the same submission path instead of fabricating an
/// event or writing native state directly.
#[cfg(test)]
#[derive(Debug, Default, Resource)]
pub(crate) struct FocusSubmissionGate {
    pub(crate) hold: bool,
    pub(crate) held: bool,
}

/// Failed focus activations, per window.
///
/// An activation that fails to submit keeps its readback, and the coordinator
/// retries within the request's own budget, so the record is not per attempt —
/// but a window whose activation keeps failing across *requests* is the case a
/// reader most needs, and the one where a line per request helps least. The
/// count says how long that has been going on.
#[derive(Default, Resource)]
pub(crate) struct ActivationSubmissionFailures(HashMap<WinID, u32>);

impl ActivationSubmissionFailures {
    fn fail(&mut self, window_id: WinID) -> u32 {
        let streak = self.0.entry(window_id).or_insert(0);
        *streak = streak.saturating_add(1);
        *streak
    }

    fn recover(&mut self, window_id: WinID) {
        self.0.remove(&window_id);
    }
}

/// Announces a failed activation submission, first of a streak and then every
/// tenth.
fn announce_activation_failure(
    run_id: &str,
    window_id: WinID,
    attempt: u32,
    error: &crate::errors::Error,
) {
    if attempt != 1 && !attempt.is_multiple_of(10) {
        return;
    }
    warn!(
        %error,
        run_id,
        window_id,
        attempt,
        "activation submission failed; only readback remains"
    );
}

#[allow(
    clippy::too_many_lines,
    reason = "qualification, native membership, Tabs authorization, and submission failures form one activation state transition"
)]
pub(crate) fn reconcile_activation(
    mut focus: ResMut<FocusCoordinator>,
    mut effects: ActivationEffects,
    lifecycle: Option<Res<crate::lifecycle::Lifecycle>>,
    mut activation_failures: ResMut<ActivationSubmissionFailures>,
    time: Res<Time>,
    #[cfg(test)] mut submission_gate: Option<ResMut<FocusSubmissionGate>>,
) {
    let Some(request) = focus.requested.filter(|request| request.pending()) else {
        return;
    };
    // The lifecycle is inserted once the app is built; a request during startup
    // has none, and the record says so rather than borrowing an empty id.
    let run_id = lifecycle
        .as_ref()
        .map_or("unattributed", |lifecycle| lifecycle.run_id().as_str());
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
    #[cfg(test)]
    if let Some(gate) = submission_gate.as_deref_mut()
        && gate.hold
    {
        gate.held = true;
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
    let current_tabs_owned = effects.tabs_owned.get(request.entity).ok().copied();
    let safe_focus_context_available =
        !request.raise && safe_focus_only_context(&effects).is_some();
    if !prepare_tabs_submission(
        request,
        current_tabs_owned,
        window.incarnation(),
        (
            &effects.tabs_selection,
            &effects.tabs_presentation,
            &mut effects.tabs_raise,
        ),
        &mut focus,
        safe_focus_context_available,
        time.elapsed(),
    ) {
        return;
    }
    let focused_context = if request.raise {
        None
    } else {
        safe_focus_only_context(&effects)
    };
    // Reserve before the first native effect, including partial failures.
    if let Some(current) = &mut focus.requested {
        current.submitted = Some(time.elapsed());
        current.blocker = None;
        current.blocked_since = None;
        current.outcome = ActivationOutcome::Unconfirmed;
    }
    let psn = app.psn();
    let result = if let Some((focused_window, focused_psn)) = focused_context {
        window.focus_without_raise(psn, focused_window, focused_psn)
    } else {
        window.focus_with_raise(psn)
    };
    match result {
        Ok(()) => activation_failures.recover(request.window_id),
        Err(error) => {
            let attempt = activation_failures.fail(request.window_id);
            announce_activation_failure(run_id, request.window_id, attempt, &error);
            if let Some(current) = &mut focus.requested {
                current.submission_failed = true;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::World;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    /// One captured record: its stable name, then its fields.
    type Record = (String, BTreeMap<String, String>);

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
    fn history_keeps_one_sequence_and_filters_at_read() {
        let mut world = World::new();
        let first = world.spawn(()).id();
        let second = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, first, true);
        focus.record_navigation(1, second, true);

        // One sequence ordered by focus time; each reader supplies its own
        // predicate, so the older entry stays reachable even though it is not
        // the newest.
        assert_eq!(focus.last_matching(1, |_| true), Some(second));
        assert_eq!(
            focus.last_matching(1, |entity| entity == first),
            Some(first)
        );
        assert_eq!(focus.last_matching(1, |_| false), None);
    }

    #[test]
    fn record_ignores_minimized_and_hidden() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, entity, false);

        assert_eq!(focus.last_matching(1, |_| true), None);
    }

    #[test]
    fn per_workspace_isolation() {
        let mut world = World::new();
        let a = world.spawn(()).id();
        let b = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, a, true);
        focus.record_navigation(2, b, true);

        assert_eq!(focus.last_matching(1, |_| true), Some(a));
        assert_eq!(focus.last_matching(2, |_| true), Some(b));
    }

    /// The arrival is not its own anchor: when the coordinator already reports the
    /// arriving window as the focus, the Space's history names the window it
    /// displaced.
    #[test]
    fn an_arriving_window_anchors_on_the_focus_it_displaced() {
        let mut world = World::new();
        let previous = world.spawn(()).id();
        let arriving = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        // A tiled window is recorded only once it is in a strip, so the arriving
        // window has no entry of its own yet.
        focus.record_navigation(2, previous, true);

        assert_eq!(
            focus.insertion_anchor(2, arriving, Some(arriving)),
            Some(previous),
            "the window macOS focused for the arrival is not its own anchor"
        );
        assert_eq!(
            focus.insertion_anchor(2, arriving, Some(previous)),
            Some(previous),
            "a focus that has not moved yet is the anchor directly"
        );
    }

    /// A window that was already the focus before it re-enters the strip displaced
    /// nothing, so it has no anchor and appends.
    #[test]
    fn a_window_that_was_already_focused_has_no_anchor() {
        let mut world = World::new();
        let older = world.spawn(()).id();
        let reentering = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();
        focus.record_navigation(2, older, true);
        focus.record_navigation(2, reentering, true);

        assert_eq!(
            focus.insertion_anchor(2, reentering, Some(reentering)),
            None,
            "the newest history entry is the arriving window itself"
        );
    }

    /// Without any focus knowledge there is nothing to anchor on, and an unknown
    /// Space has no history at all.
    #[test]
    fn an_insertion_anchor_needs_a_known_focus_and_a_history() {
        let mut world = World::new();
        let other = world.spawn(()).id();
        let arriving = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        assert_eq!(
            focus.insertion_anchor(2, arriving, None),
            None,
            "no focused window is not evidence of an anchor"
        );

        focus.record_navigation(3, other, true);
        assert_eq!(
            focus.insertion_anchor(2, arriving, Some(arriving)),
            None,
            "another Space's history never anchors this Space's insertion"
        );
    }

    #[test]
    fn forget_clears_entity_across_workspaces() {
        let mut world = World::new();
        let target = world.spawn(()).id();
        let other = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, target, true);
        focus.record_navigation(2, target, true);
        focus.record_navigation(2, other, true);

        focus.forget(target);

        assert_eq!(focus.last_matching(1, |_| true), None);
        assert_eq!(focus.last_matching(2, |entity| entity == target), None);
        assert_eq!(focus.last_matching(2, |_| true), Some(other));
    }

    #[test]
    fn forget_workspace_drops_entry() {
        let mut world = World::new();
        let entity = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        focus.record_navigation(1, entity, true);
        focus.forget_workspace(1);

        assert_eq!(focus.last_matching(1, |_| true), None);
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
    fn restoration_is_the_newest_eligible_history_entry() {
        let mut world = World::new();
        let requested = world.spawn(()).id();
        let newer = world.spawn(()).id();
        let mut focus = FocusCoordinator::default();

        // A request names one window, but a later focus change is the newest
        // history and therefore the restore target: there is no authored
        // preference and no veto that would keep `requested` in front.
        focus.record_navigation(1, requested, true);
        focus.record_navigation(1, newer, true);
        focus.request(requested);

        assert_eq!(focus.restoration_entity(1, |_| true), Some(newer));
        assert_eq!(
            focus.restoration_entity(1, |entity| entity == requested),
            Some(requested)
        );
        assert_eq!(focus.restoration_entity(1, |_| false), None);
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

    /// A window whose activation keeps failing across requests is the case a
    /// reader most needs, and the one where a line per request helps least: the
    /// first announces and every tenth renews it, with the run and window named.
    #[test]
    fn a_repeated_activation_failure_announces_first_and_every_tenth() {
        use tracing_subscriber::prelude::*;

        let mut failures = ActivationSubmissionFailures::default();
        let error =
            crate::errors::Error::macos("activation", accessibility_sys::kAXErrorCannotComplete);
        let records = Records::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                for _ in 0..25 {
                    let attempt = failures.fail(7);
                    announce_activation_failure("run-under-test", 7, attempt, &error);
                }
            },
        );

        let captured = records.0.lock().unwrap();
        let attempts = captured
            .iter()
            .filter_map(|(_, fields)| fields.get("attempt").cloned())
            .collect::<Vec<_>>();
        assert_eq!(
            attempts,
            ["1".to_string(), "10".to_string(), "20".to_string()],
            "the first failure announces and every tenth renews it"
        );
        for (record, fields) in &*captured {
            assert_eq!(
                fields.get("run_id").map(String::as_str),
                Some("run-under-test"),
                "{record} names the run it belongs to"
            );
            assert_eq!(
                fields.get("window_id").map(String::as_str),
                Some("7"),
                "{record} names the window"
            );
        }
    }

    /// An activation that lands ends the streak, so the next failure announces
    /// as a first failure rather than a continuation.
    #[test]
    fn a_submitted_activation_clears_the_streak() {
        let mut failures = ActivationSubmissionFailures::default();
        assert_eq!(failures.fail(7), 1);
        assert_eq!(failures.fail(7), 2);
        failures.recover(7);
        assert_eq!(
            failures.fail(7),
            1,
            "after a submitted activation the next failure is a first failure"
        );
    }
}
