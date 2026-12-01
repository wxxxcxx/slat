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
mod dump_window;
mod e2e;
mod echo;
mod execute;
mod floating;
mod focus;
mod focus_display;
mod hover;
mod interaction;
mod layout;
mod maximize;
mod maximize_exit;
mod membership;
mod presentation;
mod reconcile;
mod rules;
mod rules_action;
mod rules_explain;
mod rules_move;
mod shutdown;
mod space_move;
mod space_sync;
mod standin_controls;
mod standin_space;
mod standins;
mod startup;
mod status;
#[cfg(test)]
mod tests;
mod transition;
mod writers;

use activation::PointerSpaceRefusal;
use appeared::{
    APPEARED_WRITE_CONFIRM_ATTEMPTS, APPEARED_WRITE_CONFIRM_DELAY, AppearedWriteConfirmation,
    frames_close,
};
pub(crate) use diagnostics::FileDiagnostics;
use diagnostics_report::{
    FOCUS_UNREADABLE_MESSAGE, INVISIBLE_AX_FOCUS_MESSAGE, WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
use drag_gate::{DragGateProducer, DragGateProducers, NativePress};
use dump::{DumpWindowPlacement, dump_rect};
use echo::{EchoDecision, LAYOUT_GEOMETRY_ECHO_BURST, LayoutGeometryEcho};
use execute::ActivationSpaceOrigin;
pub(crate) use execute::DirectionalHotkeyOutcome;
use maximize::{MaximizeExitAttempt, MaximizeExitTriggers};
use rules::{RULE_MOVE_MAX_ATTEMPTS, RULE_WINDOW_NOT_WRITABLE, RuleMoveAttempt};
use rules_action::RuleTargetError;
use space_move::RuleMoveCommit;
use standin_controls::StandInControlsState;
use standin_space::StandInSpaceReconciler;
use writers::{EngineDesktop, GracefulRestoreRunner, InteractiveWindowWriter, ParkedLandingWriter};

use crate::debug_seam::e2e_empty_desktop;
use crate::profile_store::SlotProfileStore;
use crate::standin_host::EngineStandIns;
use hover::{SlotHandleHover, occludes_slot_handle};
use spool_domain::{
    BackdropCandidates, BackdropPresentationSpec, BackdropPresenting, BackdropState,
    BackdropSurface, ContainerId, ContainerMoveOutcome, ContainerSwapOutcome,
    ContainerSwapRejection, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayFocusOutcome, DisplayId, DisplayInfo, DisplayTarget, EngineCommand, EngineCommandResult,
    EngineState, FactValue, FloatingGeometry, FloatingMoveOutcome, FocusDirection, FocusOwner,
    GeometryOutcome, HotkeyCommand, InteractionPresenting, KeyBinding, LayoutConfig,
    LayoutPassReport, LayoutRatioAction, LayoutWindowStatus, MaximizeLayer, MaximizeOutcome,
    PauseReason, PointerEventObserving, PointerReading, PointerWriting, ProcessId, ReconcileGate,
    ReconcileScheduler, Rect, RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger,
    RuleEvaluation, RuleFacts, RuleRef, RuleSet, SlotDragState, SlotProfileEditOutcome, SpaceId,
    SpaceSwitchAnimation, SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching,
    SpaceTarget, SplitHandleDrag, StageManagerObserving, StandInLanding, StandInWrite,
    SystemEventObserving, Window, WindowClass, WindowFactChange, WindowFilterOptions, WindowId,
    WindowLayer, WindowObservationFailure, WindowObserving, WindowReading, WindowSpaceMoveOutcome,
    WindowSpaceMoving, WindowTileState, WindowWriteError, WindowWriting, backdrop_surfaces,
    current_space_is_fullscreen, resolve_display_target, resolve_space_target,
    split_handle_placements, surface_window,
};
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
    engine: EngineState,
    focus_display_id: Option<DisplayId>,
    suppressed_system_focus: Option<(WindowId, spool_domain::Point)>,
    /// The last `(focused_space, current_space)` pair whose AX focus was
    /// ignored because the focused Space is not visible.
    last_reported_invisible_focus: Option<(SpaceId, Option<SpaceId>)>,
    /// Pointer clicks the Space guard refused because the stand-in under the
    /// pointer belongs to another Space. That is ordinary use, not a failure,
    /// so repeated refusals inside one pointer-Space episode are folded into a
    /// single bounded `Notice`; see `note_pointer_space_refusal`.
    pointer_space_refusals: BTreeMap<WindowId, PointerSpaceRefusal>,
    /// Whether the one-per-process "Accessibility cannot answer size limits"
    /// diagnostic has been written. The probe conclusion itself lives in the
    /// platform adapter; this only keeps the log to one line.
    window_limits_availability_reported: bool,
    /// How many extra reconciles the current unreadable-focus episode has
    /// scheduled. Reset by a readable fact; see `retry_unreadable_focus`.
    focus_read_retries: u8,
    /// The last unreadable-focus reason reported, so one failure episode emits
    /// one diagnostic instead of one per retry.
    last_reported_focus_failure: Option<String>,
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
    /// Hover reveal state for the current Space's Slot Drag Handle
    /// (ADR-0043 §5): the visible difference, the debounced reveal machine
    /// and the recompute triggers' dirty flag.
    slot_handle_hover: SlotHandleHover,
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
    session_window_set: Option<BTreeSet<(WindowId, bool)>>,
    last_session_poll: Option<Instant>,
    layout_geometry_echoes: BTreeMap<WindowId, LayoutGeometryEcho>,
    appeared_write_confirmations: BTreeMap<WindowId, AppearedWriteConfirmation>,
    /// Source of the write generation stamped on each echo round. It names the
    /// write whose echo a diagnostic compared, so a window written several
    /// times in one Loop stays traceable across rounds.
    layout_echo_generation: u64,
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
    /// A display topology change owes one re-anchor of the windows this engine
    /// parked outside a display that no longer exists (Spec §5.2).
    parked_rescue: ParkedRescue,
    standin_space: StandInSpaceReconciler,
    controls: StandInControlsState,
    /// The window-rule configuration this daemon started with.
    rule_set: RuleSet,
    /// The configured Space Switch transition mode, passed to the platform at
    /// every switch entry point.
    space_switch_animation: SpaceSwitchAnimation,
    /// The daemon's override slot for Space-switch hotkeys (latest target
    /// wins, ADR-0039 third revision), shared with the tap callback and the
    /// engine loop. Read-only here: the switch tail consults it to decide
    /// whether a newer, different target is waiting, and skips the
    /// layout/activation tail for a Space the user is already leaving. The
    /// engine loop owns taking and clearing the slot.
    pending_switch_slot: Option<Rc<RefCell<Option<KeyBinding>>>>,
    /// The target of this process's own still-unconfirmed in-flight Space
    /// transition, set when a switch's readback is cut short by a newer
    /// request (ADR-0039 third revision). The next switch chains its gesture
    /// steps from this target — the gesture transport is step-relative and
    /// the live current Space still reads as the pre-transition value until
    /// the transition lands. Consumed by the next `switch_space` call;
    /// cleared when a switch confirms, fails after its full budget, or the
    /// display is already confirmed at the target.
    in_flight_switch_target: Option<SpaceId>,
    /// The configured stretch duration in milliseconds, passed alongside the
    /// mode for the `stretch` transport.
    space_stretch_duration_ms: u32,
    /// System-tween permission for the direct-write path (ADR-0044 §5):
    /// `true` lets fitting layout targets write with animation intent and
    /// keeps Floating Move animated; `false` makes every direct write
    /// instant. Park-path flights answer to `layoutTransitionAnimation`.
    window_frame_animation: bool,
    /// Session-level rule decisions: one per window, never persisted.
    rule_decisions: RuleDecisionLedger,
    /// Session-level pid -> first window observed. `firstWindowOfApp` is
    /// defined by observation order, not by Chain/Floating membership, so a
    /// window that later becomes ignored still counts (Q15).
    first_window_by_pid: BTreeMap<ProcessId, WindowId>,
    /// Whether windows that existed when the daemon started have been marked
    /// as not adopted. With `adoptExisting = false` they never enter the rule
    /// pipeline; the baseline supplies their terminal decisions.
    rule_baseline_ready: bool,
    /// Windows the first readable inventory saw when the daemon started.
    ///
    /// This is not a Decision: `dump`/`explain` use it to label a rule verdict
    /// as `startup` or `new`. The startup adoption boundary itself lives in the
    /// `NotAdopted` decisions and [`Self::rule_startup_adoptable`].
    rule_startup_windows: BTreeSet<WindowId>,
    /// Startup windows whose live Space membership proved a currently visible
    /// Space during the baseline. A startup window missing from this set had
    /// an unreadable membership then; it may only be adopted after a later
    /// readable pass proves the same visibility.
    rule_startup_adoptable: BTreeSet<WindowId>,
    /// One move episode per window: the Space the engine held it in when the
    /// platform move was dispatched, how many readback ticks it has waited,
    /// and whether the platform write already happened. Bounded retry turns a
    /// membership that never confirms into a terminal `Failed` (Q9).
    rule_move_attempts: BTreeMap<WindowId, RuleMoveAttempt>,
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
