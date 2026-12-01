//! Engine orchestration split across startup, reconcile, interaction,
//! shutdown, and diagnostic modules.

mod activation;
mod appeared;
mod candidates;
mod diagnostics;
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
mod maximize;
mod maximize_exit;
mod membership;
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
use drag_gate::{DragGateProducer, DragGateProducers, NativePress};
use dump::{DumpWindowPlacement, dump_rect};
use echo::{EchoDecision, LAYOUT_GEOMETRY_ECHO_BURST, LayoutGeometryEcho};
use execute::ActivationSpaceOrigin;
pub(crate) use execute::DirectionalHotkeyOutcome;
use maximize::{MaximizeExitAttempt, MaximizeExitTriggers};
use rules::RuleMoveAttempt;
use rules::{RULE_MOVE_MAX_ATTEMPTS, RULE_WINDOW_NOT_WRITABLE};
use rules_action::RuleTargetError;
use space_move::RuleMoveCommit;
use space_sync::ReconcileSyncOutcome;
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

/// Diagnosed when AX focus lands on a window whose Known Space no display is
/// currently showing. Reported once per `(focused_space, current_space)` pair.
const INVISIBLE_AX_FOCUS_MESSAGE: &str = "AX focus in an invisible Space ignored";

/// Diagnosed once per daemon when the platform reports that Accessibility
/// cannot answer `AXMinSize` / `AXMaxSize` at all (macOS 27). `WindowLimits`
/// then comes only from the WindowServer's own constraint query.
const WINDOW_LIMITS_UNAVAILABLE_MESSAGE: &str =
    "AX window size limits unavailable; WindowServer constraints are the only source";

/// How many extra reconciles an unreadable focus fact may schedule before the
/// engine stops retrying and waits for the next system event. Each retry costs
/// one fresh snapshot generation, so this is a small budget, not a timer.
pub(crate) const FOCUS_READ_RETRY_LIMIT: u8 = 3;

/// Diagnosed once per failure episode when the system focused window cannot be
/// read. The previous Focus Owner is kept, so this is the only trace that focus
/// adoption was skipped.
const FOCUS_UNREADABLE_MESSAGE: &str = "focused window unreadable";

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

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn new(config: LayoutConfig, dependencies: EngineHostDependencies<D, W, G>) -> Self {
        let space_switch_animation = config.space_switch_animation;
        let space_stretch_duration_ms = config.space_stretch_duration_ms;
        let window_frame_animation = config.window_frame_animation;
        // The one presentation decision point (ADR-0042): which strategy
        // `layoutTransitionAnimation` selects, evaluated exactly once —
        // runtime never re-reads the config. ADR-0044: the composite runs the
        // dual path — fitting targets write directly with animation intent
        // (the `windowFrameAnimation` grant), parked windows fly as AppKit
        // stand-in animations paced by `layoutTransitionDurationMs`.
        let presentation: Box<dyn spool_domain::InterruptibleLayoutPresentation> =
            if config.layout_transition_animation && config.layout_transition_duration_ms > 0 {
                Box::new(crate::engine_host::transition::CompositePresentation::new(
                    config.window_frame_animation,
                ))
            } else {
                Box::new(spool_domain::InstantPresentation)
            };
        let layout_transition_duration_ms = u64::from(config.layout_transition_duration_ms);
        let backdrop_presentation = BackdropPresentationSpec::from_config(&config.backdrop);
        let controls_presentation =
            spool_domain::StandInControlsPresentationSpec::from_config(&config.standin_controls);
        let EngineHostDependencies {
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            standin_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            ui,
            profile_store,
        } = dependencies;
        let loaded = profile_store.load();
        if let Some(diagnostic) = loaded.diagnostic {
            let mut fields = BTreeMap::new();
            fields.insert("reason".into(), diagnostic.reason);
            diagnostics.report(DiagnosticEvent::new(
                diagnostic.level,
                diagnostic.message,
                fields,
                BTreeMap::new(),
            ));
        }
        Self {
            engine: EngineState::with_slot_profiles(config, loaded.profiles),
            focus_display_id: None,
            suppressed_system_focus: None,
            last_reported_invisible_focus: None,
            pointer_space_refusals: BTreeMap::new(),
            window_limits_availability_reported: false,
            focus_read_retries: 0,
            last_reported_focus_failure: None,
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            standin_diagnostics,
            observer,
            events,
            pointer,
            stage_manager,
            standins: ui.standins,
            scheduler: ReconcileScheduler::new(),
            completed_reconciles: 0,
            managed_processes: Vec::new(),
            backdrop: ui.backdrop,
            backdrop_presentation,
            interaction: ui.interaction,
            profile_store: profile_store.clone(),
            split_handle_drag: SplitHandleDrag::default(),
            split_handle_profile_changed: false,
            presentation,
            layout_transition_duration_ms,
            slot_drag: None,
            slot_drag_hover: None,
            slot_handle_hover: SlotHandleHover::default(),
            drag_gate_producers: DragGateProducers::default(),
            #[cfg(debug_assertions)]
            e2e_drag_gate_debug_producer: false,
            native_press: None,
            native_press_reported_overdue: false,
            desktop_io_enabled: true,
            layout_deferred: false,
            floating_geometry_settling: false,
            session_window_set: None,
            last_session_poll: None,
            layout_geometry_echoes: BTreeMap::new(),
            appeared_write_confirmations: BTreeMap::new(),
            layout_echo_generation: 0,
            #[cfg(debug_assertions)]
            e2e_geometry_outcomes: VecDeque::new(),
            restore_outcome: None,
            restore_runner: None,
            pending_maximize_standin_settle: BTreeMap::new(),
            maximize_exits: MaximizeExitTriggers::default(),
            parked_rescue: ParkedRescue::default(),
            standin_space: StandInSpaceReconciler::default(),
            controls: StandInControlsState::new(controls_presentation),
            rule_set: RuleSet::default(),
            space_switch_animation,
            pending_switch_slot: None,
            in_flight_switch_target: None,
            space_stretch_duration_ms,
            window_frame_animation,
            rule_decisions: RuleDecisionLedger::new(),
            first_window_by_pid: BTreeMap::new(),
            rule_baseline_ready: false,
            rule_startup_windows: BTreeSet::new(),
            rule_startup_adoptable: BTreeSet::new(),
            rule_move_attempts: BTreeMap::new(),
        }
    }

    /// Shares the daemon's Space-switch override slot with this host so a
    /// completed switch's tail can see whether a newer, different target is
    /// waiting (ADR-0039 revision). Read-only: only the engine loop takes and
    /// clears the slot, immediately before dispatching it.
    pub(crate) fn set_pending_switch_slot(&mut self, slot: Rc<RefCell<Option<KeyBinding>>>) {
        self.pending_switch_slot = Some(slot);
    }

    /// Whether the override slot holds a switch request that resolves to a
    /// Space other than `confirmed`. The comparison resolves the pending
    /// request against the same display inventory this switch used, so an
    /// index target maps through the order the switch itself was resolved
    /// with. An unresolvable pending request counts as superseding: its own
    /// dispatch will report the failure, and the tail for the confirmed Space
    /// would still be wasted work.
    ///
    /// This decides the tail skip only. The gesture transport is
    /// step-relative, so the pending switch itself is dispatched from the
    /// *confirmed* state — after this switch's readback has run to its own
    /// settle — never from a mid-transition Space.
    fn pending_switch_supersedes(
        &self,
        confirmed: SpaceId,
        displays: &[DisplayInfo],
        focus_display_id: &DisplayId,
    ) -> bool {
        let Some(slot) = &self.pending_switch_slot else {
            return false;
        };
        let binding = slot.borrow();
        let Some(binding) = binding.as_ref() else {
            return false;
        };
        let HotkeyCommand::SwitchSpace(target) = &binding.command else {
            return false;
        };
        match resolve_space_target(displays, focus_display_id, target) {
            Some(resolved) => resolved.space != confirmed,
            None => true,
        }
    }

    /// Installs the window-rule configuration this daemon reads at startup.
    ///
    /// The first readable inventory (the baseline) decides which windows
    /// existed before the daemon started. With `adoptExisting = false` they
    /// are marked not adopted; with `true`, only the ones on a currently
    /// visible Space are left for rule evaluation (ADR-0034).
    pub(crate) fn set_rule_set(&mut self, rule_set: RuleSet) {
        self.rule_baseline_ready = false;
        self.rule_set = rule_set;
    }

    fn apply_current_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for_directed(&display, spool_domain::PassOrigin::Command);
    }

    /// The swap entry's layout pass (ADR-0044): the keyboard/container swap
    /// is the tracer entry whose yielding windows fly through the AppKit-
    /// native park path. A distinct origin keeps the swap's entry identity
    /// for the entry matrix evidence.
    fn apply_current_layout_for_swap(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for_directed(&display, spool_domain::PassOrigin::Swap);
    }

    /// Layer toggles reflow the Window Chain from cached facts. They must not
    /// read live window frames: one write per changed slot is enough, and the
    /// next dirty reconcile owns convergence. Background origin: a reflow's
    /// changed windows write instantly (spec's entry matrix), while windows
    /// already animating keep holding their flights.
    fn apply_reflow_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if self.engine.is_maximizing() {
            self.apply_maximize_layout_for(&display);
            return;
        }
        let _ = self.apply_interactive_layout_for(
            &display,
            spool_domain::PassOrigin::Background,
            &BTreeSet::new(),
        );
    }

    fn apply_interactive_layout(&mut self) -> Option<LayoutPassReport> {
        let display = self.target_display()?;
        // The gesture's MouseUp landing is a user-driven command commit
        // (Slot Drag swap, ticket 04): its changed windows animate their
        // slide into the new slot. The Split Handle release uses its own
        // entry (`PassOrigin::SplitHandleRelease`, ADR-0044 §6) and never
        // reaches this wrapper.
        self.apply_interactive_layout_for(
            &display,
            spool_domain::PassOrigin::Command,
            &BTreeSet::new(),
        )
    }

    fn apply_interactive_layout_for(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
        write_through: &BTreeSet<WindowId>,
    ) -> Option<LayoutPassReport> {
        if !self.engine.effective_tiling_enabled() || !self.desktop_io_enabled {
            return None;
        }
        // ADR-0044 §6: while the Split Handle drag is live the gesture owns
        // zero-write semantics — every pass (command, window-gone refill,
        // reflow) defers, and the MouseUp release pass lands the newest tree.
        // The release pass itself is outside this gate: `end_pointer_interaction`
        // ends the drag before it lands.
        if self.split_handle_drag.is_active() {
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "layout pass deferred while the split handle drag is live",
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return None;
        }
        let interactive = InteractiveWindowWriter(&self.writer);
        let grace =
            standin_controls::ControlGraceWriter::new(&interactive, self.controls.pending());
        let writer = ParkedLandingWriter {
            inner: &grace,
            parked: write_through,
            visible_frame: display.visible_frame,
            offscreen_corner: self.engine.offscreen_corner(),
        };
        let facts = spool_domain::PassFacts {
            origin,
            screen_bounds: display.visible_frame,
            offscreen_corner: self.engine.offscreen_corner(),
        };
        // The interactive pass runs directly against the current Known
        // Space's state, like the settled pass below (see the wiring note
        // there); no current Space is the empty report, not a skipped tail.
        let (report, begins) = match self.engine.layout_pass_state(None) {
            Some((tree, memory)) => {
                let policy = spool_domain::OnScreenTransitionPolicy::new();
                spool_domain::apply_interactive_layout_with_presentation(
                    &tree,
                    facts,
                    &writer,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    memory,
                    self.presentation.as_mut(),
                    &policy,
                    write_through,
                )
            }
            None => (LayoutPassReport::default(), Vec::new()),
        };
        if !begins.is_empty() {
            let handed_over: Vec<spool_domain::PresentationBegin> = begins
                .iter()
                .map(|begin| spool_domain::PresentationBegin {
                    window_id: begin.window_id,
                    from: begin.from,
                    to: begin.effect.frame(),
                })
                .collect();
            self.presentation.began(&handed_over);
            self.report_transition_diagnostic(
                "layout transitions begun",
                begins.iter().map(|begin| begin.window_id).collect(),
            );
        }
        self.fly_pending_stand_in_flights();
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.arm_layout_echoes(&report);
        #[cfg(debug_assertions)]
        self.report_probe_interactive_layout(&report, begins.len());
        self.present_current_interaction_from_cache();
        Some(report)
    }

    /// Debug-only system-probe evidence: one notice per interactive layout so
    /// `RM-INPUT-002` can prove a Slot Drag commit lays out exactly once and
    /// native drags never lay out at all. `begins` counts the windows the
    /// pass handed to the park path instead of writing — with the
    /// animation on, the commit's presentation is begins, not writes.
    #[cfg(debug_assertions)]
    fn report_probe_interactive_layout(&self, report: &LayoutPassReport, begins: usize) {
        if crate::debug_seam::system_probe_window_ids().is_none() {
            return;
        }
        let written = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .count();
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("written".into(), written.to_string());
        fields.insert("begins".into(), begins.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "probe interactive layout",
            fields,
            std::collections::BTreeMap::new(),
        ));
    }

    fn apply_layout_for(&mut self, display: &DisplayInfo, origin: spool_domain::PassOrigin) {
        self.apply_layout_for_directed(display, origin);
    }

    /// The settled layout pass. `origin` reports where the pass came from:
    /// the command entries, Manual Reconcile and display reflow route their
    /// changed windows through the ADR-0044 dual path (direct write or park
    /// flight, tickets 02/04/05); every other origin (startup, event-driven
    /// reconcile, rule moves, space-switch tails) keeps the instant
    /// semantics, but still holds or re-targets a window whose flight is
    /// already running — a running animation never fights a reconcile write.
    fn apply_layout_for_directed(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
    ) {
        if !self.engine.effective_tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        // ADR-0044 §6: same zero-write deferral as the interactive pass —
        // a command or window-gone pass issued mid-drag must not write the
        // cascade the gesture will land on MouseUp.
        if self.split_handle_drag.is_active() {
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "layout pass deferred while the split handle drag is live",
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return;
        }
        if self.engine.is_maximizing() {
            self.apply_maximize_layout_for(display);
            return;
        }
        let writer =
            standin_controls::ControlGraceWriter::new(&self.writer, self.controls.pending());
        let facts = spool_domain::PassFacts {
            origin,
            screen_bounds: display.visible_frame,
            offscreen_corner: self.engine.offscreen_corner(),
        };
        // The layout pass runs directly against the current Known Space's
        // state (ADR-0042: the daemon owns origin, writer wrapping and the
        // presentation strategy; the engine only projects the pass state).
        // No current Space is the empty report, not a skipped pass tail:
        // the post-pass tail below still runs on the empty report.
        let (report, begins) = match self.engine.layout_pass_state(None) {
            Some((tree, memory)) => {
                let pass_now = Instant::now();
                let (report, begins) = spool_domain::apply_settled_layout_with_transitions(
                    &tree,
                    facts,
                    &self.desktop,
                    &writer,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    memory,
                    self.presentation.as_mut(),
                    pass_now,
                );
                // Ticket 02 (ADR-0044 §4): an animation-intent write arms the
                // bounded compositor-check exemption — the application tweens
                // the frame over its measured bound, so Fix A's cross-check
                // waits until the window expires, then judges the settled
                // frame through the existing bounded retry. `record_applied`
                // cleared any earlier deadline during the pass; this arms the
                // fresh one from the pass's own clock.
                for result in &report.window_results {
                    if matches!(result.status, LayoutWindowStatus::Written(_))
                        && result.transition.kind == spool_domain::TransitionKind::Animated
                    {
                        memory.arm_tween_exemption(
                            result.window_id,
                            pass_now + spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION,
                        );
                    }
                }
                (report, begins)
            }
            None => (LayoutPassReport::default(), Vec::new()),
        };
        if !begins.is_empty() {
            let handed_over: Vec<spool_domain::PresentationBegin> = begins
                .iter()
                .map(|begin| spool_domain::PresentationBegin {
                    window_id: begin.window_id,
                    from: begin.from,
                    to: begin.effect.frame(),
                })
                .collect();
            self.presentation.began(&handed_over);
            self.report_transition_diagnostic(
                "layout transitions begun",
                begins.iter().map(|begin| begin.window_id).collect(),
            );
        }
        self.fly_pending_stand_in_flights();
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.arm_layout_echoes(&report);
        // The settled pass wrote (or confirmed) window geometry: both the
        // placement and the window stack the handle's visible difference is
        // derived from may have changed (ADR-0043 §2). The mark is consumed
        // at the next tick; the present below still carries the fresh
        // placement geometry either way.
        self.slot_handle_hover.mark_diff_dirty();
        self.present_current_interaction();
        self.defer_layout_if_unreadable(&report);
    }

    /// A settled pass that could not read a window's facts skipped its write.
    /// That is a deferred write, not a pass without work: keep the scheduler
    /// dirty so the next reconcile retries, and remember the deferral so the
    /// command path does not report a landed layout. The retry rate is bounded
    /// by `prepare_window_snapshot` in `on_tick`, not by this mark: an
    /// unreadable window cannot make the Loop reconcile every frame.
    fn defer_layout_if_unreadable(&mut self, report: &LayoutPassReport) {
        if report.unreadable_windows.is_empty() {
            return;
        }
        self.layout_deferred = true;
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::LayoutFactsUnreadable);
    }

    /// Whether the last command deferred a window write because its facts were
    /// unreadable. The next reconcile retries; the RPC result says so.
    pub(crate) fn layout_deferred(&self) -> bool {
        self.layout_deferred
    }

    /// Present one Space's Split Handles from its current spine tree. While the
    /// Space maximizes the placement list is empty, which retracts the layers
    /// without destroying the resident Underlay panel (ADR-0028).
    fn present_split_handles_for_space(
        &mut self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        let placements = if self.space_is_maximizing(space) {
            Vec::new()
        } else {
            self.engine
                .view(space)
                .map(|view| {
                    let tree = view.spine_tree();
                    split_handle_placements(&tree, display.visible_frame)
                })
                .unwrap_or_default()
        };
        self.interaction
            .update_split_handles_for_space(space, &placements);
    }

    fn present_visible_space_handles(&mut self, visible: &[(spool_domain::SpaceId, DisplayInfo)]) {
        for (space, display) in visible {
            // A native fullscreen Space takes no split handles: Spool does not
            // tile it (spec §6.1/§6.2), so a handle there would be an
            // interactive surface for a layout that does not exist. This is a
            // presentation-only skip; the gesture cleanup and stand-in paths
            // keep their existing Visible Space semantics.
            if spool_domain::current_space_is_fullscreen(display) {
                continue;
            }
            self.present_split_handles_for_space(*space, display);
        }
        // Retire handles only for Spaces that no longer exist in the engine.
        // Visible Spaces keep their resident windows when they leave the
        // screen: macOS hides them, and switching back shows them without a
        // rebuild.
        let known_spaces = self
            .engine
            .initialized_spaces()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.interaction.retain_split_handle_spaces(&known_spaces);
        self.backdrop.retain_spaces(&known_spaces);
    }

    pub(super) fn cancel_pointer_interactions_outside_visible_spaces(&mut self) {
        match self.visible_spaces() {
            Ok(visible) => {
                let visible_spaces = visible
                    .iter()
                    .map(|(space, _)| *space)
                    .collect::<BTreeSet<_>>();
                self.cancel_pointer_interactions_not_visible(&visible_spaces);
            }
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                // If current visibility is unreadable, preserving a live drag
                // risks applying its next event to a different current Space.
                self.cancel_all_pointer_interactions();
            }
        }
    }

    fn refresh_visible_split_handles(&mut self) {
        if !self.engine.effective_tiling_enabled() {
            // Tiling-off and global pauses have no interactive handles, even
            // when an explicit Space command triggers this refresh. The
            // windows stay resident.
            self.slot_handle_hover.clear_context();
            self.interaction.clear_interaction_presentation();
            return;
        }
        let visible = match self.visible_spaces() {
            Ok(visible) => visible,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                return;
            }
        };
        let visible_spaces = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        self.cancel_pointer_interactions_not_visible(&visible_spaces);
        self.present_visible_space_handles(&visible);
    }

    fn present_current_interaction(&mut self) {
        self.present_current_interaction_impl();
    }

    fn present_current_interaction_from_cache(&mut self) {
        self.present_current_interaction_impl();
    }

    fn present_current_interaction_impl(&mut self) {
        let space = self.engine.current_space();
        let display = space.and_then(|space| {
            self.desktop
                .displays()
                .ok()
                .and_then(|displays| spool_domain::owner_display(&displays, space).cloned())
        });
        if let (Some(space), Some(display)) = (space, display) {
            self.present_split_handles_for_space(space, &display);
        }
        self.present_backdrop();
    }

    /// The Slot Drag Handle's reveal machine advance + trigger consumption on
    /// the engine-loop boundary (ADR-0043 §5).
    ///
    /// The recompute triggers (window-stack facts, the session-window poll, a
    /// completed layout pass) only mark the difference dirty; this method is
    /// where the mark is consumed — the next present recomputes it. The
    /// machine itself advances through its debounce deadlines here, and a
    /// verdict flip re-delivers the current placement so the resident Overlay
    /// handle's visibility follows the machine (ADR-0043, ticket 02: the
    /// carrier is the Floating Overlay; the reveal verdict rides the
    /// placement's `revealed` flag).
    fn advance_slot_handle_hover(&mut self, now: Instant) {
        if !self.engine.effective_tiling_enabled() {
            return;
        }
        if self.slot_drag.is_some() || self.split_handle_drag.is_active() {
            return;
        }
        if self.slot_handle_hover.take_diff_dirty() {
            // Force the next recompute of the visible difference; the machine
            // state survives because a recompute is a geometry fact, not a
            // pointer-context reset.
            self.slot_handle_hover.clear_observed();
        }
        self.slot_handle_hover.advance(now);
        if self.slot_handle_hover.take_verdict_flip() {
            // Verdict flipped (debounced enter completed, exit completed, or
            // the difference emptied): re-deliver the placement so the
            // resident handle hides or shows. The overlay presentation is
            // declarative — the same placement re-delivered with the new
            // verdict reuses the resident layer.
            let Some(mut placement) = self.current_slot_drag_handle_placement() else {
                return;
            };
            self.refresh_slot_handle_visibility(&mut placement);
            placement.revealed = self.slot_handle_hover.presents();
            self.interaction
                .update_slot_drag_handle_for_space(placement.space_id, Some(placement));
        }
    }

    /// Hides the current Space's Slot Drag Handle without destroying it. Other
    /// Spaces keep their own resident handles.
    fn hide_slot_drag_handle(&mut self, space: Option<spool_domain::SpaceId>) {
        // A hidden handle has no hover context: the reveal machine resets and
        // the next present recomputes the visible difference from scratch
        // (ADR-0043 §5 — hover is a pointer fact about one placement, never
        // carried across contexts such as a Space switch or a pause).
        self.slot_handle_hover.clear_context();
        if let Some(space) = space {
            self.interaction
                .update_slot_drag_handle_for_space(space, None);
        }
    }

    fn present_slot_drag_handle(
        &mut self,
        current_space: Option<spool_domain::SpaceId>,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(mut placement) => {
                self.refresh_slot_handle_visibility(&mut placement);
                // The reveal verdict is the daemon's (ADR-0043 §5): the
                // platform layer only executes it. While a gesture owns the
                // pointer the machine is frozen, so the verdict stays what it
                // was at MouseDown — the revealed handle keeps presenting
                // through the drag (ADR-0043 §5 手势优先).
                placement.revealed = self.slot_handle_hover.presents();
                let space = placement.space_id;
                self.interaction
                    .update_slot_drag_handle_for_space(space, Some(placement));
            }
            None => self.hide_slot_drag_handle(current_space),
        }
    }

    /// Computes the Slot Drag Handle's visible difference (ADR-0043 §2) and
    /// fills it into the placement delivered to the interaction port.
    ///
    /// The recomputation is trigger-driven, never polled: it runs when the
    /// placement geometry changed or a window-stack trigger marked the
    /// difference dirty (window appear/disappear/move facts, the session
    /// window poll, a completed layout pass). Between triggers the cached
    /// difference is reused — the ADR accepts that a stack change is at most
    /// one event ahead of the recompute, and click correctness never depends
    /// on it (`PointerOrigin::Local` + the input shape decide that).
    fn refresh_slot_handle_visibility(
        &mut self,
        placement: &mut spool_domain::SlotDragHandlePlacement,
    ) {
        if !self.slot_handle_hover.needs_recompute(placement) {
            placement.visible_rects = self.slot_handle_hover.visible_rects().to_vec();
            return;
        }
        match self.slot_handle_visible_rects(placement.handle_rect) {
            Some(rects) => {
                // An unreadable pointer reads as outside: without a pointer
                // fact the machine fails closed to hidden.
                let pointer_inside = self
                    .desktop
                    .pointer_location()
                    .map(|point| rects.iter().any(|rect| rect.contains(point)))
                    .unwrap_or(false);
                self.slot_handle_hover
                    .adopt_region(rects, pointer_inside, Instant::now());
                self.slot_handle_hover.observe_placement(placement);
                self.slot_handle_hover.clear_unreadable_episode();
            }
            None => {
                // The window-stack enumeration is unreadable: the old
                // difference must not survive silently. Fail closed to an
                // empty difference and diagnose once per outage episode.
                if !self.slot_handle_hover.unreadable_reported() {
                    self.slot_handle_hover.mark_unreadable_reported();
                    self.report_error(
                        "slot drag handle visibility unreadable",
                        "the WindowServer hit-test order could not be read; \
                         the handle's visible difference is cleared until the \
                         next successful recompute"
                            .into(),
                    );
                }
                self.slot_handle_hover
                    .adopt_region(Vec::new(), false, Instant::now());
            }
        }
        placement.visible_rects = self.slot_handle_hover.visible_rects().to_vec();
    }

    /// The handle pixels the current window stack leaves visible: the hit
    /// rect minus every occluding window above the carrier (ADR-0043 §2).
    /// `None` means the enumeration itself was unreadable.
    fn slot_handle_visible_rects(&self, hit_rect: Rect) -> Option<Vec<Rect>> {
        let windows = self.desktop.window_hit_test_order().ok()?;
        let own_process = spool_domain::ProcessId(std::process::id() as i32);
        let occluders = windows
            .iter()
            .filter(|window| occludes_slot_handle(window, own_process))
            .filter_map(|window| window.cg_bounds)
            .filter(|bounds| bounds.intersects(hit_rect))
            .collect::<Vec<_>>();
        Some(spool_domain::visible_rect_difference(hit_rect, &occluders))
    }

    fn present_backdrop(&mut self) {
        let current_space = self.engine.current_space();
        if !self.engine.effective_tiling_enabled() {
            // A global clear is a hover-context reset too: nothing may stay
            // revealed across a pause or tiling-off (ADR-0043 §5).
            self.slot_handle_hover.clear_context();
            self.interaction.clear_interaction_presentation();
            self.backdrop.present(None, &[]);
            return;
        }
        if !self.desktop_io_enabled {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
            return;
        }
        if let Some(space) = current_space
            && self.space_is_visible(space) == Some(false)
        {
            // A per-Space window binds to whichever Space is frontmost when it
            // first orders in, and re-ordering never rebinds it (ADR-0024).
            // `SpaceChanged` reaches this path before the next reconcile has
            // adopted the new active Space, so presenting the old Space's
            // surfaces here would bind its windows to the visible Space. Clear
            // the stale Space instead and let the next pass present the real
            // one.
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(current_space, &[]);
            return;
        }
        let Some(display) = self.target_display() else {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
            return;
        };
        let Some(view) = self.engine.current_space_view() else {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
            return;
        };
        let tree = view.spine_tree();
        let focus_owner = view.focus_owner();
        // Maximize keeps the target focused but parks every neighbour, so the
        // Slot Drag Handle would still point at the target's old Slot inside a
        // layout the screen no longer shows. Retract it for the maximizing
        // Space; the next present after exit derives it from the restored tree.
        let slot_drag_handle = current_space
            .filter(|space| !self.space_is_maximizing(*space))
            .and_then(|space| {
                SlotDragState::handle_placement(
                    space,
                    &tree,
                    focus_owner,
                    display.visible_frame,
                    spool_domain::InteractionPresentationSpec::default(),
                )
            });
        self.present_slot_drag_handle(current_space, slot_drag_handle);

        let split_resize = self.engine.current_space().and_then(|space| {
            if self.split_handle_drag.space_id() != Some(space) || self.space_is_maximizing(space) {
                return None;
            }
            let placements = split_handle_placements(&tree, display.visible_frame);
            self.split_handle_drag
                .current_placement(&placements)
                .map(|placement| placement.parent_rect)
        });
        let (drag_source, drag_targets, drag_target_active) = match self
            .slot_drag
            .as_ref()
            .filter(|slot_drag| self.slot_drag_is_current(slot_drag))
        {
            Some(slot_drag) => (
                Some(slot_drag.source_window()),
                slot_drag.target_windows().collect(),
                self.slot_drag_hover,
            ),
            None => (None, Vec::new(), None),
        };
        let maximized = self.engine.maximize_target();
        let candidates = BackdropCandidates {
            focus: focus_owner.tiling_window_id(),
            maximized,
            drag_source,
            drag_targets,
            drag_target_active,
            split_resize,
        };
        let surfaces = backdrop_surfaces(
            &tree,
            display.visible_frame,
            // The maximized border lives in the ring: its layer is the window
            // frame expanded by the ring, which is exactly `visible_frame`.
            display.visible_frame,
            &self.backdrop_presentation,
            &candidates,
        );
        let surfaces = self.visible_backdrop_surfaces(surfaces, &display);
        self.backdrop.present(current_space, &surfaces);
    }

    /// A band surface is invisible when its own window covers the visible
    /// frame or is in native full screen. `maximized` and the drag states are
    /// exempt: `maximized` draws its border in the ring the covering window
    /// leaves uncovered, and a drag outline stays a transient Overlay layer,
    /// so both surfaces must reach their presenter.
    fn visible_backdrop_surfaces(
        &self,
        surfaces: Vec<BackdropSurface>,
        display: &DisplayInfo,
    ) -> Vec<BackdropSurface> {
        surfaces
            .into_iter()
            .filter(|surface| {
                if surface.state == BackdropState::Maximized || surface.state.is_drag() {
                    return true;
                }
                let Some(window_id) = surface_window(surface) else {
                    return true;
                };
                let covers_screen = |frame: Rect| {
                    frame.size.width >= display.visible_frame.size.width - 10.0
                        && frame.size.height >= display.visible_frame.size.height - 10.0
                };
                match self.desktop.latest_window_fact(window_id) {
                    Some(fact) => !(fact.is_full_screen || fact.frame.is_some_and(covers_screen)),
                    None => true,
                }
            })
            .collect()
    }

    pub(crate) fn poll_session_window_set(&mut self) {
        if !self.desktop_io_enabled {
            return;
        }
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        else {
            return;
        };
        let snapshot = windows
            .into_iter()
            .filter(|window| window.layer == WindowLayer::Normal)
            .map(|window| (window.id, window.is_on_screen))
            .collect::<BTreeSet<_>>();
        if self.session_window_set.as_ref() != Some(&snapshot) {
            self.session_window_set = Some(snapshot);
            if self.slot_drag.is_some() {
                self.cancel_slot_drag();
            }
            // An unobserved application's window set changed: the handle's
            // visible difference is derived from the WindowServer stack, so
            // the change re-computes it at the next tick (ADR-0043 §2).
            self.slot_handle_hover.mark_diff_dirty();
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SessionWindowSetChanged);
        }
    }

    fn poll_session_window_set_if_due(&mut self) {
        let now = Instant::now();
        // ADR-0011 fixes this fallback at one second. It is not the discovery
        // path for applications the daemon observes: their `AXWindowCreated`
        // attaches in the launch/activation batch. It only bounds how long an
        // unobserved or failed-to-observe application can go unnoticed.
        let due = self
            .last_session_poll
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1));
        if due {
            self.last_session_poll = Some(now);
            self.poll_session_window_set();
        }
    }

    fn retain_managed_standins(&mut self) {
        let keep = self
            .engine
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.standins.retain_presented(&keep);
        // A window the reconcile no longer manages (application terminated or
        // hidden without a per-window fact) must not keep a timeline alive to
        // re-present a dismissed cover (ticket 06).
        self.cancel_transitions_not_kept(&keep);
    }

    /// Which stand-ins stand in for a window the user can see.
    fn sync_standin_visibility(&mut self, visible: &[(spool_domain::SpaceId, DisplayInfo)]) {
        let visible_tiling = visible
            .iter()
            .flat_map(|(space, _)| {
                self.engine
                    .view(*space)
                    .map(|view| view.window_chain().window_ids())
                    .unwrap_or_default()
            })
            .collect::<BTreeSet<_>>();
        self.standins.set_visible_windows(&visible_tiling);
    }

    fn sync_standin_visibility_from_current_displays(&mut self) {
        if let Ok(visible) = self.visible_spaces() {
            self.sync_standin_visibility(&visible);
        }
    }

    fn forget_windows_from_other_spaces_and_dismiss(
        &mut self,
        window_ids: &[WindowId],
        keep: spool_domain::SpaceId,
    ) -> bool {
        for window_id in window_ids {
            if self
                .engine
                .window_space(*window_id)
                .is_some_and(|space| space != keep)
            {
                self.standins.dismiss(*window_id);
            }
        }
        self.engine
            .forget_windows_from_other_spaces(window_ids, keep)
    }

    fn report_observation_failure(&self, failure: &WindowObservationFailure) {
        let mut fields = BTreeMap::new();
        fields.insert("pid".into(), failure.pid.0.to_string());
        fields.insert("reason".into(), failure.reason.clone());
        // ADR-0032: an unreadable AX fact is not an absent window. The window
        // stays a fact through the Session Window Set poll; name that fallback
        // so the degradation is visible in the log instead of only in behavior.
        fields.insert("fallback".into(), "sessionWindowSetPoll".into());
        // A just-launched application often answers `AXErrorCannotComplete`
        // while it is still starting up. The next activation event (and every
        // reconcile for a managed application) retries registration, so the
        // polling fallback usually lasts milliseconds, not until discovery.
        fields.insert(
            "retry".into(),
            "nextApplicationEventOrManagedReconcile".into(),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "window observation could not be established",
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_window_error(&self, message: &str, window_id: WindowId, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_state_transition(&self, message: &str, key: &str, value: String) {
        let mut fields = BTreeMap::new();
        fields.insert(key.into(), value);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// A Layout Geometry Echo was absorbed (ADR-0014 §4), so this fact never
    /// became a Dirty Mark. Reported at `Info` rather than `Notice`: layout
    /// passes routinely produce these, so they are diagnostic detail, but the
    /// file sink keeps everything above `Debug`, which leaves the line
    /// available when a write the application did not honor has to be traced
    /// back. At most one line per window per suppression round; `fact` names
    /// the first absorbed kind, `suppression_remaining_ms` the round's leftover
    /// budget, `write_generation` the write whose echo this was, and `evidence`
    /// how the frame was checked (`matched`, `expectation-missing`, or
    /// `unreadable`).
    fn report_layout_echo_absorbed(
        &self,
        window: WindowId,
        generation: u64,
        fact: &'static str,
        evidence: &'static str,
        remaining: Duration,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("fact".into(), fact.into());
        fields.insert("write_generation".into(), generation.to_string());
        fields.insert("evidence".into(), evidence.into());
        fields.insert(
            "suppression_remaining_ms".into(),
            remaining.as_millis().to_string(),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Info,
            "layout geometry echo absorbed",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A geometry fact arrived inside a suppression round but the WindowServer
    /// reports a frame the write did not ask for, so the fact is treated as a
    /// real change: the echo entry is dropped and the scheduler marks dirty.
    /// Reported at `Notice` with both frames and the write generation, which is
    /// how this line is told apart from an absorbed echo at `Info`.
    fn report_layout_echo_mismatch(
        &self,
        window: WindowId,
        generation: u64,
        fact: &'static str,
        expected: Rect,
        observed: Rect,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("fact".into(), fact.into());
        fields.insert("write_generation".into(), generation.to_string());
        fields.insert("expected_frame".into(), describe_rect(expected));
        fields.insert("observed_frame".into(), describe_rect(observed));
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "layout geometry echo did not match the write",
            fields,
            BTreeMap::new(),
        ));
    }

    /// One line per Focus Owner change, so adoption latency is visible in the
    /// log: `source` says whether the `ApplicationActivated` live read, the
    /// retained background fact, or the full reconcile adopted the window.
    fn report_focus_adopted(&self, source: &str, window: WindowId) {
        let mut fields = BTreeMap::new();
        fields.insert("source".into(), source.into());
        fields.insert("window".into(), window.0.to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "focus owner adopted",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Reports AX focus landing in an invisible Space, at most once per
    /// `(focused_space, current_space)` pair so a stuck AX focus does not log
    /// on every tick.
    fn report_invisible_ax_focus(&mut self, focused_space: SpaceId) {
        let current_space = self.engine.current_space();
        let pair = (focused_space, current_space);
        if self.last_reported_invisible_focus == Some(pair) {
            return;
        }
        self.last_reported_invisible_focus = Some(pair);
        let mut fields = BTreeMap::new();
        fields.insert("focused_space".into(), focused_space.0.to_string());
        fields.insert(
            "current_space".into(),
            current_space
                .map(|space| space.0.to_string())
                .unwrap_or_else(|| "none".into()),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            INVISIBLE_AX_FOCUS_MESSAGE,
            fields,
            BTreeMap::new(),
        ));
    }

    /// A ratio shortcut with no applicable split is a deliberate no-op, not a
    /// failure; it must still be diagnosable when a hotkey appears dead.
    fn report_layout_ratio_no_op(
        &self,
        action: LayoutRatioAction,
        outcome: SlotProfileEditOutcome,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("action".into(), action.as_str().into());
        fields.insert("reason".into(), outcome.as_str().into());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "layout ratio shortcut has no target",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A requested Space switch did not settle through the system gesture.
    ///
    /// There is deliberately no private fallback: `SLSManagedDisplaySetCurrentSpace`
    /// skips the WindowServer's shown-Space bookkeeping and can leave two
    /// Spaces composited on one display, so the command reports failure and
    /// leaves the next attempt to the user or the next automatic pass.
    fn report_space_switch_failure(
        &self,
        space: SpaceId,
        display: &DisplayId,
        outcome: SpaceSwitchOutcome,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("space".into(), space.0.to_string());
        fields.insert("display".into(), display.0.clone());
        fields.insert("outcome".into(), outcome.as_str().into());
        fields.insert(
            "reason".into(),
            "the native Space gesture did not land; no private current-Space write was attempted"
                .into(),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "Space switch failed",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A `SpaceTarget::Index` named an ordinal the display does not have.
    ///
    /// The shortfall is reported instead of clamped: an index past the strip is
    /// a configuration mistake, and switching to the nearest Space would hide
    /// it behind a switch that looks like it worked.
    fn report_space_index_out_of_range(&self, display: &DisplayInfo, index: usize) {
        let available = display.spaces.as_ref().map_or(0, Vec::len);
        let mut fields = BTreeMap::new();
        fields.insert("display".into(), display.id.0.clone());
        fields.insert("requestedIndex".into(), index.to_string());
        fields.insert("availableSpaces".into(), available.to_string());
        fields.insert(
            "reason".into(),
            format!("display has only {available} Spaces; requested index {index}"),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "Space index out of range",
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_error(&self, message: &str, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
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
