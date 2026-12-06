//! Engine orchestration split across startup, reconcile, interaction,
//! shutdown, and diagnostic modules.

mod activation;
mod appeared;
mod candidates;
mod construct;
mod diagnostics;
mod diagnostics_report;
mod drag_gate;
mod dump;
mod e2e;
mod echo;
mod execute;
mod floating;
mod focus;
mod hover;
mod interaction;
mod layout;
mod maximize;
// Ticket 147/02 wires this into `EngineHost` and retires the two shallow
// presenters under `hover/`; until then it has no production caller, so the
// dead-code lint would flag every item it owns.
#[allow(dead_code)]
mod overlay_reveal;
mod presentation;
mod reconcile;
mod rules;
mod shutdown;
mod space;
mod staged_animated;
mod standins;
mod startup;
mod status;
#[cfg(test)]
mod tests;
mod toast;
mod transition;
mod tween_settle;
mod writers;

use appeared::{
    APPEARED_WRITE_CONFIRM_ATTEMPTS, APPEARED_WRITE_CONFIRM_DELAY, AppearedWriteConfirmation,
    frames_close,
};
pub(crate) use diagnostics::FileDiagnostics;
#[cfg(test)]
use diagnostics_report::INVISIBLE_AX_FOCUS_MESSAGE;
use diagnostics_report::{
    COMMAND_FOCUS_REFUSED_MESSAGE, FOCUS_UNREADABLE_MESSAGE, WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
use drag_gate::{DragGateProducer, DragGateProducers, NativePress};
#[cfg(test)]
use echo::LAYOUT_GEOMETRY_ECHO_BURST;
#[cfg(test)]
use echo::{EchoDecision, LayoutGeometryEcho};
use echo::{EchoLedger, EchoVerdict};
use execute::ActivationSpaceOrigin;
pub(crate) use execute::DirectionalHotkeyOutcome;
use maximize::{MaximizeExitAttempt, MaximizeExitTriggers};
use rules::RuleLedgers;
use space::RuleMoveCommit;
pub(crate) use standins::ControlGrace;
use standins::StandInControlsState;
use standins::StandInSpaceReconciler;
use writers::{EngineDesktop, GracefulRestoreRunner, InteractiveWindowWriter, ParkedLandingWriter};

use crate::debug_seam::e2e_empty_desktop;
use crate::profile_store::SlotProfileStore;
use crate::standin_host::EngineStandIns;
use focus::{FocusGuard, PointerSpaceRefusal};
use hover::{SlotHandlePresenter, SplitDividerPresenter};
use space::SpaceSwitchSequencer;
use spool_domain::{
    BackdropCandidates, BackdropPresentationSpec, BackdropPresenting, ContainerId,
    ContainerMoveOutcome, ContainerSwapOutcome, ContainerSwapRejection, DiagnosticEvent,
    DiagnosticsReporting, DisplayAndSpaceReading, DisplayFocusOutcome, DisplayId, DisplayInfo,
    DisplayTarget, EngineCommand, EngineCommandResult, EngineFacts, FactValue, FloatingGeometry,
    FloatingMoveOutcome, FocusDirection, FocusOwner, FocusRingPresentationSpec, GeometryOutcome,
    HotkeyCommand, InteractionPresenting, KeyBinding, KnownSpaces, LayoutConfig, LayoutPassReport,
    LayoutRatioAction, LayoutWindowStatus, MaximizeLayer, MaximizeOutcome, PauseReason,
    PointerEventObserving, PointerReading, PointerWriting, ProcessId, Reach, ReconcileGate,
    ReconcileScheduler, Rect, RuleAction, RuleApplication, RuleDecision, RuleEvaluation, RuleFacts,
    RuleRef, RuleSet, SlotDragState, SlotProfileEditOutcome, SpaceId, SpaceSwitchAnimation,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching, SpaceTarget, SplitHandleDrag,
    StageManagerObserving, StandInLanding, StandInWrite, SystemEventObserving, TransitionKind,
    Window, WindowClass, WindowFactChange, WindowFilterOptions, WindowId, WindowLayer,
    WindowObservationFailure, WindowObserving, WindowReading, WindowSpaceMoveOutcome,
    WindowSpaceMoving, WindowTileState, WindowWriteError, WindowWriting, WriteAxes, WriteIntent,
    WriteKind, backdrop_surfaces, current_space_is_fullscreen, resolve_display_target,
    resolve_space_target, split_handle_placements,
};
use standins::SessionPoll;
use std::cell::RefCell;
#[cfg(debug_assertions)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How many extra reconciles an unreadable focus fact may schedule before the
/// engine stops retrying and waits for the next system event. Each retry costs
/// one fresh snapshot generation, so this is a small budget, not a timer.
pub(crate) const FOCUS_READ_RETRY_LIMIT: u8 = 3;

/// Frames in diagnostics are written as `x,y wxh` with one decimal so a
/// tolerance-sized difference stays visible without dumping floats.
fn describe_rect(rect: Rect) -> String {
    format!(
        "{:.1},{:.1} {:.1}x{:.1}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

pub(crate) struct EngineUiPorts {
    standins: Box<dyn EngineStandIns>,
    backdrop: Box<dyn BackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
}

pub(crate) struct EngineHostDependencies<D, W, G> {
    pub desktop: D,
    pub writer: W,
    pub diagnostics: G,
    pub desktop_diagnostics: G,
    /// The presentation host's own sink: `standin-space` reconciliation must
    /// not borrow the engine's diagnostic category.
    pub standin_diagnostics: G,
    pub observer: Box<dyn WindowObserving>,
    pub events: Box<dyn SystemEventObserving>,
    pub pointer: Box<dyn PointerEventObserving>,
    pub stage_manager: Box<dyn StageManagerObserving>,
    pub ui: EngineUiPorts,
    pub profile_store: SlotProfileStore,
}

impl EngineUiPorts {
    pub(crate) fn new(
        standins: Box<dyn EngineStandIns>,
        backdrop: Box<dyn BackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        Self {
            standins,
            backdrop,
            interaction,
        }
    }
}

pub(crate) struct EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    facts: EngineFacts,
    spaces: KnownSpaces,
    /// The last focus event, the Focus Owner's display, and the per-episode
    /// memos that keep focus diagnostics and retries bounded.
    /// [`focus::guard::FocusGuard`] owns every entry; adding focus-episode
    /// state means extending that struct, not this one.
    focus_guard: FocusGuard,
    /// Whether the one-per-process "Accessibility cannot answer size limits"
    /// diagnostic has been written. The probe conclusion itself lives in the
    /// platform adapter; this only keeps the log to one line.
    window_limits_availability_reported: bool,
    desktop: D,
    writer: W,
    diagnostics: G,
    desktop_diagnostics: G,
    standin_diagnostics: G,
    observer: Box<dyn WindowObserving>,
    events: Box<dyn SystemEventObserving>,
    pointer: Box<dyn PointerEventObserving>,
    stage_manager: Box<dyn StageManagerObserving>,
    standins: Box<dyn EngineStandIns>,
    scheduler: ReconcileScheduler,
    completed_reconciles: u64,
    managed_processes: Vec<ProcessId>,
    backdrop: Box<dyn BackdropPresenting>,
    backdrop_presentation: BackdropPresentationSpec,
    interaction: Box<dyn InteractionPresenting>,
    profile_store: SlotProfileStore,
    split_handle_drag: SplitHandleDrag,
    split_handle_profile_changed: bool,
    /// The layout presentation strategy (ADR-0042), chosen once from
    /// configuration at construction time: `InstantPresentation` writes every
    /// changed window, the daemon's `CompositePresentation` animates them
    /// through the ADR-0044 dual path — fitting targets write directly with
    /// animation intent, parked windows fly one AppKit-native stand-in
    /// animation. The interrupt extension (ticket 06) lets an external fact
    /// resolve a running flight; the stateless strategy keeps its no-op
    /// default.
    presentation: Box<dyn spool_domain::InterruptibleLayoutPresentation>,
    /// The AppKit animation duration for parked stand-in flights, from
    /// `layoutTransitionDurationMs` at construction time (never re-read).
    layout_transition_duration_ms: u64,
    slot_drag: Option<SlotDragState>,
    /// The target window currently under the pointer during a Slot Drag. It is
    /// presentation-only; resolution still comes from the frozen gesture.
    slot_drag_hover: Option<WindowId>,
    /// The session-window poll's memo: last poll time and last observed
    /// window set. [`standins::session_poll::SessionPoll`] owns the cadence
    /// and the change detection.
    session_poll: SessionPoll,
    /// When the WindowServer liveness batch read last ran. The poll evicts the
    /// managed windows it omits, without waiting for the Accessibility
    /// snapshot generation (Item #137 ticket 137b). A bare timestamp rather
    /// than a [`SessionPoll`]-style memo: this poll keeps no observed set to
    /// compare, so the memo struct would own nothing but this field.
    last_liveness_poll: Option<Instant>,
    /// How many consecutive reconcile passes deferred at the snapshot gate.
    /// The first deferral and every sixtieth report one line, so a generation
    /// that never settles leaves a trace without flooding the log.
    snapshot_gate_deferrals: u32,
    /// Hover reveal state for the current Space's Slot Drag Handle
    /// (ADR-0043 §5): the visible difference, the debounced reveal machine
    /// and the recompute triggers' dirty flag.
    slot_handle_presenter: SlotHandlePresenter,
    /// The tiled Slot the pointer hovers (ADR-0043 §5, ticket 142): the
    /// handle hangs on the window under the pointer, not on the focused one.
    /// Resolved from the WindowServer hit-test order when the pointer crosses
    /// into another Slot, and kept across a leave so the exit debounce runs
    /// where the handle already is.
    slot_handle_hovered: Option<WindowId>,
    /// Hover reveal and occlusion state for every Split Divider of the current
    /// Space (`.scratch/split-divider/spec.md`): one machine per divider, the
    /// cached hot-zone occluder list, and the fail-closed read policy.
    split_divider_presenter: SplitDividerPresenter,
    /// Which producer holds the drag gate closed. Every gesture closes the
    /// gate through [`Self::set_drag_producer`], so the scheduler's gate opens
    /// only once every producer has released its half.
    drag_gate_producers: DragGateProducers,
    /// The e2e debug seam's gate half. `debug_assertions` only: it closes the
    /// drag gate without a gesture and releases with the producer counts.
    #[cfg(debug_assertions)]
    e2e_drag_gate_debug_producer: bool,
    /// The live native-drag press, if any. See [`NativePress`].
    native_press: Option<NativePress>,
    /// Whether the "press outlives expectation" diagnostic already fired for
    /// the current press. One press reports once, not once per tick.
    native_press_reported_overdue: bool,
    desktop_io_enabled: bool,
    /// Whether the command being executed deferred at least one window write
    /// because its live facts were unreadable. Reset per command; the RPC layer
    /// reports it instead of claiming the layout landed.
    layout_deferred: bool,
    floating_geometry_settling: bool,
    /// Every layout geometry echo round: arming, judging, expiry, and the
    /// write generation counter live behind this ledger's interface (see
    /// echo/ledger.rs). The suppression round itself is a
    /// `LayoutGeometryEcho`.
    echo_ledger: EchoLedger,
    appeared_write_confirmations: BTreeMap<WindowId, AppearedWriteConfirmation>,
    #[cfg(debug_assertions)]
    e2e_geometry_outcomes: VecDeque<GeometryOutcome>,
    restore_outcome: Option<usize>,
    /// Production's per-application parallel restore. `None` keeps the
    /// sequential path, which is what unit tests and probes use.
    restore_runner: Option<Box<dyn GracefulRestoreRunner>>,
    /// Covers the previous Maximize layout pass wanted kept for one frame,
    /// with the write outcome that pass produced for each. The engine loop
    /// settles them from live facts before the next tick's reconcile gate, so
    /// an unreadable AX snapshot cannot keep a stand-in over a maximized
    /// window — and a cover whose target cannot show the real window stays up.
    pending_maximize_standin_settle: BTreeMap<WindowId, StandInWrite>,
    maximize_exits: MaximizeExitTriggers,
    /// The size legs animated both-axes writes still owe (Item #145 ticket
    /// 2): the layout pass wrote each window's position, and the engine loop
    /// writes the size once the origin arrives. See `staged_animated.rs`.
    pub(in crate::engine_host) pending_animated_size_stages:
        BTreeMap<WindowId, staged_animated::PendingAnimatedSizeStage>,
    /// A display topology change owes one re-anchor of the windows this engine
    /// parked outside a display that no longer exists (Spec §5.2).
    parked_rescue: ParkedRescue,
    standin_space: StandInSpaceReconciler,
    controls: StandInControlsState,
    /// The window-rule configuration this daemon started with.
    rule_set: RuleSet,
    /// The Space Switch transport config, the daemon's override slot, and the
    /// in-flight transition target (ADR-0039). [`space::sequencer::
    /// SpaceSwitchSequencer`] owns every entry; adding switch state means
    /// extending that struct, not this one.
    space_switch: SpaceSwitchSequencer,
    /// System-tween permission for the direct-write path (ADR-0044 §5):
    /// `true` lets fitting layout targets write with animation intent and
    /// keeps Floating Move animated; `false` makes every direct write
    /// instant. Park-path flights answer to `layoutTransitionAnimation`.
    window_frame_animation: bool,
    /// The focus ring's edge bookkeeping and resolved presentation spec
    /// (ticket 03 of the focus-truth-monocle spec).
    focus_ring: focus::FocusRingEdge,
    /// The Space-switch Toast's landing edge (`.scratch/toast/spec.md`): the
    /// last Space the engine presented, so only a real adoption is announced.
    space_toast: toast::SpaceToastEdge,
    /// Session-level rule state: decisions, the startup adoption baseline,
    /// the pid first-window map, and bounded move-retry bookkeeping.
    /// [`rules::ledgers::RuleLedgers`] owns every entry; adding a rule-state
    /// field means extending that struct, not this one.
    rule_ledgers: RuleLedgers,
}

/// The parked-window rescue a display topology change owes (Spec §5.2).
///
/// `DisplaysChanged` is the trigger; the write itself runs on the next dirty
/// tick, after the Maximize lifecycle exits of the same change have run. An
/// exit rebuilds the Space from its chain and restores the windows Maximize
/// parked, so the rescue has to judge what is *still* parked afterwards rather
/// than a copy taken at the event. `pending` therefore carries only the intent,
/// never a window or frame list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ParkedRescue {
    pending: bool,
    /// Whether the deferred retry for the current episode was already
    /// diagnosed, so an unreadable display inventory reports once instead of
    /// once per dirty tick.
    reported_failure: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShutdownReport {
    pub unrestored: usize,
    pub restore_executed: bool,
}

#[cfg(test)]
pub(super) fn container_move_settle_timeout() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
pub(super) fn container_move_settle_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(2)
}

#[cfg(test)]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    spool_domain::RESTORE_SETTLE
}
