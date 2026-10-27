use std::collections::{HashMap, HashSet};
use std::time::Duration;

use accessibility_sys::{kAXErrorAPIDisabled, kAXErrorCannotComplete, kAXErrorNoValue};
use bevy::ecs::change_detection::DetectChangesMut as _;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut, SystemParam};
use bevy::math::IRect;
use bevy::time::{Time, Timer, TimerMode};
use tracing::{debug, warn};

use crate::config::Config;
use crate::ecs::focus::{FocusCoordinator, FocusSignal, FocusSnapshot};
use crate::ecs::layout::{IntentTicket, LayoutStrip};
use crate::ecs::window_frame::{
    WindowFrameCorrection, WindowFrameProjectionHold, WindowFrameProjectionRevision,
    checked_window_frame,
};
use crate::ecs::window_geometry::WindowGeometrySettling;
use crate::ecs::workspace::WindowSpaceReassignmentPending;
use crate::ecs::{
    Bounds, DesiredWindowFrame, Floating, Initializing, MissionControlActive, NativeFullscreen,
    ObservedWindowFrame, Position, PresentedWindowFrame, RepositionMarker, ResizeMarker,
    SendMessageTrigger, SpawnWindowTrigger, WindowDefaultsPending, WindowFrameCommitSuspended,
    WindowFrameMotion, WindowVisibility,
};
use crate::errors::Error;
use crate::events::{Event, FocusSource, ReconcileScope};
use crate::manager::{Application, Window, WindowManager, app::ApplicationWindowInventory};
use crate::platform::{Pid, WinID, WindowIncarnation};

const CONFIRMATION_DELAY: Duration = Duration::from_millis(250);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
const FRAME_CHECKPOINTS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(5),
];
const MAX_FRAME_ATTEMPTS: u8 = 3;
const MAX_APPLICATION_AX_RETRY_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug)]
struct ApplicationAxRetry {
    code: i32,
    delay: Duration,
    retry_after: Duration,
}

/// The next backoff step for one application-level AX failure, and whether the
/// failure kind changed (which is what makes the log line informative).
///
/// One policy, two callers: an unreadable window list and a subscription that
/// cannot be registered back off on the same curve but on separate clocks.
fn next_ax_retry(
    previous: Option<&ApplicationAxRetry>,
    code: i32,
    elapsed: Duration,
) -> (ApplicationAxRetry, bool) {
    let changed = previous.is_none_or(|retry| retry.code != code);
    let delay = previous.map_or(HEARTBEAT_INTERVAL, |retry| {
        retry
            .delay
            .saturating_mul(2)
            .min(MAX_APPLICATION_AX_RETRY_DELAY)
    });
    (
        ApplicationAxRetry {
            code,
            delay,
            retry_after: elapsed.saturating_add(delay),
        },
        changed,
    )
}

/// The transient AX codes worth backing off for: the application did not answer
/// in time, or accessibility is switched off for it. Anything else is a fact
/// about the request, not a reason to stop asking.
fn is_transient_ax_failure(error: &Error) -> Option<i32> {
    error
        .macos_code()
        .filter(|code| *code == kAXErrorCannotComplete || *code == kAXErrorAPIDisabled)
}

/// Whether a focus read's error means "the focused window could not be read".
///
/// Three shapes, one meaning. `kAXErrorNoValue` is the application answering
/// that it has no focused window; `InvalidWindow` is the window going away;
/// `InvalidInput` is `ax_window_id` failing on the element the application
/// called its focused window — the shape a sheet produces, because a sheet's
/// accessibility element carries no window number. All three are an absence of
/// evidence, not evidence that focus moved somewhere else, so the audit asks
/// for a revalidation instead of silently keeping a stale anchor.
fn focus_read_is_unreadable(error: &Error) -> bool {
    matches!(error, Error::InvalidWindow | Error::InvalidInput(_))
        || error.macos_code() == Some(kAXErrorNoValue)
}

/// The realization budget and outcome of one window's frame round.
///
/// The round's identity is [`IntentTicket`], which comes from `LayoutStrip` and
/// names every fact the alignment gate may read: the column, the structure
/// revision, the column's width and height revisions, this window's own stack
/// item and its revision, and the width slot the edit resolves to. The last one
/// is the *resolved* slot, not the authored revision: a viewport change
/// re-resolves the same intent to a different slot, and the alignment gate must
/// judge that like an edit.
#[derive(Clone, Debug)]
struct FrameConvergence {
    target: IRect,
    attempts: u8,
    incarnation: Option<WindowIncarnation>,
    /// The edit this round is bound to. Its item revision is what lets a height
    /// alignment answer only for the item whose edit failed (ADR 0011).
    intent: Option<IntentTicket>,
    /// The ticket this entity's frame last provably reached. A round whose bound
    /// resolved width slot is already this one is a correction or a drift, not an
    /// accepted edit that failed, and it may not rewrite the authored width
    /// (ADR 0011).
    realized_intent: Option<IntentTicket>,
    active: bool,
    blocked: bool,
    confirmed: bool,
    issued_at: Duration,
    next_checkpoint: usize,
}

impl FrameConvergence {
    fn new(target: IRect, incarnation: Option<WindowIncarnation>) -> Self {
        Self {
            target,
            incarnation,
            intent: None,
            realized_intent: None,
            attempts: 0,
            active: false,
            blocked: false,
            confirmed: false,
            issued_at: Duration::ZERO,
            next_checkpoint: FRAME_CHECKPOINTS.len(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "diagnostic projection keeps execution and readback facets independently visible"
)]
pub(crate) struct FrameProgress {
    pub(crate) attempts: u8,
    pub(crate) active: bool,
    pub(crate) blocked: bool,
    pub(crate) confirmed: bool,
    pub(crate) checks_pending: bool,
}

/// Coalesces unreliable macOS notifications with a low-frequency inventory
/// audit. Notifications keep the common path responsive; the heartbeat closes
/// gaps when AX, SLS, or `WindowServer` drops an event.
#[derive(Resource, Debug, Default)]
pub(crate) struct WindowStateSync {
    /// The intent each entity's round was bound to before its current one. Kept
    /// outside the round so dropping and rebuilding a round (startup defaults, a
    /// Space reassignment) cannot erase which edits are still new (ADR 0011).
    last_bound_intent: HashMap<Entity, IntentTicket>,
    elapsed: Duration,
    since_heartbeat: Duration,
    frame_convergence: HashMap<Entity, FrameConvergence>,
    application_observers: HashSet<Entity>,
    application_ax_retries: HashMap<Entity, ApplicationAxRetry>,
    application_observer_retries: HashMap<Entity, ApplicationAxRetry>,
    window_observers: HashSet<Entity>,
    focus_absent: HashMap<Entity, FocusSnapshot>,
    retired_window_incarnations: HashSet<(Entity, WindowKey)>,
}

impl WindowStateSync {
    pub(crate) fn frame_progress(&self, entity: Entity) -> Option<FrameProgress> {
        self.frame_convergence
            .get(&entity)
            .map(|round| FrameProgress {
                attempts: round.attempts,
                active: round.active,
                blocked: round.blocked
                    || round.attempts >= MAX_FRAME_ATTEMPTS && !round.active && !round.confirmed,
                confirmed: round.confirmed,
                checks_pending: round.next_checkpoint < FRAME_CHECKPOINTS.len(),
            })
    }

    pub(crate) fn forget_window(&mut self, entity: Entity) {
        self.frame_convergence.remove(&entity);
        self.last_bound_intent.remove(&entity);
        self.window_observers.remove(&entity);
    }

    /// Starts fresh realization accounting for a window whose authored target
    /// did not change but whose physical frame did.
    ///
    /// A round that already `confirmed` (or spent its attempts) describes the
    /// old physical placement: keeping it would refuse the presentation that
    /// brings the window back to the target it never stopped owning. The bound
    /// intent stays, so an unanswered edit is still recognized as new.
    pub(crate) fn restart_frame_round(&mut self, entity: Entity) {
        self.frame_convergence.remove(&entity);
    }

    pub(crate) fn retire_window(&mut self, application: Entity, window: &Window) {
        self.retired_window_incarnations
            .insert((application, WindowKey::new(window)));
    }

    pub(crate) fn is_window_retired(&self, application: Entity, window: &Window) -> bool {
        self.retired_window_incarnations
            .contains(&(application, WindowKey::new(window)))
    }

    fn is_key_retired(&self, application: Entity, key: WindowKey) -> bool {
        self.retired_window_incarnations
            .contains(&(application, key))
    }

    fn forget_application(&mut self, application: Entity) {
        self.application_observers.remove(&application);
        self.application_ax_retries.remove(&application);
        self.application_observer_retries.remove(&application);
        self.focus_absent.remove(&application);
        self.retired_window_incarnations
            .retain(|(owner, _)| *owner != application);
    }

    fn retain_applications(&mut self, live: &HashSet<Entity>) {
        self.application_observers
            .retain(|entity| live.contains(entity));
        self.application_ax_retries
            .retain(|entity, _| live.contains(entity));
        self.application_observer_retries
            .retain(|entity, _| live.contains(entity));
        self.focus_absent.retain(|entity, _| live.contains(entity));
        self.retired_window_incarnations
            .retain(|(entity, _)| live.contains(entity));
    }

    fn tick(&mut self, delta: Duration) -> bool {
        self.elapsed = self.elapsed.saturating_add(delta);
        self.since_heartbeat = self.since_heartbeat.saturating_add(delta);
        if self.since_heartbeat < HEARTBEAT_INTERVAL {
            return false;
        }
        self.since_heartbeat = Duration::ZERO;
        true
    }

    fn application_ax_ready(&self, entity: Entity) -> bool {
        self.application_ax_retries
            .get(&entity)
            .is_none_or(|retry| self.elapsed >= retry.retry_after)
    }

    fn defer_application_ax(&mut self, entity: Entity, app: &Application, error: &Error) -> bool {
        let Some(code) = is_transient_ax_failure(error) else {
            return false;
        };
        let (retry, changed) =
            next_ax_retry(self.application_ax_retries.get(&entity), code, self.elapsed);
        let delay = retry.delay;
        self.application_ax_retries.insert(entity, retry);
        if changed {
            warn!(
                pid = app.pid(), app = app.name(), bundle_id = ?app.bundle_id(),
                %error, ?delay,
                "application AX endpoint unavailable; backing off probes"
            );
        } else {
            debug!(pid = app.pid(), %error, ?delay, "application AX retry deferred");
        }
        true
    }

    /// Whether this application's notification registration may be attempted
    /// now. Subscriptions run on their own clock: failing to subscribe says
    /// nothing about whether the window list can be read.
    fn application_observer_due(&self, entity: Entity) -> bool {
        self.application_observer_retries
            .get(&entity)
            .is_none_or(|retry| self.elapsed >= retry.retry_after)
    }

    /// Records a failed subscription and returns whether it was deferred. Only
    /// the transient codes back off; a notification an application does not
    /// implement is not a reason to stop reading its windows.
    fn defer_application_observer(
        &mut self,
        entity: Entity,
        app: &Application,
        error: &Error,
    ) -> bool {
        let Some(code) = is_transient_ax_failure(error) else {
            return false;
        };
        let (retry, changed) = next_ax_retry(
            self.application_observer_retries.get(&entity),
            code,
            self.elapsed,
        );
        let delay = retry.delay;
        self.application_observer_retries.insert(entity, retry);
        if changed {
            warn!(
                pid = app.pid(), app = app.name(), bundle_id = ?app.bundle_id(),
                %error, ?delay,
                "application notifications unavailable; the window list is still read"
            );
        } else {
            debug!(pid = app.pid(), %error, ?delay, "application observer retry deferred");
        }
        true
    }

    fn application_observer_registered(&mut self, entity: Entity, app: &Application) {
        if self.application_observer_retries.remove(&entity).is_some() {
            debug!(
                pid = app.pid(),
                app = app.name(),
                "application notifications recovered"
            );
        }
    }

    fn application_ax_recovered(&mut self, entity: Entity, app: &Application) {
        if self.application_ax_retries.remove(&entity).is_some() {
            debug!(
                pid = app.pid(),
                app = app.name(),
                "application AX endpoint recovered"
            );
        }
    }

    pub(crate) fn confirm_frame_convergence(
        &mut self,
        entity: Entity,
        frame: IRect,
        target: IRect,
    ) -> bool {
        if !frames_equivalent(frame, target) {
            return false;
        }
        // Keep the completed round: identical goals and later noise cannot
        // replenish its budget. A fresh observation still confirms exhaustion.
        if let Some(round) = self.frame_convergence.get_mut(&entity) {
            if round.target != target {
                let intent = round.intent.clone();
                let realized = round.realized_intent.clone();
                *round = FrameConvergence::new(target, round.incarnation);
                round.intent = intent;
                round.realized_intent = realized;
            }
            round.realized_intent = round.intent.clone();
            round.confirmed = true;
            round.blocked = false;
            round.active = false;
            round.next_checkpoint = FRAME_CHECKPOINTS.len();
        }
        true
    }

    /// Bind the projection to the current domain edit without spending budget.
    pub(crate) fn bind_frame_intent(
        &mut self,
        entity: Entity,
        incarnation: WindowIncarnation,
        target: IRect,
        intent: IntentTicket,
    ) {
        let round = self
            .frame_convergence
            .entry(entity)
            .or_insert_with(|| FrameConvergence::new(target, Some(incarnation)));
        let previous = round.intent.clone();
        if round.intent.as_ref() != Some(&intent)
            || round.target != target
            || round.incarnation != Some(incarnation)
        {
            *round = FrameConvergence::new(target, Some(incarnation));
            round.intent = Some(intent.clone());
        }
        // Recorded only when the bind carries a *different* edit, so the newest
        // edit stays visible for as long as it takes to judge it. The baseline is
        // the first intent this entity was ever bound to, so a window whose first
        // round is still running aligns nothing.
        if previous.as_ref() != Some(&intent) {
            self.last_bound_intent
                .insert(entity, previous.unwrap_or(intent));
        }
    }

    /// Called only after all execution gates, immediately before a native write.
    /// One normal animation stream shares its token through its endpoint.
    pub(crate) fn begin_frame_attempt(
        &mut self,
        entity: Entity,
        incarnation: WindowIncarnation,
        target: IRect,
        now: Duration,
        correction: bool,
        postponed: bool,
    ) -> bool {
        if postponed {
            // The desktop cannot answer for this window right now (the overview is
            // up, or discovery has not finished). Spool keeps trying — the write
            // still happens — but nothing is charged and nothing is judged, so a
            // suspension can never be mistaken for a failed realization and
            // aligned away (ADR 0011).
            return true;
        }
        let round = self
            .frame_convergence
            .entry(entity)
            .or_insert_with(|| FrameConvergence::new(target, Some(incarnation)));
        if round.target != target || round.incarnation != Some(incarnation) {
            let realized = round.realized_intent.clone();
            *round = FrameConvergence::new(target, Some(incarnation));
            round.realized_intent = realized;
        }
        if round.blocked || round.confirmed {
            return false;
        }
        if round.active {
            return !correction;
        }
        if round.attempts >= MAX_FRAME_ATTEMPTS {
            return false;
        }
        round.attempts += 1;
        round.active = true;
        round.issued_at = now;
        round.next_checkpoint = 0;
        true
    }

    pub(crate) fn finish_frame_attempt(&mut self, entity: Entity, target: IRect, blocked: bool) {
        if let Some(round) = self.frame_convergence.get_mut(&entity)
            && round.target == target
        {
            round.active = false;
            round.blocked |= blocked;
        }
    }

    /// The monotonic clock the frame rounds are measured against, for callers
    /// that record when they gave up on a target.
    pub(crate) fn elapsed(&self) -> Duration {
        self.elapsed
    }

    /// Whether the resolved width this round is bound to changed since the
    /// previous bind: the gate for letting the authored width follow the display.
    ///
    /// It asks [`IntentTicket::resolves_a_newer_width_than`], which compares the
    /// *resolved slot* rather than the authored intent revision, so a viewport
    /// change re-resolving the same intent to a slot the window cannot reach is
    /// judged like an edit. External displacement never changes the resolved slot,
    /// so it still may not rewrite the authored width.
    pub(crate) fn unrealized_edit(&self, entity: Entity) -> bool {
        self.field_changed(entity, IntentTicket::resolves_a_newer_width_than)
    }

    /// The same gate for the stack item's height: only the item whose weight was
    /// edited follows the display, never a neighbour that merely shares the
    /// column's height revision.
    pub(crate) fn unrealized_height_edit(&self, entity: Entity) -> bool {
        self.field_changed(entity, IntentTicket::edits_a_newer_item_height_than)
    }

    /// Whether the round's bound edit is newer than the edit the previous bind
    /// carried for the same column.
    ///
    /// This is the alignment gate for an authored field, and it is deliberately
    /// about the *edit* rather than about confirmed history: a round that was
    /// dropped and rebuilt (startup defaults, a Space reassignment) must not make
    /// an untouched weight look like a failed edit, and a correction or a drift
    /// never edits the authored value at all.
    fn field_changed(
        &self,
        entity: Entity,
        differs: impl Fn(&IntentTicket, &IntentTicket) -> bool,
    ) -> bool {
        let Some(round) = self.frame_convergence.get(&entity) else {
            return false;
        };
        let Some(current) = round.intent.as_ref() else {
            return false;
        };
        let Some(previous) = self.last_bound_intent.get(&entity) else {
            return false;
        };
        differs(previous, current)
    }

    /// Whether the judgement of a round is suspended: the grace period measures
    /// time during which realization was possible, not wall time (ADR 0011).
    fn due_frame_checks(&mut self, postponed: bool) -> Vec<Entity> {
        if postponed {
            return Vec::new();
        }
        let mut due = Vec::new();
        for (entity, round) in &mut self.frame_convergence {
            let elapsed = self.elapsed.saturating_sub(round.issued_at);
            let mut ready = false;
            while round.next_checkpoint < FRAME_CHECKPOINTS.len()
                && elapsed >= FRAME_CHECKPOINTS[round.next_checkpoint]
            {
                round.next_checkpoint += 1;
                ready = true;
            }
            if ready {
                due.push(*entity);
            }
        }
        due
    }
}

#[derive(Debug, Default)]
struct SyncRequest {
    /// A full sweep was asked for by name: a manual `reconcile-windows`, or the
    /// suspension protocol confirming an absence it already suspects.
    all: bool,
    /// The heartbeat, or an event that says something may have changed
    /// everywhere rather than which window did. This is the expensive one — it
    /// reads every tracked application's accessibility window list — so
    /// `automatic_reconcile = false` drops heartbeat/mouse-up sweeps only;
    /// structural events and explicit requests still sweep.
    sweep: bool,
    /// Read every live window's frame back and re-resolve focus. Cheap, and what
    /// the heartbeat is for: it catches drift whose notification never arrived.
    /// The option does not drop this, only the per-application sweep.
    frames: bool,
    pids: HashSet<Pid>,
    frame_ids: HashSet<WinID>,
    checkpoint_only_ids: HashSet<WinID>,
}

impl SyncRequest {
    fn collect(messages: &mut MessageReader<Event>, heartbeat: bool, automatic: bool) -> Self {
        Self::collect_from(messages.read(), heartbeat, automatic)
    }

    /// The classification itself, over events rather than a reader, so what
    /// each event asks for can be tested without a world.
    fn collect_from<'a>(
        events: impl IntoIterator<Item = &'a Event>,
        heartbeat: bool,
        automatic: bool,
    ) -> Self {
        let mut request = Self {
            // The heartbeat is the expensive pass only while reconciliation is
            // automatic; its cheap pass runs either way.
            sweep: heartbeat && automatic,
            frames: heartbeat,
            ..Self::default()
        };
        for event in events {
            match event {
                Event::ReconcileWindows { scope } => match scope {
                    ReconcileScope::Application(pid) => {
                        request.pids.insert(*pid);
                    }
                    ReconcileScope::All => request.all = true,
                },
                Event::WindowFocused(observation) => {
                    if let Some(pid) = observation.pid {
                        request.pids.insert(pid);
                    } else {
                        // Focus moved and the observation cannot say whose. That
                        // is a reason to re-resolve focus and read frames, not
                        // to read every application's window list.
                        request.frames = true;
                    }
                }
                Event::WindowMoved { window_id, .. } | Event::WindowResized { window_id, .. } => {
                    request.frame_ids.insert(*window_id);
                }
                Event::ApplicationActivated { pid }
                | Event::ApplicationDeactivated { pid }
                | Event::ApplicationVisible { pid }
                | Event::ApplicationHidden { pid } => {
                    request.pids.insert(*pid);
                }
                Event::WindowDestroyed {
                    incarnation: None, ..
                }
                | Event::SpaceChanged
                | Event::SpaceDestroyed { .. }
                | Event::MissionControlExit
                | Event::DisplayChanged
                | Event::SystemWoke { .. } => request.sweep = true,
                Event::MouseUp { .. } => request.sweep |= automatic,
                _ => {}
            }
        }
        if request.sweeps() {
            request.frames = true;
        }
        request
    }

    /// Whether this request covers every application.
    fn sweeps(&self) -> bool {
        self.all || self.sweep
    }

    fn is_empty(&self) -> bool {
        !self.sweeps() && !self.frames && self.pids.is_empty() && self.frame_ids.is_empty()
    }

    fn lifecycle_requested(&self) -> bool {
        self.sweeps() || !self.pids.is_empty()
    }

    fn includes_application(&self, pid: Pid) -> bool {
        self.sweeps() || self.pids.contains(&pid)
    }
}

#[derive(Default)]
struct LifecycleAudit {
    window_server: Option<HashMap<WinID, Pid>>,
    ax_absent: HashSet<Entity>,
    confirmed: HashSet<Entity>,
    retiring: HashSet<Entity>,
    actions: Vec<LifecycleAction>,
}

enum LifecycleAction {
    Resume(Entity, bool),
    Suspend(Entity, bool),
    Destroy(Entity),
    Spawn(Entity, Vec<Window>),
    RetireApplication(Entity),
}

impl LifecycleAction {
    fn priority(&self) -> u8 {
        match self {
            Self::Resume(..) | Self::Suspend(..) => 0,
            Self::Destroy(_) => 1,
            Self::Spawn(..) => 2,
            Self::RetireApplication(_) => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct WindowKey {
    id: WinID,
    incarnation: WindowIncarnation,
}

struct ApplicationInventory<'a> {
    entity: Entity,
    pid: Pid,
    buckets: &'a HashMap<WinID, HashSet<WindowKey>>,
    complete: bool,
}

impl WindowKey {
    fn new(window: &Window) -> Self {
        Self {
            id: window.id(),
            incarnation: window.incarnation(),
        }
    }
}

fn inventory_buckets(
    identities: Vec<(WinID, WindowIncarnation)>,
    application: Entity,
    sync: &WindowStateSync,
) -> HashMap<WinID, HashSet<WindowKey>> {
    let mut buckets = HashMap::<WinID, HashSet<WindowKey>>::new();
    for (id, incarnation) in identities {
        let key = WindowKey { id, incarnation };
        if !sync.is_key_retired(application, key) {
            buckets.entry(id).or_default().insert(key);
        }
    }
    buckets
}

impl LifecycleAudit {
    fn contains_window(&self, window_id: WinID, pid: Pid) -> bool {
        self.window_server
            .as_ref()
            .is_some_and(|windows| windows.get(&window_id) == Some(&pid))
    }

    fn record_discovered(
        &mut self,
        application: Entity,
        pid: Pid,
        candidates: Vec<Window>,
        buckets: &HashMap<WinID, HashSet<WindowKey>>,
        tracked: &HashMap<WindowKey, Entity>,
        sync: &mut WindowStateSync,
    ) {
        let mut discovered_ids = HashSet::new();
        let discovered = candidates
            .into_iter()
            .filter(|window| {
                let key = WindowKey::new(window);
                let unique_identity = buckets
                    .get(&key.id)
                    .is_some_and(|keys| keys.len() == 1 && keys.contains(&key));
                let conflicting_tracked = tracked.iter().any(|(tracked_key, entity)| {
                    tracked_key.id == key.id
                        && *tracked_key != key
                        && !self.retiring.contains(entity)
                });
                self.contains_window(window.id(), pid)
                    && unique_identity
                    && !conflicting_tracked
                    && !tracked.contains_key(&key)
                    && !sync.is_key_retired(application, key)
                    && discovered_ids.insert(key.id)
            })
            .collect::<Vec<_>>();
        if !discovered.is_empty() {
            debug!(
                pid,
                count = discovered.len(),
                "window-state audit found windows"
            );
            for replacement in &discovered {
                let replacement_key = WindowKey::new(replacement);
                for (tracked_key, entity) in tracked {
                    if tracked_key.id != replacement_key.id
                        || tracked_key.incarnation == replacement_key.incarnation
                    {
                        continue;
                    }
                    retire_tracked_window(application, *tracked_key, *entity, sync, self);
                }
            }
            self.actions
                .push(LifecycleAction::Spawn(application, discovered));
        }
    }
}

/// How long an unresolved departure may keep its presentation slot and Bar
/// icon. Deliberately the same bound as the native intake
/// grace: this is the existing bounded lifecycle window, not a second timer.
const PRESENTATION_HOLD: Duration = super::handover::ADMISSION_GRACE;

/// Whether a suspended window is still a presentation subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnavailablePhase {
    /// Unusable for native operations, but not established as removed. The
    /// layout slot and Bar icon stay, so a cross-surface transition never
    /// publishes a temporary absence.
    ///
    /// `observed` is the instant of the **first** suspension of this entity and
    /// is never renewed. `bounded` records whether that first departure already
    /// showed the native surface gone, which is what puts an end to the hold:
    /// the hold ends at `observed + PRESENTATION_HOLD`, computed from the first
    /// departure rather than re-armed by later observations. A hold with live
    /// surface evidence behind it stays until the audit resumes or retires the
    /// window, which is what keeps a hidden Space's and a minimized window's
    /// icon in place.
    Provisional { observed: Duration, bounded: bool },
    /// Confirmed not presented. The ordinary removal rules apply to the slot
    /// and icon. The departure instant is kept: a retirement
    /// decided after this point must still measure from the first observation
    /// rather than starting a second clock.
    Absent { observed: Duration },
}

impl UnavailablePhase {
    /// The phase one suspension request leaves behind. Neither the first
    /// departure timestamp nor the boundedness is ever revised: a later
    /// tightening observation cannot extend a hold that already began.
    fn after_suspension_request(self, surface_absent: bool) -> Self {
        match self {
            Self::Provisional {
                observed,
                bounded: false,
            } if surface_absent => Self::Provisional {
                observed,
                bounded: true,
            },
            unchanged => unchanged,
        }
    }

    fn is_absent(self) -> bool {
        matches!(self, Self::Absent { .. })
    }

    /// The first instant this entity was seen departing. Retained through every
    /// phase, including a confirmed absence, so one departure always has one
    /// clock.
    fn epoch(self) -> Duration {
        match self {
            Self::Provisional { observed, .. } | Self::Absent { observed } => observed,
        }
    }

    /// Whether the projection slot and Bar icon are removed.
    ///
    /// Only a departure whose first observation already showed the native
    /// surface gone is bounded this way. A hold backed by a still-reported
    /// surface keeps the slot and icon (the hidden-Space and minimized cases),
    /// which is the behaviour this projection already had.
    fn slot_expires_at(self, now: Duration, epoch: Duration, extended: bool) -> bool {
        match self {
            Self::Absent { .. } => true,
            Self::Provisional { bounded, .. } => {
                bounded && !extended && now >= epoch.saturating_add(PRESENTATION_HOLD)
            }
        }
    }
}

/// The AX window is no longer usable, but `CoreGraphics` has not yet confirmed
/// that its identity was destroyed. Retained layout membership is restoration
/// data; a confirmed non-presented surface no longer occupies a tile or Bar icon.
#[derive(Component, Debug)]
pub(crate) struct WindowUnavailable {
    phase: UnavailablePhase,
    confirmation: Timer,
}

impl WindowUnavailable {
    pub(crate) fn suspended(previous: Option<&Self>, surface_absent: bool, now: Duration) -> Self {
        let phase = previous.map_or(
            UnavailablePhase::Provisional {
                observed: now,
                bounded: surface_absent,
            },
            |state| state.phase.after_suspension_request(surface_absent),
        );
        Self {
            phase,
            // A repeated suspension continues the existing confirmation window
            // instead of restarting it.
            confirmation: previous.map_or_else(
                || Timer::new(CONFIRMATION_DELAY, TimerMode::Once),
                |state| state.confirmation.clone(),
            ),
        }
    }

    /// The first instant this entity was seen departing, if it has been
    /// suspended. Retained through every phase, so a retirement decided later
    /// reuses this clock.
    pub(crate) fn suspended_at(&self) -> Duration {
        self.phase.epoch()
    }

    #[cfg(test)]
    pub(crate) fn absent_for_test() -> Self {
        Self {
            phase: UnavailablePhase::Absent {
                observed: Duration::ZERO,
            },
            confirmation: Timer::new(Duration::from_millis(250), TimerMode::Once),
        }
    }

    /// Whether the window is confirmed gone. Only this removes its projection
    /// slot and Bar icon; a provisional hold keeps both.
    pub(crate) fn excludes_from_layout_projection(&self) -> bool {
        self.phase.is_absent()
    }
}

type ReconcileWindowData = (
    Entity,
    &'static mut Window,
    &'static ChildOf,
    Option<&'static mut WindowUnavailable>,
    &'static mut Position,
    &'static mut Bounds,
    &'static mut DesiredWindowFrame,
    &'static mut PresentedWindowFrame,
    Option<&'static mut ObservedWindowFrame>,
    Has<Floating>,
    Option<&'static WindowVisibility>,
    (
        Has<WindowDefaultsPending>,
        Has<RepositionMarker>,
        Has<ResizeMarker>,
        Has<WindowFrameMotion>,
        Has<WindowSpaceReassignmentPending>,
    ),
    Option<&'static WindowFrameProjectionHold>,
    Option<&'static WindowFrameProjectionRevision>,
);

/// Computes the members whose independent-column projection depends on an
/// observed width anchor that is no longer available.
///
/// Render and reconcile must answer this question from the same layout rule.
/// The optional excluded entity models the frame read that just failed before
/// its removal command has been applied.
fn withheld_projection_members<'a>(
    strips: impl Iterator<Item = &'a LayoutStrip>,
    frames: &HashMap<Entity, IRect>,
    observed_frames: &HashMap<Entity, IRect>,
    excluded_observation: Option<Entity>,
) -> HashSet<Entity> {
    strips
        .flat_map(|strip| {
            strip.projection_withheld_members(&|entity| frames.get(&entity).copied(), &|entity| {
                if Some(entity) == excluded_observation {
                    None
                } else {
                    observed_frames.get(&entity).copied()
                }
            })
        })
        .collect()
}

#[cfg(test)]
#[derive(Resource, Clone, Copy, Default)]
pub(crate) enum ReconcileFrameIteration {
    #[default]
    Forward,
    Reverse,
}

#[derive(SystemParam)]
pub(crate) struct ReconcileState<'w, 's> {
    applications: Query<'w, 's, (Entity, &'static mut Application)>,
    windows: Query<'w, 's, ReconcileWindowData>,
    workspaces: Query<'w, 's, &'static mut LayoutStrip, Without<Window>>,
    fullscreen: Query<'w, 's, Entity, With<NativeFullscreen>>,
    focus: ResMut<'w, FocusCoordinator>,
    focused: super::params::ConfirmedFocus<'w, 's>,
    mission_control: Res<'w, MissionControlActive>,
    admissions: ResMut<'w, super::handover::SurfaceAdmissions>,
    initializing: Option<Res<'w, Initializing>>,
    settling: Res<'w, WindowGeometrySettling>,
    topology: Res<'w, super::topology::NativeTopology>,
    alignments: ResMut<'w, super::alignment::RealizationAlignments>,
    refusals: Query<'w, 's, &'static super::alignment::FrameWriteRefused>,
    native_moves: Query<'w, 's, (), bevy::ecs::query::With<super::native_space::NativeMoveOwner>>,
    #[cfg(test)]
    frame_iteration: Option<Res<'w, ReconcileFrameIteration>>,
}

impl ReconcileState<'_, '_> {
    #[allow(clippy::too_many_lines)]
    fn audit_lifecycle(
        &mut self,
        request: &SyncRequest,
        window_manager: &WindowManager,
        config: &Config,
        now: Duration,
        sync: &mut WindowStateSync,
        commands: &mut Commands,
    ) -> LifecycleAudit {
        let window_server = if request.lifecycle_requested() {
            window_manager.window_owners_in_session()
        } else {
            None
        };
        if request.lifecycle_requested() && window_server.is_none() {
            warn!("window lifecycle audit skipped: unable to read the WindowServer inventory");
        }
        let mut audit = LifecycleAudit {
            window_server,
            ..LifecycleAudit::default()
        };

        for (app_entity, mut app) in &mut self.applications {
            let pid = app.pid();
            if !request.includes_application(pid) {
                continue;
            }
            match app.is_running() {
                Ok(false) => {
                    retire_application(app_entity, &mut self.windows, sync, &mut audit);
                    continue;
                }
                Ok(true) => {}
                Err(error) => {
                    warn!(pid, %error, "application liveness audit failed open");
                }
            }
            // Reading the window list and subscribing to notifications are two
            // facts: existence and freshness. A subscription that cannot be
            // registered must not stop the read, and a deferred read already
            // defers the application below.
            let can_probe = sync.application_ax_ready(app_entity);
            if audit.window_server.is_none() {
                continue;
            }
            let inventory = can_probe
                .then(|| refresh_application_inventory(app_entity, &app, config, sync))
                .flatten();
            if can_probe && sync.application_observer_due(app_entity) {
                refresh_application_observer(app_entity, &mut app, sync);
            }
            let Some(inventory) = inventory else {
                suspend_windows_missing_from_window_server(
                    app_entity,
                    pid,
                    &mut self.windows,
                    sync,
                    &mut audit,
                );
                continue;
            };
            let buckets = inventory_buckets(inventory.identities, app_entity, sync);
            if !inventory.complete {
                debug!(
                    pid,
                    "AX window inventory incomplete; destructive absence decisions deferred"
                );
            }
            let tracked = audit_application_windows(
                ApplicationInventory {
                    entity: app_entity,
                    pid,
                    buckets: &buckets,
                    complete: inventory.complete,
                },
                &mut app,
                &mut self.windows,
                sync,
                &mut audit,
            );
            audit.record_discovered(
                app_entity,
                pid,
                inventory.candidates,
                &buckets,
                &tracked,
                sync,
            );
        }

        if request.sweeps() {
            let live_applications = self
                .applications
                .iter()
                .map(|(entity, _)| entity)
                .collect::<HashSet<_>>();
            sync.retain_applications(&live_applications);
            let live_windows = self
                .windows
                .iter()
                .map(|(entity, ..)| entity)
                .collect::<HashSet<_>>();
            sync.window_observers
                .retain(|entity| live_windows.contains(entity));
            sync.frame_convergence
                .retain(|entity, _| live_windows.contains(entity));
        }
        self.exclude_nonpresented_surfaces(&mut audit, window_manager);
        self.apply_lifecycle_actions(&mut audit, now, commands);
        audit
    }

    fn exclude_nonpresented_surfaces(
        &mut self,
        audit: &mut LifecycleAudit,
        manager: &WindowManager,
    ) {
        if audit.ax_absent.is_empty() || self.mission_control.0 {
            return;
        }
        let mut memberships = None;
        let mut presented = HashMap::new();
        for entity in std::mem::take(&mut audit.ax_absent) {
            let Ok((
                _,
                window,
                _,
                unavailable,
                _,
                _,
                _,
                _,
                _,
                _,
                visibility,
                (_, _, _, _, reassigned),
                _,
                _,
            )) = self.windows.get_mut(entity)
            else {
                continue;
            };
            if visibility.is_some()
                || reassigned
                || self.native_moves.contains(entity)
                || unavailable
                    .as_deref()
                    .is_some_and(WindowUnavailable::excludes_from_layout_projection)
            {
                continue;
            }
            let Ok(memberships) =
                memberships.get_or_insert_with(|| self.topology.observe_memberships(manager))
            else {
                continue;
            };
            let Some(space) = memberships.unique_space(window.id()) else {
                continue;
            };
            // A complete AX enumeration omits a sibling surface whose Space is
            // not the one macOS is showing: the read succeeds, no element is
            // unreadable, and the window is simply not among `AXWindows`. That
            // omission is not evidence about *this* window only when everything
            // else still agrees it is there — its retained control target still
            // names its own window, the strip that owns it in layout really is
            // its one unique native Space, that Space is attached to exactly one
            // connected display, and that display is positively showing some
            // *other* Space. An unknown visibility is not a hidden Space, and a
            // window whose owning strip disagrees with its native membership is
            // unresolved rather than qualified.
            //
            // A withdrawn tab lives in the *visible* Space, so it keeps the
            // presentation-list rule below, which only ever tightens a visible
            // Space.
            if !self.topology.is_fullscreen(space)
                && let Some(display_id) = self.topology.attached_display_for_space(space)
                && self
                    .topology
                    .visible_space(display_id)
                    .is_some_and(|visible| visible != space)
                && self
                    .workspaces
                    .iter()
                    .any(|strip| strip.id() == space && strip.contains(entity))
                && window.is_presenting().unwrap_or(false)
            {
                debug!(
                    window_id = window.id(),
                    space_id = space,
                    "AX omission is not evidence for a window on an attached, hidden Space"
                );
                audit.actions.retain(|action| {
                    !matches!(action, LifecycleAction::Suspend(target, _) if *target == entity)
                });
                audit.confirmed.insert(entity);
                // A confirmed absence never reached this branch: the guard above
                // skips it. So the only hold that can be released is provisional.
                if unavailable.is_some() {
                    audit.actions.push(LifecycleAction::Resume(entity, false));
                }
                continue;
            }
            if self.topology.visible_display_for_space(space).is_none()
                || self.topology.is_fullscreen(space)
            {
                continue;
            }
            let ids = presented.entry(space).or_insert_with(|| {
                // An empty Space is `Ok(vec![])`; `None` here means the read
                // itself failed, which is not evidence of absence.
                manager
                    .presentation_windows_in_workspace(space)
                    .ok()
                    .map(|ids| ids.into_iter().collect::<HashSet<_>>())
            });
            if ids.as_ref().is_some_and(|ids| !ids.contains(&window.id())) {
                request_suspension(audit, entity, unavailable.as_deref(), true);
            }
        }
    }

    fn apply_lifecycle_actions(
        &mut self,
        audit: &mut LifecycleAudit,
        now: Duration,
        commands: &mut Commands,
    ) {
        audit.actions.sort_by_key(LifecycleAction::priority);
        for action in audit.actions.drain(..) {
            match action {
                LifecycleAction::Resume(entity, layout_projection_invalidated) => resume_window(
                    entity,
                    layout_projection_invalidated,
                    &mut self.workspaces,
                    commands,
                ),
                LifecycleAction::Suspend(entity, invalidate_layout_projection) => {
                    suspend_window(
                        entity,
                        invalidate_layout_projection,
                        now,
                        &mut self.windows,
                        &mut self.workspaces,
                        &mut self.focus,
                        commands,
                    );
                }
                LifecycleAction::Destroy(entity) => {
                    let Ok((_, window, parent, unavailable, ..)) = self.windows.get_mut(entity)
                    else {
                        continue;
                    };
                    let window_id = window.id();
                    let incarnation = window.incarnation();
                    // One departure, one clock. If a suspension already
                    // recorded when this entity was first seen departing, the
                    // deferred disposal measures from that same instant rather
                    // than starting a fresh grace period of its own.
                    let departure = unavailable
                        .as_deref()
                        .map_or(now, |state| state.suspended_at().min(now));
                    if self.admissions.defer_retirement(
                        entity,
                        &window,
                        crate::events::DestroySource::Reconciliation,
                        departure,
                    ) {
                        continue;
                    }
                    if let Ok((_, mut app)) = self.applications.get_mut(parent.parent()) {
                        app.unobserve_window(&window);
                    }
                    self.focus.observe(FocusSignal::Invalidated { entity });
                    self.focus.forget(entity);
                    if let Ok(mut entity_commands) = commands.get_entity(entity) {
                        entity_commands.try_despawn();
                    }
                    // Preserve the public lifecycle event after the exact
                    // Entity has been retired. The incarnation token makes
                    // this delayed notification harmless if the ID is reused.
                    commands.trigger(SendMessageTrigger(Event::WindowDestroyed {
                        window_id,
                        source: crate::events::DestroySource::Reconciliation,
                        incarnation: Some(incarnation),
                    }));
                }
                LifecycleAction::Spawn(application, windows) => {
                    commands.trigger(SpawnWindowTrigger::for_application(application, windows));
                }
                LifecycleAction::RetireApplication(entity) => {
                    if let Ok(mut entity_commands) = commands.get_entity(entity) {
                        entity_commands.try_despawn();
                    }
                }
            }
        }
    }

    fn audit_frontmost_focus(
        &mut self,
        request: &SyncRequest,
        sync: &mut WindowStateSync,
        commands: &mut Commands,
    ) {
        let snapshot = self.focus.snapshot();
        let preferred_window = snapshot
            .requested_entity()
            .or_else(|| snapshot.confirmed_entity());
        let preferred_application = preferred_window.and_then(|entity| {
            self.windows
                .get_mut(entity)
                .ok()
                .map(|(_, _, parent, ..)| parent.parent())
        });
        let mut selected = None;
        for (app_entity, app) in &mut self.applications {
            let pid = app.pid();
            if !request.includes_application(pid)
                || sync.application_ax_retries.contains_key(&app_entity)
                || !app.is_frontmost()
            {
                continue;
            }
            let candidate = (app_entity, pid, app.focused_window_id());
            if Some(app_entity) == preferred_application {
                selected = Some(candidate);
                break;
            }
            selected.get_or_insert(candidate);
        }
        let Some((app_entity, pid, focused_window)) = selected else {
            if request.sweeps() {
                sync.focus_absent.clear();
            }
            return;
        };
        if request.sweeps() {
            sync.focus_absent.retain(|entity, _| *entity == app_entity);
        }
        let window_id = match focused_window {
            Ok(window_id) => {
                sync.focus_absent.remove(&app_entity);
                window_id
            }
            Err(error) if focus_read_is_unreadable(&error) => {
                let previous = sync.focus_absent.insert(app_entity, snapshot);
                if previous != Some(snapshot)
                    && snapshot.confirmed_entity().is_some()
                    && snapshot.needs_resolution(pid)
                {
                    debug!(pid, "window-state audit found no focused window");
                    commands.trigger(SendMessageTrigger(Event::FocusRevalidationRequested {
                        pid,
                        source: FocusSource::StateSync,
                    }));
                }
                return;
            }
            Err(error) => {
                debug!(pid, %error, "window-state audit could not observe focus");
                return;
            }
        };

        let tracked_entity = self
            .windows
            .iter_mut()
            .filter_map(|(entity, window, parent, unavailable, ..)| {
                (parent.parent() == app_entity && window.id() == window_id && unavailable.is_none())
                    .then_some(entity)
            })
            .min_by_key(|entity| Some(*entity) != snapshot.confirmed_entity());
        if !self
            .focus
            .snapshot()
            .needs_revalidation(pid, window_id, tracked_entity)
        {
            return;
        }

        debug!(pid, window_id, "window-state audit found focus drift");
        commands.trigger(SendMessageTrigger(Event::FocusRevalidationRequested {
            pid,
            source: FocusSource::StateSync,
        }));
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one audit pass keeps each window's observation, correction request, and publication contiguous"
    )]
    fn reconcile_frames(
        &mut self,
        request: &SyncRequest,
        audit: &LifecycleAudit,
        sync: &mut WindowStateSync,
        commands: &mut Commands,
        postponed: bool,
    ) {
        #[derive(Clone, Copy)]
        enum FrameRead {
            Observed(IRect),
            Failed,
        }

        #[derive(Clone, Copy)]
        #[allow(
            clippy::struct_excessive_bools,
            reason = "the fields are independent gates over the same precomputed frame decision"
        )]
        struct PreparedFrame {
            frame: IRect,
            reprojection_pending: bool,
            projection_blocked: bool,
            can_adopt_frame: bool,
            inactive_tab: bool,
        }

        let height_participants = self
            .windows
            .iter()
            .filter_map(|row| {
                (row.3
                    .is_none_or(|state| !state.excludes_from_layout_projection())
                    && !row.11.4)
                    .then_some(row.0)
            })
            .collect::<HashSet<_>>();
        let projection_frames = self
            .windows
            .iter()
            .filter_map(|row| {
                let unavailable = row
                    .3
                    .as_ref()
                    .is_some_and(|state| state.excludes_from_layout_projection());
                if unavailable || row.9 || row.11.4 {
                    return None;
                }
                checked_window_frame(row.4.0, row.5.0).map(|frame| (row.0, frame))
            })
            .collect::<HashMap<_, _>>();
        let stored_observed_projection_frames = self
            .windows
            .iter()
            .filter_map(|row| row.8.as_ref().map(|observed| (row.0, observed.0)))
            .collect::<HashMap<_, _>>();
        let held_projection_members = self
            .windows
            .iter()
            .filter_map(|row| row.12.is_some().then_some(row.0))
            .collect::<HashSet<_>>();
        let frame_entities = self.windows.iter().map(|row| row.0).collect::<Vec<_>>();
        #[cfg(test)]
        let frame_entities = {
            let mut entities = frame_entities;
            if self
                .frame_iteration
                .as_ref()
                .is_some_and(|order| matches!(order.as_ref(), ReconcileFrameIteration::Reverse))
            {
                entities.reverse();
            }
            entities
        };

        // Phase one: read every live frame before making any confirmation or
        // adoption decision. A later read failure must invalidate an upstream
        // anchor for earlier members in the same tick, regardless of query
        // iteration order.
        let mut frame_reads = HashMap::<Entity, FrameRead>::default();
        for frame_entity in frame_entities.iter().copied() {
            let Ok((
                entity,
                mut window,
                parent,
                unavailable,
                _,
                _,
                _,
                _,
                _,
                _,
                _,
                (defaults_pending, _, _, _, space_reassignment_pending),
                _,
                _,
            )) = self.windows.get_mut(frame_entity)
            else {
                continue;
            };
            let window_id = window.id();
            if sync.application_ax_retries.contains_key(&parent.parent()) {
                continue;
            }
            if defaults_pending {
                sync.frame_convergence.remove(&entity);
                continue;
            }
            let unavailable = unavailable.is_some() && !audit.confirmed.contains(&entity);
            if should_skip_frame(request, audit, entity, window_id, unavailable) {
                if audit.retiring.contains(&entity) {
                    sync.frame_convergence.remove(&entity);
                }
                if unavailable {
                    remove_observed_frame(entity, commands);
                }
                continue;
            }

            let frame = if space_reassignment_pending {
                window.update_frame().inspect_err(|error| {
                    warn!(window_id, %error, "unable to observe transitioning window frame");
                })
            } else {
                window.update_frame().inspect_err(|error| {
                    warn!(window_id, %error, "unable to observe window frame");
                })
            };
            if let Ok(frame) = frame {
                frame_reads.insert(entity, FrameRead::Observed(frame));
            } else {
                remove_observed_frame(entity, commands);
                frame_reads.insert(entity, FrameRead::Failed);
            }
        }

        let mut observed_projection_frames = stored_observed_projection_frames;
        for (&entity, read) in &frame_reads {
            match read {
                FrameRead::Observed(frame) => {
                    observed_projection_frames.insert(entity, *frame);
                }
                FrameRead::Failed => {
                    observed_projection_frames.remove(&entity);
                }
            }
        }
        let withheld = withheld_projection_members(
            self.workspaces.iter(),
            &projection_frames,
            &observed_projection_frames,
            None,
        );
        let height_eligible = |member: Entity| height_participants.contains(&member);
        let native_fullscreen_windows = self.fullscreen.iter().collect::<HashSet<_>>();
        let focused = self.focused.focused();

        // Phase two: derive every entity's readiness from the unified frame and
        // anchor snapshot. Hold insertion is deferred, so downstream members see
        // the same withheld set as the failing upstream, independent of order.
        let mut prepared = HashMap::<Entity, PreparedFrame>::default();
        for frame_entity in frame_entities.iter().copied() {
            let Ok((
                entity,
                window,
                _,
                unavailable,
                _,
                _,
                _,
                _,
                _,
                floating,
                visibility,
                (_, repositioning, resizing, presenting, space_reassignment_pending),
                projection_hold,
                projection_revision,
            )) = self.windows.get_mut(frame_entity)
            else {
                continue;
            };
            let Some(FrameRead::Observed(frame)) = frame_reads.get(&entity) else {
                continue;
            };
            let unavailable = unavailable.is_some() && !audit.confirmed.contains(&entity);
            let projection_revision = projection_revision.map_or(0, |revision| revision.0);
            let upstream_anchor_missing = withheld.contains(&entity);
            if upstream_anchor_missing
                && !floating
                && !unavailable
                && !space_reassignment_pending
                && projection_hold.is_none()
                && !held_projection_members.contains(&entity)
            {
                commands
                    .entity(entity)
                    .try_insert(WindowFrameProjectionHold::new(projection_revision));
            }
            let reprojection_pending = upstream_anchor_missing
                || projection_hold
                    .is_some_and(|hold| hold.requires_reprojection_after(projection_revision));
            let native_fullscreen = native_fullscreen_windows.contains(&entity)
                || window.try_is_full_screen().unwrap_or(true);
            let inactive_tab = !floating
                && self
                    .workspaces
                    .iter()
                    .any(|strip| strip.is_inactive_tab(entity, focused));
            let owning_strip = self.workspaces.iter().find(|strip| strip.contains(entity));
            let projection_blocked = upstream_anchor_missing
                || owning_strip.as_ref().is_some_and(|strip| {
                    strip.index_of(entity).ok().is_none_or(|index| {
                        strip.effective_column_width(index).is_err()
                            || strip
                                .height_projection_is_blocked_for_column(index, &height_eligible)
                    })
                });
            let can_adopt_frame = !projection_blocked
                && !reprojection_pending
                && visibility.is_none()
                && !repositioning
                && !resizing
                && !presenting
                && !native_fullscreen
                && !inactive_tab
                && !self.settling.contains(entity);
            prepared.insert(
                entity,
                PreparedFrame {
                    frame: *frame,
                    reprojection_pending,
                    projection_blocked,
                    can_adopt_frame,
                    inactive_tab,
                },
            );
        }

        // Phase three: execute confirmation, alignment, and adoption against
        // the immutable readiness snapshot above.
        for (
            entity,
            window,
            _,
            _,
            mut position,
            mut bounds,
            mut desired,
            mut presented,
            observed,
            floating,
            _,
            (_, _, _, _, space_reassignment_pending),
            _,
            _,
        ) in &mut self.windows
        {
            let Some(prepared) = prepared.get(&entity).copied() else {
                continue;
            };
            let frame = prepared.frame;
            let window_id = window.id();
            let reprojection_pending = prepared.reprojection_pending;
            let projection_blocked = prepared.projection_blocked;
            let can_adopt_frame = prepared.can_adopt_frame;
            let inactive_tab = prepared.inactive_tab;

            if space_reassignment_pending {
                sync.frame_convergence.remove(&entity);
                if !reprojection_pending {
                    adopt_floating_frame(
                        &mut position,
                        &mut bounds,
                        &mut desired,
                        &mut presented,
                        frame,
                    );
                }
                if let Some(mut observed) = observed {
                    if observed.0 != frame {
                        observed.0 = frame;
                    }
                } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_insert(ObservedWindowFrame(frame));
                }
                continue;
            }

            if inactive_tab {
                commands
                    .entity(entity)
                    .remove::<(WindowFrameCorrection, WindowFrameCommitSuspended)>();
            }
            let owning_strip = self.workspaces.iter().find(|strip| strip.contains(entity));
            if !floating
                && !projection_blocked
                && !reprojection_pending
                && let Some(ticket) = owning_strip.and_then(|strip| strip.intent_ticket(entity))
            {
                sync.bind_frame_intent(entity, window.incarnation(), desired.0, ticket);
            }
            let refusal = self.refusals.get(entity).ok().copied();
            if !floating && can_adopt_frame {
                let target = desired.0;
                if sync.confirm_frame_convergence(entity, frame, target) {
                    if let Ok(mut entity_commands) = commands.get_entity(entity) {
                        entity_commands.try_remove::<WindowFrameCommitSuspended>();
                    }
                } else if let Some(refusal) = refusal
                    && !postponed
                    && (sync.unrealized_edit(entity) || sync.unrealized_height_edit(entity))
                {
                    // The platform answered that this request is invalid for this
                    // window: the authored width follows the display at once, with
                    // no grace period to wait out (ADR 0011).
                    align_unrealized_fields(
                        &mut self.workspaces,
                        &mut self.alignments,
                        entity,
                        frame,
                        super::alignment::AlignmentReason::WriteRefused { code: refusal.code },
                        sync.elapsed(),
                        sync.unrealized_edit(entity),
                        sync.unrealized_height_edit(entity),
                        &height_eligible,
                    );
                    if let Ok(mut entity_commands) = commands.get_entity(entity) {
                        entity_commands.try_remove::<super::alignment::FrameWriteRefused>();
                    }
                } else if !postponed
                    && sync.frame_progress(entity).is_some_and(|progress| {
                        // The grace period is the whole readback sequence: the
                        // authored value follows the display once the last
                        // checkpoint has passed and the window has kept showing
                        // something else (ADR 0011).
                        progress.blocked && !progress.checks_pending
                    })
                    && (sync.unrealized_edit(entity) || sync.unrealized_height_edit(entity))
                {
                    // The round is over: the target was never reached and the code
                    // has stopped trying. If the window keeps showing the same
                    // value, the authored width follows the display so state and
                    // display agree again (ADR 0011). A value the window is still
                    // moving away from is not an observation, and a field the
                    // previous pass already aligned is already equal to it.
                    let stable = observed
                        .as_ref()
                        .is_some_and(|observed| observed.0 == frame);
                    if stable {
                        align_unrealized_fields(
                            &mut self.workspaces,
                            &mut self.alignments,
                            entity,
                            frame,
                            super::alignment::AlignmentReason::NotRealizedWithinGrace,
                            sync.elapsed(),
                            sync.unrealized_edit(entity),
                            sync.unrealized_height_edit(entity),
                            &height_eligible,
                        );
                    }
                } else if postponed {
                    // A refusal that arrives while the session is suspended is
                    // about the suspension, not about the request. It is dropped
                    // rather than kept, and the round answers again from a fresh
                    // attempt once the suspension ends (ADR 0011).
                    if let Ok(mut entity_commands) = commands.get_entity(entity) {
                        entity_commands.try_remove::<super::alignment::FrameWriteRefused>();
                    }
                } else if !request.checkpoint_only_ids.contains(&window_id)
                    && let Ok(mut entity_commands) = commands.get_entity(entity)
                {
                    entity_commands.try_insert(WindowFrameCorrection(target));
                }
            } else if floating {
                sync.frame_convergence.remove(&entity);
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_remove::<(
                        WindowFrameCommitSuspended,
                        super::alignment::FrameWriteRefused,
                    )>();
                }
            }

            if let Some(mut observed) = observed {
                if observed.0 != frame {
                    observed.0 = frame;
                }
            } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
                entity_commands.try_insert(ObservedWindowFrame(frame));
            }

            if floating && can_adopt_frame {
                adopt_floating_frame(
                    &mut position,
                    &mut bounds,
                    &mut desired,
                    &mut presented,
                    frame,
                );
            }
        }
    }
}

/// Reconciles the macOS window inventory with ECS. Query failures are
/// deliberately fail-open: absence is actionable only when both AX and the
/// full `WindowServer` session inventory succeeded.
pub(crate) fn reconcile_windows(
    mut messages: MessageReader<Event>,
    mut state: ReconcileState,
    window_manager: Res<WindowManager>,
    config: Res<Config>,
    time: Res<Time>,
    mut sync: ResMut<WindowStateSync>,
    mut commands: Commands,
) {
    // The heartbeat always reads frames; collect gates only its full sweep.
    let heartbeat = sync.tick(time.delta());
    // A suspension postpones the failure and timeout checks; it does not stop the
    // attempt (ADR 0011). Exit is not a suspension: admission refuses everything.
    let postponed = state.mission_control.0 || state.initializing.is_some();
    let automatic = config.automatic_reconcile();
    let mut request = SyncRequest::collect(&mut messages, heartbeat, automatic);
    for entity in sync.due_frame_checks(postponed) {
        if let Ok((_, window, ..)) = state.windows.get(entity) {
            let id = window.id();
            if !request.all && !request.frame_ids.contains(&id) {
                request.checkpoint_only_ids.insert(id);
            }
            request.frame_ids.insert(id);
        }
    }
    if request.is_empty() {
        return;
    }

    let focus_audit_enabled = state.initializing.is_none() && !state.mission_control.0;
    let audit = state.audit_lifecycle(
        &request,
        &window_manager,
        &config,
        time.elapsed(),
        &mut sync,
        &mut commands,
    );
    // Mouse-up and Space signals request a full lifecycle pass immediately,
    // while AX focus may still lag the direct interaction evidence. Audit
    // focus only after the heartbeat debounce or an application-scoped signal.
    if (request.frames || !request.pids.is_empty()) && focus_audit_enabled {
        state.audit_frontmost_focus(&request, &mut sync, &mut commands);
    }
    state.reconcile_frames(&request, &audit, &mut sync, &mut commands, postponed);
}

/// Registers the application's notifications, if it is worth asking now.
///
/// This is a freshness concern and never gates the window list: a subscription
/// that fails backs off on its own clock and the audit keeps reading. That
/// separation is what makes a slow application's windows discoverable at all
/// (see `docs/research/ax-reliability-2026-09-17.md`).
fn refresh_application_observer(entity: Entity, app: &mut Application, sync: &mut WindowStateSync) {
    let pid = app.pid();
    if sync.application_observers.contains(&entity) {
        return;
    }
    match app.observe() {
        Ok(true) => {
            sync.application_observers.insert(entity);
            sync.application_observer_registered(entity, app);
        }
        Ok(false) => {
            debug!(pid, "application observer registration remains incomplete");
        }
        Err(error) => {
            if !sync.defer_application_observer(entity, app, &error) {
                warn!(pid, %error, "unable to refresh application observers");
            }
        }
    }
}

fn refresh_application_inventory(
    entity: Entity,
    app: &Application,
    config: &Config,
    sync: &mut WindowStateSync,
) -> Option<ApplicationWindowInventory> {
    match app.window_inventory(config) {
        Ok(inventory) => {
            sync.application_ax_recovered(entity, app);
            Some(inventory)
        }
        Err(error) => {
            if !sync.defer_application_ax(entity, app, &error) {
                warn!(pid = app.pid(), %error, "window reconciliation skipped application");
            }
            None
        }
    }
}

fn retire_application(
    application: Entity,
    windows: &mut Query<ReconcileWindowData>,
    sync: &mut WindowStateSync,
    audit: &mut LifecycleAudit,
) {
    debug!(
        ?application,
        "window-state audit found terminated application"
    );
    sync.forget_application(application);
    for (entity, _, parent, ..) in windows.iter_mut() {
        if parent.parent() != application || !audit.retiring.insert(entity) {
            continue;
        }
        sync.frame_convergence.remove(&entity);
        sync.window_observers.remove(&entity);
    }
    audit
        .actions
        .push(LifecycleAction::RetireApplication(application));
}

fn retire_tracked_window(
    application: Entity,
    key: WindowKey,
    entity: Entity,
    sync: &mut WindowStateSync,
    audit: &mut LifecycleAudit,
) {
    sync.retired_window_incarnations.insert((application, key));
    if audit.retiring.insert(entity) {
        sync.frame_convergence.remove(&entity);
        sync.window_observers.remove(&entity);
        audit.actions.push(LifecycleAction::Destroy(entity));
    }
}

fn audit_application_windows(
    inventory: ApplicationInventory<'_>,
    app: &mut Application,
    windows: &mut Query<ReconcileWindowData>,
    sync: &mut WindowStateSync,
    audit: &mut LifecycleAudit,
) -> HashMap<WindowKey, Entity> {
    let mut tracked = HashMap::new();
    for (entity, window, parent, unavailable, ..) in windows.iter_mut() {
        if parent.parent() != inventory.entity {
            continue;
        }
        let window_id = window.id();
        let key = WindowKey::new(&window);
        let surface_present = audit.contains_window(window_id, inventory.pid);
        tracked.insert(key, entity);
        if sync.is_key_retired(inventory.entity, key) {
            retire_tracked_window(inventory.entity, key, entity, sync, audit);
            continue;
        }
        let identities = inventory.buckets.get(&window_id);
        if identities.is_some_and(|keys| keys.len() > 1) {
            debug!(
                window_id,
                pid = inventory.pid,
                ?entity,
                "multiple AX incarnations claim one WindowServer ID; deferring selection"
            );
            request_suspension(audit, entity, unavailable.as_deref(), !surface_present);
            continue;
        }
        let observed_key = identities.and_then(|keys| keys.iter().next()).copied();
        let replaced = observed_key.is_some_and(|observed| observed != key);
        if replaced && inventory.complete {
            debug!(
                window_id,
                pid = inventory.pid,
                ?entity,
                "window ID now belongs to a new AX incarnation"
            );
            retire_tracked_window(inventory.entity, key, entity, sync, audit);
            continue;
        }
        if replaced {
            request_suspension(audit, entity, unavailable.as_deref(), !surface_present);
            continue;
        }
        match (observed_key == Some(key), surface_present) {
            (true, true) => {
                audit.confirmed.insert(entity);
                refresh_window_observer(entity, app, &window, sync);
                if let Some(unavailable) = unavailable.as_deref() {
                    audit.actions.push(LifecycleAction::Resume(
                        entity,
                        unavailable.excludes_from_layout_projection(),
                    ));
                }
            }
            (false, false) if inventory.complete => {
                debug!(
                    window_id,
                    pid = inventory.pid,
                    "AX and WindowServer inventories confirmed missing window"
                );
                retire_tracked_window(inventory.entity, key, entity, sync, audit);
            }
            (false, true) if !inventory.complete => {
                debug!(
                    window_id,
                    pid = inventory.pid,
                    "incomplete AX inventory omitted a live WindowServer surface"
                );
            }
            (false, true)
                if window.role().is_err_and(|error| {
                    error.macos_code() == Some(accessibility_sys::kAXErrorInvalidUIElement)
                }) =>
            {
                // WindowServer can retain a closed app surface after AX teardown.
                // A complete inventory plus a definitively invalid retained root
                // is destruction, not a transient read failure or identity match.
                debug!(
                    window_id,
                    pid = inventory.pid,
                    "complete AX inventory and invalid retained root confirmed window teardown"
                );
                retire_tracked_window(inventory.entity, key, entity, sync, audit);
            }
            (false, true) => {
                audit.ax_absent.insert(entity);
                request_suspension(audit, entity, unavailable.as_deref(), false);
            }
            _ => {
                request_suspension(audit, entity, unavailable.as_deref(), !surface_present);
            }
        }
    }
    tracked
}

fn suspend_windows_missing_from_window_server(
    app_entity: Entity,
    pid: Pid,
    windows: &mut Query<ReconcileWindowData>,
    _sync: &mut WindowStateSync,
    audit: &mut LifecycleAudit,
) {
    for (entity, window, parent, unavailable, ..) in windows.iter_mut() {
        if parent.parent() != app_entity
            || audit.contains_window(window.id(), pid)
            || unavailable.is_some()
        {
            continue;
        }
        request_suspension(audit, entity, unavailable.as_deref(), true);
    }
}

fn request_suspension(
    audit: &mut LifecycleAudit,
    entity: Entity,
    unavailable: Option<&WindowUnavailable>,
    surface_absent: bool,
) {
    // Only an actual transition warrants a suspension. The audit repeats its
    // observation on every pass, and re-inserting the component each time would
    // mark it changed forever — which the overlay's change gate would read as a
    // presentation change on every frame. So this mirrors exactly what
    // `after_suspension_request` would alter: a first suspension, or a first
    // look at this departure that shows the native surface gone.
    let needs_transition = unavailable.is_none_or(|state| {
        matches!(
            state.phase,
            UnavailablePhase::Provisional { bounded: false, .. }
        ) && surface_absent
    });
    if needs_transition {
        if let Some(LifecycleAction::Suspend(_, invalidate)) = audit.actions.iter_mut().find(
            |action| matches!(action, LifecycleAction::Suspend(target, _) if *target == entity),
        ) {
            *invalidate |= surface_absent;
            return;
        }
        audit
            .actions
            .push(LifecycleAction::Suspend(entity, surface_absent));
    }
}

fn refresh_window_observer(
    entity: Entity,
    app: &mut Application,
    window: &Window,
    sync: &mut WindowStateSync,
) {
    let window_id = window.id();
    if sync.window_observers.contains(&entity) {
        return;
    }
    match app.observe_window(window) {
        Ok(true) => {
            sync.window_observers.insert(entity);
        }
        Ok(false) => {
            debug!(window_id, "window observer registration remains incomplete");
        }
        Err(error) => {
            warn!(window_id, %error, "unable to refresh window observers");
        }
    }
}

fn should_skip_frame(
    request: &SyncRequest,
    audit: &LifecycleAudit,
    entity: Entity,
    window_id: WinID,
    unavailable: bool,
) -> bool {
    audit.retiring.contains(&entity)
        || unavailable
        || (!request.frames
            && !request.frame_ids.contains(&window_id)
            && !audit.confirmed.contains(&entity))
        || (request.lifecycle_requested()
            && audit.window_server.is_some()
            && !audit.confirmed.contains(&entity))
}

/// Withdraws the current native observation when it can no longer be trusted.
fn remove_observed_frame(entity: Entity, commands: &mut Commands) {
    if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_remove::<ObservedWindowFrame>();
    }
}

/// Aligns every authored field of this window's column that a finished round
/// never realized: the width, the item's height weight, or both.
#[allow(
    clippy::too_many_arguments,
    reason = "one call site pairs the two fields"
)]
fn align_unrealized_fields(
    workspaces: &mut Query<&mut LayoutStrip, Without<Window>>,
    alignments: &mut super::alignment::RealizationAlignments,
    entity: Entity,
    observed: IRect,
    reason: super::alignment::AlignmentReason,
    now: Duration,
    width: bool,
    height: bool,
    eligible: &impl Fn(Entity) -> bool,
) {
    if width {
        align_column_width(workspaces, alignments, entity, observed, reason, now);
    }
    if height {
        align_stack_item_height(
            workspaces, alignments, entity, observed, reason, now, eligible,
        );
    }
}

/// Aligns one stack item's authored weight to the height its window keeps
/// showing, after the derived target was never reached.
///
/// Only the failing item's weight moves: the other items keep their weights, and
/// therefore their share, so the display's split is reproduced rather than
/// re-derived. The conversion total is the current eligibility cohort's
/// projected content height, which may exceed or fall short of the viewport.
fn align_stack_item_height(
    workspaces: &mut Query<&mut LayoutStrip, Without<Window>>,
    alignments: &mut super::alignment::RealizationAlignments,
    entity: Entity,
    observed: IRect,
    reason: super::alignment::AlignmentReason,
    now: Duration,
    eligible: &impl Fn(Entity) -> bool,
) {
    use super::alignment::{AlignedField, AlignmentRecord, aligned_item_weight};
    for mut strip in workspaces.iter_mut() {
        let Ok(index) = strip.index_of(entity) else {
            continue;
        };
        let Some(items) = strip.column_height_items(index).map(<[_]>::to_vec) else {
            return;
        };
        let cohort = items
            .iter()
            .filter(|item| item.members().iter().any(|member| eligible(*member)))
            .collect::<Vec<_>>();
        // A single participating item owns the whole content extent: there is no
        // split to align.
        if cohort.len() < 2 {
            return;
        }
        let Some(item) = cohort.iter().find(|item| item.members().contains(&entity)) else {
            return;
        };
        let others = cohort
            .iter()
            .filter(|other| other.id() != item.id())
            .map(|other| other.weight())
            .sum::<f64>();
        let Some(content_height) = strip
            .effective_stack_heights_for(index, strip.height_viewport(), eligible)
            .ok()
            .map(|projection| projection.content_height)
        else {
            return;
        };
        let Some(adopted) = aligned_item_weight(others, observed.height(), content_height) else {
            return;
        };
        let prior = item.weight();
        if strip
            .set_height_weight_for_alignment(entity, adopted)
            .unwrap_or(false)
        {
            alignments.record(
                entity,
                AlignmentRecord {
                    field: AlignedField::StackItemHeight {
                        item: item.id(),
                        prior,
                        adopted,
                    },
                    reason,
                    at: now,
                },
            );
        }
        return;
    }
}

/// Aligns one tiled column's authored width to the width its window keeps
/// showing, after the derived target was never reached.
///
/// Only the authored intent is corrected; the derived target is recomputed from
/// it, so the alignment converges by construction — the display already shows
/// that value. A column whose intent already equals the displayed width is left
/// alone, which is also what stops a native constraint that keeps clamping the
/// result from aligning the same value forever.
fn align_column_width(
    workspaces: &mut Query<&mut LayoutStrip, Without<Window>>,
    alignments: &mut super::alignment::RealizationAlignments,
    entity: Entity,
    observed: IRect,
    reason: super::alignment::AlignmentReason,
    now: Duration,
) {
    use super::alignment::{AlignedField, AlignmentRecord, aligned_width_intent};
    for mut strip in workspaces.iter_mut() {
        let Ok(index) = strip.index_of(entity) else {
            continue;
        };
        let Some((column, prior)) = strip
            .column_state(index)
            .map(|state| (state.id, state.width))
        else {
            return;
        };
        let Some(adopted) = aligned_width_intent(prior, observed.width(), strip.viewport_width())
        else {
            return;
        };
        if adopted == prior {
            return;
        }
        if strip.set_width_intent(column, adopted).unwrap_or(false) {
            alignments.record(
                entity,
                AlignmentRecord {
                    field: AlignedField::ColumnWidth {
                        column,
                        prior,
                        adopted,
                    },
                    reason,
                    at: now,
                },
            );
        }
        return;
    }
}

/// Adopts an observed frame as a floating window's frame.
///
/// The retained intent is written alongside it by the caller; this only moves
/// the frame the pipeline presents and commits.
fn adopt_floating_frame(
    position: &mut Position,
    bounds: &mut Bounds,
    desired: &mut DesiredWindowFrame,
    presented: &mut PresentedWindowFrame,
    frame: IRect,
) {
    if position.0 != frame.min {
        position.0 = frame.min;
    }
    if bounds.0 != frame.size() {
        bounds.0 = frame.size();
    }
    if desired.0 != frame {
        desired.0 = frame;
    }
    if presented.0 != frame {
        presented.0 = frame;
    }
}

pub(crate) fn frames_equivalent(left: IRect, right: IRect) -> bool {
    let origin_delta = (left.min - right.min).abs();
    let size_delta = (left.size() - right.size()).abs();
    origin_delta.max_element() <= 1 && size_delta.max_element() <= 1
}

#[allow(
    clippy::too_many_arguments,
    reason = "one call site pairs the audit's decision with its projections"
)]
fn suspend_window(
    entity: Entity,
    invalidate_layout_projection: bool,
    now: Duration,
    windows: &mut Query<ReconcileWindowData>,
    workspaces: &mut Query<&mut LayoutStrip, Without<Window>>,
    focus: &mut FocusCoordinator,
    commands: &mut Commands,
) {
    focus.suspend(entity);
    if invalidate_layout_projection {
        for mut strip in workspaces.iter_mut().filter(|strip| strip.contains(entity)) {
            strip.set_changed();
        }
    }
    let unavailable = match windows.get_mut(entity) {
        Ok((_, _, _, previous, ..)) => {
            WindowUnavailable::suspended(previous.as_deref(), invalidate_layout_projection, now)
        }
        Err(_) => WindowUnavailable::suspended(None, invalidate_layout_projection, now),
    };
    if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_insert(unavailable);
        entity_commands.remove::<(
            RepositionMarker,
            ResizeMarker,
            WindowFrameMotion,
            ObservedWindowFrame,
        )>();
    }
    debug!(
        ?entity,
        "suspended native operations while presentation is unresolved"
    );
}

/// The one place a departure's presentation is decided each frame.
///
/// An unresolved departure may keep its slot and Bar icon, but only for the
/// same bounded window the native intake already uses. The bound is
/// measured from the departure instant the lifecycle owner recorded — the same
/// clock `defer_retirement` uses, not a second one started here — so a later
/// observation can only shorten the wait, never restart it. The one extension is
/// a paired Space handover bound to this entity's own incarnation: that is
/// evidence about *this* window's departure, unlike a pending intake of the
/// successor's ID, which is target-bound and deliberately not consulted.
///
/// Expiry dirties the owning strip so the layout and the Bar re-project.
pub(super) fn resolve_presentation_holds(
    time: Res<Time>,
    admissions: Res<super::handover::SurfaceAdmissions>,
    mut windows: Query<(Entity, &Window, &mut WindowUnavailable)>,
    mut workspaces: Query<&mut LayoutStrip, Without<Window>>,
) {
    let now = time.elapsed();
    for (entity, window, mut unavailable) in &mut windows {
        // Every write below is conditional. A decision that has not changed
        // must not mark this component on every frame.
        let extended = admissions.holds_departure(window.id(), window.incarnation());
        // One departure has one clock: the earliest instant the lifecycle owner
        // recorded, or this hold's own first suspension when nothing was ever
        // deferred. A later deferral can only move that instant earlier, never
        // restart it.
        let recorded = admissions.departure_observed(entity);
        let epoch = match recorded {
            Some(recorded) => recorded.min(unavailable.phase.epoch()),
            None => unavailable.phase.epoch(),
        };
        let phase = unavailable.phase;
        let slot_expired = phase.slot_expires_at(now, epoch, extended);
        // Guarded: re-writing the absence every frame would mark this component
        // changed forever.
        if slot_expired && !phase.is_absent() {
            unavailable.phase = UnavailablePhase::Absent {
                observed: phase.epoch(),
            };
        }
        // Only a newly removed slot has to be reprojected. A hold that was
        // never bounded keeps the slot exactly as it was.
        if slot_expired && !phase.is_absent() {
            for mut strip in workspaces.iter_mut().filter(|strip| strip.contains(entity)) {
                strip.set_changed();
            }
            debug!(
                ?entity,
                id = window.id(),
                "presentation hold ended; applying the confirmed absence"
            );
        }
    }
}

fn resume_window(
    entity: Entity,
    layout_projection_invalidated: bool,
    workspaces: &mut Query<&mut LayoutStrip, Without<Window>>,
    commands: &mut Commands,
) {
    if layout_projection_invalidated {
        for mut strip in workspaces.iter_mut().filter(|strip| strip.contains(entity)) {
            strip.set_changed();
        }
    }
    if let Ok(mut entity_commands) = commands.get_entity(entity) {
        // A resumed window has a live observation again; the retained
        // confirmation existed only to survive the suspension.
        entity_commands.try_remove::<WindowUnavailable>();
    }
    debug!(?entity, "resumed available window operations");
}

/// Rechecks only the owning application after the public CG surface has had a
/// short opportunity to disappear. This avoids a permanent global poll.
pub(super) fn confirm_unavailable_windows(
    time: Res<Time>,
    mut windows: Query<(&mut WindowUnavailable, &ChildOf)>,
    applications: Query<&Application>,
    mut commands: Commands,
) {
    let mut pids = HashSet::new();
    for (mut unavailable, parent) in &mut windows {
        // Internal bookkeeping only: ticking through change detection would
        // mark every suspended window changed on every frame, which the
        // overlay gate would read as a presentation change.
        unavailable
            .bypass_change_detection()
            .confirmation
            .tick(time.delta());
        if unavailable.confirmation.just_finished()
            && let Ok(app) = applications.get(parent.parent())
        {
            pids.insert(app.pid());
        }
    }
    for pid in pids {
        commands.trigger(SendMessageTrigger(Event::ReconcileWindows {
            scope: ReconcileScope::Application(pid),
        }));
    }
}

#[cfg(test)]
mod tests {

    /// An application that answers its focused window with an element that has
    /// no window number is unreadable evidence, exactly like "no value". A sheet
    /// is the shape that produces it, and treating it as "some other error" is
    /// what left the audit silent while a save panel was open.
    #[test]
    fn an_element_without_a_window_number_is_unreadable_focus() {
        use accessibility_sys::{kAXErrorCannotComplete, kAXErrorNoValue};

        assert!(focus_read_is_unreadable(&Error::InvalidInput(
            "ax_window_id: Unable to get window id from element 0x7569a08360.".into()
        )));
        assert!(focus_read_is_unreadable(&Error::InvalidWindow));
        assert!(focus_read_is_unreadable(&Error::macos(
            "focused window",
            kAXErrorNoValue
        )));
        assert!(
            !focus_read_is_unreadable(&Error::macos("focused window", kAXErrorCannotComplete)),
            "a slow application is a different fact and keeps its own path"
        );
        assert!(!focus_read_is_unreadable(&Error::NotFound(
            "unrelated".into()
        )));
    }

    /// A suspended round records nothing to judge: no attempt is charged, no
    /// checkpoint advances, and the grace period measures only time during which
    /// realization was possible (ADR 0011).
    #[test]
    fn a_postponed_round_charges_nothing() {
        let mut world = bevy::prelude::World::new();
        let entity = world.spawn(()).id();
        let target = IRect::new(0, 0, 10, 10);
        let mut sync = WindowStateSync::default();
        for tick in 0..5 {
            assert!(sync.begin_frame_attempt(
                entity,
                7,
                target,
                Duration::from_millis(tick * 16),
                false,
                true
            ));
        }
        assert!(
            sync.frame_progress(entity).is_none(),
            "a suspended round records nothing to judge"
        );
        assert!(
            sync.due_frame_checks(true).is_empty(),
            "and it does not advance the grace period"
        );

        // The same attempt once the suspension ends is charged normally.
        assert!(sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, false, false));
        assert_eq!(
            sync.frame_progress(entity)
                .map(|progress| progress.attempts),
            Some(1)
        );
    }
    use std::sync::{Arc, Mutex};

    use bevy::prelude::World;
    use tracing_subscriber::{Layer, layer::Context, prelude::*};

    use super::*;
    use crate::events::FocusObservation;
    use crate::manager::app::MockApplicationApi;
    use objc2_core_foundation::CGPoint;

    #[derive(Clone, Default)]
    struct LogLevels(Arc<Mutex<Vec<tracing::Level>>>);

    impl<S: tracing::Subscriber> Layer<S> for LogLevels {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            self.0.lock().unwrap().push(*event.metadata().level());
        }
    }

    /// The full sweep is what costs: it reads every tracked application's
    /// accessibility window list — 59 applications on a real desktop — and both
    /// the one-second heartbeat and every mouse-up ask for one. Turning the
    /// option off must drop exactly those two, and keep everything that says
    /// what changed, including the manual request and the suspension protocol's
    /// own confirmation.
    #[test]
    fn automatic_reconciliation_drops_only_the_sweeps() {
        let mouse_up = Event::MouseUp {
            point: CGPoint { x: 0.0, y: 0.0 },
            modifiers: crate::platform::Modifiers::empty(),
        };
        let manual = Event::ReconcileWindows {
            scope: ReconcileScope::All,
        };
        let focused = Event::WindowFocused(FocusObservation::resolved(
            7,
            11,
            FocusSource::AccessibilityWindow,
            1,
        ));
        let confirmation = Event::ReconcileWindows {
            scope: ReconcileScope::Application(11),
        };

        let on =
            |events: &[Event], heartbeat| SyncRequest::collect_from(events.iter(), heartbeat, true);
        let off = |events: &[Event], heartbeat| {
            SyncRequest::collect_from(events.iter(), heartbeat, false)
        };

        // The heartbeat keeps its cheap pass either way.
        assert!(on(&[], true).sweeps());
        assert!(on(&[], true).frames);
        assert!(off(&[], true).frames);
        assert!(!off(&[], true).sweeps());
        assert!(
            !off(&[], true).is_empty(),
            "the heartbeat still has work to do"
        );

        // A click no longer sweeps.
        assert!(on(std::slice::from_ref(&mouse_up), false).sweeps());
        assert!(!off(std::slice::from_ref(&mouse_up), false).sweeps());
        assert!(off(std::slice::from_ref(&mouse_up), false).is_empty());

        for event in [
            Event::SpaceChanged,
            Event::DisplayChanged,
            Event::MissionControlExit,
        ] {
            let request = off(std::slice::from_ref(&event), false);
            assert!(request.sweeps(), "structural events still audit membership");
            assert!(request.frames);
        }

        // A request by name is not automatic, and neither is the suspension
        // protocol's own confirmation of an absence it already suspects.
        assert!(off(std::slice::from_ref(&manual), false).sweeps());
        assert!(!off(std::slice::from_ref(&manual), false).is_empty());
        assert!(off(std::slice::from_ref(&confirmation), false).includes_application(11));

        // A notification that names the application still resolves focus.
        assert!(off(std::slice::from_ref(&focused), false).includes_application(11));
        assert!(!off(std::slice::from_ref(&focused), false).is_empty());
    }

    #[test]
    fn application_ax_retry_is_bounded_scoped_and_reports_changed_errors() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let other = world.spawn_empty().id();
        let mut mock = MockApplicationApi::new();
        mock.expect_pid().return_const(1);
        mock.expect_name().return_const("Test".to_owned());
        mock.expect_bundle_id().return_const(None);
        let app = Application::new(Box::new(mock));
        let mut sync = WindowStateSync::default();
        let error = Error::macos("AXCreated", kAXErrorCannotComplete);
        let logs = LogLevels::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(logs.clone()),
            || {
                for seconds in [1, 2, 4, 8, 16, 30, 30] {
                    let delay = Duration::from_secs(seconds);
                    assert!(sync.defer_application_ax(entity, &app, &error));
                    assert_eq!(sync.application_ax_retries[&entity].delay, delay);
                    assert!(!sync.application_ax_ready(entity));
                    assert!(sync.application_ax_ready(other));
                    sync.tick(delay.checked_sub(Duration::from_millis(1)).unwrap());
                    assert!(!sync.application_ax_ready(entity));
                    sync.tick(Duration::from_millis(1));
                    assert!(sync.application_ax_ready(entity));
                }
                let permission_error = Error::macos("AXCreated", kAXErrorAPIDisabled);
                assert!(sync.defer_application_ax(entity, &app, &permission_error));
                sync.application_ax_recovered(entity, &app);
                assert!(sync.application_ax_ready(entity));
                assert!(sync.defer_application_ax(entity, &app, &error));
                assert_eq!(
                    sync.application_ax_retries[&entity].delay,
                    HEARTBEAT_INTERVAL
                );
                sync.forget_application(entity);
                assert!(sync.application_ax_ready(entity));
                assert!(!sync.defer_application_ax(entity, &app, &Error::InvalidWindow));
            },
        );
        let levels = logs.0.lock().unwrap();
        assert_eq!(
            levels
                .iter()
                .filter(|&&level| level == tracing::Level::WARN)
                .count(),
            3
        );
        assert!(!levels.contains(&tracing::Level::ERROR));
    }
    /// A subscription failure gets the same bounded curve as an unreadable
    /// window list, but on its own clock: the two never gate each other, and a
    /// notification an application simply does not implement is not a failure
    /// worth backing off for.
    #[test]
    fn observer_retries_back_off_independently_of_the_window_list() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let mut mock = MockApplicationApi::new();
        mock.expect_pid().return_const(1);
        mock.expect_name().return_const("Test".to_owned());
        mock.expect_bundle_id().return_const(None);
        let app = Application::new(Box::new(mock));
        let mut sync = WindowStateSync::default();
        let error = Error::macos(
            "AXObserverAddNotification(AXCreated)",
            kAXErrorCannotComplete,
        );

        for seconds in [1, 2, 4, 8, 16, 30, 30] {
            let delay = Duration::from_secs(seconds);
            assert!(sync.defer_application_observer(entity, &app, &error));
            assert_eq!(sync.application_observer_retries[&entity].delay, delay);
            assert!(!sync.application_observer_due(entity));
            // The window list is never deferred by a subscription failure.
            assert!(sync.application_ax_ready(entity));
            sync.tick(delay.checked_sub(Duration::from_millis(1)).unwrap());
            assert!(!sync.application_observer_due(entity));
            sync.tick(Duration::from_millis(1));
            assert!(sync.application_observer_due(entity));
        }

        // A notification the application does not implement is a fact about the
        // request, not a reason to stop asking.
        assert!(!sync.defer_application_observer(
            entity,
            &app,
            &Error::macos(
                "AXObserverAddNotification",
                accessibility_sys::kAXErrorNotificationUnsupported
            )
        ));
        // Registration success clears the retry state.
        sync.application_observer_registered(entity, &app);
        assert!(sync.application_observer_due(entity));
        assert!(sync.defer_application_observer(entity, &app, &error));
        assert_eq!(
            sync.application_observer_retries[&entity].delay,
            HEARTBEAT_INTERVAL
        );
        // A retired application forgets its observer backoff too.
        sync.forget_application(entity);
        assert!(sync.application_observer_due(entity));
        sync.defer_application_observer(entity, &app, &error);
        sync.retain_applications(&HashSet::new());
        assert!(sync.application_observer_due(entity));
    }

    #[test]
    fn animation_attempt_covers_all_frames_and_failed_retries_are_bounded() {
        let entity = World::new().spawn_empty().id();
        let mut sync = WindowStateSync::default();
        let target = IRect::new(0, 0, 900, 600);
        for tick in 0..60 {
            assert!(sync.begin_frame_attempt(
                entity,
                7,
                target,
                Duration::from_millis(tick * 16),
                false,
                false
            ));
        }
        assert_eq!(sync.frame_convergence[&entity].attempts, 1);
        sync.finish_frame_attempt(entity, target, false);
        for expected in [2, 3] {
            assert!(sync.begin_frame_attempt(
                entity,
                7,
                target,
                Duration::from_secs(1),
                true,
                false
            ));
            assert_eq!(sync.frame_convergence[&entity].attempts, expected);
            sync.finish_frame_attempt(entity, target, false);
        }
        for seconds in [5, 30, 300] {
            sync.tick(Duration::from_secs(seconds));
            assert!(!sync.begin_frame_attempt(entity, 7, target, sync.elapsed, true, false));
            assert!(!sync.begin_frame_attempt(entity, 7, target, sync.elapsed, false, false));
        }
        assert!(sync.confirm_frame_convergence(entity, target, target));
        assert_eq!(sync.frame_convergence[&entity].attempts, 3);
        let new_target = IRect::new(0, 0, 1000, 600);
        assert!(sync.begin_frame_attempt(entity, 7, new_target, sync.elapsed, false, false));
        assert_eq!(sync.frame_convergence[&entity].attempts, 1);
    }

    #[test]
    fn read_checkpoints_are_relative_bounded_and_cancel_on_confirmation() {
        let entity = World::new().spawn_empty().id();
        let target = IRect::new(0, 0, 900, 600);
        let mut sync = WindowStateSync::default();
        assert!(sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, false, false));
        for (millis, due) in [
            (249, false),
            (250, true),
            (999, false),
            (1000, true),
            (4999, false),
            (5000, true),
            (60000, false),
        ] {
            sync.elapsed = Duration::from_millis(millis);
            assert_eq!(sync.due_frame_checks(false).contains(&entity), due);
            assert_eq!(
                sync.frame_convergence[&entity].attempts, 1,
                "reading never starts an attempt"
            );
        }
        let target = IRect::new(0, 0, 1000, 600);
        assert!(sync.begin_frame_attempt(entity, 7, target, sync.elapsed, false, false));
        assert!(sync.confirm_frame_convergence(entity, target, target));
        sync.tick(Duration::from_secs(10));
        assert!(sync.due_frame_checks(false).is_empty());
    }

    #[test]
    fn unknown_conflict_stops_writes_without_spending_remaining_budget() {
        let entity = World::new().spawn_empty().id();
        let target = IRect::new(0, 0, 900, 600);
        let mut sync = WindowStateSync::default();
        assert!(sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, false, false));
        sync.finish_frame_attempt(entity, target, true);
        assert!(!sync.begin_frame_attempt(entity, 7, target, Duration::from_secs(10), true, false));
        assert_eq!(sync.frame_convergence[&entity].attempts, 1);
        assert!(sync.confirm_frame_convergence(entity, target, target));
    }
    #[test]
    fn newer_height_intent_gets_its_own_budget_even_with_the_same_effective_frame() {
        let entity = Entity::from_bits(1);
        let target = IRect::new(0, 0, 800, 200);
        let mut sync = WindowStateSync::default();
        let column = crate::ecs::layout::ColumnId(1);
        let item = crate::ecs::layout::StackItemId(1);
        let first = IntentTicket::test_identity(column, 0, 0, 0, item, 0, Some(0));
        sync.bind_frame_intent(entity, 7, target, first.clone());
        for _ in 0..3 {
            assert!(sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, true, false));
            sync.finish_frame_attempt(entity, target, false);
        }
        assert!(!sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, true, false));
        sync.bind_frame_intent(entity, 7, target, first.clone());
        assert!(!sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, true, false));
        // Same column, same effective frame, but the column's height revision
        // moved: a different edit, so the round is rebound and the new edit gets
        // its own budget.
        let newer = IntentTicket::test_identity(column, 0, 0, 1, item, 0, Some(0));
        assert!(newer.newer_than(&first));
        assert!(
            !newer.edits_a_newer_item_height_than(&first),
            "no item's own revision moved"
        );
        assert!(!newer.resolves_a_newer_width_than(&first));
        sync.bind_frame_intent(entity, 7, target, newer);
        assert!(sync.begin_frame_attempt(entity, 7, target, Duration::ZERO, true, false));
        assert_eq!(sync.frame_progress(entity).unwrap().attempts, 1);
    }
}
