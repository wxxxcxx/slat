//! Engine orchestration split across startup, reconcile, interaction,
//! shutdown, and diagnostic modules.

mod activation;
mod appeared;
mod candidates;
mod construct;
mod desired;

use desired::{DesiredWindowWrite, captured_window_write};
pub(crate) use desired::{DesiredWriteBuffer, EngineWindowWriter};
mod diagnostics;
mod diagnostics_report;
mod drag_gate;
mod dump;
mod e2e;
mod execute;
mod floating;
mod focus;
mod frame_animator;
mod fullscreen;
mod handover;
mod identity_access;
mod interaction;
mod layout;
mod maximize;
mod overlay_reveal;
mod platform;
mod presentation;
mod reconcile;
mod registry_ports;
mod rules;
mod shutdown;
mod space;
mod standins;
mod startup;
mod status;
#[cfg(test)]
mod tests;
mod tick_schedule;
mod toast;
mod toast_refusals;
mod transition;
mod window_actions;
mod world;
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
use execute::ActivationSpaceOrigin;
pub(crate) use execute::DirectionalHotkeyOutcome;
use maximize::{MaximizeExitAttempt, MaximizeExitTriggers};
use rules::RuleLedgers;
use space::RuleMoveCommit;
pub(crate) use space::bg_worker::{BackgroundSpaceWorker, ThreadedBgSpaceWorker};
pub(crate) use standins::ControlGrace;
pub(crate) use writers::EngineDesktop;
use writers::{GracefulRestoreRunner, control_grace_writer, interactive_control_grace_writer};

use crate::debug_seam::e2e_empty_desktop;
use crate::profile_store::SlotProfileStore;
use crate::standin_host::{StandInHost, StandInHostPort, StandInPresenterBridge, StandInTeardown};
use focus::{FocusGuard, PointerSpaceRefusal};
use overlay_reveal::{Gesture, OverlayReveal, RevealChange, RevealContext};
use slat_core::WindowClass;
use slat_core::{
    BackdropConfig, FloatingGeometry, FloatingMoveOutcome, GeometryOutcome, HotkeyCommand,
    KeyBinding, LayoutConfig, SlotDragState, SlotProfileEditOutcome, SpaceSwitchAnimation,
};
use slat_engine::{ReconcileGate, ReconcileScheduler};
pub(crate) use slat_platform_api::legacy::KnownSpacesExt;
use slat_platform_api::legacy::{
    BackdropCandidates, CloseWindowOutcome, ContainerId, ContainerMoveOutcome,
    ContainerSwapOutcome, ContainerSwapRejection, DiagnosticEvent, DiagnosticsReporting,
    DisplayAndSpaceReading, DisplayFocusOutcome, DisplayId, DisplayInfo, DisplayTarget,
    EngineCommand, EngineCommandResult, EngineFacts, FactValue, FocusDirection, FocusOwner,
    FrameAnimationSpec, FullscreenOutcome, LayoutEffect, LayoutPassReport, LayoutRatioAction,
    LayoutWindowStatus, LogicalWindowId, MaximizeOutcome, PauseReason, PointerEventObserving,
    PointerReading, PointerWriting, ProcessId, QuitAppOutcome, Rect, RuleAction, RuleApplication,
    RuleDecision, RuleEvaluation, RuleFacts, RuleRef, RuleSet, SlotDragStateExt, SpaceId,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching, SpaceTarget, SplitHandleDrag,
    StageManagerObserving, StandInLanding, StandInWrite, SurfaceId, SystemEventObserving, Window,
    WindowFactChange, WindowFilterOptions, WindowId, WindowLayer, WindowLimits,
    WindowObservationFailure, WindowObserving, WindowReading, WindowSpaceMoveOutcome,
    WindowSpaceMoving, WindowWriteError, WindowWriting, WriteIntent, backdrop_surfaces,
    current_space_is_fullscreen, resolve_display_target, resolve_space_target,
    split_handle_placements,
};
use space::SpaceSwitchSequencer;
use standins::SessionPoll;
use std::cell::RefCell;
#[cfg(debug_assertions)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The concrete Known Spaces state the daemon engine drives.
pub(crate) type KnownSpaces = slat_core::KnownSpaces<LayoutEffect, WindowLimits>;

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

pub(crate) struct EngineUiPorts<S = StandInHost> {
    standins: S,
    presentation: Box<dyn slat_platform_api::Presentation>,
}

pub(crate) struct EngineHostDependencies<D, W, G, S = StandInHost> {
    pub desktop: D,
    pub writer: W,
    pub diagnostics: G,
    pub desktop_diagnostics: G,
    pub observer: Box<dyn WindowObserving>,
    pub events: Box<dyn SystemEventObserving>,
    pub pointer: Box<dyn PointerEventObserving>,
    pub stage_manager: Box<dyn StageManagerObserving>,
    pub ui: EngineUiPorts<S>,
    pub profile_store: SlotProfileStore,
}

impl<S> EngineUiPorts<S> {
    pub(crate) fn new(standins: S, presentation: Box<dyn slat_platform_api::Presentation>) -> Self {
        Self {
            standins,
            presentation,
        }
    }
}

pub(crate) struct EngineHost<D, W, G, S = StandInHost>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: StandInHostPort,
{
    facts: EngineFacts,
    spaces: KnownSpaces,
    /// The single translator between OS surface identity and logical window
    /// identity. Every conversion in the daemon goes through this registry.
    pub(crate) identity: crate::identity::WindowIdentityRegistry,
    /// Pairs SkyLight `1325`/`1326` halves into Space handovers.
    pub(in crate::engine_host) handover_tracker: crate::identity::SpaceHandoverTracker,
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
    observer: Box<dyn WindowObserving>,
    events: Box<dyn SystemEventObserving>,
    pointer: Box<dyn PointerEventObserving>,
    stage_manager: Box<dyn StageManagerObserving>,
    standins: S,
    control_grace: ControlGrace,
    scheduler: ReconcileScheduler,
    completed_reconciles: u64,
    managed_processes: Vec<ProcessId>,
    /// The implementation package's declarative presentation seam. The daemon
    /// hands it full state; diffing and every layer cache live in the
    /// implementation.
    presentation_port: Box<dyn slat_platform_api::Presentation>,
    backdrop_presentation: BackdropConfig,
    profile_store: SlotProfileStore,
    split_handle_drag: SplitHandleDrag,
    split_handle_profile_changed: bool,
    /// Stand-in follow state for the active Split Handle drag (Item #196
    /// ticket 04): the dragged cascade's covered windows and the pre-drag
    /// Slot Profile cancel restores.
    split_handle_follow: Option<interaction::SplitHandleFollow>,
    /// The lifted source cover of the active Slot Drag
    /// (`window-drag-redesign` §2.2): the source Slot's rest rect, the grab
    /// offset and the lift tokens. Taken on release or cancel.
    slot_drag_lift: Option<interaction::SlotDragLift>,
    /// The layout presentation strategy (ADR-0042), chosen once from
    /// configuration at construction time: `InstantPresentation` writes every
    /// changed window, the daemon's `CompositePresentation` animates them
    /// through the ADR-0044 dual path — fitting targets write directly with
    /// animation intent, parked windows fly one AppKit-native stand-in
    /// animation. The interrupt extension (ticket 06) lets an external fact
    /// resolve a running flight; the stateless strategy keeps its no-op
    /// default.
    presentation: Box<dyn slat_platform_api::legacy::InterruptibleLayoutPresentation>,
    /// The layout-transition timeline this host runs, resolved once from
    /// `layoutTransitionDurationMs` / `layoutTransitionAnimation` at
    /// construction (ADR-0046 §2). A disabled configuration resolves to
    /// [`FrameAnimationSpec::DISABLED`], whose zero duration is already
    /// finished, so the per-frame driver never interpolates.
    frame_animation_spec: FrameAnimationSpec,
    slot_drag: Option<SlotDragState>,
    /// The target window currently under the pointer during a Slot Drag. It is
    /// presentation-only; resolution still comes from the frozen gesture.
    slot_drag_hover: Option<LogicalWindowId>,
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
    /// Surfaces for which Accessibility already delivered
    /// `AXUIElementDestroyed`, kept briefly so macOS's ~270 ms window-close
    /// fade-out animation (where `CGWindowListCopyWindowInfo` still reports
    /// `is_on_screen = true`) does not fool the `WindowVanished` reconcile
    /// into keeping the closing window in the tree.
    vanished_surfaces: BTreeMap<SurfaceId, Instant>,
    /// How many consecutive reconcile passes deferred at the snapshot gate.
    /// The first deferral and every sixtieth report one line, so a generation
    /// that never settles leaves a trace without flooding the log.
    snapshot_gate_deferrals: u32,
    /// The one Overlay Reveal state for the current Space (ADR-0043 §5,
    /// ADR-0045 §3, `.scratch/overlay-reveal/spec.md`): the Slot Drag Handle
    /// and Split Divider verdicts, the one shared window-stack snapshot and
    /// the recompute triggers' single dirty flag.
    overlay_reveal: OverlayReveal,
    /// The tiled Slot the pointer hovers (ADR-0043 §5, ticket 142): the
    /// handle hangs on the window under the pointer, not on the focused one.
    /// Resolved from the WindowServer hit-test order when the pointer crosses
    /// into another Slot, and kept across a leave so the exit debounce runs
    /// where the handle already is.
    slot_handle_hovered: Option<LogicalWindowId>,
    /// The pointer coordinate the last completed overlay reveal probe read.
    /// Together with `overlay_reveal_probe_dirty` it short-circuits ticks that
    /// would otherwise re-run WindowServer IPC with identical inputs.
    last_overlay_reveal_pointer: Option<slat_platform_api::legacy::Point>,
    /// Whether a layout, stack, sync or context change invalidated the last
    /// overlay reveal probe. Starts dirty so the first tick always probes.
    overlay_reveal_probe_dirty: bool,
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
    /// A floating geometry write whose observed frame has not settled yet.
    /// Polled on the tick boundary; no command blocks waiting for it.
    floating_settle: Option<floating::FloatingSettle>,
    /// Two-phase convergence engine owning the desired ledger, settlement
    /// confirmer, and frame timeline over opaque `PlatformWindow` handles.
    /// In production the injected platform is the implementation package's
    /// `MacosPlatform`; unit tests keep the legacy `HostPlatform` adapter.
    engine: slat_engine::Engine<platform::LivePlatform>,
    /// Geometry diff and settlement counters.
    shadow_stats: slat_engine::ShadowDiffStats,
    /// Whether the last converge reported convergence. A converged engine
    /// with no dirty mark or pending deadline lets the tick loop sleep.
    converged: bool,
    /// Live core state machine fed self-consistent `WorldFacts` snapshots
    /// carrying binding `SizeConstraints`.
    core: slat_core::CoreMachine,
    /// Last readable live window facts per surface, the cache the snapshot
    /// gate measures binding constraints against and the WorldFacts builder
    /// consumes.
    world_live: BTreeMap<SurfaceId, slat_platform_api::legacy::LiveWindow>,
    /// Binding window limits that were accepted by `core.apply_facts`.
    world_constraints: BTreeMap<SurfaceId, slat_platform_api::legacy::WindowLimits>,
    /// Cached display/Space topology for the WorldFacts snapshot.
    world_displays: Vec<slat_core::DisplaySpaces>,
    /// Last `Effect::Place` frames emitted by core, keyed by logical id.
    core_placements: BTreeMap<LogicalWindowId, Rect>,
    /// Pending intents from the latest core effect batch.
    core_intents: Vec<slat_engine::WindowIntent>,
    /// Geometry targets captured from the legacy layout/presentation writes
    /// while live writes run through `Engine::converge` (ticket 07a1).
    desired_writes: DesiredWriteBuffer,
    /// Whether the engine owns live geometry writes (`write_desired=true`).
    engine_writes_geometry: bool,
    appeared_write_confirmations: BTreeMap<WindowId, AppearedWriteConfirmation>,
    /// The e2e fake desktop's answer to "which window holds the system focus",
    /// once a fixture provides one. `Some(None)` is the fixture reporting no
    /// focused window; `None` reads the real system, which is every build that
    /// has no fixture (the field does not exist at all in release).
    #[cfg(debug_assertions)]
    e2e_live_focused_window: Option<Option<WindowId>>,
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
    pending_maximize_standin_settle: BTreeMap<LogicalWindowId, (StandInWrite, Option<Rect>)>,
    maximize_exits: MaximizeExitTriggers,
    /// A display topology change owes one re-anchor of the windows this engine
    /// parked outside a display that no longer exists (Spec §5.2).
    parked_rescue: ParkedRescue,
    /// The window-rule configuration this daemon started with.
    rule_set: RuleSet,
    /// The Space Switch transport config, the daemon's override slot, and the
    /// in-flight transition target (ADR-0039). [`space::sequencer::
    /// SpaceSwitchSequencer`] owns every entry; adding switch state means
    /// extending that struct, not this one.
    space_switch: SpaceSwitchSequencer,
    /// The Space-switch Toast's landing edge (`.scratch/toast/spec.md`): the
    /// last Space the engine presented, so only a real adoption is announced.
    space_toast: toast::SpaceToastEdge,
    /// Unified background `UserDesktop` Space discovery, hydration, pre-layout
    /// settle-retry state, and its non-optional [`BackgroundSpaceWorker`].
    bg_pipeline: space::bg_pipeline::BackgroundSpacePipeline,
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
    slat_core::RESTORE_SETTLE
}
