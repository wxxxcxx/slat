//! The only cross-surface identity transition. AX chrome and rectangles are
//! safety observations, never alternative evidence for rebinding a window.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use bevy::ecs::message::{MessageCursor, Messages};
use bevy::prelude::*;
use tracing::{Level, debug, instrument, warn};

use super::alignment::RealizationAlignments;
use super::layout::LayoutStrip;
use super::native_space::{DeclaredSpace, NativeMoveOwner};
use super::reconcile::{WindowStateSync, WindowUnavailable};
use super::topology::NativeTopology;
use super::window_frame::WindowFrameCorrection;
use super::workspace::WindowSpaceReassignmentPending;
use super::{
    DesiredWindowFrame, MissionControlActive, NativeFullscreen, ObservedWindowFrame,
    RepositionMarker, ResizeMarker, SpawnWindowTrigger, WindowFrameCommitSuspended,
    WindowFrameMotion, WindowVisibility,
};
use crate::config::Config;
use crate::events::{DestroySource, Event};
use crate::manager::{Application, Window, WindowManager};
use crate::platform::{WinID, WindowIncarnation, WorkspaceId};

// Intake grace, NOT another identity predicate. Only an actual handover may
// consume a staged surface as a replacement. No event means ordinary admission.
// The presentation hold reuses this same bound rather than inventing a second
// window for the same unresolved departure (see `reconcile::PRESENTATION_HOLD`).
pub(crate) const ADMISSION_GRACE: Duration = Duration::from_millis(100);

#[derive(Resource, Default)]
pub(crate) struct SurfaceAdmissions {
    candidates: Vec<StagedSurface>,
    retirements: Vec<DeferredRetirement>,
    now: Duration,
    pending_targets: HashSet<WinID>,
    pending_sources: HashSet<(WinID, WindowIncarnation)>,
}

// Inventory/AX teardown may precede the Space pair (Finder: measured 28 ms).
// Delay disposal, not identity selection; only a paired edge can reuse this entity.
struct DeferredRetirement {
    entity: Entity,
    id: WinID,
    incarnation: WindowIncarnation,
    source: DestroySource,
    observed: Duration,
}

struct StagedSurface {
    application: Entity,
    window: Window,
    observed: Duration,
}

impl SurfaceAdmissions {
    /// Defers disposal of a departing window.
    ///
    /// `departure` is when this entity was first seen departing, supplied by
    /// the caller that owns that clock. A suspension records it first, and a
    /// retirement decided afterwards must reuse it: starting a fresh timer here
    /// would silently give one departure two independent deadlines.
    pub(crate) fn defer_retirement(
        &mut self,
        entity: Entity,
        window: &Window,
        source: DestroySource,
        departure: Duration,
    ) -> bool {
        let id = window.id();
        let incarnation = window.incarnation();
        let observed = if let Some(retirement) = self.retirements.iter().find(|retirement| {
            retirement.entity == entity
                && retirement.id == id
                && retirement.incarnation == incarnation
        }) {
            retirement.observed
        } else {
            self.retirements.push(DeferredRetirement {
                entity,
                id,
                incarnation,
                source,
                observed: departure,
            });
            departure
        };
        self.holds_departure(id, incarnation) || self.now.saturating_sub(observed) < ADMISSION_GRACE
    }

    pub(crate) fn holds_departure(&self, id: WinID, incarnation: WindowIncarnation) -> bool {
        self.pending_sources.contains(&(id, incarnation))
    }

    /// When this entity's departure was first recorded, if intake has already
    /// deferred a disposal for it. The presentation hold measures its bound
    /// from this same instant, so one departure has one bounded clock rather
    /// than two independent ones.
    pub(crate) fn departure_observed(&self, entity: Entity) -> Option<Duration> {
        self.retirements
            .iter()
            .filter(|retirement| retirement.entity == entity)
            .map(|retirement| retirement.observed)
            .min()
    }

    /// Suspends presentation effects while native intake is unresolved. This
    /// preserves the last request cache; it never establishes identity.
    pub(crate) fn is_pending(&self, id: WinID) -> bool {
        self.pending_targets.contains(&id)
            || self
                .candidates
                .iter()
                .any(|surface| surface.window.id() == id)
    }

    /// The application owning a surface intake is holding, if any. This is
    /// availability at intake, not identity: the candidate still has to pass
    /// the same handover validation as an already admitted window.
    pub(crate) fn staged_application(&self, id: WinID) -> Option<Entity> {
        self.candidates
            .iter()
            .find(|surface| surface.window.id() == id)
            .map(|surface| surface.application)
    }

    pub(crate) fn stage(&mut self, application: Entity, window: Window, observed: Duration) {
        if self.candidates.iter().any(|pending| {
            pending.application == application
                && pending.window.id() == window.id()
                && pending.window.incarnation() == window.incarnation()
        }) {
            return;
        }
        self.candidates.push(StagedSurface {
            application,
            window,
            observed,
        });
    }
}

const HANDOVER_TTL: Duration = Duration::from_secs(2);

/// How long the two halves may be apart and still be one handover.
///
/// Measured on Ghostty 2026-09-19: 39–46µs between the entering and leaving
/// halves of a native tab change. The window is generous against that while
/// staying far below the gaps between unrelated window activity, because a
/// wrong pairing would silently retire a window that is still there.
///
/// Judged on the notifications' own instants, never on when a frame read them:
/// a pair that arrived together is still one handover if intake runs late.
const HANDOVER_PAIRING_WINDOW: Duration = Duration::from_millis(50);

/// How long after a Space change its own join/leave burst is refused pairing.
///
/// **Not measured**: the burst was never observed on this machine, because
/// producing one means switching the operator's Space. Chosen to sit far above
/// the 39–46µs a real handover takes and below the pause between a Space switch
/// and any tab change the operator would make afterwards, so the cost of the
/// guard is a missed handover, never an invented one.
const SPACE_SWITCH_SETTLING: Duration = Duration::from_millis(200);

/// One raw half of a Space handover, exactly as the `WindowServer` callback
/// reported it. A half is not evidence until it is paired against the windows
/// Spool actually tracks.
struct RawHalf {
    /// Intake-local identity, so the halves of a pair can be released once that
    /// pair has been decided without disturbing any other half.
    token: u64,
    space: WorkspaceId,
    window: WinID,
    joined: bool,
    /// When the `WindowServer` callback delivered this half. The pairing window
    /// is measured between two of these, never from when a frame read them.
    at: Instant,
    /// When ECS intake first took this half in, on the same `Time` clock the
    /// pending edges use. Retention is measured from here, so a half read late
    /// is still available to a partner arriving on the next frame, and a test
    /// that advances the world clock expires it deterministically.
    ingested: Duration,
    /// Whether Spool tracked this window when the half first arrived. Bound on
    /// intake and never looked up again: only a window that was already tracked
    /// can be the one a successor replaced, and a later lookup could find an
    /// unrelated window that has since reused the id.
    source: Option<Endpoint>,
}

/// Halves waiting for a partner, and when a Space last changed.
///
/// Pairing lives here rather than in the notification callback because a
/// callback cannot know what Spool tracks: consuming a join with an auxiliary
/// surface's leave destroys the pair a real successor still needs (measured
/// 2026-09-20: a tracked tab's leave was spent on an input-method popup's).
#[derive(Default)]
pub(crate) struct HandoverIntake {
    halves: Vec<RawHalf>,
    next_token: u64,
    /// The latest instant any Space changed at.
    ///
    /// A change emits a join and a leave for every window it moves, all at
    /// once, and any pairing between them is invented — it would name a
    /// substitution that never happened and silently retire a live window.
    /// Halves from that change are dropped, and pairing stays off while its
    /// burst may still be arriving.
    ///
    /// Kept until a later change supersedes it rather than expiring on a wall
    /// clock: the guard is a comparison against a half's own callback instant,
    /// so a transition read late still refuses the halves it caused.
    settled_at: Option<Instant>,
}

impl HandoverIntake {
    /// A Space's membership changed at `at`: everything in flight at or before
    /// that instant belongs to the change, not to one window replacing another.
    fn observe_transition(&mut self, at: Instant) {
        self.halves.retain(|half| half.at > at);
        self.settled_at = Some(self.settled_at.map_or(at, |known| known.max(at)));
    }

    /// Whether `at` falls inside the settling window after the last change.
    fn is_settling(&self, at: Instant) -> bool {
        self.settled_at
            .is_some_and(|settled| at <= settled + SPACE_SWITCH_SETTLING)
    }

    /// Discards halves too old to find a partner.
    ///
    /// Retention is measured on the ECS clock from when intake first took the
    /// half in, so a half whose callback was delayed is still available to a
    /// partner arriving on the next frame. Pairing itself is always judged on
    /// the callbacks' own instants, never on this clock.
    fn prune(&mut self, now: Duration) {
        self.halves.retain(|half| {
            let expiring = now.saturating_sub(half.ingested) >= HANDOVER_PAIRING_WINDOW;
            if expiring {
                debug!(
                    space_id = half.space,
                    window_id = half.window,
                    joined = half.joined,
                    "a lone handover half expired without a partner"
                );
            }
            !expiring
        });
    }

    /// Keeps a half only if it can still be one side of a handover.
    fn push(&mut self, mut half: RawHalf, world: &mut World, ingested: Duration) {
        if self.is_settling(half.at) {
            debug!(
                space_id = half.space,
                window_id = half.window,
                joined = half.joined,
                "a Space change is settling; not pairing its join/leave burst"
            );
            return;
        }
        // A repeated half is the same notification arriving again. Keeping the
        // first instant is what stops a retry from renewing a pair's window.
        if self.halves.iter().any(|known| {
            known.space == half.space && known.window == half.window && known.joined == half.joined
        }) {
            return;
        }
        if !half.joined {
            half.source = endpoint(world, half.window);
        }
        self.next_token += 1;
        half.token = self.next_token;
        half.ingested = ingested;
        self.halves.push(half);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Endpoint {
    entity: Entity,
    application: Entity,
    incarnation: WindowIncarnation,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingHandover {
    left: WinID,
    joined: WinID,
    space: WorkspaceId,
    source: Endpoint,
    observed: Duration,
    /// The raw halves that named this edge, kept for the edge's whole life so
    /// the decision that ends it can release exactly them.
    evidence: Option<Evidence>,
}

fn endpoint(world: &mut World, id: WinID) -> Option<Endpoint> {
    let mut query = world.query::<(Entity, &Window, &ChildOf)>();
    let mut matches = query.iter(world).filter(|(_, window, _)| window.id() == id);
    let (entity, window, owner) = matches.next()?;
    let result = Endpoint {
        entity,
        application: owner.parent(),
        incarnation: window.incarnation(),
    };
    matches.next().is_none().then_some(result)
}

fn blocked(world: &World, entity: Entity) -> bool {
    world.get::<NativeMoveOwner>(entity).is_some()
        || world
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some()
        || world.get::<WindowVisibility>(entity).is_some()
        || world.get::<NativeFullscreen>(entity).is_some()
}

fn belongs_to(world: &mut World, entity: Entity, space: WorkspaceId) -> bool {
    let mut strips = world.query::<&LayoutStrip>();
    let owners = strips
        .iter(world)
        .filter(|strip| strip.contains(entity))
        .map(LayoutStrip::id)
        .collect::<Vec<_>>();
    // A floating frame may have no strip; its declared membership still has to
    // agree. Already contradictory ownership is not repaired by a guessed merge.
    owners.iter().all(|id| *id == space)
        && (owners.len() == 1
            || (owners.is_empty()
                && world
                    .get::<DeclaredSpace>(entity)
                    .is_some_and(|declared| declared.target == Some(space))))
}

#[derive(PartialEq, Eq)]
enum Resolution {
    Ready,
    Wait,
    Reject,
}

fn validate(
    world: &mut World,
    pending: PendingHandover,
    application: Entity,
    candidate: &Window,
) -> Resolution {
    if endpoint(world, pending.left) != Some(pending.source)
        || application != pending.source.application
        || blocked(world, pending.source.entity)
        || !belongs_to(world, pending.source.entity, pending.space)
    {
        return Resolution::Reject;
    }
    let topology = world.resource::<NativeTopology>();
    if topology.is_fullscreen(pending.space)
        || topology.visible_display_for_space(pending.space).is_none()
        || world.resource::<MissionControlActive>().0
    {
        return Resolution::Reject;
    }
    if candidate.try_is_full_screen().unwrap_or(true) || candidate.is_minimized() {
        return Resolution::Wait;
    }
    let manager = world.resource::<WindowManager>();
    let Ok(memberships) = topology.observe_memberships(manager) else {
        return Resolution::Wait;
    };
    if memberships.unique_space(pending.joined) != Some(pending.space) {
        return Resolution::Wait;
    }
    let Some(app) = world.get::<Application>(application) else {
        return Resolution::Reject;
    };
    let Ok(inventory) = app.window_inventory(world.resource::<Config>()) else {
        return Resolution::Wait;
    };
    if !inventory.complete
        || inventory
            .identities
            .iter()
            .filter(|(id, _)| *id == pending.joined)
            .count()
            != 1
        || !inventory
            .identities
            .contains(&(pending.joined, candidate.incarnation()))
        || manager
            .window_owners_in_session()
            .is_none_or(|owners| owners.get(&pending.joined) != Some(&app.pid()))
    {
        return Resolution::Wait;
    }
    Resolution::Ready
}

/// Already admitted successors are supported, but use exactly the same event
/// validation and replacement as candidates still held at intake.
fn resolve(world: &mut World, pending: PendingHandover) -> bool {
    if endpoint(world, pending.left) != Some(pending.source) {
        return true;
    }
    let Some(target) = endpoint(world, pending.joined) else {
        return false;
    };
    if target.entity == pending.source.entity || blocked(world, target.entity) {
        return true;
    }
    // Take no components until validation has finished. The inventory candidate
    // is a read handle for validation, not a second identity authority.
    let Some(app) = world.get::<Application>(target.application) else {
        return true;
    };
    let Ok(inventory) = app.window_inventory(world.resource::<Config>()) else {
        return false;
    };
    let Some(candidate) = inventory.candidates.iter().find(|candidate| {
        candidate.id() == pending.joined && candidate.incarnation() == target.incarnation
    }) else {
        return false;
    };
    match validate(world, pending, target.application, candidate) {
        Resolution::Reject => true,
        Resolution::Wait => false,
        Resolution::Ready => {
            if world
                .get::<super::WindowDefaultsPending>(target.entity)
                .is_some()
            {
                return false;
            }
            if !belongs_to(world, target.entity, pending.space) {
                return true;
            }
            // Sample with the survivor's padding before mutating layout membership.
            let Some(previous) = world.get::<Window>(pending.source.entity) else {
                return true;
            };
            let padding = previous.padding();
            let ready = {
                let Some(mut window) = world.get_mut::<Window>(target.entity) else {
                    return false;
                };
                // The survivor's padding, in one write: the successor inherits the
                // geometry space the entity's own frame is expressed in.
                window.set_padding(padding);
                window.update_frame().is_ok()
            };
            if !ready {
                return false;
            }
            let Some(candidate) = world.entity_mut(target.entity).take::<Window>() else {
                return false;
            };
            replace_target(world, pending.source, candidate);
            world
                .resource_mut::<WindowStateSync>()
                .forget_window(target.entity);
            world
                .resource_mut::<RealizationAlignments>()
                .forget(target.entity);
            world.despawn(target.entity);
            true
        }
    }
}

/// Replace only the native handle on the continuing entity. Its column, stack
/// item, width, declared Space and floating intent stay in place. Taking the
/// successor's Window removes only the successor from its own strip.
#[instrument(level = Level::DEBUG, skip_all, fields(source = ?source.entity, target = candidate.id()))]
fn replace_target(world: &mut World, source: Endpoint, candidate: Window) {
    // The successor is a raw native `Window` with no ECS entity of its own. Both
    // callers force `update_frame()` immediately before this (see the `Ready`
    // arms above), so the write-through cache already holds a fresh readback —
    // this is a native-handle read, not a logical read of the ECS cache.
    let frame = candidate.cached_frame();
    let desired = world
        .get::<DesiredWindowFrame>(source.entity)
        .map(|frame| frame.0);
    if let Some(mut app) = world.get_mut::<Application>(source.application) {
        app.unobserve_window(&candidate);
        _ = app
            .observe_window(&candidate)
            .inspect_err(|error| warn!(%error, "handover observer registration failed"));
    }
    let previous = {
        let Some(mut window) = world.get_mut::<Window>(source.entity) else {
            return;
        };
        std::mem::replace(&mut *window, candidate)
    };
    if let Some(mut app) = world.get_mut::<Application>(source.application) {
        app.unobserve_window(&previous);
    }
    world
        .resource_mut::<WindowStateSync>()
        .forget_window(source.entity);
    world
        .resource_mut::<RealizationAlignments>()
        .forget(source.entity);
    world
        .entity_mut(source.entity)
        .insert(ObservedWindowFrame(frame))
        .remove::<(
            WindowUnavailable,
            super::reconcile::ConfirmedPresentation,
            RepositionMarker,
            ResizeMarker,
            WindowFrameMotion,
            WindowFrameCommitSuspended,
        )>();
    if let Some(desired) = desired {
        world
            .entity_mut(source.entity)
            .insert(WindowFrameCorrection(desired));
    }
    // Availability may have excluded the old surface from projection while AX
    // caught up. Re-derive ONLY its existing strip so neighbours do not retain
    // frames computed for the temporary absence. No membership or intent edit.
    let mut strips = world.query::<&mut LayoutStrip>();
    for mut strip in strips
        .iter_mut(world)
        .filter(|strip| strip.contains(source.entity))
    {
        strip.set_changed();
    }
    // Native focus observations retain their own confirmation path; replacing
    // a target is not a new focus request or a confirmed activation.
    debug!("rebound native target from Space handover without editing layout");
}

/// Exclusive execution keeps endpoint validation and component replacement in
/// one transaction on the main-thread ECS schedule. New events never renew an
/// existing edge's deadline. No structural `LayoutStrip` edits occur here.
pub(super) fn reconcile(
    world: &mut World,
    mut cursor: Local<MessageCursor<Event>>,
    mut pending: Local<Vec<PendingHandover>>,
    mut intake: Local<HandoverIntake>,
) {
    let now = world.resource::<Time>().elapsed();
    world.resource_mut::<SurfaceAdmissions>().now = now;
    let events: Vec<_> = cursor
        .read(world.resource::<Messages<Event>>())
        .cloned()
        .collect();
    if events.iter().any(|event| {
        matches!(
            event,
            Event::SpaceChanged
                | Event::SpaceDestroyed { .. }
                | Event::MissionControlShowAllWindows
                | Event::MissionControlShowFrontWindows
        )
    }) {
        // The transitions in this batch are recorded first: the settling guard
        // they arm has to outlive the clears below, and a Space change is
        // exactly when a lifecycle event arrives beside them. Clearing first
        // would erase the suppression the change itself caused.
        observe_transitions(&mut intake, &events);
        discard_for_lifecycle(world, &mut pending, &mut intake, now);
        return;
    }
    ingest_events(world, &mut intake, &events, now);
    // Pair before pruning, and judge the pair on the halves' own arrival times:
    // two halves that arrived together are one handover even when a frame reads
    // them late. The departed endpoint is the one bound when the leave arrived,
    // so a window that was untracked then stays ineligible however its id is
    // reused later.
    let mut candidates = candidates_from_halves(&intake);
    intake.prune(now);
    // The mock/observer seam names pairs directly; it goes through the same
    // classification and replacement as the raw halves do.
    for event in &events {
        if let Event::SpaceHandover {
            left,
            joined,
            space_id,
        } = event
        {
            candidates.push(Candidate {
                left: *left,
                joined: *joined,
                space: *space_id,
                source: endpoint(world, *left),
                evidence: None,
            });
        }
    }
    // Existing edges keep their original deadline and are never renewed.
    pending.retain(|edge| now.saturating_sub(edge.observed) < HANDOVER_TTL);
    let mut batch: Vec<PendingHandover> = std::mem::take(&mut *pending);
    for candidate in candidates {
        if let Some(edge) = admit_candidate(&batch, candidate, now) {
            batch.push(edge);
        }
    }
    // Drop edges whose departure no longer matches before they can compete for
    // a successor: a rebound, blocked or re-homed source has stopped being the
    // window this evidence named, and letting it join the ambiguity count would
    // refuse a substitution that is real.
    batch.retain(|edge| {
        endpoint(world, edge.left) == Some(edge.source)
            && !blocked(world, edge.source.entity)
            && belongs_to(world, edge.source.entity, edge.space)
    });
    // Decide over the whole batch before mutating anything, so a later
    // candidate cannot be pre-empted by an earlier one that merely arrived
    // first in the same frame.
    let admissions = classify_admissions(world, &batch);
    for (edge, admission) in batch.iter().zip(&admissions) {
        match admission {
            Admission::Defer => pending.push(*edge),
            // A refusal ends its evidence. A commit that found its successor not
            // yet ready keeps its edge, and therefore its halves with it.
            Admission::Refuse => {}
            Admission::Commit => {
                if !resolve(world, *edge) {
                    pending.push(*edge);
                }
            }
        }
    }
    release_staged(world, &mut pending, &batch, &admissions, now);
    // A committed transaction — through an already admitted successor or
    // through a staged one released just above — has replaced its departure's
    // native handle, so edges still naming that same endpoint describe a window
    // that no longer exists. Purging here, after both paths, means neither can
    // leave a stale edge behind holding the evidence of a pair that succeeded.
    pending.retain(|edge| {
        endpoint(world, edge.left) == Some(edge.source)
            && !blocked(world, edge.source.entity)
            && belongs_to(world, edge.source.entity, edge.space)
    });
    // Evidence is released only once its pair has actually been decided, and
    // never while a surviving edge still depends on it. A commit whose
    // successor was not ready keeps its edge, so its halves stay too: a second
    // eligible join arriving inside the original window must still be able to
    // compete with it and force a refusal, rather than finding its only rival
    // already erased.
    let surviving: HashSet<u64> = pending
        .iter()
        .filter_map(|edge| edge.evidence)
        .flat_map(|evidence| [evidence.left, evidence.joined])
        .collect();
    let consumed: HashSet<u64> = batch
        .iter()
        .zip(&admissions)
        .filter(|(_, admission)| **admission != Admission::Defer)
        .filter_map(|(edge, _)| edge.evidence)
        .flat_map(|evidence| [evidence.left, evidence.joined])
        .filter(|token| !surviving.contains(token))
        .collect();
    intake.halves.retain(|half| !consumed.contains(&half.token));
    world.resource_mut::<SurfaceAdmissions>().pending_targets =
        pending.iter().map(|edge| edge.joined).collect();
    world.resource_mut::<SurfaceAdmissions>().pending_sources = pending
        .iter()
        .map(|edge| (edge.left, edge.source.incarnation))
        .collect();
    release_retirements(world, now);
}

/// Records every Space transition this batch reported.
///
/// Applied before the halves: a transition refuses the joins and leaves it
/// caused whether they were delivered before it or after, because the guard is
/// a comparison against each half's own callback instant rather than an order
/// of arrival.
fn observe_transitions(intake: &mut HandoverIntake, events: &[Event]) {
    for event in events {
        if let Event::SpaceTransitionObserved { at } = event {
            intake.observe_transition(*at);
        }
    }
}

/// Takes this frame's raw halves into intake.
fn ingest_events(world: &mut World, intake: &mut HandoverIntake, events: &[Event], now: Duration) {
    observe_transitions(intake, events);
    for event in events {
        if let Event::SpaceHandoverHalf {
            space_id,
            window_id,
            joined,
            at,
        } = event
        {
            intake.push(
                RawHalf {
                    token: 0,
                    ingested: now,
                    space: *space_id,
                    window: *window_id,
                    joined: *joined,
                    at: *at,
                    source: None,
                },
                world,
                now,
            );
        }
    }
}

/// Drops every unresolved edge and half when the visible layout is about to be
/// resolved wholesale.
///
/// A Space switch, a Space destruction and Mission Control move or hide whole
/// sets of windows at once, so nothing in flight is evidence of one window
/// replacing another.
fn discard_for_lifecycle(
    world: &mut World,
    pending: &mut Vec<PendingHandover>,
    intake: &mut HandoverIntake,
    now: Duration,
) {
    pending.clear();
    intake.halves.clear();
    world
        .resource_mut::<SurfaceAdmissions>()
        .pending_targets
        .clear();
    world
        .resource_mut::<SurfaceAdmissions>()
        .pending_sources
        .clear();
    release_staged(world, pending, &[], &[], now);
    release_retirements(world, now);
}

/// Turns one named pair into a pending edge, unless it is unusable or already
/// known.
fn admit_candidate(
    batch: &[PendingHandover],
    candidate: Candidate,
    now: Duration,
) -> Option<PendingHandover> {
    if candidate.left == candidate.joined
        || batch.iter().any(|edge| {
            (edge.left == candidate.left
                && edge.joined == candidate.joined
                && edge.space == candidate.space)
                || (candidate.evidence.is_some() && edge.evidence == candidate.evidence)
        })
    {
        return None;
    }
    let Some(source) = candidate.source else {
        debug!(
            left = candidate.left,
            joined = candidate.joined,
            space = candidate.space,
            "handover source is not tracked; refusing to infer continuity"
        );
        return None;
    };
    Some(PendingHandover {
        left: candidate.left,
        joined: candidate.joined,
        space: candidate.space,
        source,
        observed: now,
        evidence: candidate.evidence,
    })
}

/// One substitution named by a pair of raw halves, before it is an edge.
///
/// The endpoint is the one bound when the leaving half first arrived, so a
/// window that was untracked then stays ineligible even if its id is reused.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    left: WinID,
    joined: WinID,
    space: WorkspaceId,
    source: Option<Endpoint>,
    /// The halves this pair was read from: the loopback seam names a pair
    /// directly and carries none.
    evidence: Option<Evidence>,
}

/// The pair of raw halves a candidate was read from, held by intake-local
/// token so a decision made frames later still releases exactly these two and
/// no other half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Evidence {
    left: u64,
    joined: u64,
}

/// What this frame decides for one candidate edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admission {
    /// The successor is known and alone; attempt the replacement.
    Commit,
    /// No admissible successor yet. Keep the edge under the existing TTL
    /// instead of discarding evidence whose readiness merely lagged.
    Defer,
    /// Competing evidence names no single substitution. Never merge.
    Refuse,
}

fn apart(a: Instant, b: Instant) -> Duration {
    if a >= b { a - b } else { b - a }
}

/// Names every substitution the raw halves of this frame could describe.
///
/// Arrival order is not pinned, so both halves wait: whichever came first, the
/// partner closes the pair. Only a window that was already tracked can be the
/// one replaced — an auxiliary surface's leave (an input-method popup, an
/// autocomplete panel) names no window Spool owns, and spending a successor's
/// join on it destroys the pair the real successor still needs (measured
/// 2026-09-20: a tracked tab's leave was spent on a popup's, and the tab was
/// then admitted as a second layout window).
///
/// Nothing is chosen and nothing is discarded here. Every pair a tracked
/// departure can form is named, and a pair is released only once the batch has
/// decided it; while a pair is undecided its halves stay available to the
/// successor that may still arrive on a later frame.
fn candidates_from_halves(intake: &HandoverIntake) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for left in &intake.halves {
        let Some(source) = left.source else {
            // Nothing Spool tracks left, so nothing Spool owns was replaced.
            continue;
        };
        for joined in &intake.halves {
            // A handover is one window replacing another inside ONE Space.
            if !joined.joined
                || joined.space != left.space
                || joined.window == left.window
                || apart(joined.at, left.at) >= HANDOVER_PAIRING_WINDOW
            {
                continue;
            }
            candidates.push(Candidate {
                left: left.window,
                joined: joined.window,
                space: left.space,
                source: Some(source),
                evidence: Some(Evidence {
                    left: left.token,
                    joined: joined.token,
                }),
            });
        }
    }
    candidates
}

/// Decides which edges may commit, over the whole batch at once.
///
/// One Space substitutes one window at a time, so uniqueness is required on
/// **both** endpoints: two departures pointing at one successor, and one
/// departure with two candidate successors, are both competing claims. Naming
/// one of them would invent the identity this path exists to avoid, so the
/// whole ambiguous component is refused rather than committed and later
/// resurrected.
///
/// Only genuinely unknown successors are deferred, because only they may still
/// become this departure's replacement. A successor that belongs to something
/// else can never become one, so holding it would keep an unrelated window out
/// of ordinary admission for the edge's whole lifetime.
///
/// Eligible is not the same as ready. A successor Spool tracks or stages for
/// the same application competes for the edge now and only then has to pass
/// [`validate`] to actually commit; otherwise whichever candidate happened to
/// become ready first would decide the graph.
fn classify_admissions(world: &mut World, batch: &[PendingHandover]) -> Vec<Admission> {
    let mut admissions = vec![Admission::Defer; batch.len()];
    let mut standings = Vec::with_capacity(batch.len());
    for edge in batch {
        standings.push(successor_standing(world, edge));
    }
    let spaces: Vec<WorkspaceId> = {
        let mut seen = HashSet::new();
        batch
            .iter()
            .filter(|edge| seen.insert(edge.space))
            .map(|edge| edge.space)
            .collect()
    };
    for space in spaces {
        let group: Vec<usize> = batch
            .iter()
            .enumerate()
            .filter(|(_, edge)| edge.space == space)
            .map(|(index, _)| index)
            .collect();
        let eligible: Vec<usize> = group
            .iter()
            .copied()
            .filter(|index| standings[*index] == Successor::Eligible)
            .collect();
        let sources: HashSet<WinID> = eligible.iter().map(|index| batch[*index].left).collect();
        if sources.len() > 1 {
            warn!(
                space,
                left = ?sources,
                "several departures could name one successor; refusing to choose"
            );
            for index in group {
                admissions[index] = Admission::Refuse;
            }
            continue;
        }
        if eligible.len() > 1 {
            warn!(
                space,
                joined = ?eligible
                    .iter()
                    .map(|index| batch[*index].joined)
                    .collect::<Vec<_>>(),
                "several successors could continue one departure; refusing to choose"
            );
            for index in group {
                admissions[index] = Admission::Refuse;
            }
            continue;
        }
        for index in &group {
            if standings[*index] == Successor::Ineligible {
                admissions[*index] = Admission::Refuse;
            }
        }
        if let Some(&index) = eligible.first() {
            admissions[index] = Admission::Commit;
        }
    }
    admissions
}

/// What Spool knows about an edge's joining side.
///
/// The distinction that matters is between a surface that is merely not ready
/// yet and one that can never be this departure's successor. Genuine readiness
/// lag (an inventory read, a membership query, a frame not yet committed) is
/// [`Successor::Eligible`] and is settled later by [`validate`]; a surface that
/// belongs to something else is [`Successor::Ineligible`], because holding it
/// would keep an unrelated window out of ordinary admission for the edge's
/// whole lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Successor {
    /// Nothing tracks or stages this surface yet. Its readiness may simply be a
    /// frame behind, so the edge keeps its existing bound.
    Unknown,
    /// This departure's possible replacement.
    Eligible,
    /// Cannot be this departure's replacement: another application's surface,
    /// this departure itself, or a window whose native state forbids acting on
    /// it. Refused, exactly as such targets were refused before.
    Ineligible,
}

/// Whether this edge's joining side may continue its departure at all.
///
/// A tracked window has to belong to the same application as the departure,
/// because a native tab change never hands a window to another application; a
/// surface intake is holding for a different application is just as foreign.
/// A blocked window is equally ineligible: its existing protection is that
/// Spool refuses to act through it, and deferring it here would only delay that
/// decision while holding the surface.
fn successor_standing(world: &mut World, edge: &PendingHandover) -> Successor {
    let source_application = edge.source.application;
    let Some(known) = endpoint(world, edge.joined) else {
        return match world
            .resource::<SurfaceAdmissions>()
            .staged_application(edge.joined)
        {
            Some(application) if application == source_application => Successor::Eligible,
            Some(_) => Successor::Ineligible,
            None => Successor::Unknown,
        };
    };
    if known.entity == edge.source.entity
        || known.application != source_application
        || blocked(world, known.entity)
    {
        return Successor::Ineligible;
    }
    Successor::Eligible
}

/// Hands staged surfaces either to a committed handover or to ordinary intake.
///
/// The decision is the batch's own: an edge classified [`Admission::Commit`]
/// replaces its target here exactly as it does for an already admitted
/// successor, so both paths act on one classification rather than each deciding
/// for itself. Because a staged surface is looked up by the eligible decision
/// rather than by the first edge that happens to name it, a foreign or
/// unknown edge earlier in the batch cannot shadow its own replacement.
///
/// A [`Admission::Defer`] keeps the surface staged — the successor's readiness
/// may simply be a frame behind — and a [`Admission::Refuse`] releases it to
/// ordinary admission, because a substitution that cannot be named must not
/// consume a window either.
fn release_staged(
    world: &mut World,
    pending: &mut Vec<PendingHandover>,
    batch: &[PendingHandover],
    admissions: &[Admission],
    now: Duration,
) {
    let staged = std::mem::take(&mut world.resource_mut::<SurfaceAdmissions>().candidates);
    for mut surface in staged {
        let id = surface.window.id();
        // The authoritative decision for this successor, not whichever edge
        // happens to name it first: a foreign or unknown edge earlier in the
        // batch must not shadow the one classification found admissible for
        // this very surface.
        let decided = batch
            .iter()
            .zip(admissions)
            .filter(|(edge, _)| edge.joined == id)
            .map(|(edge, admission)| (*edge, *admission))
            .max_by_key(|(_, admission)| match admission {
                Admission::Commit => 2,
                Admission::Defer => 1,
                Admission::Refuse => 0,
            });
        match decided {
            Some((edge, Admission::Commit)) => {
                match validate(world, edge, surface.application, &surface.window) {
                    Resolution::Ready => {
                        let Some(previous) = world.get::<Window>(edge.source.entity) else {
                            continue;
                        };
                        let padding = previous.padding();
                        surface.window.set_padding(padding);
                        if surface.window.update_frame().is_err() {
                            world
                                .resource_mut::<SurfaceAdmissions>()
                                .candidates
                                .push(surface);
                            continue;
                        }
                        pending.retain(|known| known.joined != id);
                        replace_target(world, edge.source, surface.window);
                        continue;
                    }
                    Resolution::Wait => {
                        world
                            .resource_mut::<SurfaceAdmissions>()
                            .candidates
                            .push(surface);
                        continue;
                    }
                    Resolution::Reject => {}
                }
            }
            Some((_, Admission::Defer)) => {
                // The successor may still become this departure's replacement,
                // so both the surface and the edge that is waiting for it stay.
                world
                    .resource_mut::<SurfaceAdmissions>()
                    .candidates
                    .push(surface);
                continue;
            }
            Some((_, Admission::Refuse)) | None => {}
        }
        // Nothing admissible is waiting for this surface, so it is an ordinary
        // window: any edge that was only ever guessing at it ends here, or it
        // would keep holding the very window being admitted.
        pending.retain(|known| known.joined != id);
        if now.saturating_sub(surface.observed) < ADMISSION_GRACE {
            world
                .resource_mut::<SurfaceAdmissions>()
                .candidates
                .push(surface);
        } else {
            world.trigger(SpawnWindowTrigger::admitted(
                surface.application,
                vec![surface.window],
            ));
        }
    }
}

fn release_retirements(world: &mut World, now: Duration) {
    let retirements = std::mem::take(&mut world.resource_mut::<SurfaceAdmissions>().retirements);
    for retirement in retirements {
        // Rebinding or ID reuse invalidates the old disposal request, never the
        // new target. Entity plus incarnation are bound at first observation.
        if world.get::<Window>(retirement.entity).is_none_or(|window| {
            window.id() != retirement.id || window.incarnation() != retirement.incarnation
        }) {
            continue;
        }
        if now.saturating_sub(retirement.observed) >= ADMISSION_GRACE
            && !world
                .resource::<SurfaceAdmissions>()
                .holds_departure(retirement.id, retirement.incarnation)
        {
            world.write_message(Event::WindowDestroyed {
                window_id: retirement.id,
                source: retirement.source,
                incarnation: Some(retirement.incarnation),
            });
        }
        world
            .resource_mut::<SurfaceAdmissions>()
            .retirements
            .push(retirement);
    }
}
