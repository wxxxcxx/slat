//! Engine orchestration split across startup, reconcile, interaction,
//! shutdown, and diagnostic modules.

mod diagnostics;
mod hover;
mod interaction;
mod reconcile;
mod shutdown;
mod standin_controls;
mod standin_space;
mod startup;
#[cfg(test)]
mod tests;
mod transition;

pub(crate) use diagnostics::FileDiagnostics;
use standin_controls::StandInControlsState;
use standin_space::StandInSpaceReconciler;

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

const LAYOUT_GEOMETRY_ECHO_BURST: Duration = Duration::from_millis(100);

/// A newly launched application animates its first window into place. The
/// appeared fast path can win that race by writing the tiled frame while the
/// opening animation is still running, and AppKit then restores the window's
/// default frame without posting another AX notification. Re-assert the same
/// target once the animation must be over instead of leaving the window on its
/// default frame until the next unrelated event.
const APPEARED_WRITE_CONFIRM_DELAY: Duration = Duration::from_millis(250);
const APPEARED_WRITE_CONFIRM_ATTEMPTS: u8 = 2;
/// AppKit/AX may round or clamp a written frame by a few points. Only a frame
/// that is clearly the application's default counts as a lost write.
const APPEARED_WRITE_CONFIRM_TOLERANCE: f64 = 8.0;

#[derive(Clone, Copy)]
struct AppearedWriteConfirmation {
    pid: ProcessId,
    space: SpaceId,
    target: Rect,
    due: Instant,
    remaining: u8,
}

fn frames_close(lhs: Rect, rhs: Rect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.origin.y - rhs.origin.y).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.size.width - rhs.size.width).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.size.height - rhs.size.height).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
}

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

/// Who asked for a Window Activation. Neither path may move the user's Space:
/// directional commands treat an invisible target as "no window found", and a
/// click operates only on what is already visible. Only commands that name an
/// explicit target go through the Space-switching path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivationSpaceOrigin {
    Command,
    Pointer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatingMoveObservation {
    Observed(Rect),
    Unchanged,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DirectionalHotkeyOutcome {
    FloatingMove(FloatingMoveOutcome),
    Swapped(ContainerSwapOutcome),
    Paused(PauseReason),
    UnexpectedResult,
    NoFocus,
}

#[derive(Debug, Clone, Copy)]
struct LayoutGeometryEcho {
    suppress_until: Instant,
    /// The window this round was armed for. The map is keyed by it too; the
    /// copy makes the diagnostics name the write without a second lookup.
    window: WindowId,
    /// Which write armed this round. A window can be written several times in
    /// one Loop, so the diagnostic says which write's echo was compared rather
    /// than only which window echoed.
    generation: u64,
    expects_moved: bool,
    expects_resized: bool,
    /// The frame the write asked for. A geometry fact inside the burst is
    /// absorbed only when the WindowServer reports this frame within
    /// [`spool_domain::rectangles_within_tolerance`]; a different frame is a
    /// real change (owner decision: `.scratch/wm-research/
    /// window-management-comparison.md` §3.2 -- compare evidence, do not just
    /// trust the suppression window).
    expected_frame: Option<Rect>,
    /// One absorbed fact per window per suppression round is reported; the
    /// rest of that round's echoes are folded into the same line. A layout
    /// pass can write many windows, and each write can echo back both a
    /// `Moved` and a `Resized`, so per-fact logging would flood the file.
    diagnosed: bool,
    /// Ticket 02 (ADR-0044 §4): the write carried animation intent, so the
    /// application tweens the frame toward the written target over its
    /// measured bound (0.27s across Ghostty/Chrome/Safari/Finder). For the
    /// whole exemption window the echo absorbs expected facts WITHOUT judging
    /// the WindowServer frame — every intermediate frame IS the expectation.
    /// At expiry the echo falls out and Fix A's compositor cross-check judges
    /// the settled frame through the existing bounded retry.
    exempt_tween: bool,
}

/// What one geometry fact means for the suppression round it arrived in.
#[derive(Debug, Clone, Copy)]
enum EchoDecision {
    /// Not this round's echo: no entry, expired, or a fact kind the write did
    /// not expect. The fact stays a real change, as before.
    NotAnEcho,
    /// The round's echo, absorbed without a Dirty Mark. Frame evidence either
    /// matched the write, was never recorded, or was unreadable.
    Absorbed,
    /// The round's echo window, but the WindowServer frame contradicts the
    /// frame the write asked for. This is a real change.
    Mismatched { expected: Rect, observed: Rect },
}

struct DumpWindowPlacement<'a> {
    slot: Option<usize>,
    layer: spool_ipc::DumpLayer,
    layout: Option<Rect>,
    /// WindowServer bounds for the real window, read in the same dump call so
    /// the frame does not trail Spool's own writes behind the AX snapshot.
    real_bounds: Option<Rect>,
    memory: &'a spool_domain::LayoutMemory,
    focus_owner: &'a FocusOwner,
    /// The owning display of the Known Space, and the rule tier that named it.
    /// Both are `None` for an unowned Space.
    display_id: Option<&'a str>,
    owner_rule: Option<spool_ipc::DumpOwnerRule>,
}

impl LayoutGeometryEcho {
    /// The ordinary write's echo burst: an echo window just long enough to
    /// cover the write's own landing (100ms), with frame judgment on.
    fn for_transition(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
    ) -> Option<Self> {
        Self::for_window(
            now,
            window,
            generation,
            transition,
            LAYOUT_GEOMETRY_ECHO_BURST,
            false,
        )
    }

    /// The animation-intent variant (ticket 02, ADR-0044 §4): the exemption
    /// window covers the tween's measured upper bound plus margin —
    /// [`spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION`] — and expected
    /// facts are absorbed without frame judgment for its whole duration.
    fn for_tween_transition(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
    ) -> Option<Self> {
        Self::for_window(
            now,
            window,
            generation,
            transition,
            spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION,
            true,
        )
    }

    fn for_window(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
        suppression: Duration,
        exempt_tween: bool,
    ) -> Option<Self> {
        let (moved, resized) = transition
            .from
            .map(|from| {
                (
                    (from.origin.x - transition.to.origin.x).abs() > spool_domain::ORIGIN_TOLERANCE
                        || (from.origin.y - transition.to.origin.y).abs()
                            > spool_domain::ORIGIN_TOLERANCE,
                    (from.size.width - transition.to.size.width).abs()
                        > spool_domain::SIZE_TOLERANCE
                        || (from.size.height - transition.to.size.height).abs()
                            > spool_domain::SIZE_TOLERANCE,
                )
            })
            .unwrap_or((true, true));
        let echo = Self {
            suppress_until: now + suppression,
            window,
            generation,
            expects_moved: moved,
            expects_resized: resized,
            expected_frame: Some(transition.to),
            diagnosed: false,
            exempt_tween,
        };
        (moved || resized).then_some(echo)
    }

    fn expects_fact(&self, change: WindowFactChange) -> bool {
        match change {
            WindowFactChange::Moved(_) => self.expects_moved,
            WindowFactChange::Resized(_) => self.expects_resized,
            _ => false,
        }
    }

    /// Decide a geometry fact against the frame the write asked for.
    ///
    /// `observed` is the WindowServer's frame for the window, read by the
    /// caller only when this round recorded an expectation. Missing evidence
    /// (no recorded target, or an adapter that cannot report the frame) is not
    /// proof of a user move, so it stays absorbed: swallowing one echo round is
    /// the conservative side, and the absorbed diagnostic says so.
    fn decide(&self, change: WindowFactChange, observed: Option<Rect>) -> EchoDecision {
        if !self.expects_fact(change) {
            return EchoDecision::NotAnEcho;
        }
        // A tween-exempt round (ticket 02, ADR-0044 §4) absorbs the expected
        // fact without judging the frame: the application is mid-tween, so
        // every WindowServer frame short of the target is the expectation,
        // not a mismatch. The cross-check at expiry judges the settled frame.
        if self.exempt_tween {
            return EchoDecision::Absorbed;
        }
        match (self.expected_frame, observed) {
            (Some(expected), Some(observed))
                if !spool_domain::rectangles_within_tolerance(expected, observed) =>
            {
                EchoDecision::Mismatched { expected, observed }
            }
            _ => EchoDecision::Absorbed,
        }
    }

    fn for_floating_move(now: Instant, window: WindowId, generation: u64, expected: Rect) -> Self {
        Self {
            suppress_until: now + LAYOUT_GEOMETRY_ECHO_BURST,
            window,
            generation,
            expects_moved: true,
            expects_resized: true,
            expected_frame: Some(expected),
            diagnosed: false,
            exempt_tween: false,
        }
    }
}

/// Frames in diagnostics are written as `x,y wxh` with one decimal so a
/// tolerance-sized difference stays visible without dumping floats.
fn describe_rect(rect: Rect) -> String {
    format!(
        "{:.1},{:.1} {:.1}x{:.1}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

pub(crate) trait EngineDesktop:
    WindowReading
    + DisplayAndSpaceReading
    + PointerReading
    + PointerWriting
    + SpaceSwitching
    + WindowSpaceMoving
{
}

/// The shutdown restore pass, injected by the composition root.
///
/// Production supplies a runner that groups candidates by application and
/// restores different applications concurrently; unit tests keep the
/// single-threaded `RestoreService` because their ports are `Rc` fakes. The
/// host itself only knows this seam, so the shutdown lifecycle is identical in
/// both cases.
pub(crate) trait GracefulRestoreRunner {
    fn restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize;
}

struct InteractiveWindowWriter<'a, W>(&'a W);

impl<W: WindowWriting> WindowWriting for InteractiveWindowWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.0.place_interactive(window_id, frame)
    }

    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.place_interactive_animated(window_id, frame)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.place_interactive(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.0.place_interactive_animated(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.park_interactive(window_id, frame)
    }

    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.park_interactive(window_id, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.minimize(window_id)
    }
}

/// The drag landing's writer for windows the gesture parked offscreen (ticket 08).
///
/// A gesture-parked window's remembered frame still names its pre-drag
/// on-screen rect — ticket 07's MouseDown park is a raw write that does not
/// touch `LayoutMemory`. This wrapper rewrites every place-family write for
/// those windows into two legs: first a `park` write resizes the window at its
/// offscreen anchor, then one instant placement carries the final frame. The
/// visible process is a single placement: no native move/resize animation, and
/// no "old size at the new position" intermediate state (ADR-0040 addendum).
/// Ticket 08 keeps the two legs even though the tiled policy is now always
/// `Instant`: the offscreen resize is what releases the gesture cover without
/// a size jump.
struct ParkedLandingWriter<'a, W> {
    inner: &'a W,
    /// Windows the gesture parked offscreen (ticket 07 covers with a
    /// `parked_from`). An empty set makes the wrapper a pure passthrough.
    parked: &'a BTreeSet<WindowId>,
    visible_frame: Rect,
    offscreen_corner: spool_domain::OffscreenCorner,
}

impl<W: WindowWriting> ParkedLandingWriter<'_, W> {
    /// The two-leg placement: resize offscreen, then one placement that brings
    /// the window back with the final frame. A refused resize leaves the
    /// window parked and reports the refusal — the placement never runs, so
    /// the cover stays up (ADR-0021) and the next reconcile converges.
    fn place_parked(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let resize_at = spool_domain::calculate_offscreen_rect(
            frame.size,
            self.visible_frame,
            self.offscreen_corner,
        );
        self.inner.park(window_id, resize_at)?;
        self.inner.place(window_id, frame, false)
    }
}

impl<W: WindowWriting> WindowWriting for ParkedLandingWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.parked.contains(&window_id) {
            return self.place_parked(window_id, frame);
        }
        self.inner.place(window_id, frame, clamping)
    }

    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        if self.parked.contains(&window_id) {
            return self.place_parked(window_id, frame);
        }
        self.inner.place_animated(window_id, frame)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        if self.parked.contains(&window_id) {
            return self.place_parked(window_id, frame);
        }
        self.inner.place_interactive(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        if self.parked.contains(&window_id) {
            return self.place_parked(window_id, frame);
        }
        self.inner.place_interactive_animated(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.inner.park(window_id, frame)
    }

    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.inner.park_interactive(window_id, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }
}

impl<T> EngineDesktop for T where
    T: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
{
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

/// What one Split Handle drag cover makes the gesture restore when it ends
/// (ticket 07). A cover the gesture created rides above a real window the
/// gesture itself parked offscreen at MouseDown (ADR-0021's enter order:
/// cover first, park second), so cancel and every landing that skips the
/// write must put that window back on its pre-drag frame. A reused
/// pre-existing proxy cover already lives in the park semantics the proxy
/// state owns, so the gesture neither parks nor restores it. A cover taken
/// over from a running layout transition (ticket 07) keeps the transition's
/// pre-animation frame only as a last resort: a canceled gesture lands the
/// newest layout target (ADR-0032, no rollback) and falls back to this frame
/// when no target can be read. A landing that writes it through converges on
/// the newest target.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SplitHandleDragCover {
    /// The rect of a stand-in this window already showed before the gesture;
    /// `None` when the gesture created the cover.
    pub(crate) pre_standin_rect: Option<Rect>,
    /// The frame the real window had when the gesture parked it offscreen;
    /// `None` when the gesture did not park it.
    pub(crate) parked_from: Option<Rect>,
    /// The frame the window showed before the layout transition this gesture
    /// took over first covered it; `None` when no transition was running.
    pub(crate) takeover_origin: Option<Rect>,
}

/// The settled-reconcile gate's producers, one half each.
///
/// `ReconcileScheduler::set_gate` is a boolean switch, but three independent
/// gestures can close the same `ReconcileGate::Dragging` half: a native press
/// on a managed window, a Slot Drag and a Split Handle drag. A second
/// MouseDown while one gesture is live used to arm the second producer, and
/// the first MouseUp would then reopen the gate underneath the still-live
/// gesture. This registry hands each producer its own half; the scheduler's
/// gate only opens when every producer has released its half, mirroring the
/// `SharedDragGate` the pre-2026-11-22 drag.rs carried.
#[derive(Debug, Default)]
struct DragGateProducers {
    native_press: bool,
    slot_drag: bool,
    split_handle: bool,
}

impl DragGateProducers {
    const fn any_active(&self) -> bool {
        self.native_press || self.slot_drag || self.split_handle
    }
}

/// One drag-gate producer half. Each live gesture owns exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragGateProducer {
    NativePress,
    SlotDrag,
    SplitHandle,
}

/// A native (application-owned) window drag the engine recognized at
/// MouseDown. The press half of the drag gate stays closed while it lives;
/// it is released by MouseUp, by a cancel-path event, or by an explicit
/// manual reconcile. There is deliberately no timeout that reopens it:
/// an automatic reopen mid-drag would bring the pull-back defect back,
/// only stochastically.
#[derive(Debug, Clone, Copy)]
struct NativePress {
    window_id: WindowId,
    space: SpaceId,
    started_at: Instant,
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
    /// The windows the active Split Handle drag covered at MouseDown, each
    /// with what the gesture must restore when it ends (ADR-0040 + ticket 07).
    split_handle_drag_standins: BTreeMap<WindowId, SplitHandleDragCover>,
    /// The layout presentation strategy (ADR-0042), chosen once from
    /// configuration at construction time: `InstantPresentation` writes every
    /// changed window, the daemon's `CompositePresentation` animates them —
    /// yielding windows through one AppKit-native stand-in animation
    /// (ADR-0044), every other entry through the legacy timeline. The
    /// interrupt extension (ticket 06) lets an external fact resolve a
    /// running animation before its next tick; the stateless strategy keeps
    /// its no-op default.
    presentation: Box<dyn spool_domain::InterruptibleLayoutPresentation>,
    /// The AppKit animation duration for parked stand-in flights, from
    /// `layoutTransitionDurationMs` at construction time (never re-read).
    layout_transition_duration_ms: u64,
    /// The tick the transitions last advanced from, for the elapsed delta.
    last_transition_tick: Option<Instant>,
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
    /// Whether a Floating Move write may use the application's own animation.
    /// Tiled layout no longer reads this switch: every tiled write is instant
    /// and the stand-in layer carries the transition (ticket 08, ADR-0041).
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

/// How many reconcile ticks a dispatched rule move waits for membership
/// readback before it fails (Q9: about three dirty ticks).
const RULE_MOVE_MAX_ATTEMPTS: u8 = 3;
const RULE_WINDOW_NOT_WRITABLE: &str = "window is not writable yet";

#[derive(Debug, Clone, Copy, Default)]
struct RuleMoveAttempt {
    /// The window's source Space, recorded when the rule first deferred or
    /// dispatched. A different Space at commit time means the user moved the
    /// window and the rule gives up (ADR-0032).
    source_space: Option<SpaceId>,
    /// The container the window occupied when the attempt started. Only a
    /// layer change counts as a user override; Tiling node ids move when
    /// neighbours leave the chain.
    container: Option<ContainerId>,
    /// The Space the platform write targeted, frozen at dispatch so a later
    /// Space reorder cannot change what the readback is compared against.
    target_space: Option<SpaceId>,
    /// Reconcile ticks this episode has spent without progress. Every failed
    /// tick spends one, so a decision can never wait forever (Q9).
    attempts: u8,
    /// Whether `move_windows_to_space` was already dispatched. Retries only
    /// read membership; they never re-send the write.
    dispatched: bool,
    /// The window was fullscreen when this attempt deferred. Leaving full
    /// screen moves the window from its dedicated fullscreen Space back to a
    /// user Space; that membership change is the transition the rule waited
    /// for, not a user move, so the origin is re-based instead of abandoned.
    deferred_fullscreen: bool,
}

/// Whether two container identities describe the same layer membership.
///
/// A Tiling node id is derived from its slot, so another window leaving the
/// same chain legitimately changes it; only the layer matters there. A
/// Floating container is identified by its window.
fn same_container_kind(left: ContainerId, right: ContainerId) -> bool {
    match (left, right) {
        (ContainerId::Tiling(_), ContainerId::Tiling(_)) => true,
        (ContainerId::Floating(a), ContainerId::Floating(b)) => a == b,
        _ => false,
    }
}

/// Result of dispatching a Space move and waiting for live membership.
///
/// One implementation serves the container command, the rule follow path and
/// `rules undo`; the caller decides how a partial/timeout result is reported.
#[derive(Debug, Clone, Copy)]
struct SpaceMoveReadback {
    dispatch: WindowSpaceMoveOutcome,
    /// How many windows the live read placed in the target and no longer in the
    /// source Space.
    observed: usize,
    /// Every window confirmed: target present, source absent.
    confirmed: bool,
}

/// Everything a confirmed rule move needs for its engine commit.
struct RuleMoveCommit<'a> {
    source_space: SpaceId,
    target_space: SpaceId,
    container: ContainerId,
    source_display: &'a DisplayInfo,
    target_display: &'a DisplayInfo,
}

/// Why a rule's Space target has no answer yet.
#[derive(Debug)]
enum RuleTargetError {
    /// A fact is missing; the action stays `Deferred` and is retried.
    Deferred(String),
    /// The target cannot exist; the action is terminally `Failed`.
    Failed(String),
}

/// Project the pure `RuleFacts` into the wire shape `spool rules explain`
/// prints. A known-absent string stays distinct from an unreadable one.
fn rule_facts_report(facts: &RuleFacts) -> spool_ipc::RuleFactsReport {
    fn optional_string(fact: &FactValue<Option<String>>) -> spool_ipc::RuleFactReport {
        match fact {
            FactValue::Unknown => spool_ipc::RuleFactReport {
                known: false,
                value: None,
            },
            FactValue::Known(value) => spool_ipc::RuleFactReport {
                known: true,
                value: value.clone(),
            },
        }
    }
    fn boolean(fact: &FactValue<bool>) -> spool_ipc::RuleFactReport {
        match fact {
            FactValue::Unknown => spool_ipc::RuleFactReport {
                known: false,
                value: None,
            },
            FactValue::Known(value) => spool_ipc::RuleFactReport {
                known: true,
                value: Some(value.to_string()),
            },
        }
    }
    spool_ipc::RuleFactsReport {
        bundle_id: optional_string(&facts.bundle_id),
        app_name: optional_string(&facts.app_name),
        title: optional_string(&facts.title),
        subrole: optional_string(&facts.subrole),
        first_window_of_app: boolean(&facts.first_window_of_app),
        fullscreen: boolean(&facts.fullscreen),
        minimized: boolean(&facts.minimized),
    }
}

/// One pointer-Space episode of refused stand-in clicks for a window.
#[derive(Debug, Clone)]
struct PointerSpaceRefusal {
    /// The Visible Space under the pointer when the clicks happened.
    space: SpaceId,
    /// How many clicks this episode absorbed.
    count: u32,
    /// The most recent refusal reason, so the one aggregated line reports the
    /// last observed membership rather than the first.
    reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MaximizeExitTriggers {
    /// Spaces that held transient Maximize state when the display topology
    /// changed and still owe that lifecycle exit. Snapshotting the set at the
    /// trigger keeps the intent scoped to the state it was created for: a
    /// Maximize the user enters afterwards is never a member (ADR-0032
    /// constraint 2).
    pending_spaces: BTreeSet<SpaceId>,
    /// Spaces whose deferred exit has already been diagnosed, so retrying on
    /// every dirty tick does not repeat the same event.
    reported_failures: BTreeSet<SpaceId>,
}

/// What one lifecycle exit attempt achieved for a Space.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MaximizeExitAttempt {
    /// Maximize ended and its parked neighbours were restored.
    Exited,
    /// The Space no longer holds transient Maximize state; nothing to retry.
    NothingToExit,
    /// Live display facts were unreadable, so no exit plan could be built. The
    /// Space still owes an exit (ADR-0032 constraint 3).
    Deferred(String),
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

impl MaximizeExitAttempt {
    fn exited(&self) -> bool {
        matches!(self, Self::Exited)
    }
}

/// One visible-Space sync. `visible` is `None` when the Space inventory itself
/// could not be read.
struct VisibleSpaceSync {
    visible: Option<Vec<(spool_domain::SpaceId, DisplayInfo)>>,
    outcome: ReconcileSyncOutcome,
}

/// What one reconcile pass achieved. Counting the pass as completed and
/// scheduling a membership retry are two separate questions (ADR-0032
/// constraint 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReconcileSyncOutcome {
    /// Every fact the pass needed was readable. Only this outcome is a
    /// completed reconcile.
    Complete,
    /// The visible-Space inventory could not be read: a display read failed,
    /// or no display reported a current Space. No membership fact was read,
    /// and this is a stable failure the display/Space event sources own, so it
    /// never asks for a membership retry.
    VisibleSpacesUnreadable,
    /// The Space inventory was read but at least one membership read failed.
    /// The caller must schedule a retry.
    MembershipUnreadable,
}

impl ReconcileSyncOutcome {
    fn is_complete(self) -> bool {
        matches!(self, Self::Complete)
    }

    fn needs_membership_retry(self) -> bool {
        matches!(self, Self::MembershipUnreadable)
    }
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
        // `layoutTransitionAnimation` + `layoutTransitionDurationMs` select,
        // evaluated exactly once — runtime never re-reads the config.
        // ADR-0044 expansion period: the composite routes yielding (park-path)
        // windows to the AppKit-native animation and every other entry to the
        // legacy timeline, so the swap entry consumes zero scheduler entries.
        let presentation: Box<dyn spool_domain::InterruptibleLayoutPresentation> =
            if config.layout_transition_animation && config.layout_transition_duration_ms > 0 {
                Box::new(crate::engine_host::transition::CompositePresentation::new(
                    config.layout_transition_duration_ms,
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
            split_handle_drag_standins: BTreeMap::new(),
            presentation,
            layout_transition_duration_ms,
            last_transition_tick: None,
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

    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        self.layout_deferred = false;
        if matches!(command, EngineCommand::Maximize) {
            return self.execute_maximize();
        }
        if matches!(command, EngineCommand::Toggle) && self.engine.tiling_enabled() {
            self.exit_maximize_in_all_spaces();
        }
        if self.floating_geometry_settling {
            return match command {
                EngineCommand::Maximize => EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                },
                EngineCommand::Toggle => EngineCommandResult::Toggled {
                    tiling_enabled: self.engine.tiling_enabled(),
                },
                EngineCommand::ToggleFloating => {
                    EngineCommandResult::ToggledFloating { layer: None }
                }
                EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                    command,
                    owner: self.engine.focus_owner(),
                    focused_window: self.engine.focused_window_id(),
                    changed: false,
                },
                EngineCommand::Swap(_) | EngineCommand::SwapContainers { .. } => {
                    EngineCommandResult::Swapped {
                        outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::Busy),
                    }
                }
                EngineCommand::Insert { .. } | EngineCommand::InsertFocused(_) => {
                    EngineCommandResult::Inserted {
                        outcome: Err(spool_domain::WindowInsertError::Busy),
                    }
                }
                EngineCommand::SetSlotProfileRatio { .. }
                | EngineCommand::AdjustLayoutRatio(_)
                | EngineCommand::ResetSlotProfile
                | EngineCommand::UndoSlotProfileReset => EngineCommandResult::SlotProfileEdited {
                    outcome: spool_domain::SlotProfileEditOutcome::Busy,
                },
            };
        }
        let toggle_parked_restore =
            if matches!(command, EngineCommand::Toggle) && self.engine.tiling_enabled() {
                self.engine
                    .parked_window_ids()
                    .into_iter()
                    .map(|window_id| {
                        let rect = self
                            .engine
                            .window_space(window_id)
                            .and_then(|space| self.engine.layout_memory_for_space(space))
                            .and_then(|memory| memory.interaction_rect(window_id));
                        (window_id, rect)
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
        let toggle_floating_restore = if matches!(command, EngineCommand::ToggleFloating) {
            self.engine.current_space_view().and_then(|view| {
                if view.focus_owner().floating_window_id().is_some() {
                    return None;
                }
                let window_id = view
                    .focus_owner()
                    .tiling_window_id()
                    .or_else(|| view.window_chain().window_ids().first().copied())?;
                view.layout_memory()
                    .parks_real_window(window_id)
                    .then(|| (window_id, view.layout_memory().interaction_rect(window_id)))
            })
        } else {
            None
        };
        let ratio_shortcut = match command {
            EngineCommand::AdjustLayoutRatio(action) => Some(action),
            _ => None,
        };
        let result = if matches!(command, EngineCommand::ToggleFloating) {
            match self.toggle_rule_ignored_window() {
                Some(layer) => EngineCommandResult::ToggledFloating { layer: Some(layer) },
                None => self.engine.execute(command),
            }
        } else {
            self.engine.execute(command)
        };
        if self
            .slot_drag
            .as_ref()
            .is_some_and(|drag| !self.slot_drag_is_current(drag))
        {
            self.cancel_slot_drag();
        }
        match result {
            EngineCommandResult::Maximized { .. } => {}
            EngineCommandResult::Toggled {
                tiling_enabled: true,
            } => self.retile_and_apply(),
            EngineCommandResult::Toggled {
                tiling_enabled: false,
            } => {
                if self.desktop_io_enabled {
                    let fallback = self.target_display().map(|display| display.visible_frame);
                    for (window_id, restore_rect) in toggle_parked_restore {
                        if let Some(rect) = restore_rect.or(fallback) {
                            let _ = self.writer.place_instant(window_id, rect, true);
                        }
                    }
                }
                self.standins.dismiss_all();
                self.clear_standin_space_rebuilds();
                self.backdrop.present(None, &[]);
                self.cancel_all_pointer_interactions();
                self.reset_standin_controls();
                // Tiling-off is a global mode change, not a Space switch:
                // clear every layer and shape but keep the overlays resident
                // (D3). Resume repopulates them from the next layout pass.
                self.slot_handle_hover.clear_context();
                self.interaction.clear_interaction_presentation();
            }
            EngineCommandResult::ToggledFloating { layer: Some(layer) } => {
                if layer == spool_domain::WindowClass::Floating
                    && self.desktop_io_enabled
                    && let Some((window_id, restore_rect)) = toggle_floating_restore
                    && let Some(rect) = restore_rect
                        .or_else(|| self.target_display().map(|display| display.visible_frame))
                {
                    let _ = self.writer.place_instant(window_id, rect, true);
                }
                self.apply_reflow_layout();
                self.retain_managed_standins();
                if let Some(window_id) = self.focused_window_id() {
                    self.activate_in_visible_space(window_id, ActivationSpaceOrigin::Command);
                }
                if self.engine.focus_owner().is_floating() {
                    self.raise_floating_windows();
                }
                self.present_backdrop();
            }
            EngineCommandResult::ToggledFloating { layer: None } => {
                self.present_backdrop();
            }
            EngineCommandResult::Focused {
                command,
                focused_window,
                owner,
                changed,
            } => {
                let apply_focus = changed
                    || matches!(
                        command,
                        spool_domain::FocusCommand::Floating | spool_domain::FocusCommand::Tiling
                    );
                if apply_focus {
                    if let Some(window_id) = focused_window {
                        self.activate_in_visible_space(window_id, ActivationSpaceOrigin::Command);
                    }
                    if owner.is_floating() {
                        self.raise_floating_windows();
                    }
                    self.present_backdrop();
                }
            }
            EngineCommandResult::Swapped { outcome } => {
                if matches!(outcome, ContainerSwapOutcome::Swapped { .. }) {
                    self.apply_current_layout_for_swap();
                }
            }
            EngineCommandResult::Inserted { outcome: Ok(_) } => self.apply_current_layout(),
            EngineCommandResult::Inserted { outcome: Err(_) } => {}
            EngineCommandResult::SlotProfileEdited {
                outcome: spool_domain::SlotProfileEditOutcome::Applied,
            } => {
                self.apply_current_layout();
                self.persist_slot_profiles();
            }
            EngineCommandResult::SlotProfileEdited { outcome } => {
                if let Some(action) = ratio_shortcut {
                    self.report_layout_ratio_no_op(action, outcome);
                }
            }
            EngineCommandResult::Paused { .. } => {}
        }
        result
    }

    pub(crate) fn move_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, false)
    }

    pub(crate) fn resize_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, true)
    }

    pub(crate) fn execute_directional_hotkey(
        &mut self,
        direction: FocusDirection,
    ) -> DirectionalHotkeyOutcome {
        // Floating and no-focus branches never run a layout command, so this
        // entry point must clear the deferral itself instead of inheriting the
        // previous command's flag through `layout_deferred()`.
        self.layout_deferred = false;
        match self.engine.focus_owner() {
            FocusOwner::Floating(_) => {
                let step = self.engine.floating_move_step();
                let (dx, dy) = FloatingGeometry::directional_offset(direction, step);
                DirectionalHotkeyOutcome::FloatingMove(self.move_floating_by(dx, dy))
            }
            FocusOwner::Tiling(_) => match self.execute(EngineCommand::Swap(direction)) {
                EngineCommandResult::Swapped { outcome } => {
                    DirectionalHotkeyOutcome::Swapped(outcome)
                }
                EngineCommandResult::Paused { reason } => DirectionalHotkeyOutcome::Paused(reason),
                _ => DirectionalHotkeyOutcome::UnexpectedResult,
            },
            FocusOwner::None => DirectionalHotkeyOutcome::NoFocus,
        }
    }

    pub(crate) fn execute_maximize(&mut self) -> EngineCommandResult {
        if self.floating_geometry_settling || !self.desktop_io_enabled {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        // The press acts on the window the user is focused on. Maximize is a
        // per-Space transient fact, so deciding from `is_maximizing()` alone
        // would exit the recorded target after focus moved to another window,
        // and the user would need a second press to maximize the new one.
        let Some(target) = self.system_focused_managed_window() else {
            // No managed focus: an active Maximize is still an explicit cancel.
            if self.engine.is_maximizing() {
                return self.exit_maximize();
            }
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::NoFocusedWindow,
            };
        };
        let mut resumed_return_frame = None;
        if self.engine.is_maximizing() {
            if self.engine.maximize_target() == Some(target) {
                return self.exit_maximize();
            }
            // A sheet, dialog, or panel that briefly owns system focus is not
            // a new Maximize target; the press stays a cancel. This also keeps
            // an unreadable AX snapshot from silently replacing the visible
            // Maximize with a target we cannot park or restore.
            let can_take_over = match self.desktop.live_window(target) {
                Ok(Some(live)) => {
                    spool_domain::maximize_window_disposition(&live)
                        == spool_domain::MaximizeWindowDisposition::Park
                }
                Ok(None) | Err(_) => false,
            };
            if !can_take_over {
                return self.exit_maximize();
            }
            let Some(space) = self.engine.current_space() else {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            };
            // The old Maximize parked this window, so its live frame is
            // offscreen. The park record is the frame it must return to once
            // the new Maximize ends.
            resumed_return_frame = self
                .engine
                .maximize_for_space(space)
                .and_then(|state| state.parked_return_frames.get(&target).copied());
            if !self.exit_maximize_in_space(space).exited() {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            }
        }
        let Some(display) = self.target_display() else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let Some(space) = self
            .engine
            .window_space(target)
            .filter(|space| Some(*space) == self.engine.current_space())
        else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let memory = self.engine.layout_memory_for_space(space);
        let target_was_proxy = memory.is_some_and(|memory| memory.has_standin_proxy(target));
        // The previous command's writes invalidate the AX snapshot, so a press
        // that lands before the next generation publishes may not read the
        // target. Layout Memory still holds the presentation that command
        // landed; use it instead of dropping the press.
        let live = match self.desktop.live_window(target) {
            Ok(Some(live)) => Some(live),
            Ok(None) => {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::NoFocusedWindow,
                };
            }
            Err(error) => {
                self.report_window_error("maximize target unreadable", target, error.to_string());
                None
            }
        };
        let remembered_frame = memory.and_then(|memory| memory.interaction_rect(target));
        let target_return_frame = resumed_return_frame.or_else(|| {
            if target_was_proxy {
                remembered_frame.or_else(|| live.as_ref().and_then(|live| live.frame))
            } else {
                live.as_ref()
                    .and_then(|live| live.frame)
                    .or(remembered_frame)
            }
        });
        let Some(target_return_frame) = target_return_frame else {
            self.report_window_error(
                "maximize target frame unreadable",
                target,
                "Accessibility returned no frame".into(),
            );
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let window_ids = self.engine.window_ids_for_space(space);
        let mut parked_return_frames = std::collections::BTreeMap::new();
        for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
            let live = self.desktop.live_window(*window_id).ok().flatten();
            if live.as_ref().is_some_and(|live| {
                spool_domain::maximize_window_disposition(live)
                    == spool_domain::MaximizeWindowDisposition::LeaveVisible
            }) {
                continue;
            }
            let frame = memory
                .and_then(|memory| memory.interaction_rect(*window_id))
                .or_else(|| live.and_then(|live| live.frame));
            if let Some(frame) = frame {
                parked_return_frames.insert(*window_id, frame);
            }
        }
        if self
            .engine
            .start_maximize(target, target_return_frame, parked_return_frames)
            .is_none()
        {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        self.cancel_all_pointer_interactions();
        self.apply_maximize_layout_for(&display);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target);
        self.raise_floating_windows();
        // The maximized window covers the Space's container geometry: retract
        // the tiled Split Handles now instead of waiting for the next
        // reconcile, which derives the same empty list from the parking pass.
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Entered,
        }
    }

    fn apply_maximize_layout_for(&mut self, display: &DisplayInfo) {
        self.settle_pending_maximize_standins();
        let writer = InteractiveWindowWriter(&self.writer);
        let writer = standin_controls::ControlGraceWriter::new(&writer, self.controls.pending());
        let report = self.engine.apply_maximize_layout(
            display.visible_frame,
            &self.desktop,
            &writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        self.arm_layout_echoes(&report);
        // The target's cover is retained for one frame so its real window can
        // accept the new geometry without exposing the desktop. The engine
        // loop owns that settlement (see `settle_pending_maximize_standins`);
        // waiting for the next Maximize layout pass would keep the cover up for
        // as long as the AX snapshot stays unreadable.
        for window_id in &report.standin_dismissals {
            let write = report
                .window_results
                .iter()
                .find(|result| result.window_id == *window_id)
                .map_or(StandInWrite::Rejected, |result| {
                    StandInWrite::from_layout_status(&result.status)
                });
            self.pending_maximize_standin_settle
                .insert(*window_id, write);
        }
        self.defer_layout_if_unreadable(&report);
    }

    /// Settle every Maximize cover the last layout pass deliberately kept for
    /// one frame, from the facts that decide whether the real window is now
    /// what the user sees.
    ///
    /// Called from the engine loop before the reconcile gate, so a stand-in
    /// never outlives the frame that revealed its real window just because the
    /// AX snapshot is invalidated. A cover whose target cannot show the real
    /// window (another Space, minimized, off screen, unreadable) stays up and
    /// is retried on the next tick with the pass's newest write outcome.
    fn settle_pending_maximize_standins(&mut self) {
        let pending = std::mem::take(&mut self.pending_maximize_standin_settle);
        for (window_id, write) in pending {
            if EngineStandIns::settle(self.standins.as_mut(), window_id, write)
                == StandInLanding::KeepShown
            {
                self.pending_maximize_standin_settle
                    .insert(window_id, write);
            }
        }
    }

    /// Resolve a Maximize exit into one presentation per window from engine
    /// truth alone: the Window Chain geometry plus the constraints Layout
    /// Memory already recorded. No live Accessibility fact is read, so the
    /// exit cannot block on the generation its own writes just invalidated.
    ///
    /// A frame the window's known min/max constraints cannot satisfy is
    /// resolved to its `SnapshotProxy` presentation up front. That parks the
    /// real window behind a cover before it is ever written to the target
    /// frame, instead of placing it and moving it offscreen on the next pass.
    fn maximize_exit_placements(
        &self,
        space: spool_domain::SpaceId,
        exit: &spool_domain::MaximizeExit,
        display: &DisplayInfo,
    ) -> Vec<spool_domain::MaximizeExitPlacement> {
        let memory = self.engine.layout_memory_for_space(space);
        let tree = self.engine.view(space).map(|view| view.spine_tree());
        let layouts = tree
            .as_ref()
            .map(|tree| tree.compute_layout(display.visible_frame));
        let config = tree
            .as_ref()
            .map(|tree| tree.config.clone())
            .unwrap_or_default();

        // Evaluate a tiled window against its slot with the constraints known
        // before Maximize began. Unknown constraints stay unconstrained: exit
        // must not invent a proxy from a frame it has not read.
        let tiled_state = |window_id: WindowId| -> Option<spool_domain::WindowTileState> {
            let tree = tree.as_ref()?;
            let layouts = layouts.as_ref()?;
            let (node_id, _) = tree.find_leaf(window_id)?;
            let container = layouts.get(&node_id).copied()?;
            let limits = memory
                .and_then(|memory| memory.known_limits(window_id))
                .unwrap_or_else(spool_domain::WindowLimits::unconstrained);
            Some(spool_domain::evaluate_window_state_with_frame(
                limits,
                None,
                container,
                display.visible_frame,
                &config,
            ))
        };
        let resolve_tiled =
            |window_id: WindowId, recorded: Option<WindowTileState>, fallback: Rect| {
                // Known constraints decide the presentation outright. Only an
                // unknown constraint set falls back to the recorded proxy: it
                // must not expose a window that was parked because it did not
                // fit, when the exit cannot prove that it now does.
                let constraints_known = memory
                    .and_then(|memory| memory.known_limits(window_id))
                    .is_some_and(|limits| {
                        limits.min_width_known
                            && limits.min_height_known
                            && limits.max_width_known
                            && limits.max_height_known
                    });
                let recorded_proxy =
                    recorded.filter(|state| matches!(state, WindowTileState::SnapshotProxy { .. }));
                match tiled_state(window_id) {
                    Some(state) if constraints_known => state,
                    Some(state) => recorded_proxy.unwrap_or(state),
                    None => recorded_proxy.unwrap_or(WindowTileState::Normal { frame: fallback }),
                }
            };

        let target_state = match exit.layer {
            MaximizeLayer::Tiling => resolve_tiled(
                exit.target,
                exit.target_return_state.clone(),
                exit.target_return_frame,
            ),
            MaximizeLayer::Floating => {
                exit.target_return_state
                    .clone()
                    .unwrap_or(WindowTileState::Normal {
                        frame: exit.target_return_frame,
                    })
            }
        };

        let mut placements = vec![spool_domain::MaximizeExitPlacement {
            window_id: exit.target,
            state: target_state,
        }];
        for (window_id, frame) in &exit.parked_return_frames {
            if *window_id == exit.target {
                continue;
            }
            // A sheet/dialog/panel that was never parked keeps the frame the
            // user put it in. But a window that really carries an offscreen
            // park effect must come back even if its AX subrole has changed
            // since, otherwise exit would leave it hidden offscreen.
            if self.window_reads_as_passed_through(*window_id)
                && !self.engine.parks_real_window(*window_id)
            {
                continue;
            }
            let recorded = exit.parked_return_states.get(window_id).cloned();
            let state = if self.engine.is_floating_container(*window_id) {
                recorded.unwrap_or(WindowTileState::Normal { frame: *frame })
            } else {
                resolve_tiled(*window_id, recorded, *frame)
            };
            placements.push(spool_domain::MaximizeExitPlacement {
                window_id: *window_id,
                state,
            });
        }
        placements
    }

    fn window_reads_as_passed_through(&self, window_id: WindowId) -> bool {
        self.desktop
            .live_window(window_id)
            .ok()
            .flatten()
            .is_some_and(|live| {
                spool_domain::maximize_window_disposition(&live)
                    == spool_domain::MaximizeWindowDisposition::LeaveVisible
            })
    }

    /// Confirm the visible placements with a WindowServer bounds readback.
    ///
    /// This is the exit's cheap proof that its own writes reached the window
    /// server. The AX snapshot cannot serve here: the writes just invalidated
    /// it, and a full capture outlasts any latency the exit may spend.
    ///
    /// A mismatch only marks the scheduler dirty: the write was accepted and
    /// the application may still be applying the geometry, so it is not a
    /// deferred layout. An unreadable inventory is unverifiable, which is the
    /// one case the RPC reports as deferred.
    fn verify_maximize_exit_layout(
        &mut self,
        placements: &[spool_domain::MaximizeExitPlacement],
        display: &DisplayInfo,
    ) {
        let expected = placements
            .iter()
            .filter(|placement| placement.is_visible_placement())
            .map(|placement| (placement.window_id, placement.frame()))
            .filter(|(_, frame)| spool_domain::frame_is_visible(*frame, &[display.visible_frame]))
            .collect::<Vec<_>>();
        if expected.is_empty() {
            return;
        }
        let Ok(windows) = self.desktop.window_rects(None) else {
            self.layout_deferred = true;
            self.retry_exit_layout();
            return;
        };
        for (window_id, frame) in expected {
            let actual = windows
                .iter()
                .find(|window| window.id == window_id)
                .and_then(|window| window.cg_bounds);
            if !actual
                .is_some_and(|actual| spool_domain::rectangles_within_tolerance(frame, actual))
            {
                self.retry_exit_layout();
                return;
            }
        }
    }

    fn retry_exit_layout(&mut self) {
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::LayoutFactsUnreadable);
    }

    fn exit_maximize(&mut self) -> EngineCommandResult {
        let Some(space) = self.engine.current_space() else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        if self.exit_maximize_in_space(space).exited() {
            EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Exited,
            }
        } else {
            EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            }
        }
    }

    /// Global lifecycle exits apply to every Known Space that still holds
    /// transient Maximize state. Layout Memory is about to be dropped or
    /// paused as a whole, so leaving a background Space behind would strand
    /// its parked neighbours.
    ///
    /// The result names what this pass achieved per Space instead of a single
    /// aggregate flag: one Space's success must never imply another Space's
    /// pending exit is done (ADR-0032 constraint 3).
    fn exit_maximize_in_all_spaces(&mut self) -> BTreeMap<SpaceId, MaximizeExitAttempt> {
        self.exit_maximize_in_spaces(self.engine.maximizing_spaces())
    }

    /// One lifecycle exit pass over exactly `spaces`. A `Deferred` Space still
    /// owes its exit; every other entry is resolved.
    fn exit_maximize_in_spaces(
        &mut self,
        spaces: impl IntoIterator<Item = SpaceId>,
    ) -> BTreeMap<SpaceId, MaximizeExitAttempt> {
        spaces
            .into_iter()
            .map(|space| (space, self.exit_maximize_in_space(space)))
            .collect()
    }

    /// Ends Maximize for one Known Space and restores its target and parked
    /// neighbours. The caller owns whether this Space is current: lifecycle
    /// exits may target a display that just disappeared.
    fn exit_maximize_in_space(&mut self, space: spool_domain::SpaceId) -> MaximizeExitAttempt {
        let (display, space_visible) = match self.desktop.displays() {
            Ok(displays) => {
                // One read answers both: where to restore the windows, and
                // whether this Space's resident Underlay panel may be
                // repopulated.
                // A background Space's handles stay retracted until a pass
                // that presents it does the work (ADR-0028).
                let space_visible = displays
                    .iter()
                    .any(|display| display.current_space == Some(space));
                let display = displays
                    .iter()
                    .find(|display| display.current_space == Some(space))
                    .or_else(|| displays.iter().find(|display| display.is_active))
                    .or_else(|| displays.first())
                    .cloned();
                (display, space_visible)
            }
            Err(error) => return MaximizeExitAttempt::Deferred(error.to_string()),
        };
        let Some(display) = display else {
            return MaximizeExitAttempt::Deferred("no display facts available".into());
        };
        let Some(exit) = self.engine.stop_maximize_in_space(space) else {
            return MaximizeExitAttempt::NothingToExit;
        };

        // The target's cover is no longer wanted: the exit plan re-evaluates
        // every window it restores, including whether it needs a stand-in
        // again. Leaving a maximise is an object-level change (the cover's
        // reason is gone), so any pending settle is dropped rather than acted
        // on.
        self.pending_maximize_standin_settle.clear();

        let placements = self.maximize_exit_placements(space, &exit, &display);
        let report = {
            let writer = InteractiveWindowWriter(&self.writer);
            let writer =
                standin_controls::ControlGraceWriter::new(&writer, self.controls.pending());
            self.engine.apply_maximize_exit_placements(
                space,
                &placements,
                &writer,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
            )
        };
        self.arm_layout_echoes(&report);
        // No wait for a new AX generation: the plan already resolved every
        // frame, and WindowServer bounds prove the visible ones landed.
        self.verify_maximize_exit_layout(&placements, &display);

        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        // Give focus back to the window the user was maximizing. The AX focus
        // read depends on the snapshot the exit's own writes just invalidated,
        // so name the target directly instead of leaving the next Maximize
        // press to discover an empty Focus Owner.
        let focus_target = self
            .engine
            .contains_window_in_space(space, exit.target)
            .then_some(exit.target)
            .or_else(|| self.focused_window_id());
        if let Some(window_id) = focus_target {
            self.activate_window(window_id);
        }
        if self.engine.focus_owner().is_floating() {
            self.raise_floating_windows();
        }
        if space_visible {
            // Exit rebuilt the tiled layout, so the Split Handles come back
            // from the current Window Chain and Slot Profile rather than from
            // the geometry Maximize covered.
            self.present_split_handles_for_space(space, &display);
        }
        self.present_backdrop();
        MaximizeExitAttempt::Exited
    }

    pub(crate) fn move_floating_by(&mut self, dx: f64, dy: f64) -> FloatingMoveOutcome {
        if !dx.is_finite() || !dy.is_finite() {
            return FloatingMoveOutcome::Failed;
        }
        if self.floating_geometry_settling {
            return FloatingMoveOutcome::Failed;
        }
        #[cfg(debug_assertions)]
        if !self.desktop_io_enabled {
            return self
                .e2e_geometry_outcomes
                .pop_front()
                .map(FloatingMoveOutcome::from)
                .unwrap_or(FloatingMoveOutcome::Failed);
        }
        if !self.desktop_io_enabled {
            return FloatingMoveOutcome::Failed;
        }
        let Some(window_id) = self.engine.focus_owner().floating_window_id() else {
            return FloatingMoveOutcome::NoFloatingFocus;
        };
        if dx == 0.0 && dy == 0.0 {
            return FloatingMoveOutcome::Applied;
        }
        let live = match self.desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                self.report_window_error(
                    "floating move target unreadable",
                    window_id,
                    "window no longer exists".into(),
                );
                return FloatingMoveOutcome::Failed;
            }
            Err(error) => {
                self.report_window_error(
                    "floating move target unreadable",
                    window_id,
                    error.to_string(),
                );
                return FloatingMoveOutcome::Failed;
            }
        };
        let Some(before) = live.frame else {
            self.report_window_error(
                "floating move target unreadable",
                window_id,
                "window frame is unavailable".into(),
            );
            return FloatingMoveOutcome::Failed;
        };
        if !live.is_movable {
            return FloatingMoveOutcome::Refused;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error(
                    "floating move display inventory unreadable",
                    error.to_string(),
                );
                return FloatingMoveOutcome::Failed;
            }
        };
        let Some(display) = display_owning_frame(&displays, before) else {
            self.report_window_error(
                "floating move display unreadable",
                window_id,
                "no display owns the current frame".into(),
            );
            return FloatingMoveOutcome::Failed;
        };
        if !valid_frame(before)
            || !valid_frame(display.frame)
            || !valid_frame(display.visible_frame)
        {
            self.report_window_error(
                "floating move geometry unreadable",
                window_id,
                "frame or display bounds are not finite".into(),
            );
            return FloatingMoveOutcome::Failed;
        }
        let raw_target = Rect::new(
            before.origin.x + dx,
            before.origin.y + dy,
            before.size.width,
            before.size.height,
        );
        let requested =
            FloatingGeometry::clamped_move_target(before, dx, dy, display.visible_frame);
        if FloatingGeometry::rects_identical(requested, before) {
            return if FloatingGeometry::rects_identical(raw_target, requested) {
                FloatingMoveOutcome::Applied
            } else {
                FloatingMoveOutcome::Clamped(before)
            };
        }

        let write_result = self.write_floating_frame(window_id, requested);
        let observed = if write_result.is_ok() {
            self.await_floating_move(window_id, before)
        } else {
            FloatingMoveObservation::Unchanged
        };

        if let Err(error) = write_result {
            self.report_window_error("floating move write refused", window_id, error.to_string());
            return FloatingMoveOutcome::Refused;
        }
        let generation = self.next_layout_echo_generation();
        self.layout_geometry_echoes.insert(
            window_id,
            LayoutGeometryEcho::for_floating_move(Instant::now(), window_id, generation, requested),
        );
        let observed = match observed {
            FloatingMoveObservation::Observed(observed) => observed,
            FloatingMoveObservation::Unchanged => return FloatingMoveOutcome::Refused,
            FloatingMoveObservation::Unreadable => return FloatingMoveOutcome::Failed,
        };
        if FloatingGeometry::rects_identical(observed, before) {
            return FloatingMoveOutcome::Refused;
        }
        if !FloatingGeometry::rects_identical(observed, requested) {
            FloatingMoveOutcome::Clamped(observed)
        } else if !FloatingGeometry::rects_identical(raw_target, requested) {
            FloatingMoveOutcome::Clamped(requested)
        } else {
            FloatingMoveOutcome::Applied
        }
    }

    fn apply_floating_geometry(
        &mut self,
        direction: FocusDirection,
        resize: bool,
    ) -> Option<GeometryOutcome> {
        if self.floating_geometry_settling {
            return None;
        }
        #[cfg(debug_assertions)]
        if !self.desktop_io_enabled {
            return self.e2e_geometry_outcomes.pop_front();
        }
        if !self.desktop_io_enabled {
            return None;
        }
        let window_id = self.engine.focus_owner().floating_window_id()?;
        let live = self.desktop.live_window(window_id).ok().flatten()?;
        if (resize && !live.is_resizable) || (!resize && !live.is_movable) {
            return Some(GeometryOutcome::Refused);
        }
        let before = live.frame?;
        let requested = if resize {
            FloatingGeometry::resize_target(before, direction)
        } else {
            FloatingGeometry::move_target(before, direction)
        };

        let write_result = self.write_floating_frame(window_id, requested);
        let observed = self.await_floating_geometry(window_id, before);

        if let Err(error) = write_result {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), error.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
                "floating geometry write refused",
                fields,
                BTreeMap::new(),
            ));
        }
        Some(FloatingGeometry::outcome(
            before,
            requested,
            observed.unwrap_or(before),
        ))
    }

    fn write_floating_frame(
        &mut self,
        window_id: WindowId,
        requested: Rect,
    ) -> Result<(), WindowWriteError> {
        self.floating_geometry_settling = true;
        self.scheduler.set_gate(ReconcileGate::Settling, false);
        // Floating Move has no stand-in, so it is the one path that still
        // consults `windowFrameAnimation`. The bounded settle readback below
        // observes the frame the application actually applied.
        let result = if self.window_frame_animation {
            self.writer.place_animated(window_id, requested)
        } else {
            self.writer.place(window_id, requested, false)
        };
        self.scheduler.set_gate(ReconcileGate::Settling, true);
        self.floating_geometry_settling = false;
        result
    }

    fn await_floating_geometry(&self, window_id: WindowId, before: Rect) -> Option<Rect> {
        let deadline = Instant::now() + Duration::from_millis(spool_domain::SETTLE_TIMEOUT_MILLIS);
        loop {
            if let Ok(Some(live)) = self.desktop.live_window(window_id)
                && let Some(current) = live.frame
                && !FloatingGeometry::rects_equal(current, before)
            {
                return Some(current);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(
                spool_domain::SETTLE_POLL_INTERVAL_MILLIS,
            ));
        }
    }

    fn await_floating_move(&self, window_id: WindowId, before: Rect) -> FloatingMoveObservation {
        let deadline = Instant::now() + Duration::from_millis(spool_domain::SETTLE_TIMEOUT_MILLIS);
        loop {
            match self.desktop.live_window(window_id) {
                Ok(Some(live)) => {
                    let Some(current) = live.frame else {
                        return FloatingMoveObservation::Unreadable;
                    };
                    if !FloatingGeometry::rects_identical(current, before) {
                        return FloatingMoveObservation::Observed(current);
                    }
                }
                Ok(None) | Err(_) => return FloatingMoveObservation::Unreadable,
            }
            if Instant::now() >= deadline {
                return FloatingMoveObservation::Unchanged;
            }
            std::thread::sleep(Duration::from_millis(
                spool_domain::SETTLE_POLL_INTERVAL_MILLIS,
            ));
        }
    }

    /// Test-only direct gate access. Production closes and opens the drag
    /// gate exclusively through [`Self::set_drag_producer`] (and the
    /// debug-only e2e seam), so the producer counts stay the one source of
    /// truth; the Settling gate has no producer registry.
    #[cfg(test)]
    pub(crate) fn set_gate(&mut self, gate: ReconcileGate, open: bool) {
        self.scheduler.set_gate(gate, open);
    }

    /// Sets whether `producer` holds the drag gate closed.
    ///
    /// The scheduler gate closes when the first producer goes live and only
    /// reopens once every producer has released its half, so a second gesture
    /// arming underneath a live one can never be reopened by the first
    /// gesture's MouseUp. The e2e debug seam's half counts the same way.
    fn set_drag_producer(&mut self, producer: DragGateProducer, live: bool) {
        match producer {
            DragGateProducer::NativePress => self.drag_gate_producers.native_press = live,
            DragGateProducer::SlotDrag => self.drag_gate_producers.slot_drag = live,
            DragGateProducer::SplitHandle => self.drag_gate_producers.split_handle = live,
        }
        self.sync_drag_gate();
    }

    /// Applies the producer registry to the scheduler gate: closed while any
    /// producer holds a half, open once every half is released.
    fn sync_drag_gate(&mut self) {
        let any_active = self.drag_gate_producers.any_active()
            || cfg!(debug_assertions) && self.e2e_drag_gate_debug_producer;
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !any_active);
    }

    /// The e2e debug seam's way to close the drag gate without a gesture.
    /// It rides the same producer registry a gesture would, so a later
    /// `force_release_drag_gate` (the same RPC's user-request path) releases
    /// it through the same counts — the debug gate cannot leak past the
    /// producer bookkeeping.
    #[cfg(debug_assertions)]
    pub(crate) fn close_drag_gate_for_e2e(&mut self) {
        self.e2e_drag_gate_debug_producer = true;
        self.scheduler.set_gate(ReconcileGate::Dragging, false);
    }

    /// Reopens the drag gate for an explicit user request (manual reconcile
    /// RPC). Clears the native press — the user's convergence request outranks
    /// a drag the application owns (ADR-0032) — and reports the release.
    ///
    /// Live Slot Drag / Split Handle gestures keep their halves: those are
    /// Spool-owned interactions whose contracts ("exactly one interactive
    /// layout at the commit") a queued reconcile must not break open.
    ///
    /// Returns whether a closed gate was actually forced open, so the caller
    /// can report the outcome.
    pub(crate) fn force_release_drag_gate(&mut self) -> bool {
        let was_closed = !self.scheduler.gates_open();
        let had_press = self.native_press.is_some();
        self.native_press = None;
        self.native_press_reported_overdue = false;
        self.drag_gate_producers.native_press = false;
        #[cfg(debug_assertions)]
        {
            self.e2e_drag_gate_debug_producer = false;
        }
        self.sync_drag_gate();
        if was_closed {
            let mut fields = BTreeMap::new();
            fields.insert("trigger".to_string(), "manual reconcile".to_string());
            fields.insert("native press cleared".to_string(), had_press.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "drag gate force-released by user request",
                fields,
                BTreeMap::new(),
            ));
        }
        was_closed
    }

    fn persist_slot_profiles(&self) {
        if let Err(error) = self.profile_store.save(&self.engine.slot_profiles()) {
            let mut fields = BTreeMap::new();
            fields.insert("reason".into(), error.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
                "slot profile store write failed",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    pub(crate) fn is_floating_geometry_settling(&self) -> bool {
        self.floating_geometry_settling
    }

    #[cfg(test)]
    pub(crate) fn set_floating_geometry_settling_for_test(&mut self, settling: bool) {
        self.floating_geometry_settling = settling;
    }

    pub(crate) fn tiling_enabled(&self) -> bool {
        self.engine.tiling_enabled()
    }

    pub(crate) fn effective_tiling_enabled(&self) -> bool {
        self.engine.effective_tiling_enabled()
    }

    pub(crate) fn pause_reason(&self) -> Option<PauseReason> {
        self.engine.pause_reason()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.spine_tree().all_window_ids().len())
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.floating_layer().len())
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<WindowId> {
        self.engine
            .current_space_view()
            .map(|view| view.floating_layer().order().to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.engine.focused_window_id()
    }

    /// The macOS focused window when it belongs to the current Known Space's
    /// Window Chain or Floating Layer. Maximize uses this instead of the
    /// engine's Focus Owner so an unmanaged front application keeps Alt+Enter.
    pub(crate) fn system_focused_managed_window(&self) -> Option<WindowId> {
        let space = self.engine.current_space()?;
        // Read the system focus now, not from the snapshot generation the last
        // reconcile consumed: a press that lands within a second of an
        // application activation must act on the window the user just
        // clicked, not the previous owner still cached in that generation.
        let focused = match self.desktop.focused_window_now() {
            Ok(focused) => focused,
            // An unreadable live read is not evidence that focus left Spool.
            // Fall back to the last published generation, and only then to the
            // engine's owner, so the hotkey still acts rather than doing
            // nothing.
            Err(_) => match self.desktop.focused_window() {
                Ok(focused) => focused,
                Err(_) => {
                    return self.engine.focused_window_id().filter(|window_id| {
                        self.engine.contains_window_in_space(space, *window_id)
                    });
                }
            },
        };
        let focused = focused?;
        let window_id = focused.id();
        self.engine
            .contains_window_in_space(space, window_id)
            .then_some(window_id)
    }

    /// Whether a matched global hotkey should be consumed. Only Maximize has a
    /// conditional contract; every other matched chord remains consumed.
    pub(crate) fn hotkey_should_consume(&self, action: spool_domain::HotkeyAction) -> bool {
        if action != spool_domain::HotkeyAction::Maximize {
            return true;
        }
        self.system_focused_managed_window().is_some()
    }

    #[cfg(test)]
    pub(crate) fn focused_window_is_managed(&self) -> bool {
        self.system_focused_managed_window().is_some()
    }

    pub(crate) fn engine_loop_status(
        &self,
        mut status: spool_ipc::EngineLoopStatus,
    ) -> spool_ipc::EngineLoopStatus {
        status.dirty_reason_counts = self
            .scheduler
            .dirty_reason_counts()
            .iter()
            .map(|(reason, count)| (reason.as_str().into(), *count))
            .collect();
        status.completed_reconciles = self.completed_reconciles;
        status
    }
    pub(crate) fn switch_space_target(&mut self, target: SpaceTarget) -> SpaceSwitchCommandOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return SpaceSwitchCommandOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return SpaceSwitchCommandOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            return SpaceSwitchCommandOutcome::Failed;
        };
        if self.engine.current_space() == Some(resolved.space)
            && resolved.display.current_space == Some(resolved.space)
        {
            self.focus_display_id = Some(resolved.display.id.clone());
            // The display is confirmed at the target: nothing of ours is in
            // flight toward elsewhere, so no later switch may chain from a
            // stale in-flight origin.
            self.in_flight_switch_target = None;
            return SpaceSwitchCommandOutcome::Noop;
        }
        if let Err(outcome) = self.switch_display_to_space(resolved.space, &resolved.display) {
            // The platform switch is gesture-only on purpose: the private
            // current-Space write is what left two Spaces composited, so
            // there is no fallback that could paper this failure over.
            return SpaceSwitchCommandOutcome::from(outcome);
        }
        if self.pending_switch_supersedes(resolved.space, &displays, &focus_display.id) {
            // A newer, *different* switch target is waiting in the override
            // slot: skip this switch's layout/activation tail for a Space the
            // user is already leaving (ADR-0039 revision). The platform
            // switch itself was readback-confirmed, so the outcome is still
            // Switched; the pending dispatch applies layout and activation
            // for its own target. A pending request for the *same* Space
            // keeps the tail — the user is staying here.
            return SpaceSwitchCommandOutcome::Switched;
        }
        self.apply_layout_for(&resolved.display, spool_domain::PassOrigin::Background);
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        match self.try_activate_focused_container(resolved.space, "space switch activation refused")
        {
            Ok(true) => self.suppressed_system_focus = None,
            Ok(false) => {
                let focused = self
                    .desktop
                    .focused_window()
                    .ok()
                    .flatten()
                    .map(|window| window.id());
                let pointer = self.desktop.pointer_location().unwrap_or_default();
                self.suppressed_system_focus = focused.map(|window_id| (window_id, pointer));
            }
            Err(()) => return SpaceSwitchCommandOutcome::SwitchedFocusFailed,
        }
        SpaceSwitchCommandOutcome::Switched
    }

    /// The Activation Space invariant: a Window Activation is only allowed
    /// while the window's live Space membership intersects the Visible Spaces.
    ///
    /// Neither origin switches Space here. Directional navigation resolves
    /// inside the current Visible Space chain, so an invisible target means
    /// "no window found": refuse and diagnose. A pointer click operates on
    /// what is already visible. Commands that name an explicit target switch
    /// through `switch_space_target` / the follow path instead of this guard.
    fn activate_in_visible_space(
        &mut self,
        window_id: WindowId,
        origin: ActivationSpaceOrigin,
    ) -> bool {
        let live_spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if !spaces.is_empty() => spaces,
            Ok(Some(_)) => {
                self.report_activation_space_refusal(
                    window_id,
                    "live Space membership is an empty list".into(),
                );
                return false;
            }
            Ok(None) => {
                self.report_activation_space_refusal(
                    window_id,
                    "live Space membership is unavailable".into(),
                );
                return false;
            }
            Err(error) => {
                self.report_activation_space_refusal(window_id, error.to_string());
                return false;
            }
        };
        let visible = match self.visible_spaces() {
            Ok(spaces) => spaces
                .into_iter()
                .map(|(space, _)| space)
                .collect::<BTreeSet<_>>(),
            Err(error) => {
                self.report_error("Visible Space inventory unreadable", error);
                return false;
            }
        };
        if live_spaces.iter().any(|space| visible.contains(space)) {
            return self.activate_window(window_id);
        }
        let reason = match origin {
            ActivationSpaceOrigin::Pointer => {
                format!("window is outside every Visible Space {visible:?}")
            }
            ActivationSpaceOrigin::Command => format!(
                "window is outside every Visible Space {visible:?}; this activation never switches Spaces"
            ),
        };
        match (origin, self.engine.current_space()) {
            // A pointer click operates on what is already visible, so a hit on
            // a stand-in of another Space is expected during ordinary use. It
            // is aggregated per window and pointer Space instead of one Error
            // per click.
            (ActivationSpaceOrigin::Pointer, Some(pointer_space)) => {
                self.note_pointer_space_refusal(window_id, pointer_space, reason);
            }
            _ => self.report_activation_space_refusal(window_id, reason),
        }
        false
    }

    /// The caller already switched to `space`; never switch again. Only accept
    /// a live membership that still contains the confirmed Space.
    fn verify_window_in_confirmed_space(
        &self,
        window_id: WindowId,
        space: SpaceId,
        context: &str,
    ) -> bool {
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.contains(&space) => true,
            Ok(Some(spaces)) => {
                self.report_window_error(
                    context,
                    window_id,
                    format!(
                        "window is no longer in confirmed Space #{}: live {spaces:?}",
                        space.0
                    ),
                );
                false
            }
            Ok(None) => {
                self.report_window_error(
                    context,
                    window_id,
                    "live Space membership is unavailable".into(),
                );
                false
            }
            Err(error) => {
                self.report_window_error(context, window_id, error.to_string());
                false
            }
        }
    }

    fn report_activation_space_refusal(&self, window_id: WindowId, reason: String) {
        self.report_activation_space_event(
            spool_domain::DiagnosticLevel::Error,
            "activation refused across a Space boundary",
            window_id,
            reason,
        );
    }

    fn report_activation_space_event(
        &self,
        level: spool_domain::DiagnosticLevel,
        message: &str,
        window_id: WindowId,
        reason: String,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// Record a pointer click the Space guard refused because the stand-in
    /// under the pointer belongs to another Space.
    ///
    /// This is ordinary use: the pointer's Space shows a different set of
    /// windows, and the click landed on a rectangle a stand-in of another
    /// Space still covers. Spool deliberately does not switch Spaces for it,
    /// so the click is refused. One episode is one window in one pointer
    /// Space; repeated refusals are counted and written once, as a `Notice`,
    /// when the episode ends: the Space changes, the same window is next
    /// refused in a different Space, or the host stops.
    fn note_pointer_space_refusal(&mut self, window_id: WindowId, space: SpaceId, reason: String) {
        let same_episode = self
            .pointer_space_refusals
            .get(&window_id)
            .is_some_and(|entry| entry.space == space);
        if same_episode {
            if let Some(entry) = self.pointer_space_refusals.get_mut(&window_id) {
                entry.count += 1;
                entry.reason = reason;
            }
            return;
        }
        if let Some(previous) = self.pointer_space_refusals.remove(&window_id) {
            self.report_pointer_space_refusal_episode(window_id, &previous);
        }
        self.pointer_space_refusals.insert(
            window_id,
            PointerSpaceRefusal {
                space,
                count: 1,
                reason,
            },
        );
    }

    /// End every open episode and write its one aggregated line. Called when
    /// the user's Space changes and when the host stops; an episode also ends
    /// lazily when the same window is next refused in a different Space.
    fn flush_pointer_space_refusals(&mut self) {
        let ended = std::mem::take(&mut self.pointer_space_refusals);
        for (window_id, entry) in ended {
            self.report_pointer_space_refusal_episode(window_id, &entry);
        }
    }

    fn report_pointer_space_refusal_episode(
        &self,
        window_id: WindowId,
        entry: &PointerSpaceRefusal,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("pointerSpace".into(), entry.space.0.to_string());
        fields.insert("count".into(), entry.count.to_string());
        fields.insert("reason".into(), entry.reason.clone());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "pointer click refused across a Space boundary",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(crate) fn focus_display_target(&mut self, target: DisplayTarget) -> DisplayFocusOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return DisplayFocusOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return DisplayFocusOutcome::Failed;
        };
        let target_display = match &target {
            DisplayTarget::Direction(_) => {
                let Some(display) = resolve_display_target(&displays, &focus_display.id, &target)
                else {
                    return DisplayFocusOutcome::NoNeighbour;
                };
                display
            }
            DisplayTarget::Id(display_id) => {
                let Some(display) = displays.iter().find(|display| &display.id == display_id)
                else {
                    return DisplayFocusOutcome::Failed;
                };
                display.clone()
            }
        };
        if target_display.id == focus_display.id {
            return DisplayFocusOutcome::Noop;
        }
        // A display showing a native fullscreen Space has no managed window to
        // activate and no tiled Space to point the engine at (spec §6.4). It
        // gets the §3.4 pointer-only answer: move the pointer to the display's
        // centre and leave both displays' visible Spaces and the engine's
        // current Space untouched, so directional navigation cannot land in a
        // Space Spool does not take over.
        if spool_domain::current_space_is_fullscreen(&target_display) {
            if let Err(outcome) = self.warp_pointer_to_display_center(&target_display) {
                return outcome;
            }
            self.focus_display_id = Some(target_display.id.clone());
            self.refresh_visible_split_handles();
            self.retain_managed_standins();
            self.sync_standin_visibility_from_current_displays();
            return DisplayFocusOutcome::Focused;
        }
        let Some(target_space) = target_display.current_space else {
            // Guessing a Space here would point the engine at a desktop the
            // user is not looking at. Report the unreadable fact and stop
            // (ticket 04: an unreadable target Space is an explicit failure).
            self.report_error(
                "display focus target Space unreadable",
                format!(
                    "display {} reports no current Space; refusing to guess one",
                    target_display.id.0
                ),
            );
            return DisplayFocusOutcome::Failed;
        };
        let candidates = match self.focus_display_candidates(&target_display, target_space) {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("display focus windows unreadable", error);
                return DisplayFocusOutcome::Failed;
            }
        };
        let mut activation_window = None;
        let mut attempted_windows = BTreeSet::new();
        let mut vanished_windows = BTreeSet::new();
        for window in &candidates {
            let candidate = window.id();
            if !attempted_windows.insert(candidate) {
                continue;
            }
            if !self.verify_window_in_confirmed_space(
                candidate,
                target_space,
                "display focus activation refused",
            ) {
                continue;
            }
            match self.writer.activate(candidate) {
                Ok(()) => {
                    activation_window = Some(candidate);
                    break;
                }
                Err(WindowWriteError::WindowNotFound(_)) => {
                    vanished_windows.insert(candidate);
                }
                Err(error) => {
                    self.report_window_error(
                        "display focus activation refused",
                        candidate,
                        error.to_string(),
                    );
                    return DisplayFocusOutcome::Failed;
                }
            }
        }
        if activation_window.is_some() {
            self.suppressed_system_focus = None;
        } else {
            if let Err(outcome) = self.warp_pointer_to_display_center(&target_display) {
                return outcome;
            }
        }

        self.engine.ensure_space(target_space);
        self.engine.switch_space(target_space);
        for window_id in &vanished_windows {
            self.engine.remove_from_space(target_space, *window_id);
        }
        let live_candidates = candidates
            .iter()
            .filter(|window| !vanished_windows.contains(&window.id()))
            .cloned()
            .collect::<Vec<_>>();
        self.adopt_focus_display_candidates(target_space, &target_display, &live_candidates);
        if let Some(window_id) = activation_window {
            self.focus_window_in_current_space(window_id);
        }
        self.focus_display_id = Some(target_display.id.clone());
        self.apply_layout_for(&target_display, spool_domain::PassOrigin::Background);
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        DisplayFocusOutcome::Focused
    }

    /// The §3.4 pointer-only answer for a display with no window to activate.
    ///
    /// Moves the pointer to the display's visible-frame centre and records the
    /// system focus fact so the next reconcile can keep the engine on the Space
    /// the user is actually looking at. Writes no window and switches no Space.
    fn warp_pointer_to_display_center(
        &mut self,
        display: &DisplayInfo,
    ) -> Result<(), DisplayFocusOutcome> {
        let previous_system_focus = match self.desktop.focused_window() {
            Ok(Some(window)) => Some(window.id()),
            Ok(None) => None,
            Err(error) => {
                self.report_error("focused window unreadable", error.to_string());
                return Err(DisplayFocusOutcome::Failed);
            }
        };
        let center = spool_domain::Point::new(
            display.visible_frame.origin.x + display.visible_frame.size.width / 2.0,
            display.visible_frame.origin.y + display.visible_frame.size.height / 2.0,
        );
        if let Err(error) = self.desktop.warp_pointer(center) {
            self.report_error("pointer move refused", error.to_string());
            return Err(DisplayFocusOutcome::Failed);
        }
        self.suppressed_system_focus = previous_system_focus.map(|window_id| (window_id, center));
        Ok(())
    }

    pub(crate) fn move_focused_container_to_space(
        &mut self,
        target: SpaceTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            return ContainerMoveOutcome::Failed;
        };
        let Some(container_id) = self.focused_container_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        let Some(moving_window_id) = self.focused_window_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        // Tiling ContainerIDs are Spine ids keyed by slot and therefore repeat
        // across Known Spaces (`t:1` is slot 0 everywhere). The source Space
        // must come from the moving window, whose id is globally unique —
        // exactly how display moves resolve it. Looking it up by container id
        // answers the lowest known Space, which for a high-to-low move is the
        // target itself and reads as `Noop` (RM-SPACE-002).
        let Some(source_space) = self.engine.window_space(moving_window_id) else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(
            container_id,
            moving_window_id,
            source_space,
            resolved,
            focus_display,
            follow,
        )
    }

    pub(crate) fn move_focused_container_to_display(
        &mut self,
        target: DisplayTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        if matches!(self.engine.focus_owner(), FocusOwner::Floating(_)) {
            return ContainerMoveOutcome::RequiresTilingContainer;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(target_display) = resolve_display_target(&displays, &focus_display.id, &target)
        else {
            return ContainerMoveOutcome::NoNeighbour;
        };
        // A display showing a native fullscreen Space does not take over
        // (multi-display spec §6.1/§6.3). Refuse before resolving the moving
        // container or touching the platform: the fullscreen picture must not
        // gain a tiled window, and Space membership, frame, Focus Owner and
        // follow state stay untouched. Ticket 07 reuses this outcome name.
        if current_space_is_fullscreen(&target_display) {
            return ContainerMoveOutcome::TargetSpaceFullscreen;
        }
        let Some(space) = target_display.current_space else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(container_id) = self.focused_container_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        let Some(moving_window_id) = self.focused_window_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        // Tiling ContainerID is a temporary Spine node identity and can repeat
        // across Known Spaces; display moves identify the source by its window.
        let Some(source_space) = self.engine.window_space(moving_window_id) else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(
            container_id,
            moving_window_id,
            source_space,
            spool_domain::ResolvedSpaceTarget {
                display: target_display,
                space,
            },
            focus_display,
            follow,
        )
    }

    fn move_focused_container_to_resolved_space(
        &mut self,
        container_id: ContainerId,
        moving_window_id: WindowId,
        source_space: spool_domain::SpaceId,
        target: spool_domain::ResolvedSpaceTarget,
        source_display: DisplayInfo,
        follow: bool,
    ) -> ContainerMoveOutcome {
        if source_space == target.space {
            return ContainerMoveOutcome::Noop;
        }
        let Some(window_ids) = self.engine.container_window_ids(source_space, container_id) else {
            return ContainerMoveOutcome::Failed;
        };
        if window_ids.is_empty() {
            return ContainerMoveOutcome::Failed;
        }
        let readback =
            self.dispatch_space_move_and_readback(&window_ids, Some(source_space), target.space);
        match readback.dispatch {
            WindowSpaceMoveOutcome::Unsupported => return ContainerMoveOutcome::Unsupported,
            WindowSpaceMoveOutcome::Failed => return ContainerMoveOutcome::Failed,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {}
        }
        if !readback.confirmed {
            if readback.observed > 0 {
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                self.engine.ensure_space(target.space);
                self.sync_visible_spaces(false);
                return ContainerMoveOutcome::Partial;
            }
            return ContainerMoveOutcome::Failed;
        }
        if let Err(rejection) = self.commit_confirmed_container_move(
            source_space,
            target.space,
            container_id,
            &target.display,
        ) {
            self.report_error(
                "container move commit failed",
                format!(
                    "confirmed platform membership did not match engine container: {rejection:?}"
                ),
            );
            return ContainerMoveOutcome::Failed;
        }
        for window_id in &window_ids {
            self.standins.dismiss(*window_id);
        }
        if follow {
            if self
                .switch_display_to_space(target.space, &target.display)
                .is_err()
            {
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
            if !self.verify_window_in_confirmed_space(
                moving_window_id,
                target.space,
                "followed container activation refused",
            ) {
                self.restore_follow_source(source_space, &source_display);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
            if let Err(error) = self.writer.activate(moving_window_id) {
                self.report_window_error(
                    "followed container activation refused",
                    moving_window_id,
                    error.to_string(),
                );
                self.restore_follow_source(source_space, &source_display);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
        }
        self.sync_visible_spaces(true);
        ContainerMoveOutcome::Moved
    }

    /// Dispatch one Space move and wait until the live read confirms it.
    ///
    /// The single settle/readback loop behind the container command, rule
    /// follow and `rules undo` (ADR-0013). `source_space = None` only checks
    /// that the target Space is present.
    fn dispatch_space_move_and_readback(
        &self,
        window_ids: &[WindowId],
        source_space: Option<spool_domain::SpaceId>,
        target_space: spool_domain::SpaceId,
    ) -> SpaceMoveReadback {
        let dispatch = self.desktop.move_windows_to_space(window_ids, target_space);
        if matches!(
            dispatch,
            WindowSpaceMoveOutcome::Unsupported | WindowSpaceMoveOutcome::Failed
        ) {
            return SpaceMoveReadback {
                dispatch,
                observed: 0,
                confirmed: false,
            };
        }
        let deadline = Instant::now() + container_move_settle_timeout();
        loop {
            let observed = window_ids
                .iter()
                .filter(|window_id| {
                    self.desktop
                        .spaces_of_window(**window_id)
                        .ok()
                        .flatten()
                        .is_some_and(|spaces| {
                            spaces.contains(&target_space)
                                && source_space.is_none_or(|source| !spaces.contains(&source))
                        })
                })
                .count();
            if observed == window_ids.len() {
                return SpaceMoveReadback {
                    dispatch,
                    observed,
                    confirmed: true,
                };
            }
            if Instant::now() >= deadline {
                return SpaceMoveReadback {
                    dispatch,
                    observed,
                    confirmed: false,
                };
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn focused_container_id(&self) -> Option<ContainerId> {
        match self.engine.focus_owner() {
            FocusOwner::Tiling(window_id) => self
                .engine
                .current_space_view()?
                .spine_tree()
                .find_leaf(window_id)
                .map(|(node_id, _)| ContainerId::tiling(node_id)),
            FocusOwner::Floating(window_id) => Some(ContainerId::floating(window_id)),
            FocusOwner::None => None,
        }
    }

    fn restore_follow_source(
        &mut self,
        source_space: spool_domain::SpaceId,
        source_display: &DisplayInfo,
    ) {
        // Chain from any unconfirmed in-flight transition, exactly like the
        // command path; the restore does not track a new in-flight target —
        // the follow failure that called it already owns the diagnosis.
        let origin = self.in_flight_switch_target.take();
        match self.desktop.switch_space(
            source_space,
            &source_display.id,
            self.space_switch_animation,
            self.space_stretch_duration_ms,
            origin,
        ) {
            // A `Superseded` restore readback means a newer switch request
            // took over mid-wait; the superseding switch owns the visible
            // outcome, so it needs no failure diagnostic here.
            SpaceSwitchOutcome::Switched
            | SpaceSwitchOutcome::Noop
            | SpaceSwitchOutcome::Superseded => {}
            SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed => {
                self.report_error(
                    "follow failure could not restore source Space",
                    format!(
                        "platform did not return to Space #{} on display {}",
                        source_space.0, source_display.id.0
                    ),
                );
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            }
        }
        self.engine.ensure_space(source_space);
        self.engine.switch_space(source_space);
    }

    fn focus_window_in_current_space(&mut self, window_id: WindowId) {
        let Some(view) = self.engine.current_space_view() else {
            return;
        };
        if view.floating_layer().contains(window_id) {
            self.engine.focus_floating_window(window_id);
            return;
        }
        if view.window_chain().contains(window_id) {
            self.engine.set_focused_window(Some(window_id));
        }
    }

    fn active_window_in_container(
        &self,
        space: spool_domain::SpaceId,
        container_id: ContainerId,
    ) -> Option<WindowId> {
        match container_id {
            ContainerId::Floating(window_id) => Some(window_id),
            ContainerId::Tiling(node_id) => {
                let tree = self.engine.tree_for_space(space)?;
                let node = tree.find_node(node_id)?;
                let leaf_id = tree.descend_focused(node);
                tree.find_node(leaf_id)?.window_id()
            }
        }
    }

    /// The display `status` reports as the current focus display (spec §3.5).
    ///
    /// `None` only when the display inventory itself is unreadable; an
    /// unreadable focus window resolves through the documented fallback chain
    /// instead of being reported as a display it is not.
    pub(crate) fn current_focus_display_id(&self) -> Option<DisplayId> {
        let displays = self.desktop.displays().ok()?;
        self.focus_display(&displays).map(|display| display.id)
    }

    fn focus_display(&self, displays: &[DisplayInfo]) -> Option<DisplayInfo> {
        let focused_spaces = match self.engine.focus_owner() {
            FocusOwner::Floating(window_id) => {
                self.desktop.spaces_of_window(window_id).ok().flatten()
            }
            FocusOwner::Tiling(window_id) => {
                self.desktop.spaces_of_window(window_id).ok().flatten()
            }
            FocusOwner::None => None,
        };
        // One chain, in the spec §3.5 order: the focused window's live Space,
        // the last focus display, the system active display, the inventory
        // head. `spool_domain::focus_display` owns it so display focus, Space
        // index/step resolution and window rules all agree on the answer.
        spool_domain::focus_display(
            displays,
            focused_spaces.as_deref(),
            self.focus_display_id.as_ref(),
        )
        .cloned()
    }

    pub(crate) fn tree_payload(&self) -> serde_json::Value {
        let displays = self.desktop.displays().unwrap_or_default();
        let spaces = self
            .engine
            .initialized_spaces()
            .into_iter()
            .map(|space| {
                let owner = spool_domain::owner_display(&displays, space);
                let tree = self.engine.tree_for_space(space);
                let floating = self.engine.floating_layer_for_space(space);
                let focus_owner = self.engine.focus_owner_for_space(space);
                serde_json::json!({
                    "spaceId": space.0.to_string(),
                    "displayId": owner.map(|display| display.id.0.clone()).unwrap_or_default(),
                    "current": self.engine.current_space() == Some(space),
                    "tree": tree.as_ref().and_then(|tree| tree.root()).map(|root| {
                        container_json(root, focus_owner)
                    }),
                    "floating": floating.map(|layer| layer.order().iter().map(|window_id| {
                        serde_json::json!({
                            "containerId": ContainerId::floating(*window_id).to_string(),
                            "windowId": window_id.0.to_string(),
                            "focused": focus_owner == FocusOwner::Floating(*window_id),
                        })
                    }).collect::<Vec<_>>()).unwrap_or_default(),
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({"spaces": spaces})
    }

    /// Read-only debug snapshot assembled from cached layout state.
    ///
    /// This intentionally avoids `live_window`, `windows`, `size_limits`,
    /// snapshot preparation/commit, and reconcile scheduling. A `dump` must
    /// never turn a diagnostics command into an AX read or a layout write.
    pub(crate) fn dump_snapshot(&self) -> spool_ipc::DumpSnapshot {
        let (displays, displays_readable) = match self.desktop.displays() {
            Ok(displays) => (displays, true),
            Err(error) => {
                self.report_error("dump display inventory unreadable", error.to_string());
                (Vec::new(), false)
            }
        };
        let initialized_spaces = self.engine.initialized_spaces();
        let mut spaces_by_display = BTreeMap::<
            String,
            Vec<(
                SpaceId,
                spool_domain::OwnerRule,
                Option<spool_ipc::DumpSpaceKind>,
            )>,
        >::new();
        let mut unowned_spaces = Vec::<SpaceId>::new();
        let mut placed = BTreeSet::<SpaceId>::new();

        for display in &displays {
            let Some(listed) = &display.spaces else {
                continue;
            };
            for space in listed {
                if !placed.insert(space.id) {
                    continue;
                }
                // A Space shared by several displays is grouped under the one
                // that owns it, the same answer presentation and restore use
                // (ADR-0035). The rule tier travels with the group so the dump
                // can say why this display was chosen.
                match spool_domain::owner_display_with_rule(&displays, space.id) {
                    Some(owned) => spaces_by_display
                        .entry(owned.display.id.0.clone())
                        .or_default()
                        .push((space.id, owned.rule, Some(dump_space_kind(space.kind)))),
                    None => unowned_spaces.push(space.id),
                }
            }
        }
        // A Known Space can outlive the display inventory that listed it (a
        // full-screen Space exiting, an unreadable inventory). Group it by the
        // same rule; when no display owns it, report it as unowned instead of
        // silently attaching it to the active display.
        for space in &initialized_spaces {
            if !placed.insert(*space) {
                continue;
            }
            match spool_domain::owner_display_with_rule(&displays, *space) {
                Some(owned) => spaces_by_display
                    .entry(owned.display.id.0.clone())
                    .or_default()
                    .push((*space, owned.rule, None)),
                None => unowned_spaces.push(*space),
            }
        }
        for spaces in spaces_by_display.values_mut() {
            spaces.sort_by_key(|(space, _, _)| *space);
            spaces.dedup_by_key(|(space, _, _)| *space);
        }
        unowned_spaces.sort_unstable();
        unowned_spaces.dedup();

        // The AX facts trail Spool's own window writes until the next snapshot
        // generation publishes. A dump is a diagnostic, so prefer the immediate
        // WindowServer bounds for the real frame and keep AX facts for titles.
        let window_bounds = self
            .desktop
            .window_rects(None)
            .map(|windows| {
                windows
                    .into_iter()
                    .filter_map(|window| Some((window.id, window.cg_bounds?)))
                    .collect::<HashMap<WindowId, Rect>>()
            })
            .unwrap_or_default();
        // `kCGWindowIsOnscreen` is not Space-scoped, so the dump's `visible`
        // column cannot come from it alone. Membership in a Visible Space is
        // the Space-scoped fact; when either read is unavailable the answer is
        // unknown rather than a misleading default.
        let visible_spaces: Option<BTreeSet<SpaceId>> = match self.visible_spaces() {
            Ok(spaces) if !spaces.is_empty() => {
                Some(spaces.into_iter().map(|(space, _)| space).collect())
            }
            Ok(_) => {
                self.report_error(
                    "dump Visible Space unreadable",
                    "no display reported a current Space and no active Space was readable".into(),
                );
                None
            }
            Err(error) => {
                self.report_error("dump Visible Space unreadable", error);
                None
            }
        };
        let mut unreadable_membership = Vec::new();
        let mut dump_displays = Vec::with_capacity(displays.len());
        for display in &displays {
            let mut dump_spaces = Vec::new();
            if let Some(spaces) = spaces_by_display.remove(&display.id.0) {
                for (space, rule, kind) in spaces {
                    dump_spaces.push(self.dump_space(
                        space,
                        Some((display, rule)),
                        kind,
                        &window_bounds,
                        visible_spaces.as_ref(),
                        &mut unreadable_membership,
                    ));
                }
            }
            dump_displays.push(spool_ipc::DumpDisplay {
                display_id: display.id.0.clone(),
                name: display.name.clone(),
                frame: dump_rect(display.frame),
                active: display.is_active,
                main: display.is_active,
                spaces_readable: display.spaces.is_some(),
                spaces: dump_spaces,
            });
        }
        let mut dump_unowned_spaces = Vec::with_capacity(unowned_spaces.len());
        for space in unowned_spaces {
            dump_unowned_spaces.push(self.dump_space(
                space,
                None,
                None,
                &window_bounds,
                visible_spaces.as_ref(),
                &mut unreadable_membership,
            ));
        }
        if !unreadable_membership.is_empty() {
            self.report_error(
                "dump window Space membership unreadable",
                format!("{unreadable_membership:?}"),
            );
        }

        spool_ipc::DumpSnapshot {
            schema: spool_ipc::RPC_SCHEMA.into(),
            displays_readable,
            displays: dump_displays,
            unowned_spaces: dump_unowned_spaces,
        }
    }

    fn dump_space(
        &self,
        space: SpaceId,
        owner: Option<(&DisplayInfo, spool_domain::OwnerRule)>,
        kind: Option<spool_ipc::DumpSpaceKind>,
        window_bounds: &HashMap<WindowId, Rect>,
        visible_spaces: Option<&BTreeSet<SpaceId>>,
        unreadable_membership: &mut Vec<WindowId>,
    ) -> spool_ipc::DumpSpace {
        let (display_id, owner_rule, current) = match owner {
            Some((display, rule)) => (
                Some(display.id.0.clone()),
                Some(dump_owner_rule(rule)),
                display.current_space == Some(space),
            ),
            None => (None, None, false),
        };
        let focus_owner = self.engine.focus_owner_for_space(space);
        let view = self.engine.view(space);
        let mut windows = Vec::new();

        if let Some(view) = view {
            let tree = view.spine_tree();
            // Layout is computed against the owning display's visible frame.
            // An unowned Space has no display to clamp against, so it reports
            // no computed layout rather than borrowing a guessed one.
            let layouts = owner.map(|(display, _)| tree.compute_layout(display.visible_frame));
            let chain = view.window_chain();
            for (slot, entry) in chain.entries().iter().enumerate() {
                let node_id = tree
                    .root()
                    .and_then(|root| root.find_leaf(entry.window_id))
                    .map(|(node_id, _)| node_id);
                windows.push(self.dump_window(
                    space,
                    entry.window_id,
                    DumpWindowPlacement {
                        slot: Some(slot),
                        layer: spool_ipc::DumpLayer::Tiling,
                        layout: node_id.and_then(|node_id| {
                            layouts
                                .as_ref()
                                .and_then(|layouts| layouts.get(&node_id).copied())
                        }),
                        real_bounds: window_bounds.get(&entry.window_id).copied(),
                        memory: view.layout_memory(),
                        focus_owner: &focus_owner,
                        display_id: display_id.as_deref(),
                        owner_rule,
                    },
                    visible_spaces,
                    unreadable_membership,
                ));
            }
            for window_id in view.floating_layer().order() {
                windows.push(
                    self.dump_window(
                        space,
                        *window_id,
                        DumpWindowPlacement {
                            slot: None,
                            layer: spool_ipc::DumpLayer::Floating,
                            layout: view.layout_memory().state_for_window(*window_id).map(
                                |state| match state {
                                    spool_domain::WindowTileState::Normal { frame }
                                    | spool_domain::WindowTileState::Centered { frame, .. } => {
                                        frame
                                    }
                                    spool_domain::WindowTileState::SnapshotProxy {
                                        proxy_rect,
                                        ..
                                    } => proxy_rect,
                                },
                            ),
                            real_bounds: window_bounds.get(window_id).copied(),
                            memory: view.layout_memory(),
                            focus_owner: &focus_owner,
                            display_id: display_id.as_deref(),
                            owner_rule,
                        },
                        visible_spaces,
                        unreadable_membership,
                    ),
                );
            }
        }

        let mut dump_space = spool_ipc::DumpSpace {
            id: space.0,
            current,
            engine_current: self.engine.current_space() == Some(space),
            display_id,
            kind,
            owner_rule,
            windows,
        };
        dump_space.sort_windows();
        dump_space
    }

    /// Whether a window's rule verdict came from startup adoption or from
    /// appearing after the daemon started.
    ///
    /// `None` when window rules are off (disabled or no rules configured):
    /// there is no verdict whose origin could be labelled.
    fn rule_source_label(&self, window_id: WindowId) -> Option<String> {
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return None;
        }
        Some(
            if self.rule_startup_windows.contains(&window_id) {
                "startup"
            } else {
                "new"
            }
            .to_owned(),
        )
    }

    fn dump_window(
        &self,
        space: SpaceId,
        window_id: WindowId,
        placement: DumpWindowPlacement<'_>,
        visible_spaces: Option<&BTreeSet<SpaceId>>,
        unreadable_membership: &mut Vec<WindowId>,
    ) -> spool_ipc::DumpWindow {
        let DumpWindowPlacement {
            slot,
            layer,
            layout,
            real_bounds,
            memory,
            focus_owner,
            display_id,
            owner_rule,
        } = placement;
        let cached = self.desktop.recent_window_snapshot(window_id);
        let parked_frame = memory.parked_frame(window_id);
        let standin = memory.has_standin_proxy(window_id);
        let focused = match focus_owner {
            FocusOwner::Tiling(owner) | FocusOwner::Floating(owner) => *owner == window_id,
            FocusOwner::None => false,
        };
        let onscreen = (standin || !memory.parks_real_window(window_id))
            && cached.as_ref().is_some_and(|snapshot| {
                snapshot.is_on_screen && !snapshot.is_minimized && !snapshot.is_hidden
            });
        // One read answers both the Space-scoped visibility and the live Space
        // attribution. `null` is "unreadable"; an empty list is a readable
        // "no Space claims this window".
        let (space_scope, live_spaces) = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => (
                visible_spaces.map(|visible| spaces.iter().any(|space| visible.contains(space))),
                Some(spaces.into_iter().map(|space| space.0).collect::<Vec<_>>()),
            ),
            Ok(None) => (None, None),
            Err(_) => {
                unreadable_membership.push(window_id);
                (None, None)
            }
        };
        let visible = match space_scope {
            Some(true) => Some(onscreen),
            Some(false) => Some(false),
            None => None,
        };
        let slot_profile = self
            .engine
            .slot_profile_for_space(space)
            .map(|profile| profile.ratios().to_vec())
            .unwrap_or_default();
        let (rule, rule_application, rule_detail) = match self.rule_decisions.get(window_id) {
            None => (None, None, None),
            Some(RuleDecision::NoMatch) => (None, Some("noMatch".to_owned()), None),
            Some(RuleDecision::NotAdopted) => (None, Some("notAdopted".to_owned()), None),
            Some(RuleDecision::Undone) => (None, Some("undone".to_owned()), None),
            Some(RuleDecision::Matched {
                rule,
                application,
                detail,
            }) => (
                Some(spool_ipc::DumpRule {
                    index: rule.index,
                    name: rule.name.clone(),
                    action: rule.action.as_str().to_owned(),
                }),
                Some(application.as_str().to_owned()),
                detail.clone(),
            ),
        };
        let rule_source = self.rule_source_label(window_id);

        spool_ipc::DumpWindow {
            window_id: window_id.0,
            space_id: space.0,
            display_id: display_id.map(str::to_owned),
            owner_rule,
            live_spaces,
            standin_real_window_id: standin.then_some(window_id.0),
            slot,
            layer,
            app_name: cached
                .as_ref()
                .and_then(|snapshot| snapshot.app_name.clone()),
            pid: cached.as_ref().map(|snapshot| snapshot.pid.0),
            title: cached.as_ref().and_then(|snapshot| snapshot.title.clone()),
            layout: layout.map(dump_rect),
            real: if memory.parks_real_window(window_id) {
                parked_frame.or_else(|| cached.as_ref().and_then(|snapshot| snapshot.frame))
            } else {
                real_bounds
                    .or_else(|| cached.as_ref().and_then(|snapshot| snapshot.frame))
                    .or(parked_frame)
            }
            .map(dump_rect),
            parked_frame: parked_frame.map(dump_rect),
            parked: memory.parks_real_window(window_id),
            standin,
            onscreen,
            facts_age: cached.as_ref().map(|snapshot| spool_ipc::DumpFactAge {
                generation: snapshot.facts_age.generation(),
                retained: snapshot.facts_age.is_retained(),
            }),
            visible,
            focused,
            slot_ratios: slot_profile,
            ignore_reason: None,
            rule,
            rule_application,
            rule_detail,
            rule_source,
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_focus_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine.retile(
            &[WindowId(1), WindowId(2), WindowId(3)],
            display.visible_frame,
        );
        self.present_backdrop();
        let placements = self
            .engine
            .current_space_view()
            .map(|view| {
                let tree = view.spine_tree();
                split_handle_placements(&tree, display.visible_frame)
            })
            .unwrap_or_default();
        if let Some(space) = self.engine.current_space() {
            self.interaction
                .update_split_handles_for_space(space, &placements);
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_floating_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine
            .retile(&[WindowId(1), WindowId(2)], display.visible_frame);
        self.engine.add_floating_window(WindowId(101));
        self.engine.add_floating_window(WindowId(102));
        self.engine.focus_floating_window(WindowId(102));
        self.present_backdrop();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn set_e2e_geometry_outcomes(
        &mut self,
        outcomes: impl IntoIterator<Item = GeometryOutcome>,
    ) {
        self.e2e_geometry_outcomes = outcomes.into_iter().collect();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn disable_desktop_io_for_e2e(&mut self) {
        self.desktop_io_enabled = false;
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_windows(&mut self, window_ids: &[WindowId]) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.standins.start();
        self.pointer.start();
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        // The seed is the one admission point that runs before any window
        // facts are in the model, so it has to read them here. A window the
        // facts say cannot be tiled belongs in the Floating Layer from the
        // first read; seeding it into a Slot is what let the Window Chain
        // change length mid-case (RM-RECON-001). A window whose facts stay
        // unreadable keeps the historical chain seed: ADR-0032 says a failed
        // read is not a decision, and the reconcile corrects it once readable.
        let (tiling, floating) = self.split_seed_windows_by_tiling_eligibility(window_ids);
        self.engine.insert_dwindle(&tiling, display.visible_frame);
        if let Some(space) = self.engine.current_space() {
            for window_id in floating {
                self.engine
                    .insert_floating_into_initialized_space(space, window_id);
            }
        }
    }

    /// Split a probe seed into chain members and Floating Layer members.
    ///
    /// Only a readable fact can demote a window: a missing read is not a
    /// window saying it cannot tile (ADR-0032), so it keeps the chain seed the
    /// probe's fixture was built around.
    #[cfg(debug_assertions)]
    fn split_seed_windows_by_tiling_eligibility(
        &self,
        window_ids: &[WindowId],
    ) -> (Vec<WindowId>, Vec<WindowId>) {
        let mut tiling = Vec::new();
        let mut floating = Vec::new();
        for window_id in window_ids {
            let eligible = match self.desktop.live_window(*window_id) {
                Ok(Some(live)) if live.has_accessibility_facts() => live.is_tiling_eligible(),
                Ok(Some(_)) | Ok(None) | Err(_) => true,
            };
            if eligible {
                tiling.push(*window_id);
            } else {
                floating.push(*window_id);
            }
        }
        (tiling, floating)
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_window_in_space(
        &mut self,
        space: spool_domain::SpaceId,
        window_id: WindowId,
    ) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.engine.ensure_space(space);
        // Same admission rule as the boot seed: an exact Space seed names a
        // window before facts exist, so it reads them here instead of giving a
        // Slot to a window that can never be tiled.
        let (tiling, floating) = self.split_seed_windows_by_tiling_eligibility(&[window_id]);
        for window_id in tiling {
            self.engine
                .insert_into_initialized_space(space, window_id, display.visible_frame);
        }
        for window_id in floating {
            self.engine
                .insert_floating_into_initialized_space(space, window_id);
        }
    }

    fn retile_and_apply(&mut self) {
        if !self.engine.effective_tiling_enabled()
            || !self.desktop_io_enabled
            || e2e_empty_desktop()
        {
            return;
        }
        self.sync_visible_spaces(true);
    }

    fn adopt_focus_display_candidates(
        &mut self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
        candidates: &[spool_domain::LiveWindow],
    ) {
        self.apply_window_rules(display);
        self.forget_windows_from_other_spaces_and_dismiss(
            &candidates
                .iter()
                .map(spool_domain::LiveWindow::id)
                .collect::<Vec<_>>(),
            space,
        );
        let reconciled = self
            .engine
            .reconcile_live_windows(candidates, display.visible_frame);
        self.activate_restored_windows(reconciled);
    }

    fn focus_display_candidates(
        &self,
        display: &DisplayInfo,
        space: spool_domain::SpaceId,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        self.display_live_windows(display, Some(space), true)
    }

    fn current_managed_live_windows(
        &self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        let candidates = self.display_window_candidates(display)?;
        let bounds = candidates
            .iter()
            .map(|window| (window.id, window.cg_bounds))
            .collect::<HashMap<_, _>>();
        let window_ids = candidates
            .iter()
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let mut live_windows = Vec::new();
        for (window_id, live) in self.desktop.live_windows(&window_ids) {
            let live = match live {
                Ok(Some(live)) => live,
                Ok(None) => continue,
                Err(error) => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
            };
            if !live.is_layout_writable() {
                continue;
            }
            if self.window_belongs_to_visible_space(
                window_id,
                bounds.get(&window_id).copied().flatten(),
                display,
                inventory,
                space,
            ) {
                live_windows.push(live);
            }
        }
        Ok(live_windows)
    }

    /// The §2.1 adoption decision for one window.
    ///
    /// Live Space membership decides, and only for exactly one Visible Space.
    /// Geometry is the fallback when membership cannot be read (ADR-0032:
    /// unreadable is not "nonexistent"), and then only the display with the
    /// largest overlap may adopt, so the fallback cannot put the same window in
    /// two chains.
    fn window_belongs_to_visible_space(
        &self,
        window_id: WindowId,
        bounds: Option<Rect>,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
        space: spool_domain::SpaceId,
    ) -> bool {
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => match spool_domain::visible_space_for_window(inventory, &spaces) {
                Some(target) => target == space,
                None => {
                    // A window on a native fullscreen Space is excluded by
                    // design (spec §6.2), not a surprise: diagnosing it as an
                    // unmanaged window would warn on every fullscreen pass.
                    if !spaces
                        .iter()
                        .any(|space| spool_domain::space_is_fullscreen(inventory, *space))
                    {
                        self.report_invisible_space_window(window_id, &spaces);
                    }
                    false
                }
            },
            Ok(None) => self.geometry_claims_window(
                window_id,
                bounds,
                display,
                inventory,
                "no Space membership reported",
            ),
            Err(error) => self.geometry_claims_window(
                window_id,
                bounds,
                display,
                inventory,
                &error.to_string(),
            ),
        }
    }

    /// Whether display geometry makes `display` the hint for an unreadable
    /// membership read, and the diagnostic that says this was a fallback.
    fn geometry_claims_window(
        &self,
        window_id: WindowId,
        bounds: Option<Rect>,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
        reason: &str,
    ) -> bool {
        let hint = spool_domain::geometry_hint_display(inventory, bounds);
        let claims = hint.is_none_or(|hint| hint.id == display.id);
        if claims {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), reason.into());
            fields.insert("fallback".into(), "display geometry".into());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "window Space membership unreadable",
                fields,
                BTreeMap::new(),
            ));
        }
        claims
    }

    fn report_invisible_space_window(&self, window_id: WindowId, spaces: &[spool_domain::SpaceId]) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert(
            "spaces".into(),
            spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "window on a Space that is not visible",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Normal-layer, on-screen windows the platform reports for `display`.
    ///
    /// The platform filters by CG-bounds intersection, not by Space ownership
    /// (spec §2.1), so this list is a candidate set only.
    fn display_window_candidates(&self, display: &DisplayInfo) -> Result<Vec<Window>, String> {
        let windows = self
            .desktop
            .windows(
                WindowFilterOptions::on_screen_any_window(),
                Some(&display.id),
            )
            .map_err(|error| error.to_string())?;
        let mut seen = BTreeSet::new();
        Ok(windows
            .into_iter()
            .filter(|window| {
                window.layer == WindowLayer::Normal
                    && crate::debug_seam::system_probe_allows_window(window)
                    && seen.insert(window.id)
            })
            .collect())
    }

    fn display_live_windows(
        &self,
        display: &DisplayInfo,
        required_space: Option<spool_domain::SpaceId>,
        tolerate_window_errors: bool,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        let window_ids = self
            .display_window_candidates(display)?
            .into_iter()
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let mut live_windows = Vec::new();
        for (window_id, live) in self.desktop.live_windows(&window_ids) {
            let live = match live {
                Ok(Some(live)) => live,
                Ok(None) => continue,
                Err(error) if tolerate_window_errors => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if !live.is_layout_writable() {
                continue;
            }
            if let Some(space) = required_space {
                let belongs = match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) => spaces.contains(&space),
                    Ok(None) => false,
                    Err(error) if tolerate_window_errors => {
                        self.report_window_error(
                            "window Space membership unreadable",
                            window_id,
                            error.to_string(),
                        );
                        false
                    }
                    Err(error) => return Err(error.to_string()),
                };
                if !belongs {
                    continue;
                }
            }
            live_windows.push(live);
        }
        Ok(live_windows)
    }

    /// Reconcile every Visible Space and, when a membership read failed, leave
    /// a retry mark for the next engine loop. `origin` is the layout pass's
    /// fact data: Manual Reconcile and display reflow animate their changed
    /// windows, every other reconcile keeps the instant semantics.
    pub(super) fn sync_windows(
        &mut self,
        origin: spool_domain::PassOrigin,
    ) -> ReconcileSyncOutcome {
        let outcome = self.sync_windows_once(origin);
        self.schedule_membership_retry(outcome);
        outcome
    }

    /// One sync attempt. It does not mark a retry, so a caller that retries
    /// within its own budget (Manual Reconcile) does not leave a stale mark
    /// behind when a later attempt succeeds.
    fn sync_windows_once(&mut self, origin: spool_domain::PassOrigin) -> ReconcileSyncOutcome {
        if !self.engine.effective_tiling_enabled()
            || !self.desktop_io_enabled
            || e2e_empty_desktop()
        {
            return ReconcileSyncOutcome::Complete;
        }
        let Some(sync) = self.sync_visible_spaces_with_snapshot_pipeline(true, origin) else {
            return ReconcileSyncOutcome::Complete;
        };
        if let Some(visible) = sync.visible {
            self.reconcile_standin_spaces(&visible);
        }
        sync.outcome
    }

    fn sync_visible_spaces(&mut self, apply_layout: bool) {
        let outcome = self
            .sync_visible_spaces_with_snapshot_pipeline(
                apply_layout,
                spool_domain::PassOrigin::Background,
            )
            .map_or(ReconcileSyncOutcome::Complete, |sync| sync.outcome);
        self.schedule_membership_retry(outcome);
    }

    /// Ask the next engine loop to retry only a failed membership read. An
    /// unreadable display inventory is left to the display/Space event
    /// sources; scheduling it here would reconcile a stable failure (locked
    /// screen, lost permission) on every generation.
    fn schedule_membership_retry(&mut self, outcome: ReconcileSyncOutcome) {
        if outcome.needs_membership_retry() {
            self.defer_reconcile_retry();
        }
    }

    /// Schedule one more reconcile because a membership read failed. This is
    /// not a timer: the next engine loop's `prepare_window_snapshot` gate
    /// decides when the retry can actually read the facts.
    fn defer_reconcile_retry(&mut self) {
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::ReconcileFactsUnreadable);
    }

    fn sync_visible_spaces_with_snapshot_pipeline(
        &mut self,
        apply_layout: bool,
        origin: spool_domain::PassOrigin,
    ) -> Option<VisibleSpaceSync> {
        if !self.desktop_io_enabled {
            return None;
        }
        self.desktop.ensure_window_snapshot();
        let sync = self.sync_visible_spaces_with_snapshot(apply_layout, origin);
        self.desktop.commit_window_snapshot();
        self.report_window_limits_availability();
        Some(sync)
    }

    /// Record once per daemon that Accessibility cannot answer a window's size
    /// limits, so every `WindowLimits` on this host comes from the
    /// WindowServer's own constraint query.
    ///
    /// The layout fallback does not change: an unknown minimum still projects
    /// from the live frame (which can park the window as a Snapshot Proxy),
    /// and an unknown maximum is unbounded for that pass only. This line just
    /// makes the missing source visible when a window appears unresizable or
    /// degrades to a proxy.
    fn report_window_limits_availability(&mut self) {
        if self.window_limits_availability_reported
            || self.desktop.window_limits_availability()
                != spool_domain::WindowLimitsAvailability::WindowServerOnly
        {
            return;
        }
        self.window_limits_availability_reported = true;
        let mut fields = BTreeMap::new();
        // Attribute names stay inside spool-platform; the daemon records only
        // the capability fact.
        fields.insert("missing".into(), "accessibility window size limits".into());
        fields.insert("source".into(), "WindowServer window constraints".into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
            fields,
            BTreeMap::new(),
        ));
    }

    fn sync_visible_spaces_with_snapshot(
        &mut self,
        apply_layout: bool,
        origin: spool_domain::PassOrigin,
    ) -> VisibleSpaceSync {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error.to_string());
                // A display inventory read is not a membership read. Retrying
                // it belongs to the display/Space event sources; keeping it
                // out of the membership retry avoids a stable failure (locked
                // screen, lost permission) reconciling on every generation.
                // It is still not a completed pass: no membership fact was
                // read (ADR-0032 constraint 3).
                return VisibleSpaceSync {
                    visible: None,
                    outcome: ReconcileSyncOutcome::VisibleSpacesUnreadable,
                };
            }
        };
        let visible = self.visible_spaces_from(&displays);
        if visible.is_empty() {
            self.report_error(
                "visible display Spaces unreadable",
                "no display reported a current Space".into(),
            );
            return VisibleSpaceSync {
                visible: None,
                outcome: ReconcileSyncOutcome::VisibleSpacesUnreadable,
            };
        }

        let visible_space_ids = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        // A native fullscreen Space is the system's own (spec §6.1/§6.2). The
        // pass still reconciles it so a window entering or leaving full screen
        // is unbound and rebound, but it never adopts or lays it out. Every
        // sibling display stays fully managed: a fullscreen Space is
        // per-display, so it must not pause the engine or freeze the other
        // display's layout (Q8). A pointer gesture belongs to an Owned Space, so
        // gesture cleanup uses the Owned set; the stand-in visibility and focus
        // disjointness checks keep using the full Visible set below.
        let owned_space_ids = visible
            .iter()
            .filter(|(_, display)| !spool_domain::current_space_is_fullscreen(display))
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        // Every Visible Space is about to be adopted in `BTreeMap` order, which
        // leaves the model on the last Space visited. Keep the current Space
        // from before the traversal so it cannot leave that residue behind
        // when the active display's Space cannot be read back (ADR-0032
        // constraint 1's boundary).
        let space_at_pass_start = self.engine.current_space();
        self.cancel_pointer_interactions_not_visible(&owned_space_ids);
        // The same cancel semantics extend to layout transitions (ticket 06):
        // a transition whose window left the visible Spaces is resolved now —
        // landed on its newest target, or kept for reconcile convergence when
        // that write is refused — instead of animating a Space the user can no
        // longer see. This is the full Visible set, not the Owned subset: a
        // native fullscreen Space is visible, so its transitions keep
        // animating. An unreadable visibility read is not evidence that a
        // Space left, so nothing is interrupted on doubt.
        if !visible.is_empty() {
            self.interrupt_transitions_outside_visible_spaces(&visible_space_ids);
        }
        let mut complete = true;
        for (space, display) in &visible {
            if owned_space_ids.contains(space) {
                complete &= self.adopt_space_if_needed(*space, display, &displays);
            }
            if let Err(error) = self.reconcile_membership(*space, display, &displays) {
                self.report_error("reconcile read failed", error);
                complete = false;
                continue;
            }
            if apply_layout && owned_space_ids.contains(space) {
                self.apply_layout_for(display, origin);
            }
        }
        // Rule moves run after every Visible Space is classified: they need
        // the container identity the classifier produced, and they commit
        // engine membership only after live readback (ADR-0013).
        self.apply_pending_rule_actions(&displays, apply_layout);
        self.retain_managed_standins();
        self.refresh_standin_control_capabilities();
        self.sync_standin_visibility(&visible);
        // Processing several visible Spaces temporarily changes the model's
        // current tree. Restore the current Space before focus adoption, which
        // may then intentionally move to the focused display.
        self.restore_current_space_after_traversal(space_at_pass_start, &visible_space_ids);
        // Membership changes are the case this check exists for: inserting a
        // discovered window moves the derived Focus Owner to the last window
        // in the batch, so the focus fact this pass reads must get the final
        // say. A layout step never replaces that fact with a newer one, so
        // this is unconditional rather than gated on membership changes.
        self.check_and_update_focus(&visible_space_ids);
        // Multi-display reconciliation temporarily visits every visible
        // Space. Publish the complete Visible Space set after that traversal
        // and focus adoption are complete, so stale handles disappear even on
        // syncs that did not run a layout.
        self.present_visible_space_handles(&visible);
        self.present_current_interaction();
        VisibleSpaceSync {
            visible: Some(visible),
            outcome: if complete {
                ReconcileSyncOutcome::Complete
            } else {
                ReconcileSyncOutcome::MembershipUnreadable
            },
        }
    }

    /// Put the model back on a Space backed by a fact after visiting every
    /// Visible Space. The live report of the active display wins; the current
    /// Space from before the traversal is a remembered position, so it only
    /// applies while it is still Visible; the dedicated reader is the last
    /// fact and owns its own failure diagnostic. When no source answers, the
    /// model stays where the traversal left it (ADR-0032 constraints 1 and 3).
    ///
    /// The model is never restored onto a native fullscreen Space (spec §6.4):
    /// the active display may be showing one, but the engine must keep pointing
    /// at an Owned Space. Only that exclusion is added here — each source still
    /// decides on its own, so the existing tie between the live active-display
    /// report, the remembered Space, and the dedicated reader is unchanged.
    fn restore_current_space_after_traversal(
        &mut self,
        space_at_pass_start: Option<spool_domain::SpaceId>,
        visible_space_ids: &BTreeSet<spool_domain::SpaceId>,
    ) {
        let displays = self.desktop.displays().ok();
        let active_display_space = displays.as_deref().and_then(|displays| {
            displays
                .iter()
                .find(|display| display.is_active)
                .or_else(|| displays.first())
                .and_then(|display| display.current_space)
        });
        let not_fullscreen = |displays: Option<&[DisplayInfo]>, space: SpaceId| {
            !displays.is_some_and(|displays| spool_domain::space_is_fullscreen(displays, space))
        };
        let Some(space) = active_display_space
            .filter(|space| not_fullscreen(displays.as_deref(), *space))
            .or_else(|| {
                space_at_pass_start
                    .filter(|space| visible_space_ids.contains(space))
                    .filter(|space| not_fullscreen(displays.as_deref(), *space))
            })
            .or_else(|| {
                self.read_active_space()
                    .filter(|space| not_fullscreen(displays.as_deref(), *space))
            })
        else {
            return;
        };
        if self.engine.current_space() != Some(space) {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
    }

    fn visible_spaces(&self) -> Result<Vec<(spool_domain::SpaceId, DisplayInfo)>, String> {
        let displays = self.desktop.displays().map_err(|error| error.to_string())?;
        Ok(self.visible_spaces_from(&displays))
    }

    /// The Visible Space inventory implied by one display read.
    ///
    /// Split out so a reconcile pass derives its Visible Spaces and the display
    /// inventory adoption decides against from the same facts.
    fn visible_spaces_from(
        &self,
        displays: &[DisplayInfo],
    ) -> Vec<(spool_domain::SpaceId, DisplayInfo)> {
        let mut by_space: BTreeMap<spool_domain::SpaceId, DisplayInfo> = BTreeMap::new();
        for display in displays {
            let Some(space) = display.current_space else {
                continue;
            };
            let owner = spool_domain::owner_display(displays, space)
                .cloned()
                .unwrap_or_else(|| display.clone());
            by_space.insert(space, owner);
        }
        if by_space.is_empty()
            && let Some(space) = self.read_active_space()
            && let Some(display) = self.target_display()
        {
            by_space.insert(space, display);
        }
        by_space.into_iter().collect()
    }

    /// The display inventory adoption decides against immediately after a
    /// command activated `space` on `display`. The platform inventory can
    /// still report the Space being left, so this pins the pair the command
    /// just established instead of adopting against stale facts.
    fn inventory_after_space_activation(
        &self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) -> Vec<DisplayInfo> {
        let mut displays = self.desktop.displays().unwrap_or_default();
        if displays.is_empty() {
            displays.push(display.clone());
        }
        match displays
            .iter_mut()
            .find(|candidate| candidate.id == display.id)
        {
            Some(pinned) => {
                pinned.frame = display.frame;
                pinned.visible_frame = display.visible_frame;
                pinned.current_space = Some(space);
            }
            None => displays.push(DisplayInfo {
                current_space: Some(space),
                ..display.clone()
            }),
        }
        displays
    }

    fn target_display(&self) -> Option<DisplayInfo> {
        match self.desktop.displays() {
            Ok(displays) => self.target_display_in(&displays),
            Err(error) => {
                self.report_error("active display unreadable", error.to_string());
                None
            }
        }
    }

    /// `target_display` over an inventory the caller already read, so a caller
    /// that needs the displays for its own purposes shares one read with it.
    fn target_display_in(&self, displays: &[DisplayInfo]) -> Option<DisplayInfo> {
        let current_space = self.engine.current_space();
        let target = current_space
            .and_then(|space| spool_domain::owner_display(displays, space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned();
        if target.is_none() {
            self.report_error(
                "active display unreadable",
                "display inventory was empty".into(),
            );
        }
        target
    }

    /// Whether some display currently shows `space`. `None` means the display
    /// inventory was unreadable (including an inventory where no display
    /// reports a current Space), which must never be treated as hidden.
    fn space_is_visible(&self, space: spool_domain::SpaceId) -> Option<bool> {
        let displays = self.desktop.displays().ok()?;
        let visible = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<std::collections::BTreeSet<_>>();
        (!visible.is_empty()).then(|| visible.contains(&space))
    }

    fn read_active_space(&self) -> Option<spool_domain::SpaceId> {
        match self.desktop.active_space() {
            Ok(Some(space)) => Some(space),
            Ok(None) => {
                self.report_error(
                    "active Space unreadable",
                    "the active Space reader returned no Space".into(),
                );
                None
            }
            Err(error) => {
                self.report_error("active Space unreadable", error.to_string());
                None
            }
        }
    }

    /// Adopt a Visible Space on first visit. Returns false when its window set
    /// could not be read; the caller then treats the sync as incomplete and
    /// schedules the retry.
    fn adopt_space_if_needed(
        &mut self,
        active_space: spool_domain::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
    ) -> bool {
        // Stand-ins are transient windows tied to their own Space. Keep them
        // alive while switching so returning to a Space can reuse them; only
        // actual removal from the managed roster dismisses a stand-in.
        if self.engine.current_space() != Some(active_space) {
            self.engine.ensure_space(active_space);
            self.engine.switch_space(active_space);
            self.report_state_transition("space changed", "space", active_space.0.to_string());
        }

        if self
            .engine
            .tree_for_space(active_space)
            .is_some_and(|tree| !tree.all_window_ids().is_empty())
        {
            return true;
        }
        // Rules run before the first classification so a rule-floating or
        // ignored window earns no transient Chain membership or geometry
        // write on its first appearance.
        self.apply_window_rules(display);
        let live_windows = match self.current_managed_live_windows(active_space, display, inventory)
        {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("first visit to Space unreadable", error);
                return false;
            }
        };
        self.forget_windows_from_other_spaces_and_dismiss(
            &live_windows
                .iter()
                .map(spool_domain::LiveWindow::id)
                .collect::<Vec<_>>(),
            active_space,
        );
        let reconciled = self
            .engine
            .reconcile_live_windows(&live_windows, display.visible_frame);
        self.activate_restored_windows(reconciled);
        true
    }

    fn reconcile_membership(
        &mut self,
        current_space: spool_domain::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
    ) -> Result<(), String> {
        self.apply_window_rules(display);
        let current_windows =
            self.current_managed_live_windows(current_space, display, inventory)?;
        let current_ids = current_windows
            .iter()
            .map(spool_domain::LiveWindow::id)
            .collect::<BTreeSet<_>>();
        let all_open = self
            .desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(crate::debug_seam::system_probe_allows_window)
            .collect::<Vec<_>>();
        let all_open_ids = all_open
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<_>>();
        let all_open_live = self
            .desktop
            .live_windows(&all_open.iter().map(|window| window.id).collect::<Vec<_>>())
            .into_iter()
            .collect::<HashMap<_, _>>();

        let managed_before = self
            .engine
            .current_space()
            .map(|space| self.engine.window_ids_for_space(space))
            .unwrap_or_default()
            .into_iter()
            .collect::<BTreeSet<_>>();

        // A window that is now current cannot linger in another Known Space,
        // in that Space's Window Chain or in its Floating Layer. Forget the
        // whole batch after snapshotting each Space's original slots.
        self.forget_windows_from_other_spaces_and_dismiss(
            &current_windows
                .iter()
                .map(spool_domain::LiveWindow::id)
                .collect::<Vec<_>>(),
            current_space,
        );
        let reconciled = self
            .engine
            .reconcile_live_windows(&current_windows, display.visible_frame);
        self.activate_restored_windows(reconciled);

        let missing = managed_before
            .difference(&current_ids)
            .copied()
            .collect::<Vec<_>>();
        let mut removals = Vec::new();
        let mut moves = Vec::new();
        let mut readable_missing = Vec::new();
        for window_id in missing {
            if !all_open_ids.contains(&window_id) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Fault,
                    "window in tree is no longer open",
                    fields,
                    BTreeMap::new(),
                ));
                removals.push(window_id);
                continue;
            }
            // A rule move owns this membership until its readback commits or
            // its bounded retry fails. Without this, the pass that observes
            // the platform move would strip the window from its source Space
            // before the rule can commit the engine side (ADR-0013).
            if self.rule_move_in_flight(window_id) {
                continue;
            }
            readable_missing.push(window_id);
        }
        let mut missing_live = self
            .desktop
            .live_windows(&readable_missing)
            .into_iter()
            .collect::<HashMap<_, _>>();
        for window_id in readable_missing {
            let live = match missing_live.remove(&window_id) {
                Some(Ok(live)) => live,
                Some(Err(error)) => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
                None => continue,
            };
            let Some(live) = live else {
                removals.push(window_id);
                continue;
            };
            if !live.is_layout_writable() {
                removals.push(window_id);
                continue;
            }

            match self.desktop.spaces_of_window(window_id) {
                Ok(Some(spaces))
                    if spool_domain::visible_space_for_window(inventory, &spaces)
                        == Some(current_space) => {}
                // A window that left this Space joins the one Visible Space
                // its live membership names, never `spaces.first()`: a Space
                // transition can report the source first. With no Visible
                // Space claiming it, the first listed Space keeps its slot in
                // the background chain, which the initialized-Space pass then
                // finds if it already exists.
                Ok(Some(spaces)) => {
                    let was_floating = self.engine.is_floating_container(window_id)
                        // A readable read that says this window cannot tile
                        // sends it to the target's Floating Layer, not a Slot.
                        // Inserting it into the chain here would grow the chain
                        // around a window a later classification demotes, which
                        // is the chain length change RM-RECON-001 depends on. A
                        // read without AX facts keeps the old chain behaviour:
                        // ADR-0032 says a failed read is not a decision.
                        || (live.has_accessibility_facts() && !live.is_tiling_eligible());
                    let target = spool_domain::visible_space_for_window(inventory, &spaces)
                        .or_else(|| spaces.first().copied());
                    if let Some(target_space) = target {
                        moves.push((window_id, target_space, was_floating));
                    }
                    removals.push(window_id);
                }
                Ok(None) => {
                    removals.push(window_id);
                }
                Err(error) => {
                    self.report_window_error(
                        "window Space membership unreadable",
                        window_id,
                        error.to_string(),
                    );
                }
            }
        }
        if !removals.is_empty() {
            self.engine
                .remove_windows_from_space(current_space, &removals);
        }
        for (window_id, target_space, was_floating) in moves {
            self.standins.dismiss(window_id);
            if was_floating {
                self.engine
                    .insert_floating_into_initialized_space(target_space, window_id);
            } else {
                // The layout this window joins belongs to the display showing
                // the target Space, not the one that just lost it (§2.3).
                let bounds = spool_domain::owner_display(inventory, target_space)
                    .map(|owner| owner.visible_frame)
                    .unwrap_or(display.visible_frame);
                self.engine
                    .insert_into_initialized_space(target_space, window_id, bounds);
            }
        }

        // Closed windows leave every parked Space tree; a window whose Space
        // read fails is retained and diagnosed rather than treated as empty.
        let initialized_spaces_now = self.engine.initialized_spaces();
        for space in initialized_spaces_now.iter().copied() {
            let ids = self.engine.window_ids_for_space(space);
            let mut removals = Vec::new();
            let mut floating_moves = Vec::new();
            for window_id in ids {
                if !all_open_ids.contains(&window_id) {
                    removals.push(window_id);
                    continue;
                }
                if self.rule_move_in_flight(window_id) {
                    continue;
                }
                match all_open_live.get(&window_id) {
                    Some(Ok(Some(live)))
                        if !(if space == current_space {
                            live.is_layout_writable()
                        } else {
                            live.is_layout_writable_ignoring_on_screen()
                        }) =>
                    {
                        removals.push(window_id);
                        continue;
                    }
                    Some(Err(error)) => {
                        self.report_window_error(
                            "window fact unreadable",
                            window_id,
                            error.to_string(),
                        );
                        continue;
                    }
                    Some(Ok(None)) => {
                        removals.push(window_id);
                        continue;
                    }
                    Some(Ok(Some(_))) | None => {}
                }
                match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) => {
                        let visible_target =
                            spool_domain::visible_space_for_window(inventory, &spaces);
                        let belongs = match visible_target {
                            Some(target) => target == space,
                            // No Visible Space claims it, so an initialized
                            // background Space keeps the window it holds.
                            None => spaces.contains(&space),
                        };
                        if belongs {
                            continue;
                        }
                        let was_floating = self.engine.is_floating_container(window_id);
                        let target = visible_target
                            .filter(|target| initialized_spaces_now.contains(target))
                            .or_else(|| {
                                spaces
                                    .iter()
                                    .copied()
                                    .find(|candidate| initialized_spaces_now.contains(candidate))
                            });
                        if was_floating && let Some(target_space) = target {
                            floating_moves.push((window_id, target_space));
                        }
                        removals.push(window_id);
                    }
                    Ok(None) => {
                        removals.push(window_id);
                    }
                    Err(error) => {
                        self.report_window_error(
                            "window Space membership unreadable",
                            window_id,
                            error.to_string(),
                        );
                    }
                }
            }
            if !removals.is_empty() {
                self.engine.remove_windows_from_space(space, &removals);
            }
            for (window_id, target_space) in floating_moves {
                self.engine
                    .insert_floating_into_initialized_space(target_space, window_id);
            }
        }

        // Global membership reconcile also catches windows that appeared or
        // moved into an already-initialized but currently invisible Space.
        // It only mutates the retained tree; layouts for invisible Spaces are
        // intentionally deferred until that Space becomes visible.
        let initialized = self.engine.initialized_spaces();
        if !initialized.is_empty() {
            for window in &all_open {
                let Some(Ok(Some(live))) = all_open_live.get(&window.id) else {
                    continue;
                };
                if !live.is_layout_writable() {
                    continue;
                }
                // A rule-ignored window is deliberately unmanaged. This
                // membership pass runs outside the current Space's reconcile
                // and would otherwise re-insert it into the Chain.
                if self.engine.rule_class_override(window.id) == Some(WindowClass::Ignored) {
                    continue;
                }
                if !live.is_standard_window() || !live.is_resizable {
                    continue;
                }
                let Ok(Some(spaces)) = self.desktop.spaces_of_window(window.id) else {
                    continue;
                };
                let visible_target = spool_domain::visible_space_for_window(inventory, &spaces);
                for target_space in spaces.into_iter().filter(|space| {
                    initialized.contains(space)
                        && visible_target.is_none_or(|target| target == *space)
                }) {
                    if self
                        .engine
                        .contains_window_in_space(target_space, window.id)
                    {
                        continue;
                    }
                    if self.engine.is_floating_container(window.id) {
                        self.engine
                            .insert_floating_into_initialized_space(target_space, window.id);
                        continue;
                    }
                    let bounds = spool_domain::owner_display(inventory, target_space)
                        .map(|owner| owner.visible_frame)
                        .unwrap_or(display.visible_frame);
                    self.engine
                        .insert_into_initialized_space(target_space, window.id, bounds);
                }
            }
        }

        // Decisions and class overrides live exactly as long as the engine
        // still manages the window. The platform inventory is Space-scoped
        // and can miss a window the rule just moved to a background Space
        // (ADR-0034), so absence is judged after this pass's engine removals
        // and against the engine roster as well as the inventory.
        self.retain_rule_ledgers(&all_open_ids);
        let managed_ids = self.engine.managed_window_ids();
        self.observe_managed_applications(&managed_ids);
        Ok(())
    }

    fn retain_rule_ledgers(&mut self, inventory: &BTreeSet<WindowId>) {
        let mut open = inventory.clone();
        open.extend(self.engine.managed_window_ids());
        self.rule_decisions.retain_open(&open);
        // A window id can be reused after its window closes; dropping a stale
        // startup id keeps `ruleSource` honest instead of labelling the new
        // window as one that existed at startup.
        self.rule_startup_windows
            .retain(|window_id| open.contains(window_id));
        self.rule_startup_adoptable
            .retain(|window_id| open.contains(window_id));
        self.rule_move_attempts
            .retain(|window_id, _| open.contains(window_id));
        self.engine.retain_rule_class_overrides(&open);
    }

    fn observe_managed_applications(&mut self, window_ids: &[WindowId]) {
        let mut seen = BTreeSet::new();
        let mut pids = Vec::new();
        for window_id in window_ids {
            let Ok(Some(live)) = self.desktop.live_window(*window_id) else {
                continue;
            };
            if seen.insert(live.window.pid) {
                pids.push(live.window.pid);
            }
        }
        self.managed_processes = pids.clone();
        for failure in self.observer.observe_applications(&pids) {
            self.report_observation_failure(&failure);
        }
    }

    /// Cover an application the system just launched or activated.
    ///
    /// A newly launched application is not managed yet, so the reconcile's
    /// `observe_managed_applications` cannot see it: its first window would
    /// only be discovered by the one-second Session Window Set poll. Attaching
    /// the observer here means `AXWindowCreated` arrives while that first
    /// window is still being created, and the appeared fast path can place it
    /// from one live read. Registration failures are diagnosed with their
    /// polling fallback instead of silently degrading.
    fn observe_application_event(&mut self, pid: ProcessId) {
        for failure in self.observer.observe_application_event(pid) {
            self.report_observation_failure(&failure);
        }
    }

    /// Evaluate window rules before the classifier sees this display's windows.
    ///
    /// Rules act only on windows with no decision yet; a `Deferred` decision is
    /// retried once the window becomes writable. `NoMatch` and terminal states
    /// are never re-evaluated, so a user's later manual change is not undone
    /// (ADR-0032).
    fn apply_window_rules(&mut self, display: &DisplayInfo) {
        // The bundled default has no rules: pay no extra fact read then.
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return;
        }
        if !self.rule_baseline_ready && !self.ensure_rule_baseline() {
            return;
        }
        for live in self.rule_candidate_live_windows(display) {
            self.evaluate_rule_for_window(&live, display.current_space);
        }
        self.schedule_pending_rule_moves();
    }

    /// A move decision recorded outside a full reconcile (the focus-display
    /// adoption command path) still owes a dispatch. Marking the scheduler
    /// dirty gives the next engine tick the pass that dispatches it.
    fn schedule_pending_rule_moves(&mut self) {
        let pending = self.rule_decisions.iter().any(|(_, decision)| {
            matches!(
                decision,
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending,
                    ..
                } if rule.action.is_move()
            )
        });
        if pending {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
        }
    }

    /// Record the windows that existed when the daemon started.
    ///
    /// `adoptExisting = false` is the safe default: a daemon restart must not
    /// reorder the desktop, so every startup window gets a terminal
    /// `NotAdopted` decision. With `adoptExisting = true` only windows whose
    /// live Space membership names a currently visible Space are left for the
    /// rule pass. A window on another Space has no current AX facts
    /// (ADR-0034): adopting it would mean guessing its Space or matching
    /// retained facts, so it is marked `NotAdopted` instead.
    ///
    /// Returns false when the inventory or the visible-Space set could not be
    /// read, so rules wait for a readable pass instead of adopting windows
    /// they should leave alone.
    fn ensure_rule_baseline(&mut self) -> bool {
        let Ok(windows) = self.desktop.windows(WindowFilterOptions::all(), None) else {
            return false;
        };
        let visible_spaces = if self.rule_set.adopt_existing {
            match self.current_visible_spaces() {
                Some(spaces) => spaces,
                None => return false,
            }
        } else {
            BTreeSet::new()
        };
        let mut evaluated = 0usize;
        let mut not_adopted = 0usize;
        let mut membership_unreadable = 0usize;
        let mut outside_layer_scope = 0usize;
        for window in windows {
            let window_id = window.id;
            self.rule_startup_windows.insert(window_id);
            if !self.rule_set.adopt_existing {
                self.rule_decisions
                    .insert(window_id, RuleDecision::NotAdopted);
                not_adopted += 1;
                continue;
            }
            // Rules only consider normal-layer windows; other startup windows
            // need no decision because they can never become candidates.
            if window.layer != WindowLayer::Normal
                || !crate::debug_seam::system_probe_allows_window(&window)
            {
                outside_layer_scope += 1;
                continue;
            }
            match self.desktop.spaces_of_window(window_id) {
                Ok(Some(spaces)) => {
                    if spaces.iter().any(|space| visible_spaces.contains(space)) {
                        self.rule_startup_adoptable.insert(window_id);
                        evaluated += 1;
                    } else {
                        self.rule_decisions
                            .insert(window_id, RuleDecision::NotAdopted);
                        not_adopted += 1;
                    }
                }
                // A failed read is not "no Space" (ADR-0032): record no
                // decision and let a later readable pass decide.
                Ok(None) | Err(_) => membership_unreadable += 1,
            }
        }
        self.rule_baseline_ready = true;
        self.report_rule_startup_adoption(
            evaluated,
            not_adopted,
            membership_unreadable,
            outside_layer_scope,
        );
        true
    }

    /// The Spaces a display was showing when the daemon started.
    ///
    /// `None` means no display reported a current Space, which is an
    /// unreadable visible-Space set rather than an empty desktop.
    fn current_visible_spaces(&self) -> Option<BTreeSet<SpaceId>> {
        let displays = self.desktop.displays().ok()?;
        let spaces = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<BTreeSet<_>>();
        (!spaces.is_empty()).then_some(spaces)
    }

    /// One startup diagnostic that says why existing windows were or were not
    /// adopted. A window title never enters it.
    fn report_rule_startup_adoption(
        &self,
        evaluated: usize,
        not_adopted: usize,
        membership_unreadable: usize,
        outside_layer_scope: usize,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert(
            "adoptExisting".into(),
            self.rule_set.adopt_existing.to_string(),
        );
        fields.insert("evaluated".into(), evaluated.to_string());
        fields.insert("notAdopted".into(), not_adopted.to_string());
        fields.insert(
            "membershipUnreadable".into(),
            membership_unreadable.to_string(),
        );
        fields.insert("outsideLayerScope".into(), outside_layer_scope.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "window rule startup adoption",
            fields,
            BTreeMap::new(),
        ));
    }

    /// The current facts of every window a rule could act on.
    ///
    /// This intentionally does not require on-screen or writability: a
    /// fullscreen or minimized window can still match (Q16), and its move
    /// action is recorded as deferred until the window is writable. The
    /// display filter keeps it to this Visible Space's windows. Only current
    /// facts are used; retained AX facts have no `LiveWindow` entry here
    /// (ADR-0034).
    fn rule_candidate_live_windows(&self, display: &DisplayInfo) -> Vec<spool_domain::LiveWindow> {
        let Ok(windows) = self.desktop.windows(
            WindowFilterOptions::anywhere_any_window(),
            Some(&display.id),
        ) else {
            return Vec::new();
        };
        let window_ids = windows
            .into_iter()
            .filter(|window| {
                window.layer == WindowLayer::Normal
                    && crate::debug_seam::system_probe_allows_window(window)
            })
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let visible_space = display.current_space;
        self.desktop
            .live_windows(&window_ids)
            .into_iter()
            .filter_map(|(_, live)| match live {
                Ok(Some(live)) => Some(live),
                // A failed or vanished read is not evidence for a rule
                // conclusion; no decision is recorded (ADR-0032).
                Ok(None) | Err(_) => None,
            })
            // Only this Visible Space's windows are rule candidates; a
            // minimized window stays one wherever it lives (Q16). A window on
            // another Space must not earn a Decision or enter the session
            // first-seen ledger: that semantic is settled elsewhere
            // (Q15/ADR-0017).
            .filter(|live| match self.desktop.spaces_of_window(live.id()) {
                Ok(Some(spaces)) if !spaces.is_empty() => {
                    live.is_minimized || visible_space.is_some_and(|space| spaces.contains(&space))
                }
                Ok(Some(_)) => live.is_minimized,
                Ok(None) | Err(_) => live.is_minimized || live.window.is_on_screen,
            })
            .collect()
    }

    fn evaluate_rule_for_window(
        &mut self,
        live: &spool_domain::LiveWindow,
        visible_space: Option<SpaceId>,
    ) {
        let window_id = live.id();
        if let Some(decision) = self.rule_decisions.get(window_id).cloned() {
            self.retry_deferred_rule_action(window_id, &decision, live);
            return;
        }
        if !self.startup_window_may_be_evaluated(window_id) {
            return;
        }
        let first_window = self.note_first_window_observed(live.window.pid, window_id);
        let bundle_id = match self.desktop.application_bundle_id(live.window.pid) {
            Ok(bundle_id) => FactValue::Known(bundle_id),
            Err(_) => FactValue::Unknown,
        };
        let facts = RuleFacts::for_live_window(live, bundle_id, first_window);
        match self.rule_set.evaluate(&facts) {
            RuleEvaluation::NoMatch => {
                self.rule_decisions.insert(window_id, RuleDecision::NoMatch);
            }
            // A required fact could not be read: no decision this pass; a
            // later readable pass evaluates again.
            RuleEvaluation::Unresolved => {}
            RuleEvaluation::Matched {
                index,
                name,
                action,
            } => {
                let rule = RuleRef {
                    index,
                    name,
                    action,
                };
                // Only a `space`/`slot` action writes the window or its
                // membership, so only it waits for writability. `ignore` and
                // `floating` are session class overrides: they can be decided
                // while a window is fullscreen, minimized or hidden, and
                // Spool never exits full screen or wakes the window to apply
                // them (Q16).
                if rule.action.is_move() && !live.is_layout_writable() {
                    self.remember_rule_move_origin(window_id, visible_space);
                    if live.is_full_screen {
                        self.rule_move_attempts
                            .entry(window_id)
                            .or_default()
                            .deferred_fullscreen = true;
                    }
                    self.defer_rule_action(window_id, &rule, RULE_WINDOW_NOT_WRITABLE);
                } else {
                    self.apply_rule_action(window_id, rule, visible_space);
                }
            }
        }
    }

    /// Resolve a startup window whose membership was unreadable during the
    /// baseline before letting it enter rule evaluation.
    ///
    /// A window is adoptable only if a current read proves it is on a visible
    /// Space. A readable non-visible membership becomes terminal `NotAdopted`;
    /// an unreadable one records nothing and waits, so a minimized window on a
    /// hidden Space can never slip into adoption later (ADR-0032/ADR-0034).
    fn startup_window_may_be_evaluated(&mut self, window_id: WindowId) -> bool {
        if !self.rule_set.adopt_existing
            || !self.rule_startup_windows.contains(&window_id)
            || self.rule_startup_adoptable.contains(&window_id)
        {
            return true;
        }
        let Some(visible) = self.current_visible_spaces() else {
            return false;
        };
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.iter().any(|space| visible.contains(space)) => {
                self.rule_startup_adoptable.insert(window_id);
                true
            }
            Ok(Some(_)) => {
                self.rule_decisions
                    .insert(window_id, RuleDecision::NotAdopted);
                false
            }
            Ok(None) | Err(_) => false,
        }
    }

    fn retry_deferred_rule_action(
        &mut self,
        window_id: WindowId,
        decision: &RuleDecision,
        live: &spool_domain::LiveWindow,
    ) {
        let RuleDecision::Matched {
            rule,
            application: RuleApplication::Deferred,
            ..
        } = decision
        else {
            return;
        };
        if !live.is_layout_writable() {
            return;
        }
        if rule.action.is_move() {
            // The post-classification pass owns move actions. A
            // `space` + `floating` action still owes the class override the
            // classifier reads; `apply_rule_action` did not run on the pass
            // that only recorded Deferred.
            self.apply_action_class_override(window_id, rule.action);
            self.rule_decisions.mark_pending(window_id, None);
        }
    }

    /// Record the class a move action owes the classifier, if any.
    fn apply_action_class_override(&mut self, window_id: WindowId, action: RuleAction) {
        if let Some(class) = RuleFacts::action_override(action) {
            self.engine.set_rule_class_override(window_id, class);
        }
    }

    /// Apply a matched action atomically.
    ///
    /// `floating`/`ignore` are class overrides the classifier reads before its
    /// own facts, so they land immediately. A `space`/`slot` action needs the
    /// container identity classification establishes: it is recorded as
    /// `Pending` and dispatched by [`Self::apply_pending_rule_actions`] after
    /// the pass has adopted every Visible Space (spec §动作的应用路径).
    fn apply_rule_action(
        &mut self,
        window_id: WindowId,
        rule: RuleRef,
        visible_space: Option<SpaceId>,
    ) {
        self.apply_action_class_override(window_id, rule.action);
        if rule.action.is_move() {
            // The Visible Space the rule was decided in is the origin every
            // later tick compares against: a user move during Deferred must
            // win, while a Space transition's leaving Space must not.
            self.remember_rule_move_origin(window_id, visible_space);
            self.rule_decisions.insert(
                window_id,
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending,
                    detail: None,
                },
            );
            return;
        }
        self.rule_decisions.insert(
            window_id,
            RuleDecision::Matched {
                rule: rule.clone(),
                application: RuleApplication::Applied,
                detail: None,
            },
        );
        self.report_rule_decision(window_id, &rule, RuleApplication::Applied, None);
    }

    /// Remember where a move action started, before it may be dispatched.
    ///
    /// A Deferred action can wait across many ticks. Recording the window's
    /// live Space and engine container here is what lets the eventual apply
    /// notice that the user moved the window in the meantime (ADR-0032).
    fn remember_rule_move_origin(&mut self, window_id: WindowId, visible_space: Option<SpaceId>) {
        if self
            .rule_move_attempts
            .get(&window_id)
            .is_some_and(|attempt| attempt.source_space.is_some())
        {
            return;
        }
        let container = self
            .engine
            .window_container_id(window_id)
            .map(|(_, container)| container);
        let attempt = self.rule_move_attempts.entry(window_id).or_default();
        if attempt.source_space.is_none() {
            attempt.source_space = visible_space;
        }
        if attempt.container.is_none() {
            attempt.container = container;
        }
    }

    /// Whether a deferred window's live membership already names the Space the
    /// rule wants.
    ///
    /// A minimized window becomes writable again without this rule writing
    /// anything. The app (or the WindowServer) may restore it straight into a
    /// different Space, including the rule's own target. That is the action
    /// succeeding without a dispatch, not a user move: the origin check would
    /// otherwise mark the Decision `UserOverridden` even though the window sits
    /// exactly where the rule asked it to go.
    fn deferred_live_space_is_rule_target(
        &self,
        rule: &RuleRef,
        displays: &[DisplayInfo],
        origin: SpaceId,
        live_spaces: &[SpaceId],
    ) -> bool {
        let Some(target) = rule.action.space_target() else {
            return false;
        };
        // Resolve the index on the display the rule was decided on, not on
        // wherever the window sits now: a user drag to another display must not
        // turn that display's matching ordinal into the rule's target.
        let Some(window_display) = spool_domain::owner_display(displays, origin) else {
            return false;
        };
        matches!(
            self.resolve_rule_space_target(target, window_display, displays),
            Ok((target_space, _)) if live_spaces.contains(&target_space)
        )
    }

    /// Record `Deferred` without repeating the same diagnostic every pass.
    fn defer_rule_action(&mut self, window_id: WindowId, rule: &RuleRef, detail: &str) {
        let already_deferred = matches!(
            self.rule_decisions.get(window_id),
            Some(RuleDecision::Matched {
                application: RuleApplication::Deferred,
                detail: Some(current),
                ..
            }) if current == detail
        );
        self.rule_decisions.insert(
            window_id,
            RuleDecision::Matched {
                rule: rule.clone(),
                application: RuleApplication::Deferred,
                detail: Some(detail.to_owned()),
            },
        );
        if !already_deferred {
            self.report_rule_decision(window_id, rule, RuleApplication::Deferred, Some(detail));
        }
    }

    /// Terminal failure: the window stays where it is and the reason is the
    /// decision's readable diagnostic (ADR-0032/ADR-0033). A `space` +
    /// `floating` action also rolls its class override back: an action applies
    /// as a whole, never partially.
    fn fail_rule_action(&mut self, window_id: WindowId, rule: &RuleRef, detail: &str) {
        if RuleFacts::action_override(rule.action).is_some() {
            self.engine.clear_rule_class_override(window_id);
        }
        self.rule_decisions.mark_failed(window_id, detail);
        self.rule_move_attempts.remove(&window_id);
        self.report_rule_decision(window_id, rule, RuleApplication::Failed, Some(detail));
    }

    /// The user acted first: drop the action and any class override it wrote
    /// (ADR-0032).
    fn abandon_rule_action(&mut self, window_id: WindowId, rule: &RuleRef) {
        if RuleFacts::action_override(rule.action).is_some() {
            self.engine.clear_rule_class_override(window_id);
        }
        self.rule_decisions.mark_user_overridden(window_id);
        self.rule_move_attempts.remove(&window_id);
    }

    /// Dispatch every matched move action after classification.
    ///
    /// A move never commits on the platform write alone: the live Space
    /// membership has to confirm it first (ADR-0013). Every tick that makes no
    /// progress spends one bounded attempt — including an unreadable window,
    /// a missing container identity and an unresolvable display — so a
    /// decision can never wait forever (Q9).
    fn apply_pending_rule_actions(&mut self, displays: &[DisplayInfo], apply_layout: bool) {
        let pending = self
            .rule_decisions
            .iter()
            .filter_map(|(window_id, decision)| match decision {
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending | RuleApplication::Deferred,
                    ..
                } if rule.action.is_move() => Some((*window_id, rule.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return;
        }

        let mut moved_displays: Vec<DisplayInfo> = Vec::new();
        for (window_id, rule) in pending {
            if let Some(display) = self.apply_pending_rule_move(window_id, &rule, displays)
                && !moved_displays.iter().any(|known| known.id == display.id)
            {
                moved_displays.push(display);
            }
        }
        if !apply_layout {
            return;
        }
        for display in moved_displays {
            self.apply_layout_for(&display, spool_domain::PassOrigin::Background);
        }
    }

    fn apply_pending_rule_move(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        displays: &[DisplayInfo],
    ) -> Option<DisplayInfo> {
        // A dispatched move already took the window off the visible Space and
        // the readback is the only remaining fact; re-checking writability
        // there would veto the rule for the state its own write produced.
        let in_flight = self.rule_move_in_flight(window_id);
        let live = match self.desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                // The window vanished; a decision for a window that no longer
                // exists has no action to apply (retain_open normally drops it).
                self.rule_decisions.remove(window_id);
                self.rule_move_attempts.remove(&window_id);
                return None;
            }
            Err(_) if in_flight => {
                self.spend_rule_move_attempt(window_id, rule, "window facts unreadable");
                return None;
            }
            Err(_) => {
                // Nothing was written yet, so an unreadable fact is a missing
                // fact, not a failed action (ADR-0032).
                self.defer_rule_action(window_id, rule, "window facts unreadable");
                return None;
            }
        };
        if !in_flight {
            // Fullscreen/minimized/hidden windows defer until writable (Q16);
            // Spool never exits full screen or wakes the window on its own.
            if !live.is_layout_writable() {
                // Remember a fullscreen deferral so leaving full screen can
                // re-base the origin. A later tick must not clear it just
                // because AX briefly reports the window as unwritable.
                if live.is_full_screen {
                    self.rule_move_attempts
                        .entry(window_id)
                        .or_default()
                        .deferred_fullscreen = true;
                }
                self.defer_rule_action(window_id, rule, RULE_WINDOW_NOT_WRITABLE);
                return None;
            }
            // `slot` only describes a Window Chain position; a window that
            // cannot tile fails the whole action instead of being forced in.
            if rule.action.slot().is_some() && !live.is_tiling_eligible() {
                self.fail_rule_action(
                    window_id,
                    rule,
                    "slot requires a tiling-eligible window; the action was not partially applied",
                );
                return None;
            }
        }
        // Before a container exists, the origin recorded at Defer time is the
        // only way to notice that the user moved the window while the action
        // waited (ADR-0032).
        if let Some(attempt) = self.rule_move_attempts.get(&window_id).copied()
            && let Some(origin) = attempt.source_space
            && let Ok(Some(spaces)) = self.desktop.spaces_of_window(window_id)
            && !spaces.is_empty()
            && !spaces.contains(&origin)
            && !attempt
                .target_space
                .is_some_and(|target| spaces.contains(&target))
        {
            // Leaving full screen returns the window from its dedicated
            // fullscreen Space to a user Space. That membership change is the
            // transition the rule waited for, not a user move; a user move
            // would land outside the visible Spaces and stays abandoned.
            let visible_spaces = displays
                .iter()
                .filter_map(|display| display.current_space)
                .collect::<BTreeSet<_>>();
            let fullscreen_transition = attempt.deferred_fullscreen
                && !live.is_full_screen
                && spaces.iter().any(|space| visible_spaces.contains(space));
            if fullscreen_transition {
                // Re-base the episode on the visible Space the window landed
                // in. The engine may still model the fullscreen Space for a
                // tick; the normal "engine Space does not match live
                // membership yet" defer keeps the action alive until it
                // reclassifies. The container belonged to the fullscreen
                // Space, so it is cleared with the origin.
                let landed = spaces
                    .iter()
                    .find(|space| visible_spaces.contains(space))
                    .copied();
                if let Some(attempt) = self.rule_move_attempts.get_mut(&window_id) {
                    attempt.source_space = landed;
                    attempt.container = None;
                    attempt.deferred_fullscreen = false;
                }
            } else if !self.deferred_live_space_is_rule_target(rule, displays, origin, &spaces) {
                // The window left the Space the rule was decided in without
                // reaching the rule's target: the user moved it.
                self.abandon_rule_action(window_id, rule);
                return None;
            }
        }
        let Some((source_space, container)) = self.engine.window_container_id(window_id) else {
            // No classification has given this window a container yet. That is
            // still a failed tick, so it spends the bounded retry instead of
            // leaving the decision Pending forever.
            self.spend_rule_move_attempt(window_id, rule, "window has no container identity yet");
            return None;
        };

        // One Owner Display derivation for the window serves both the index
        // target and the cross-display check; the engine Space is the fallback
        // when live membership cannot be read (Q3).
        let Some(window_display) = self.rule_window_display(displays, window_id, source_space)
        else {
            self.spend_rule_move_attempt(window_id, rule, "the window's display is unreadable");
            return None;
        };

        // A dispatched attempt keeps the target it wrote: re-resolving an
        // index after a Space reorder would compare readback to a new Space.
        let (target_space, target_display) = if in_flight {
            let Some(target_space) = self
                .rule_move_attempts
                .get(&window_id)
                .and_then(|attempt| attempt.target_space)
            else {
                self.spend_rule_move_attempt(window_id, rule, "the dispatched target is missing");
                return None;
            };
            let display = spool_domain::owner_display(displays, target_space)
                .cloned()
                .unwrap_or_else(|| window_display.clone());
            (target_space, display)
        } else {
            match rule.action.space_target() {
                Some(target) => {
                    match self.resolve_rule_space_target(target, &window_display, displays) {
                        Ok(resolved) => resolved,
                        Err(RuleTargetError::Deferred(reason)) => {
                            self.defer_rule_action(window_id, rule, &reason);
                            return None;
                        }
                        Err(RuleTargetError::Failed(reason)) => {
                            self.fail_rule_action(window_id, rule, &reason);
                            return None;
                        }
                    }
                }
                None => (source_space, window_display.clone()),
            }
        };

        // TODO(multi-display ticket 05): ticket 05 owns cross-display move
        // targets, insertion and readback. Until it lands, a rule move stays on
        // the window's own display instead of inventing a second
        // window→display rule here.
        if target_display.id != window_display.id {
            self.fail_rule_action(
                window_id,
                rule,
                "cross-display rule moves are not supported yet; see multi-display ticket 05",
            );
            return None;
        }

        // Same Space: a `slot` reorder (or a redundant `space` target) needs
        // no platform write and no membership readback.
        if target_space == source_space {
            self.rule_move_attempts.remove(&window_id);
            if let Some(slot) = rule.action.slot()
                && self
                    .engine
                    .insert_window_at_slot(target_space, window_id, slot)
                    .is_none()
            {
                self.fail_rule_action(
                    window_id,
                    rule,
                    "the window has no Window Chain slot in its Space",
                );
                return None;
            }
            self.rule_decisions.mark_applied(window_id);
            self.report_rule_decision(window_id, rule, RuleApplication::Applied, None);
            return Some(target_display);
        }

        let attempt = match self.rule_move_attempts.get(&window_id).copied() {
            Some(attempt) if attempt.source_space.is_some() => {
                // Once the platform write is dispatched, the engine source is
                // the Space the write started from and must still match. A
                // Deferred attempt only records the Visible Space it was
                // decided in; the engine may still be reclassifying after a
                // Space transition, which is not a user action.
                let source_matches =
                    !attempt.dispatched || attempt.source_space == Some(source_space);
                let layer_matches = attempt
                    .container
                    .is_none_or(|stored| same_container_kind(stored, container));
                if !source_matches || !layer_matches {
                    // The window is no longer in the Space or layer this move
                    // started from: the user moved it or switched its layer.
                    self.abandon_rule_action(window_id, rule);
                    return None;
                }
                attempt
            }
            Some(attempt) => attempt,
            None => RuleMoveAttempt {
                source_space: Some(source_space),
                container: Some(container),
                target_space: None,
                attempts: 0,
                dispatched: false,
                deferred_fullscreen: false,
            },
        };

        // Live membership is the only fact that may confirm or veto the move.
        let live_spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => spaces,
            Ok(None) | Err(_) => {
                // An unreadable readback neither confirms nor refutes the
                // dispatched write: an in-flight move spends one bounded
                // attempt; a move that was never dispatched simply defers.
                if attempt.dispatched {
                    self.spend_rule_move_attempt(
                        window_id,
                        rule,
                        "live Space membership is unreadable",
                    );
                } else {
                    self.defer_rule_action(window_id, rule, "live Space membership is unreadable");
                }
                return None;
            }
        };
        if live_spaces.contains(&target_space) && !live_spaces.contains(&source_space) {
            self.commit_rule_move(
                window_id,
                rule,
                RuleMoveCommit {
                    source_space,
                    target_space,
                    container,
                    source_display: &window_display,
                    target_display: &target_display,
                },
            );
            return Some(target_display);
        }
        if live_spaces.is_empty() {
            if attempt.dispatched {
                self.spend_rule_move_attempt(window_id, rule, "live Space membership is empty");
            } else {
                self.defer_rule_action(window_id, rule, "live Space membership is empty");
            }
            return None;
        }
        let origin = attempt.source_space.unwrap_or(source_space);
        if !live_spaces.contains(&origin) {
            // Neither the target nor the Space the rule was decided in: the
            // user moved the window while the rule was waiting, deferred or
            // dispatched.
            self.abandon_rule_action(window_id, rule);
            return None;
        }
        if !live_spaces.contains(&source_space) {
            // The engine still models the old Space after a transition. Let
            // the next pass reclassify it instead of overriding the user.
            self.defer_rule_action(
                window_id,
                rule,
                "engine Space does not match live membership yet",
            );
            return None;
        }

        if !attempt.dispatched {
            match self
                .desktop
                .move_windows_to_space(&[window_id], target_space)
            {
                WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {
                    self.rule_move_attempts.insert(
                        window_id,
                        RuleMoveAttempt {
                            source_space: Some(source_space),
                            container: Some(container),
                            target_space: Some(target_space),
                            dispatched: true,
                            attempts: 1,
                            deferred_fullscreen: false,
                        },
                    );
                    self.rule_decisions.mark_pending(
                        window_id,
                        Some("waiting for Space membership readback".into()),
                    );
                    self.scheduler
                        .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                }
                WindowSpaceMoveOutcome::Unsupported => self.fail_rule_action(
                    window_id,
                    rule,
                    "the platform cannot move windows between Spaces",
                ),
                WindowSpaceMoveOutcome::Failed => {
                    self.fail_rule_action(window_id, rule, "the platform refused the Space move")
                }
            }
            return None;
        }

        self.spend_rule_move_attempt(window_id, rule, "Space move was not confirmed");
        None
    }

    /// Spend one bounded attempt. The write is never re-sent; after
    /// [`RULE_MOVE_MAX_ATTEMPTS`] the action is terminally `Failed` with the
    /// window left where the platform kept it (Q9).
    fn spend_rule_move_attempt(&mut self, window_id: WindowId, rule: &RuleRef, reason: &str) {
        let attempts = {
            let attempt = self.rule_move_attempts.entry(window_id).or_default();
            attempt.attempts = attempt.attempts.saturating_add(1);
            attempt.attempts
        };
        if attempts >= RULE_MOVE_MAX_ATTEMPTS {
            self.fail_rule_action(
                window_id,
                rule,
                &format!("{reason}; gave up after {RULE_MOVE_MAX_ATTEMPTS} reconcile ticks"),
            );
            return;
        }
        self.rule_decisions
            .mark_pending(window_id, Some(reason.to_owned()));
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
    }

    /// Commit engine membership only after the live read confirms the move
    /// (ADR-0013), then apply the slot and rebuild stand-ins (ADR-0024).
    fn commit_rule_move(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        commit: RuleMoveCommit<'_>,
    ) {
        if let Err(rejection) = self.commit_confirmed_container_move(
            commit.source_space,
            commit.target_space,
            commit.container,
            commit.target_display,
        ) {
            self.fail_rule_action(
                window_id,
                rule,
                &format!(
                    "confirmed platform membership did not match the engine container: {rejection:?}"
                ),
            );
            return;
        }
        if let Some(slot) = rule.action.slot()
            && self
                .engine
                .insert_window_at_slot(commit.target_space, window_id, slot)
                .is_none()
        {
            self.fail_rule_action(
                window_id,
                rule,
                "the window has no Window Chain slot in the target Space",
            );
            return;
        }
        self.rule_move_attempts.remove(&window_id);
        // A Snapshot Proxy belongs to the source Space; the stand-in reconcile
        // rebuilds it in the target Visible Space (ADR-0024).
        self.standins.dismiss(window_id);
        self.rule_decisions.mark_applied(window_id);
        self.report_rule_decision(window_id, rule, RuleApplication::Applied, None);
        if matches!(
            rule.action,
            RuleAction::Space { follow: true, .. } | RuleAction::SpaceAtSlot { follow: true, .. }
        ) && !self.follow_rule_move(
            window_id,
            commit.source_space,
            commit.source_display,
            commit.target_space,
            commit.target_display,
        ) {
            // The Space move itself is confirmed and committed; only the
            // follow failed, so the decision stays Applied with its own
            // switch/verification diagnostic.
        }
    }

    /// The engine half of a confirmed move: create the target Space only now
    /// and move the container. Shared by the command move path and rule moves
    /// so both apply exactly the same ADR-0013 commit.
    fn commit_confirmed_container_move(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container: ContainerId,
        target_display: &DisplayInfo,
    ) -> Result<(), spool_domain::ContainerSpaceMoveRejection> {
        self.engine.ensure_space(target_space);
        match self.engine.move_container_to_space(
            source_space,
            target_space,
            container,
            target_display.visible_frame,
            false,
        ) {
            spool_domain::ContainerSpaceMoveOutcome::Moved => Ok(()),
            spool_domain::ContainerSpaceMoveOutcome::Rejected(rejection) => Err(rejection),
        }
    }

    /// `follow = true`: after the move is confirmed, switch the display to the
    /// target Space through the system transition (ADR-0033) and, on failure,
    /// restore the source Space exactly like the container-move command.
    fn follow_rule_move(
        &mut self,
        window_id: WindowId,
        source_space: SpaceId,
        source_display: &DisplayInfo,
        target_space: SpaceId,
        target_display: &DisplayInfo,
    ) -> bool {
        if self
            .switch_display_to_space(target_space, target_display)
            .is_err()
        {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            return false;
        }
        self.apply_layout_for(target_display, spool_domain::PassOrigin::Background);
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        if !self.verify_window_in_confirmed_space(
            window_id,
            target_space,
            "followed rule move refused",
        ) {
            self.restore_follow_source(source_space, source_display);
            return false;
        }
        true
    }

    /// Switch a display to `target_space` and adopt the new Space. The single
    /// implementation behind Space commands, container follow and rule follow.
    ///
    /// On `Superseded` the gesture was posted — its steps chained from the
    /// previous in-flight target, or from the live current when there was
    /// none — but the readback was cut short by a newer request: record this
    /// switch's target as the new in-flight origin for the superseding
    /// switch, and touch no state (the transition is unconfirmed; the final
    /// switch of the chain applies engine state, layout and activation for
    /// its own target).
    fn switch_display_to_space(
        &mut self,
        target_space: SpaceId,
        display: &DisplayInfo,
    ) -> Result<(), SpaceSwitchOutcome> {
        let origin = self.in_flight_switch_target.take();
        match self.desktop.switch_space(
            target_space,
            &display.id,
            self.space_switch_animation,
            self.space_stretch_duration_ms,
            origin,
        ) {
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {
                self.engine.ensure_space(target_space);
                self.engine.switch_space(target_space);
                self.focus_display_id = Some(display.id.clone());
                let inventory = self.inventory_after_space_activation(target_space, display);
                if !self.adopt_space_if_needed(target_space, display, &inventory) {
                    self.defer_reconcile_retry();
                }
                Ok(())
            }
            SpaceSwitchOutcome::Superseded => {
                self.in_flight_switch_target = Some(target_space);
                Err(SpaceSwitchOutcome::Superseded)
            }
            outcome @ (SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed) => {
                self.report_space_switch_failure(target_space, &display.id, outcome);
                Err(outcome)
            }
        }
    }

    /// The display that owns the window, in the order spec Q3 names: the
    /// window's live Spaces (the multi-display Owner Display seam), then the
    /// engine Space it is classified into, then the focus display.
    fn rule_window_display(
        &self,
        displays: &[DisplayInfo],
        window_id: WindowId,
        engine_space: SpaceId,
    ) -> Option<DisplayInfo> {
        let live_spaces = self
            .desktop
            .spaces_of_window(window_id)
            .ok()
            .flatten()
            .filter(|spaces| !spaces.is_empty());
        self.rule_owner_display(displays, live_spaces.as_deref(), Some(engine_space))
    }

    /// The display that owns a window, in spec Q3 order: its live Spaces (the
    /// multi-display Owner Display seam), the engine Space it is classified
    /// into, then the focus display. One chain for rule moves, explain and
    /// undo.
    fn rule_owner_display(
        &self,
        displays: &[DisplayInfo],
        live_spaces: Option<&[SpaceId]>,
        engine_space: Option<SpaceId>,
    ) -> Option<DisplayInfo> {
        live_spaces
            .and_then(|spaces| spool_domain::owner_display_for_any(displays, spaces).cloned())
            .or_else(|| {
                engine_space
                    .and_then(|space| spool_domain::owner_display(displays, space))
                    .cloned()
            })
            .or_else(|| self.focus_display(displays))
    }

    /// Resolve a rule's `space` target (Q3).
    ///
    /// `id` exists when a readable display inventory lists it; an inventory
    /// that could not be read is `Deferred`, never "does not exist"
    /// (ADR-0032). `index` is the window's Owner Display's own ordinal.
    fn resolve_rule_space_target(
        &self,
        target: spool_domain::RuleSpaceTarget,
        window_display: &DisplayInfo,
        displays: &[DisplayInfo],
    ) -> Result<(SpaceId, DisplayInfo), RuleTargetError> {
        match target {
            spool_domain::RuleSpaceTarget::Id(space) => {
                // Mirrors `resolve_space_target`'s Id branch; it cannot reuse
                // it verbatim because only the rule path must tell an
                // unreadable inventory (Deferred) from a readable absence
                // (Failed).
                if let Some(display) = spool_domain::owner_display(displays, space) {
                    return Ok((space, display.clone()));
                }
                if displays.is_empty() || displays.iter().any(|display| display.spaces.is_none()) {
                    return Err(RuleTargetError::Deferred(format!(
                        "the Space inventory that could name #{} is unreadable",
                        space.0
                    )));
                }
                Err(RuleTargetError::Failed(format!(
                    "Space #{} does not exist in the display inventory",
                    space.0
                )))
            }
            spool_domain::RuleSpaceTarget::Index(index) => {
                let Some(spaces) = window_display.spaces.as_ref() else {
                    return Err(RuleTargetError::Deferred(format!(
                        "display {} has no readable Space inventory",
                        window_display.id.0
                    )));
                };
                let Some(space) = spool_domain::space_at_index(window_display, index) else {
                    return Err(RuleTargetError::Failed(format!(
                        "Space index out of range: display {} lists {} Spaces",
                        window_display.id.0,
                        spaces.len()
                    )));
                };
                Ok((space, window_display.clone()))
            }
        }
    }

    /// Whether a dispatched rule move is waiting for membership readback. The
    /// membership reconciler must leave such a window in its source Space
    /// until the rule commits or its bounded retry fails.
    fn rule_move_in_flight(&self, window_id: WindowId) -> bool {
        self.rule_move_attempts
            .get(&window_id)
            .is_some_and(|attempt| attempt.dispatched)
    }

    fn note_first_window_observed(&mut self, pid: ProcessId, window_id: WindowId) -> bool {
        let first = *self.first_window_by_pid.entry(pid).or_insert(window_id);
        first == window_id
    }

    /// The user toggled a window a rule had marked `ignore`.
    ///
    /// Only a system-focused window can be toggled, and only while the rule's
    /// session override is still in place. The override is cleared and the
    /// window is adopted as user-floating; the decision becomes terminal so
    /// the rule is never replayed.
    fn toggle_rule_ignored_window(&mut self) -> Option<WindowClass> {
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return None;
        }
        let focused = self.desktop.focused_window().ok().flatten()?;
        let window_id = focused.id();
        let ignored_by_rule = matches!(
            self.rule_decisions.get(window_id),
            Some(RuleDecision::Matched { rule, .. }) if rule.action == RuleAction::Ignore
        );
        if !ignored_by_rule
            || self.engine.rule_class_override(window_id) != Some(WindowClass::Ignored)
        {
            return None;
        }
        let layer = self.engine.adopt_rule_ignored_window(window_id)?;
        self.rule_decisions.mark_user_overridden(window_id);
        Some(layer)
    }

    fn report_rule_decision(
        &self,
        window_id: WindowId,
        rule: &RuleRef,
        application: RuleApplication,
        detail: Option<&str>,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("rule".into(), rule.index.to_string());
        if let Some(name) = &rule.name {
            fields.insert("name".into(), name.clone());
        }
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("action".into(), rule.action.as_str().into());
        fields.insert("result".into(), application.as_str().into());
        if let Some(detail) = detail {
            fields.insert("reason".into(), detail.to_owned());
        }
        // Window titles are private facts: they never enter a diagnostic body.
        self.diagnostics.report(DiagnosticEvent::new(
            match application {
                RuleApplication::Failed => spool_domain::DiagnosticLevel::Error,
                _ => spool_domain::DiagnosticLevel::Notice,
            },
            "window rule decision",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Explain one window's rule facts, matched rule and application state.
    ///
    /// Unlike `dump`, this deliberately reads the window's current facts: the
    /// command exists to answer "why did (or didn't) a rule move this window".
    /// A read failure is reported as `exists = None`/missing facts, never as a
    /// clean "window does not exist" (ADR-0032).
    pub(crate) fn explain_rule_window(&self, window_id: WindowId) -> spool_ipc::RuleExplainReport {
        let mut notes = Vec::new();
        let (live, read_failed) = match self.desktop.live_window(window_id) {
            Ok(live) => (live, false),
            Err(error) => {
                notes.push(format!("window facts are unreadable: {error}"));
                (None, true)
            }
        };
        let managed = self.engine.window_container_id(window_id).is_some();
        let known_to_engine = managed
            || self.rule_decisions.contains(window_id)
            || self.engine.rule_class_override(window_id).is_some();
        let exists = match &live {
            Some(_) => Some(true),
            // An unreadable facts read leaves existence unknown; a readable
            // absence is "does not exist".
            None if read_failed => None,
            None => Some(false),
        };
        if exists == Some(false) {
            notes.push("no window with this id is in the current inventory".into());
        }
        if live.is_none() && exists == Some(false) && known_to_engine {
            notes.push("the platform no longer lists this window; its rule state is stale".into());
        }

        let facts = match &live {
            Some(live) => {
                let bundle_id = match self.desktop.application_bundle_id(live.window.pid) {
                    Ok(bundle_id) => FactValue::Known(bundle_id),
                    Err(_) => FactValue::Unknown,
                };
                let first_window = self
                    .first_window_by_pid
                    .get(&live.window.pid)
                    .map(|first| *first == window_id);
                let mut facts =
                    RuleFacts::for_live_window(live, bundle_id, first_window.unwrap_or(true));
                if first_window.is_none() {
                    // Explain never records the first-window observation; an
                    // unobserved pid is "unknown", not a guess.
                    facts.first_window_of_app = FactValue::Unknown;
                }
                Some(rule_facts_report(&facts))
            }
            None => None,
        };

        let raw_decision = self.rule_decisions.get(window_id);
        let decision = raw_decision.map(|decision| match decision {
            RuleDecision::NoMatch => spool_ipc::RuleDecisionReport {
                rule: None,
                application: None,
                detail: None,
            },
            RuleDecision::NotAdopted => spool_ipc::RuleDecisionReport {
                rule: None,
                application: Some("notAdopted".into()),
                detail: None,
            },
            RuleDecision::Undone => spool_ipc::RuleDecisionReport {
                rule: None,
                application: Some("undone".into()),
                detail: None,
            },
            RuleDecision::Matched {
                rule,
                application,
                detail,
            } => spool_ipc::RuleDecisionReport {
                rule: Some(spool_ipc::DumpRule {
                    index: rule.index,
                    name: rule.name.clone(),
                    action: rule.action.as_str().to_owned(),
                }),
                application: Some(application.as_str().to_owned()),
                detail: detail.clone(),
            },
        });

        let undone = matches!(raw_decision, Some(RuleDecision::Undone));
        if !self.rule_set.enabled {
            notes.push("window rules are disabled (windowRules.enabled = false)".into());
        }
        if undone {
            notes.push(
                "returned by spool rules undo; rules will not evaluate it again this session"
                    .into(),
            );
        }
        if raw_decision.is_none() && self.rule_set.enabled && exists != Some(false) {
            notes.push("no rule decision recorded yet".into());
        }
        if matches!(raw_decision, Some(RuleDecision::NotAdopted)) {
            if self.rule_set.adopt_existing {
                notes.push(
                    "the window existed when the daemon started but was outside the visible Space; ADR-0034 gives it no current AX facts, so it was not adopted (its Space was not guessed)"
                        .into(),
                );
            } else {
                notes.push(
                    "the window existed when the daemon started; adoptExisting=false, so rules did not evaluate it"
                        .into(),
                );
            }
        }
        let source = self.rule_source_label(window_id);
        if source.as_deref() == Some("startup")
            && matches!(
                raw_decision,
                Some(RuleDecision::Matched {
                    application: RuleApplication::Pending
                        | RuleApplication::Applied
                        | RuleApplication::Deferred,
                    ..
                })
            )
        {
            notes.push(
                "adopted at startup: the window existed when the daemon started and adoptExisting=true"
                    .into(),
            );
        }
        if !managed && !undone && exists != Some(false) {
            notes.push("Spool is not managing this window".into());
        }

        spool_ipc::RuleExplainReport {
            window_id: window_id.0,
            exists,
            managed,
            rules_enabled: self.rule_set.enabled,
            undone,
            source,
            facts,
            decision,
            notes,
        }
    }

    /// Move one window back to its display's visible Space and clear its rule
    /// state (`spool rules undo`).
    ///
    /// This deliberately depends on live facts only: after a daemon restart the
    /// session Decision is gone, but the window and its Space membership are
    /// still readable. The platform move goes through the same readback rule as
    /// every other Space move (ADR-0013) and the engine commit reuses
    /// [`Self::commit_confirmed_container_move`].
    pub(crate) fn undo_rule_window(&mut self, window_id: WindowId) -> spool_ipc::RuleUndoReport {
        let mut report = spool_ipc::RuleUndoReport {
            window_id: window_id.0,
            outcome: "failed".into(),
            target_space: None,
            from_space: None,
            cleared_decision: false,
            cleared_class_override: false,
            detail: None,
        };
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!("display inventory is unreadable: {error}"));
                self.report_rule_undo(&report);
                return report;
            }
        };
        match self.desktop.live_window(window_id) {
            Ok(Some(_)) => {}
            Ok(None) => {
                report.outcome = "notFound".into();
                report.detail = Some("no window with this id is in the current inventory".into());
                self.report_rule_undo(&report);
                return report;
            }
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!("window facts are unreadable: {error}"));
                self.report_rule_undo(&report);
                return report;
            }
        };
        let spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => spaces,
            Ok(None) => {
                report.outcome = "unreadable".into();
                report.detail = Some("the window's Space membership is unreadable".into());
                self.report_rule_undo(&report);
                return report;
            }
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!(
                    "the window's Space membership is unreadable: {error}"
                ));
                self.report_rule_undo(&report);
                return report;
            }
        };

        // The visible Space the rule should return the window to: the Owner
        // Display of the window's live Spaces, then the engine's Space owner,
        // then the focus display.
        let window_display = self.rule_owner_display(
            &displays,
            Some(&spaces),
            self.engine.window_space(window_id),
        );
        let Some(target_display) = window_display else {
            report.outcome = "unreadable".into();
            report.detail = Some("the window's display could not be resolved".into());
            self.report_rule_undo(&report);
            return report;
        };
        let Some(target_space) = target_display.current_space else {
            report.outcome = "unreadable".into();
            report.detail = Some(format!(
                "display {} reports no visible Space",
                target_display.id.0
            ));
            self.report_rule_undo(&report);
            return report;
        };
        report.target_space = Some(target_space.0);
        // "Was" is a Space the window is leaving, never the target a
        // transition already added.
        let source_space = spaces.iter().copied().find(|space| *space != target_space);
        report.from_space = source_space
            .or_else(|| spaces.first().copied())
            .map(|space| space.0);

        let already_visible =
            !spaces.is_empty() && spaces.iter().all(|space| *space == target_space);
        if already_visible {
            report.outcome = "alreadyVisible".into();
            // A visible window with no rule state needs no undo at all: do not
            // silently remove it from future rule evaluation.
            let has_rule_state = self
                .rule_decisions
                .get(window_id)
                .is_some_and(|decision| !matches!(decision, RuleDecision::Undone))
                || self.engine.rule_class_override(window_id).is_some();
            if has_rule_state {
                self.clear_rule_state(window_id, &mut report);
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                if self.desktop_io_enabled {
                    self.sync_visible_spaces(true);
                }
            }
            self.report_rule_undo(&report);
            return report;
        }

        let engine_source = self.engine.window_container_id(window_id);
        let readback =
            self.dispatch_space_move_and_readback(&[window_id], source_space, target_space);
        match readback.dispatch {
            WindowSpaceMoveOutcome::Unsupported => {
                report.outcome = "unsupported".into();
                report.detail = Some("the platform cannot move windows between Spaces".into());
                self.report_rule_undo(&report);
                return report;
            }
            WindowSpaceMoveOutcome::Failed => {
                report.outcome = "failed".into();
                report.detail = Some("the platform refused the Space move".into());
                self.report_rule_undo(&report);
                return report;
            }
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {}
        }
        if !readback.confirmed {
            report.outcome = "failed".into();
            report.detail = Some(format!(
                "the platform did not confirm the window in Space #{} before the settle timeout",
                target_space.0
            ));
            // The write may still land; a later reconcile must own the result
            // instead of leaving the engine on a stale membership.
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            self.report_rule_undo(&report);
            return report;
        }

        let commit_failed = if let Some((engine_source_space, container)) = engine_source {
            if let Err(rejection) = self.commit_confirmed_container_move(
                engine_source_space,
                target_space,
                container,
                &target_display,
            ) {
                // The user-visible move succeeded; the engine commit did not.
                // Report partial success with the reason instead of a clean
                // "moved" (failure is visible, never silent).
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                self.report_error(
                    "window rule undo commit failed",
                    format!(
                        "confirmed platform membership did not match the engine container: {rejection:?}"
                    ),
                );
                report.detail = Some(
                    "the window moved back, but the engine membership will be corrected by the next reconcile"
                        .into(),
                );
                true
            } else {
                false
            }
        } else {
            false
        };

        report.outcome = if commit_failed { "partial" } else { "moved" }.into();
        self.clear_rule_state(window_id, &mut report);
        self.standins.dismiss(window_id);
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
        if self.desktop_io_enabled {
            self.sync_visible_spaces(true);
        }
        self.report_rule_undo(&report);
        report
    }

    /// Replace the session Decision with a terminal `Undone` marker and clear
    /// the class override an undo owns.
    ///
    /// `Undone` is what keeps a still-matching rule from moving the window
    /// straight back (ADR-0032); it lives in the Decision ledger so `explain`
    /// and `status --windows` read the same state.
    fn clear_rule_state(&mut self, window_id: WindowId, report: &mut spool_ipc::RuleUndoReport) {
        let previous = self.rule_decisions.get(window_id);
        report.cleared_decision =
            previous.is_some_and(|decision| !matches!(decision, RuleDecision::Undone));
        report.cleared_class_override = self.engine.clear_rule_class_override(window_id).is_some();
        self.rule_move_attempts.remove(&window_id);
        self.rule_decisions.insert(window_id, RuleDecision::Undone);
    }

    fn report_rule_undo(&self, report: &spool_ipc::RuleUndoReport) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), report.window_id.to_string());
        fields.insert("outcome".into(), report.outcome.clone());
        if let Some(target) = report.target_space {
            fields.insert("targetSpace".into(), target.to_string());
        }
        if let Some(from) = report.from_space {
            fields.insert("fromSpace".into(), from.to_string());
        }
        if report.cleared_decision {
            fields.insert("clearedDecision".into(), "true".into());
        }
        if report.cleared_class_override {
            fields.insert("clearedClassOverride".into(), "true".into());
        }
        if let Some(detail) = &report.detail {
            fields.insert("reason".into(), detail.clone());
        }
        let level = match report.outcome.as_str() {
            "moved" | "alreadyVisible" => spool_domain::DiagnosticLevel::Notice,
            _ => spool_domain::DiagnosticLevel::Error,
        };
        // Window titles are private facts: they never enter a diagnostic body.
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            "window rule undo",
            fields,
            BTreeMap::new(),
        ));
    }

    fn apply_current_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for_directed(&display, spool_domain::PassOrigin::Command);
    }

    /// The swap entry's layout pass (ADR-0044): the keyboard/container swap
    /// is the tracer entry whose yielding windows fly through the AppKit-
    /// native park path. A distinct origin keeps every other command entry
    /// on the legacy timeline during the expansion period.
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
    /// already animating keep holding their timelines.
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
        // Ticket 08: windows this gesture parked offscreen land in two legs —
        // resize at the offscreen anchor, then one placement — so the landing
        // neither animates nor shows an old-size intermediate frame. A window
        // taken over from a running transition (ticket 07) is parked by that
        // transition and still needs the same two-leg landing and the
        // write-through that keeps it from beginning a second animation.
        let parked = self
            .split_handle_drag_standins
            .iter()
            .filter(|(_, cover)| cover.parked_from.is_some() || cover.takeover_origin.is_some())
            .map(|(window_id, _)| *window_id)
            .collect();
        self.apply_interactive_layout_for(
            &display,
            // The gesture's MouseUp landing is a user-driven command commit
            // (Slot Drag swap, ticket 04): its other changed windows animate
            // their slide into the new slot. Split-handle cascade windows are
            // handed over as `write_through` — the follow presentation owns
            // them (ADR-0040, decision 5), so they never begin a second
            // animation on top of their covers.
            spool_domain::PassOrigin::Command,
            &parked,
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
        let (begins, follow_owned) = self.split_follow_owned_begins(begins);
        if !follow_owned.is_empty() {
            self.report_transition_diagnostic(
                "layout transitions suppressed for the split handle drag follow clock",
                follow_owned,
            );
        }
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
    /// pass handed to a transition timeline instead of writing — with the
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
    /// the command entries, Manual Reconcile and display reflow animate their
    /// changed windows through stand-ins under the `TimelineAnim` strategy
    /// (tickets 02/04/05); every other origin (startup, event-driven
    /// reconcile, rule moves, space-switch tails) keeps the instant
    /// semantics, but still holds or re-targets a window whose timeline is
    /// already running — a running animation never fights a reconcile write.
    fn apply_layout_for_directed(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
    ) {
        if !self.engine.effective_tiling_enabled() || !self.desktop_io_enabled {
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
        let (begins, follow_owned) = self.split_follow_owned_begins(begins);
        if !follow_owned.is_empty() {
            self.report_transition_diagnostic(
                "layout transitions suppressed for the split handle drag follow clock",
                follow_owned,
            );
        }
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

    /// Ticket 07 review (S1): a layout pass that runs *while the pointer drag
    /// is still active* must not begin a second presentation clock on a window
    /// the gesture owns.
    ///
    /// `take_over_for_follow` only runs at MouseDown, so a command issued
    /// mid-drag (hotkey, RPC) reaches [`LayoutPresentation::decide`] with no
    /// timeline to hold and may answer `Begin` — the pass read the window's
    /// live frame, which a refused park write can leave on screen. Handing that
    /// timeline to the strategy would make the follow cover and the tween
    /// present the same stand-in every tick, and the timeline would outlive
    /// MouseUp. The follow clock stays off the strategy interface (ADR-0042
    /// decision 5), so the daemon drops the begin here instead: the pass has
    /// already covered and parked the window, the follow cover remains the only
    /// clock, and the MouseUp landing writes the newest tree target. Never
    /// silent.
    ///
    /// The MouseUp landing is deliberately outside this gate: `MouseUp` ends
    /// the drag before it lands, so a commit may still begin a timeline over a
    /// reused cover (ticket 04 semantics) — the gesture is over and the
    /// transition layer legitimately owns the window again.
    fn split_follow_owned_begins(
        &self,
        begins: Vec<spool_domain::TransitionBegin>,
    ) -> (Vec<spool_domain::TransitionBegin>, Vec<WindowId>) {
        if !self.split_handle_drag.is_active() {
            return (begins, Vec::new());
        }
        let mut kept = Vec::with_capacity(begins.len());
        let mut suppressed = Vec::new();
        for begin in begins {
            if self
                .split_handle_drag_standins
                .contains_key(&begin.window_id)
            {
                suppressed.push(begin.window_id);
            } else {
                kept.push(begin);
            }
        }
        (kept, suppressed)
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

    fn next_layout_echo_generation(&mut self) -> u64 {
        self.layout_echo_generation = self.layout_echo_generation.wrapping_add(1);
        self.layout_echo_generation
    }

    fn arm_layout_echoes(&mut self, report: &LayoutPassReport) {
        let now = Instant::now();
        for result in report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
        {
            let generation = self.next_layout_echo_generation();
            // An animation-intent write (ticket 02, ADR-0044 §4) arms the
            // tween exemption instead of the landing burst: the application
            // tweens the frame over the measured bound, so expected facts are
            // absorbed without frame judgment until the window expires.
            let echo = if result.transition.kind == spool_domain::TransitionKind::Animated {
                LayoutGeometryEcho::for_tween_transition(
                    now,
                    result.window_id,
                    generation,
                    result.transition,
                )
            } else {
                LayoutGeometryEcho::for_transition(
                    now,
                    result.window_id,
                    generation,
                    result.transition,
                )
            };
            if let Some(echo) = echo {
                self.layout_geometry_echoes.insert(result.window_id, echo);
            }
        }
    }

    /// Whether the Space is in transient Maximize. A maximizing Space presents
    /// no Tiled controls: its Split Handles, Slot Drag Handle and focus band
    /// all describe container geometry the maximized window covers (ADR-0023,
    /// ADR-0029). The state is per Known Space, so other Spaces and displays
    /// keep their own presentation.
    fn space_is_maximizing(&self, space: spool_domain::SpaceId) -> bool {
        self.engine.maximize_for_space(space).is_some()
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

    fn check_and_update_focus(&mut self, visible_space_ids: &BTreeSet<spool_domain::SpaceId>) {
        if !self.desktop_io_enabled {
            return;
        }
        let focused = match self.desktop.focused_window() {
            Ok(Some(focused)) => {
                self.focus_fact_read_succeeded();
                focused
            }
            // No application owns system focus (for example the desktop is
            // focused). That is a complete answer, not a failure to retry.
            Ok(None) => {
                self.focus_fact_read_succeeded();
                self.present_backdrop();
                return;
            }
            Err(error) => {
                self.retry_unreadable_focus(error);
                self.present_backdrop();
                return;
            }
        };
        if self.engine.is_maximizing()
            && self
                .engine
                .maximize_target()
                .is_some_and(|target| target != focused.id())
        {
            // A sheet, dialog, or newly appeared auxiliary window may briefly
            // own system focus while Maximize is active. The target remains the
            // Focus Owner, and its parked neighbours stay parked.
            self.present_backdrop();
            return;
        }
        if let Some((suppressed_window, suppressed_pointer)) = self.suppressed_system_focus {
            let pointer_unchanged = self
                .desktop
                .pointer_location()
                .is_ok_and(|pointer| pointer == suppressed_pointer);
            if suppressed_window == focused.id() && pointer_unchanged {
                if let Ok(displays) = self.desktop.displays()
                    && let Some(space) = self
                        .focus_display_id
                        .as_ref()
                        .and_then(|id| displays.iter().find(|display| &display.id == id))
                        // A pointer-only focus onto a display showing a native
                        // fullscreen Space (spec §6.4) must not point the
                        // engine at a Space Spool does not take over; an
                        // unmanaged current Space leaves it where it was.
                        .and_then(spool_domain::owned_current_space)
                {
                    self.engine.ensure_space(space);
                    self.engine.switch_space(space);
                }
                self.present_backdrop();
                return;
            }
        }
        self.suppressed_system_focus = None;
        let floating_focused = self
            .engine
            .current_space_view()
            .is_some_and(|view| view.floating_layer().contains(focused.id()));
        if floating_focused {
            self.engine.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_backdrop();
            return;
        }
        if self.engine.focus_owner() == FocusOwner::Tiling(focused.id()) {
            self.present_backdrop();
            return;
        }
        // KnownSpaces answers which Known Space owns the focused window, so no
        // per-Space Tree scan has to guess it.
        let Some(space) = self.engine.window_space(focused.id()) else {
            self.present_backdrop();
            return;
        };
        if !self
            .engine
            .current_space_view()
            .is_some_and(|view| view.window_chain().contains(focused.id()))
            && !self
                .engine
                .view(space)
                .is_some_and(|view| view.window_chain().contains(focused.id()))
        {
            self.present_backdrop();
            return;
        }
        // AX focus may briefly land on a window in a Space no display shows.
        // Adopting it would point the current tree, focus backdrop, and split
        // handles at something the user cannot see, so leave every piece of
        // focus state on the visible Space.
        if !visible_space_ids.contains(&space) {
            self.report_invisible_ax_focus(space);
            self.present_backdrop();
            return;
        }
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_display_id = Some(display.id.clone());
        }
        if self.engine.current_space() != Some(space) {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.report_focus_adopted("reconcile", focused.id());
        self.engine.set_focused_window(Some(focused.id()));
        self.present_backdrop();
    }

    /// A readable focus fact ends the retry episode and re-arms its diagnostic.
    fn focus_fact_read_succeeded(&mut self) {
        self.focus_read_retries = 0;
        self.last_reported_focus_failure = None;
    }

    /// The system focused window could not be read.
    ///
    /// Keep the previous Focus Owner: an unreadable fact is not evidence that
    /// focus moved, and guessing would point the backdrop and Maximize at a
    /// window the user did not choose. Do not freeze either: report the
    /// failure once per episode (otherwise a stuck AX read is invisible in the
    /// diagnostics) and schedule a bounded number of retries. Each retry waits
    /// for a fresh snapshot generation through the engine loop's existing gate,
    /// so this is not a timer and cannot spin on a dead read.
    fn retry_unreadable_focus(&mut self, error: spool_domain::ReadError) {
        let reason = error.to_string();
        if self.last_reported_focus_failure.as_deref() != Some(reason.as_str()) {
            self.last_reported_focus_failure = Some(reason.clone());
            self.report_error(FOCUS_UNREADABLE_MESSAGE, reason);
        }
        if self.focus_read_retries >= FOCUS_READ_RETRY_LIMIT {
            return;
        }
        self.focus_read_retries += 1;
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::FocusUnreadable);
    }

    fn try_activate_focused_container(
        &self,
        space: spool_domain::SpaceId,
        failure_message: &str,
    ) -> Result<bool, ()> {
        let Some(window_id) = self
            .focused_container_id()
            .and_then(|container_id| self.active_window_in_container(space, container_id))
        else {
            return Ok(false);
        };
        if !self.verify_window_in_confirmed_space(window_id, space, failure_message) {
            return Ok(false);
        }
        self.writer.activate(window_id).map_err(|error| {
            self.report_window_error(failure_message, window_id, error.to_string());
        })?;
        Ok(true)
    }

    fn activate_window(&self, window_id: WindowId) -> bool {
        match self.writer.activate(window_id) {
            Ok(()) => true,
            Err(error) => {
                self.report_window_error("focus activation refused", window_id, error.to_string());
                false
            }
        }
    }

    fn activate_restored_windows(&self, reconciled: Vec<spool_domain::LiveWindowReconcileOutcome>) {
        for outcome in reconciled {
            if outcome.restored_slot.is_some() {
                self.activate_window(outcome.window_id);
            }
        }
    }

    fn raise_floating_windows(&self) {
        let order = self
            .engine
            .current_space_view()
            .map(|view| view.floating_layer().raise_sequence().to_vec())
            .unwrap_or_default();
        for window_id in order {
            if let Err(error) = self.writer.raise(window_id) {
                self.report_window_error(
                    "floating window raise refused",
                    window_id,
                    error.to_string(),
                );
            }
        }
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

fn valid_frame(frame: Rect) -> bool {
    frame.origin.x.is_finite()
        && frame.origin.y.is_finite()
        && frame.size.width.is_finite()
        && frame.size.height.is_finite()
        && frame.size.width >= 0.0
        && frame.size.height >= 0.0
}

fn display_owning_frame(displays: &[DisplayInfo], frame: Rect) -> Option<DisplayInfo> {
    displays
        .iter()
        .filter_map(|display| {
            let width = (frame.origin.x + frame.size.width)
                .min(display.frame.origin.x + display.frame.size.width)
                - frame.origin.x.max(display.frame.origin.x);
            let height = (frame.origin.y + frame.size.height)
                .min(display.frame.origin.y + display.frame.size.height)
                - frame.origin.y.max(display.frame.origin.y);
            (width > 0.0 && height > 0.0).then_some((display, width * height))
        })
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(display, _)| display.clone())
}

fn container_json(
    node: &spool_domain::ContainerNode,
    focus_owner: FocusOwner,
) -> serde_json::Value {
    let container_id = ContainerId::tiling(node.id()).to_string();
    match node {
        spool_domain::ContainerNode::Leaf { window_id, .. } => serde_json::json!({
            "containerId": container_id,
            "kind": "leaf",
            "windowId": window_id.0.to_string(),
            "focused": focus_owner == FocusOwner::Tiling(*window_id),
        }),
        spool_domain::ContainerNode::Split {
            orientation,
            children,
            ratios,
            ..
        } => serde_json::json!({
            "containerId": container_id,
            "kind": "split",
            "orientation": match orientation {
                spool_domain::SplitOrientation::Horizontal => "horizontal",
                spool_domain::SplitOrientation::Vertical => "vertical",
            },
            "ratios": ratios,
            "focused": false,
            "children": children.iter().map(|child| {
                container_json(child, focus_owner)
            }).collect::<Vec<_>>(),
        }),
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

fn dump_space_kind(kind: spool_domain::SpaceType) -> spool_ipc::DumpSpaceKind {
    match kind {
        spool_domain::SpaceType::UserDesktop => spool_ipc::DumpSpaceKind::UserDesktop,
        spool_domain::SpaceType::FullscreenApp => spool_ipc::DumpSpaceKind::FullscreenApp,
        spool_domain::SpaceType::Other(_) => spool_ipc::DumpSpaceKind::Other,
    }
}

fn dump_owner_rule(rule: spool_domain::OwnerRule) -> spool_ipc::DumpOwnerRule {
    match rule {
        spool_domain::OwnerRule::Showing => spool_ipc::DumpOwnerRule::Showing,
        spool_domain::OwnerRule::ActiveShowing => spool_ipc::DumpOwnerRule::ActiveShowing,
        spool_domain::OwnerRule::ListedOnly => spool_ipc::DumpOwnerRule::ListedOnly,
    }
}

fn dump_rect(rect: Rect) -> spool_ipc::DumpRect {
    spool_ipc::DumpRect::new(
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    )
}
