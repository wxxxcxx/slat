//! Pure three-state layout selection and the injected layout pass.

use crate::{
    ContainerTree, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, InstantPresentation,
    LayoutConfig, LayoutPresentation, OffscreenCorner, PassFacts, PresentFrames,
    PresentationDecision, Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
    WindowLimits, WindowReading, WindowWriteError, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

pub const ORIGIN_TOLERANCE: f64 = 1.0;
pub const SIZE_TOLERANCE: f64 = 2.0;
const MAX_CONSTRAINT_SENTINEL: f64 = 50_000.0;
const MINIMUM_SIZE_SHRINK_SLACK: f64 = 8.0;

/// The transition strategy selected for one window frame change.
///
/// `Instant` suppresses the target application's own frame animation (the
/// enhanced-UI guard) and is what every production layout write selects today.
/// `Animated` leaves the guard off so the application may interpolate the
/// move/resize; no production path constructs it since ticket 08 (ADR-0041
/// decision 5), and it stays as the write seam a future degraded policy could
/// select. A park, a restore, or any off-screen leg is always `Instant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Instant,
    Animated,
}

/// The bounded reconciliation exemption window around an animation-intent
/// write (ticket 02, ADR-0044 §4). The application tweens the frame over its
/// measured bound — 0.27s at the slowest of the four spike apps (Ghostty,
/// Chrome, Safari, Finder; `.scratch/native-anim-spike/conclusions.md`) —
/// while its accessibility readback already reports the target, so every
/// geometry echo and Fix A's compositor cross-check inside this window are
/// absorbed instead of judged, and both resume when it expires. The value is
/// the measured upper bound plus margin for scheduling jitter and slower
/// machines. It is a reconciliation correctness envelope, not a user
/// preference: a fixed constant, deliberately not configuration.
pub const LAYOUT_TRANSITION_ECHO_EXEMPTION: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameTransition {
    pub from: Option<Rect>,
    pub to: Rect,
    pub kind: TransitionKind,
}

/// Converts a window's current fact and target frame into the transition that
/// layout reports. Both production implementations report
/// `TransitionKind::Instant`; the trait stays as the seam a future degraded
/// policy could use to select `Animated`.
pub trait TransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InstantTransition;

impl TransitionPolicy for InstantTransition {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        }
    }
}

/// The tiled path's named presentation policy.
///
/// Before ticket 08 an on-screen real→real change could leave the target
/// application's own frame animation on (`TransitionKind::Animated`) so the
/// application interpolated the move. That branch is retired (ADR-0041
/// decision 5, owner Q1): every layout change is carried by the stand-in
/// layer, so a tiled write is always instant even when both endpoints lie
/// fully inside the display and `windowFrameAnimation` is on. Park, restore
/// and proxy reveals keep their historical no-flash instant contract
/// (ADR-0021).
///
/// The type stays as the tiled path's named seam. `WindowWriting::place_animated`
/// remains for Floating Move (which writes through it directly), and
/// `TransitionKind::Animated` plus the `write_effect` branch remain as the
/// write seam a future degraded path could select.
#[derive(Debug, Clone, Copy, Default)]
pub struct OnScreenTransitionPolicy;

impl OnScreenTransitionPolicy {
    pub fn new() -> Self {
        Self
    }
}

impl TransitionPolicy for OnScreenTransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        InstantTransition.transition(from, to)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutWindowReason {
    AlreadyAtTarget,
    InitialTarget,
    TargetChanged,
    GeometryMismatch,
    WriteRefused,
    WindowUnavailable,
    MaximizeWindowPassedThrough,
    /// The same target and the same live frame have survived the bounded
    /// retry: the application is clamping or quantizing the write, so the
    /// window is left where it is until either side changes.
    ApplicationClamped,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayoutWindowStatus {
    Skipped(LayoutWindowReason),
    Written(LayoutWindowReason),
    Rejected {
        reason: LayoutWindowReason,
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutWindowReport {
    pub window_id: WindowId,
    pub transition: FrameTransition,
    pub status: LayoutWindowStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowTileState {
    Normal {
        frame: Rect,
    },
    Centered {
        frame: Rect,
        container_rect: Rect,
    },
    SnapshotProxy {
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    },
}

impl WindowTileState {
    pub fn target_frame(&self) -> Rect {
        match self {
            Self::Normal { frame } | Self::Centered { frame, .. } => *frame,
            Self::SnapshotProxy { offscreen_rect, .. } => *offscreen_rect,
        }
    }

    pub fn offscreen_frame(&self) -> Option<Rect> {
        match self {
            Self::SnapshotProxy { offscreen_rect, .. } => Some(*offscreen_rect),
            Self::Normal { .. } | Self::Centered { .. } => None,
        }
    }

    pub const fn label(&self) -> &'static str {
        match self {
            Self::Normal { .. } => "normal",
            Self::Centered { .. } => "centered",
            Self::SnapshotProxy { .. } => "snapshot proxy",
        }
    }
}

/// Select one of the three rendering states without mutating the Container Tree.
pub fn evaluate_window_state(
    limits: WindowLimits,
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> WindowTileState {
    evaluate_window_state_with_frame(limits, None, container_rect, screen_bounds, config)
}

/// Evaluate a window using the live frame as the temporary projection for
/// unknown minimum constraints. Unknown maxima are treated as unbounded for
/// this pass only; the original snapshot remains unknown so a later pass retries.
pub fn evaluate_window_state_with_frame(
    limits: WindowLimits,
    live_frame: Option<Rect>,
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> WindowTileState {
    let width = container_rect.size.width;
    let height = container_rect.size.height;
    let min_width = if limits.min_width_known {
        limits.min_width.unwrap_or(0.0)
    } else {
        live_frame.map(|frame| frame.size.width).unwrap_or(0.0)
    };
    let min_height = if limits.min_height_known {
        limits.min_height.unwrap_or(0.0)
    } else {
        live_frame.map(|frame| frame.size.height).unwrap_or(0.0)
    };
    let max_width = if limits.max_width_known {
        valid_max(limits.max_width)
    } else {
        None
    };
    let max_height = if limits.max_height_known {
        valid_max(limits.max_height)
    } else {
        None
    };

    // A few points below a hard minimum is a rounding/drag artifact: keep the
    // real window and overhang by at most half the slack on each side.
    let below_min_width = min_width > 0.0 && width < min_width;
    let below_min_height = min_height > 0.0 && height < min_height;
    let beyond_min_width = min_width > 0.0 && width < min_width - MINIMUM_SIZE_SHRINK_SLACK;
    let beyond_min_height = min_height > 0.0 && height < min_height - MINIMUM_SIZE_SHRINK_SLACK;

    if beyond_min_width || beyond_min_height {
        let target_aspect_ratio = if height > 0.0 { width / height } else { 1.0 };
        let base_min_width = min_width.max(50.0);
        let base_min_height = min_height.max(50.0);
        let best_capture_size = Size::new(
            base_min_width.max(base_min_height * target_aspect_ratio),
            base_min_height.max(base_min_width / target_aspect_ratio),
        );
        let offscreen_rect =
            calculate_offscreen_rect(best_capture_size, screen_bounds, config.offscreen_corner);

        return WindowTileState::SnapshotProxy {
            proxy_rect: container_rect,
            offscreen_rect,
            target_aspect_ratio,
            best_capture_size,
        };
    }

    let over_max_width = max_width.is_some_and(|maximum| width > maximum);
    let over_max_height = max_height.is_some_and(|maximum| height > maximum);
    // Invariant: `over_max_width`/`over_max_height` were computed with
    // `is_some_and` just above, so the matching limit is `Some` here.
    #[allow(clippy::unwrap_used)]
    if over_max_width || over_max_height || below_min_width || below_min_height {
        let target_width = if over_max_width {
            max_width.unwrap()
        } else if below_min_width {
            min_width
        } else {
            width
        };
        let target_height = if over_max_height {
            max_height.unwrap()
        } else if below_min_height {
            min_height
        } else {
            height
        };
        let frame = Rect::new(
            container_rect.origin.x + (width - target_width) / 2.0,
            container_rect.origin.y + (height - target_height) / 2.0,
            target_width,
            target_height,
        );
        return WindowTileState::Centered {
            frame,
            container_rect,
        };
    }

    WindowTileState::Normal {
        frame: container_rect,
    }
}

pub fn calculate_offscreen_rect(
    window_size: Size,
    screen_bounds: Rect,
    corner: OffscreenCorner,
) -> Rect {
    let width = window_size.width;
    let height = window_size.height;
    match corner {
        OffscreenCorner::BottomRight => Rect::new(
            screen_bounds.origin.x + screen_bounds.size.width - 1.0,
            screen_bounds.origin.y + screen_bounds.size.height - 1.0,
            width,
            height,
        ),
        OffscreenCorner::BottomLeft => Rect::new(
            screen_bounds.origin.x - width + 1.0,
            screen_bounds.origin.y + screen_bounds.size.height - 1.0,
            width,
            height,
        ),
        OffscreenCorner::Right => Rect::new(
            screen_bounds.origin.x + screen_bounds.size.width - 1.0,
            screen_bounds.origin.y + screen_bounds.size.height / 2.0 - height / 2.0,
            width,
            height,
        ),
        OffscreenCorner::Left => Rect::new(
            screen_bounds.origin.x - width + 1.0,
            screen_bounds.origin.y + screen_bounds.size.height / 2.0 - height / 2.0,
            width,
            height,
        ),
    }
}

fn valid_max(value: Option<f64>) -> Option<f64> {
    value.filter(|maximum| *maximum > 0.0 && *maximum < MAX_CONSTRAINT_SENTINEL)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutEffect {
    PlaceRealWindow(Rect),
    SnapshotProxy {
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    },
    ParkedRealWindow {
        offscreen_rect: Rect,
    },
}

impl LayoutEffect {
    fn to_state(self) -> WindowTileState {
        match self {
            Self::PlaceRealWindow(frame) => WindowTileState::Normal { frame },
            Self::SnapshotProxy {
                proxy_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            } => WindowTileState::SnapshotProxy {
                proxy_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            },
            Self::ParkedRealWindow { offscreen_rect } => WindowTileState::Normal {
                frame: offscreen_rect,
            },
        }
    }

    fn from_state(state: &WindowTileState) -> Self {
        match state {
            WindowTileState::Normal { frame } | WindowTileState::Centered { frame, .. } => {
                Self::PlaceRealWindow(*frame)
            }
            WindowTileState::SnapshotProxy {
                proxy_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            } => Self::SnapshotProxy {
                proxy_rect: *proxy_rect,
                offscreen_rect: *offscreen_rect,
                target_aspect_ratio: *target_aspect_ratio,
                best_capture_size: *best_capture_size,
            },
        }
    }

    pub const fn frame(self) -> Rect {
        match self {
            Self::PlaceRealWindow(frame) => frame,
            Self::SnapshotProxy { offscreen_rect, .. }
            | Self::ParkedRealWindow { offscreen_rect } => offscreen_rect,
        }
    }

    /// The snapshot registration this effect implies. `prepare_effect`
    /// registers it during a layout pass, and a rebuild reads it back through
    /// `LayoutMemory` from the remembered effect, so both paths share this
    /// single mapping instead of copying the fields.
    fn snapshot_target(self) -> Option<SnapshotTarget> {
        match self {
            Self::SnapshotProxy {
                target_aspect_ratio,
                best_capture_size,
                ..
            } => Some(SnapshotTarget {
                target_aspect_ratio,
                best_capture_size,
            }),
            Self::PlaceRealWindow(_) | Self::ParkedRealWindow { .. } => None,
        }
    }

    const fn parks_real_window(self) -> bool {
        !matches!(self, Self::PlaceRealWindow(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutWindowFacts {
    limits: WindowLimits,
    live_frame: Option<Rect>,
}

/// Consecutive settled passes that may answer the same clamp with the same
/// write before the engine stops. The first pass writes the target, so this
/// allows three corrective rewrites; after that the application has answered
/// the identical target with the identical frame four times.
const CLAMPED_RETRY_LIMIT: usize = 4;

/// One window's stalled write episode. The pair `(effect, observed)` is the
/// progress signal: when either changes, the episode starts over; when both
/// repeat, the engine is rewriting a target the application will not accept.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutMismatch {
    effect: LayoutEffect,
    observed: Option<Rect>,
    streak: usize,
    /// The terminal diagnostic was already reported for this episode, so later
    /// passes stay silent until the episode ends.
    reported_clamp: bool,
}

/// Whether a pass made no progress on a stalled write.
///
/// The comparison mirrors [`in_place`], which is what decides that a window is
/// done: a parked window is written for its origin only, because its size
/// belongs to the capture worker, so churn there is not progress on the write
/// the engine is repeating. Visible windows compare the whole frame within the
/// layout tolerances, so sub-pixel jitter from the application is not progress
/// either — otherwise a window the application keeps answering with "about the
/// same frame" would retry forever.
fn observation_unchanged(
    effect: LayoutEffect,
    previous: Option<Rect>,
    current: Option<Rect>,
) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) if effect.parks_real_window() => {
            (previous.origin.x - current.origin.x).abs() <= ORIGIN_TOLERANCE
                && (previous.origin.y - current.origin.y).abs() <= ORIGIN_TOLERANCE
        }
        (Some(previous), Some(current)) => rectangles_within_tolerance(previous, current),
        // A missing readback is not "nothing changed" (ADR-0032): the engine
        // keeps retrying while it cannot see the result.
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MismatchProgress {
    /// The target or the readback moved, or the readback is unavailable: write
    /// again and report the retry.
    Retry { streak: usize },
    /// The same target and readback repeated `CLAMPED_RETRY_LIMIT` times.
    Clamped { streak: usize, first: bool },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutMemory {
    last_applied: HashMap<WindowId, LayoutEffect>,
    window_facts: HashMap<WindowId, LayoutWindowFacts>,
    mismatches: HashMap<WindowId, LayoutMismatch>,
    /// Windows whose last applied effect the WindowServer has confirmed, with
    /// the effect it confirmed: a confirmation covers only the write it
    /// followed, so it is keyed by effect and reset by every write.
    compositor_confirmed: HashMap<WindowId, LayoutEffect>,
    /// Deadlines until which a window's compositor cross-check is exempt
    /// (ticket 02, ADR-0044 §4): the window was written with animation
    /// intent and the application may still be tweening the frame, so the
    /// cross-check waits until the deadline passes, then judges the settled
    /// frame. The daemon owns the clock; the constant is the domain's.
    tween_exemptions: BTreeMap<WindowId, Instant>,
}

impl LayoutMemory {
    pub fn clear(&mut self) {
        self.last_applied.clear();
        self.window_facts.clear();
        self.mismatches.clear();
        self.compositor_confirmed.clear();
        self.tween_exemptions.clear();
    }

    pub fn forget(&mut self, window_id: WindowId) {
        self.last_applied.remove(&window_id);
        self.window_facts.remove(&window_id);
        self.mismatches.remove(&window_id);
        self.compositor_confirmed.remove(&window_id);
        self.tween_exemptions.remove(&window_id);
    }

    /// Windows whose last applied effect parked the real window offscreen.
    /// Rescue uses this projection instead of introducing a second parked-state
    /// record.
    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        self.last_applied
            .iter()
            .filter_map(|(window_id, effect)| effect.parks_real_window().then_some(*window_id))
            .collect()
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.last_applied
            .get(&window_id)
            .is_some_and(|effect| effect.parks_real_window())
    }

    /// The remembered offscreen frame for a window parked by Maximize or an
    /// oversized proxy. Returns `None` for a window whose real frame is visible.
    pub fn parked_frame(&self, window_id: WindowId) -> Option<Rect> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::ParkedRealWindow { offscreen_rect } => Some(*offscreen_rect),
            LayoutEffect::SnapshotProxy { offscreen_rect, .. } => Some(*offscreen_rect),
            LayoutEffect::PlaceRealWindow(_) => None,
        }
    }

    /// Every window this engine parked, with the offscreen frame it parked at.
    /// The hot-plug rescue reads this projection instead of a second parked
    /// record (Spec §5.2 step 1).
    pub fn parked_frames(&self) -> Vec<(WindowId, Rect)> {
        let mut frames = self
            .last_applied
            .iter()
            .filter_map(|(window_id, effect)| match effect {
                LayoutEffect::ParkedRealWindow { offscreen_rect }
                | LayoutEffect::SnapshotProxy { offscreen_rect, .. } => {
                    Some((*window_id, *offscreen_rect))
                }
                LayoutEffect::PlaceRealWindow(_) => None,
            })
            .collect::<Vec<_>>();
        frames.sort_by_key(|(window_id, _)| *window_id);
        frames
    }

    /// Rewrite the remembered offscreen frame of a window this engine parked.
    ///
    /// Only the offscreen edge moves: the effect keeps its variant and, for a
    /// Snapshot Proxy, the target it projects. Returns `false` when the window
    /// is not parked, so a caller cannot turn a visible window into a parked
    /// one through this seam.
    pub fn reanchor_parked_window(&mut self, window_id: WindowId, frame: Rect) -> bool {
        let Some(effect) = self.last_applied.get_mut(&window_id) else {
            return false;
        };
        match effect {
            LayoutEffect::ParkedRealWindow { offscreen_rect } => {
                *offscreen_rect = frame;
                true
            }
            LayoutEffect::SnapshotProxy { offscreen_rect, .. } => {
                *offscreen_rect = frame;
                true
            }
            LayoutEffect::PlaceRealWindow(_) => false,
        }
    }

    pub fn interaction_rect(&self, window_id: WindowId) -> Option<Rect> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::PlaceRealWindow(frame) => Some(*frame),
            LayoutEffect::SnapshotProxy { proxy_rect, .. } => Some(*proxy_rect),
            LayoutEffect::ParkedRealWindow { .. } => None,
        }
    }

    /// Whether the window currently has a stand-in covering it.
    pub fn has_standin_proxy(&self, window_id: WindowId) -> bool {
        matches!(
            self.last_applied.get(&window_id),
            Some(LayoutEffect::SnapshotProxy { .. })
        )
    }

    /// The snapshot target the window's remembered layout projection implies.
    ///
    /// This is the same projection `prepare_effect` registers during a layout
    /// pass, so a stand-in rebuilt outside that pass must read its target here
    /// instead of reusing whatever was registered when the stand-in was
    /// dismissed. `None` means the remembered state is not a proxy any more.
    pub fn projected_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.last_applied.get(&window_id)?.snapshot_target()
    }

    /// The last projected window state, used by Maximize to restore a
    /// floating target's original Normal or proxy presentation on exit.
    pub fn state_for_window(&self, window_id: WindowId) -> Option<WindowTileState> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::PlaceRealWindow(frame) => Some(WindowTileState::Normal { frame: *frame }),
            effect @ LayoutEffect::SnapshotProxy { .. } => Some(effect.to_state()),
            LayoutEffect::ParkedRealWindow { .. } => None,
        }
    }

    /// Whether the WindowServer still owes `effect`'s last write one landing
    /// read. A write resets the check and one readable answer settles it, so
    /// the compositor cross-check costs one read per written window — not one
    /// per settled pass for every window that has long converged.
    ///
    /// A window inside its tween exemption (ticket 02, ADR-0044 §4) is not
    /// due: the application is still animating the frame toward the written
    /// target, so judging the compositor's intermediate frame would misread
    /// the tween as a mismatch and rewrite mid-flight. The check resumes at
    /// the deadline, then converges through the existing bounded retry.
    fn compositor_check_due(
        &self,
        window_id: WindowId,
        effect: LayoutEffect,
        now: Instant,
    ) -> bool {
        if self
            .tween_exemptions
            .get(&window_id)
            .is_some_and(|until| now < *until)
        {
            return false;
        }
        self.compositor_confirmed.get(&window_id) != Some(&effect)
    }

    /// Arm the bounded compositor-check exemption for an animation-intent
    /// write (ticket 02, ADR-0044 §4): until `until`, the window's
    /// compositor cross-check waits. The caller owns the clock — the daemon
    /// stamps `now + LAYOUT_TRANSITION_ECHO_EXEMPTION` after the pass — so
    /// deterministic tests inject both ends. A fresh write supersedes:
    /// [`Self::record_applied`] clears the previous deadline first.
    pub fn arm_tween_exemption(&mut self, window_id: WindowId, until: Instant) {
        self.tween_exemptions.insert(window_id, until);
    }

    /// Record that the WindowServer's frame agreed with `effect`'s write: the
    /// settled pass stops cross-checking this window until it writes again.
    fn confirm_compositor(&mut self, window_id: WindowId, effect: LayoutEffect) {
        self.compositor_confirmed.insert(window_id, effect);
    }

    /// Record the effect a window was found already presenting. Unlike
    /// [`Self::record_applied`] no write happened here, so the compositor
    /// confirmation this pass may just have read stays valid.
    fn reaffirm_applied(&mut self, window_id: WindowId, effect: LayoutEffect) {
        self.last_applied.insert(window_id, effect);
    }

    fn record_applied(&mut self, window_id: WindowId, effect: LayoutEffect) {
        self.last_applied.insert(window_id, effect);
        // A landed write invalidates the confirmation the compositor gave the
        // previous one: the next settled pass asks it once whether the new
        // frame really landed. It also supersedes the previous write's tween
        // exemption (ticket 02): the daemon re-arms one for an animation-
        // intent write after the pass; an instant write leaves none.
        self.compositor_confirmed.remove(&window_id);
        self.tween_exemptions.remove(&window_id);
    }

    fn record_window_facts(
        &mut self,
        window_id: WindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
    ) {
        self.window_facts
            .insert(window_id, LayoutWindowFacts { limits, live_frame });
    }

    fn window_facts(&self, window_id: WindowId) -> Option<LayoutWindowFacts> {
        self.window_facts.get(&window_id).copied()
    }

    /// The size constraints last read for a window. Maximize exit uses them to
    /// decide whether a restored frame fits before writing it, instead of
    /// placing the window and then discovering it has to be parked again.
    pub fn known_limits(&self, window_id: WindowId) -> Option<WindowLimits> {
        self.window_facts.get(&window_id).map(|facts| facts.limits)
    }

    fn record_live_frame(&mut self, window_id: WindowId, frame: Rect) {
        if let Some(facts) = self.window_facts.get_mut(&window_id) {
            facts.live_frame = Some(frame);
        }
    }

    /// Record one pass that read a frame different from the target it already
    /// wrote. The episode is identified by `(effect, observed)`: a new target
    /// or a new readback is progress and resets the streak.
    ///
    /// A missing readback never reaches [`MismatchProgress::Clamped`]. A failed
    /// read is a missing fact, not proof that the application refused the
    /// write (ADR-0032), so the engine keeps rewriting while it cannot see the
    /// result.
    fn record_mismatch(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        observed: Option<Rect>,
    ) -> MismatchProgress {
        let entry = self.mismatches.entry(window_id).or_insert(LayoutMismatch {
            effect,
            observed,
            streak: 0,
            reported_clamp: false,
        });
        let unchanged =
            entry.effect == effect && observation_unchanged(effect, entry.observed, observed);
        if unchanged {
            // Saturated at the bound: the streak is a diagnostic for "how many
            // identical answers", and letting it climb past the limit is what
            // produced the 54 seen on the real machine while nothing changed.
            entry.streak = (entry.streak + 1).min(CLAMPED_RETRY_LIMIT);
        } else {
            entry.effect = effect;
            entry.observed = observed;
            entry.streak = 1;
            entry.reported_clamp = false;
        }
        let streak = entry.streak;
        if observed.is_none() || streak < CLAMPED_RETRY_LIMIT {
            return MismatchProgress::Retry { streak };
        }
        let first = !entry.reported_clamp;
        entry.reported_clamp = true;
        MismatchProgress::Clamped { streak, first }
    }

    fn clear_mismatch(&mut self, window_id: WindowId) {
        self.mismatches.remove(&window_id);
    }

    /// Drop every stalled-write episode so the next pass reads each live frame
    /// again. Manual Reconcile calls this: a user asking for a fresh pass must
    /// be able to recover a window the application clamped without waiting for
    /// its target to change (ADR-0006 revision 8, restoring revision 4's
    /// escape hatch for the bounded retry).
    pub fn rearm_clamped_windows(&mut self) {
        self.mismatches.clear();
    }
}

/// Apply one remembered window state through the same prepare/write/finish
/// path as a layout pass. This is used by Maximize exit for a floating
/// target, which is not part of the Spine Tree projection.
pub fn apply_window_state(
    window_id: WindowId,
    state: WindowTileState,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    let effect = LayoutEffect::from_state(&state);
    prepare_effect(window_id, effect, standins);
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = write_effect(
        window_id,
        effect,
        WriteIntent {
            title: None,
            kind: TransitionKind::Instant,
        },
        writer,
        diagnostics,
        report,
    );
    if result.is_ok() {
        finish_effect(window_id, effect, standins);
        memory.record_applied(window_id, effect);
    }
    result
}

/// One window's restored presentation for a Maximize exit.
///
/// The caller derives it from engine truth alone: the Window Chain geometry and
/// the constraints Layout Memory already recorded during a readable pass. That
/// keeps the exit from waiting for a fresh Accessibility generation, which the
/// Maximize writes themselves just invalidated.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExitPlacement {
    pub window_id: WindowId,
    pub state: WindowTileState,
}

impl MaximizeExitPlacement {
    /// The frame this placement parks the real window at, or places it at.
    pub fn frame(&self) -> Rect {
        self.state.target_frame()
    }

    /// Whether the real window is meant to be visible after this placement.
    /// A `SnapshotProxy` parks it offscreen behind a stand-in instead.
    pub fn is_visible_placement(&self) -> bool {
        matches!(
            self.state,
            WindowTileState::Normal { .. } | WindowTileState::Centered { .. }
        )
    }
}

/// Apply a Maximize exit plan through the settled prepare/write/finish path
/// without reading live Accessibility facts.
///
/// Accepted writes are recorded in Layout Memory so the next reconcile sees the
/// restored presentation. A refused write leaves the previous park effect in
/// place, which is what makes the next dirty reconcile retry it.
pub fn apply_maximize_exit_placements(
    placements: &[MaximizeExitPlacement],
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport::default();
    for placement in placements {
        let window_id = placement.window_id;
        let effect = LayoutEffect::from_state(&placement.state);
        let from = memory
            .last_applied
            .get(&window_id)
            .map(|effect| effect.frame());
        let transition = InstantTransition.transition(from, effect.frame());
        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteIntent {
                title: None,
                kind: TransitionKind::Instant,
            },
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let status = match result {
            Ok(()) => {
                report.accepted_windows.push(window_id);
                memory.record_applied(window_id, effect);
                LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        };
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status,
        });
    }
    report
}

fn prepare_effect(window_id: WindowId, effect: LayoutEffect, standins: &mut dyn StandInPresenter) {
    match effect {
        LayoutEffect::PlaceRealWindow(_) => {}
        LayoutEffect::SnapshotProxy { proxy_rect, .. } => {
            // Cover first, then park: the user must never see an empty
            // container or the real window jump across the display.
            standins.present(window_id, proxy_rect, StandInContent::Snapshot(None));
            if let Some(target) = effect.snapshot_target() {
                standins.register_snapshot(window_id, target);
            }
        }
        LayoutEffect::ParkedRealWindow { .. } => {
            standins.dismiss(window_id);
            standins.unregister_snapshot(window_id);
        }
    }
}

fn finish_effect(window_id: WindowId, effect: LayoutEffect, standins: &mut dyn StandInPresenter) {
    if matches!(effect, LayoutEffect::PlaceRealWindow(_)) {
        standins.dismiss(window_id);
        standins.unregister_snapshot(window_id);
    }
}

/// Diagnostic title and animation intent for one frame write.
#[derive(Debug, Clone, Copy)]
struct WriteIntent<'a> {
    title: Option<&'a str>,
    kind: TransitionKind,
}

fn write_effect(
    window_id: WindowId,
    effect: LayoutEffect,
    intent: WriteIntent<'_>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    match effect {
        LayoutEffect::PlaceRealWindow(frame) => {
            // The tiled policy never selects Animated (ticket 08, ADR-0041
            // decision 5), so a tiled write is always instant. The Animated
            // branch stays as the write seam a future degraded policy could
            // select; Floating Move reaches place_animated directly.
            let result = match intent.kind {
                TransitionKind::Instant => writer.place(window_id, frame, false),
                TransitionKind::Animated => writer.place_animated(window_id, frame),
            };
            result.inspect_err(|error| {
                report_error(
                    diagnostics,
                    "window write refused",
                    window_id,
                    error.to_string(),
                    intent.title,
                    report,
                );
            })
        }
        LayoutEffect::SnapshotProxy { offscreen_rect, .. }
        | LayoutEffect::ParkedRealWindow { offscreen_rect } => {
            writer.park(window_id, offscreen_rect).inspect_err(|error| {
                report_error(
                    diagnostics,
                    "window write refused",
                    window_id,
                    error.to_string(),
                    intent.title,
                    report,
                );
            })
        }
    }
}

fn apply_effect(
    window_id: WindowId,
    intent: WriteIntent<'_>,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    prepare_effect(window_id, effect, standins);
    let result = write_effect(window_id, effect, intent, writer, diagnostics, report);
    if result.is_ok() {
        finish_effect(window_id, effect, standins);
    }
    result
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutPassReport {
    pub layouts: HashMap<crate::NodeId, Rect>,
    /// Per-window target/current-frame comparison. Skipped windows remain in
    /// this projection so callers can inspect the complete diff.
    pub window_results: Vec<LayoutWindowReport>,
    pub writes: usize,
    pub skipped: usize,
    pub errors: usize,
    /// Windows whose write request was attempted, including refusals.
    pub written_windows: Vec<WindowId>,
    /// Windows whose write request returned success. This does not read the
    /// frame back; rejected requests must never seed layout echo suppression.
    pub accepted_windows: Vec<WindowId>,
    /// Real windows whose frame write succeeded while a stand-in still covered
    /// them. The caller dismisses these covers on the next layout pass, after
    /// the real window has had one frame to accept the new geometry.
    pub standin_dismissals: Vec<WindowId>,
    /// Windows whose live facts could not be read in this pass. Unlike a
    /// window that was read and found absent, these were never evaluated: the
    /// pass skipped their write. The caller must schedule a retry; the retry
    /// goes through the same snapshot pipeline, whose readiness gate decides
    /// when the facts can be read again. Presence here is not a user-visible
    /// failure; it is a deferred write.
    pub unreadable_windows: Vec<WindowId>,
    /// Windows this pass deliberately left alone because the application
    /// answered the same target with the same different frame for
    /// [`CLAMPED_RETRY_LIMIT`] consecutive passes. Unlike a read failure,
    /// their facts were read and the engine chose not to keep rewriting a
    /// write the application rejects. Not a user-visible failure either: the
    /// next target change, new geometry fact, or Manual Reconcile retries.
    pub clamped_windows: Vec<WindowId>,
}

/// A settled layout pass with an injectable transition policy. Construct this
/// when a caller needs a policy other than the default instant strategy.
pub struct LayoutPass<'a> {
    tree: &'a ContainerTree,
    screen_bounds: Rect,
    desktop: &'a dyn WindowReading,
    writer: &'a dyn WindowWriting,
    diagnostics: &'a dyn DiagnosticsReporting,
    standins: &'a mut dyn StandInPresenter,
    transition_policy: &'a dyn TransitionPolicy,
}

impl<'a> LayoutPass<'a> {
    pub fn new(
        tree: &'a ContainerTree,
        screen_bounds: Rect,
        desktop: &'a dyn WindowReading,
        writer: &'a dyn WindowWriting,
        diagnostics: &'a dyn DiagnosticsReporting,
        standins: &'a mut dyn StandInPresenter,
        transition_policy: &'a dyn TransitionPolicy,
    ) -> Self {
        Self {
            tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
            transition_policy,
        }
    }

    pub fn apply(self, memory: &mut LayoutMemory) -> LayoutPassReport {
        let Self {
            tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
            transition_policy,
        } = self;
        let diff = preview_settled_layout(
            tree,
            screen_bounds,
            desktop,
            diagnostics,
            memory,
            transition_policy,
            // The plain pass never arms a tween exemption itself, but the
            // memory may still carry one an earlier animation-intent write
            // armed: the cross-check delay applies to this pass too, so it
            // needs the same clock the daemon-owned passes stamp.
            Instant::now(),
        );
        // The plain pass has no animation of its own: its landing runs the
        // instant presentation (ADR-0042 — the event path itself).
        let facts = PassFacts {
            origin: crate::PassOrigin::Background,
            screen_bounds,
            offscreen_corner: tree.config.offscreen_corner,
        };
        apply_settled_preview(diff, writer, diagnostics, standins, memory, facts)
    }
}

/// The window facts and ports for one transient Maximize pass.
pub struct MaximizeLayoutContext<'a> {
    pub window_ids: &'a [WindowId],
    pub target: WindowId,
    pub screen_bounds: Rect,
    pub config: &'a LayoutConfig,
    pub desktop: &'a dyn WindowReading,
    pub writer: &'a dyn WindowWriting,
    pub diagnostics: &'a dyn DiagnosticsReporting,
    /// Frames of newly parked windows, captured before their first offscreen
    /// write so exit can restore them. Existing entries are left alone to keep
    /// dirty retries idempotent.
    pub parked_return_frames: &'a mut BTreeMap<WindowId, Rect>,
}

/// The frame a maximized window targets: `visible_frame` inset by `ring` on
/// every side.
///
/// The ring is the strip the Underlay draws the `maximized` border in, so the
/// border stays visible below the real window (ADR-0038 §6). A ring wider than
/// half the display collapses to the smallest usable rect instead of producing
/// a negative size: the inset is clamped per axis and the origin stays centred.
pub fn maximize_target_rect(visible_frame: Rect, ring: f64) -> Rect {
    let half_width = (visible_frame.size.width / 2.0).max(0.0);
    let half_height = (visible_frame.size.height / 2.0).max(0.0);
    // `f64::max` maps a NaN ring to 0.0; a negative one is not a wider ring.
    let ring = ring.max(0.0);
    let inset_x = ring.min(half_width);
    let inset_y = ring.min(half_height);
    Rect::new(
        visible_frame.origin.x + inset_x,
        visible_frame.origin.y + inset_y,
        (visible_frame.size.width - inset_x * 2.0).max(0.0),
        (visible_frame.size.height - inset_y * 2.0).max(0.0),
    )
}

/// Apply a transient Maximize pass. The target alone owns the visible frame
/// inset by the ring; every other managed window is parked at the configured
/// offscreen corner without a stand-in. The caller supplies the ids from the
/// same Known Space and the return-frame map that survives until Maximize
/// exits.
pub fn apply_maximize_layout(
    context: MaximizeLayoutContext<'_>,
    memory: &mut LayoutMemory,
    standins: &mut dyn StandInPresenter,
) -> LayoutPassReport {
    let MaximizeLayoutContext {
        window_ids,
        target,
        screen_bounds,
        config,
        desktop,
        writer,
        diagnostics,
        parked_return_frames,
    } = context;
    let mut report = LayoutPassReport::default();
    let mut effects = Vec::with_capacity(window_ids.len());
    let mut live_frames = BTreeMap::new();

    for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
        let live = match desktop.live_window(*window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                report.window_results.push(LayoutWindowReport {
                    window_id: *window_id,
                    transition: InstantTransition.transition(None, screen_bounds),
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
                report.skipped += 1;
                continue;
            }
            Err(error) => {
                report_error(
                    diagnostics,
                    "window facts unreadable",
                    *window_id,
                    error.to_string(),
                    None,
                    &mut report,
                );
                report.unreadable_windows.push(*window_id);
                continue;
            }
        };
        if crate::maximize_window_disposition(&live)
            == crate::MaximizeWindowDisposition::LeaveVisible
        {
            report.window_results.push(LayoutWindowReport {
                window_id: *window_id,
                transition: InstantTransition.transition(None, live.frame.unwrap_or(screen_bounds)),
                status: LayoutWindowStatus::Skipped(
                    LayoutWindowReason::MaximizeWindowPassedThrough,
                ),
            });
            report.skipped += 1;
            continue;
        }
        if let Some(frame) = live.frame {
            parked_return_frames.entry(*window_id).or_insert(frame);
        }
        live_frames.insert(*window_id, live.frame);
        let size = live
            .frame
            .map(|frame| frame.size)
            .unwrap_or(screen_bounds.size);
        let offscreen_rect = calculate_offscreen_rect(size, screen_bounds, config.offscreen_corner);
        effects.push((
            *window_id,
            LayoutEffect::ParkedRealWindow { offscreen_rect },
        ));
    }
    let target_previous_effect_frame = memory
        .last_applied
        .get(&target)
        .map(|effect| effect.frame());
    // The target leaves the ring uncovered so the Underlay's `maximized`
    // border is visible below it. `screen_bounds` still owns parking, the
    // visibility check and the returned frames.
    let target_rect = maximize_target_rect(screen_bounds, config.space_padding.largest_inset());
    effects.insert(0, (target, LayoutEffect::PlaceRealWindow(target_rect)));

    let target_was_proxy = memory.has_standin_proxy(target);

    for (window_id, effect) in effects {
        let live_frame = if window_id == target {
            target_previous_effect_frame
        } else {
            live_frames.get(&window_id).copied().flatten()
        };
        let last_applied = memory.last_applied.get(&window_id).copied();
        let transition = InstantTransition.transition(live_frame, effect.frame());
        let already_applied = last_applied == Some(effect);

        if window_id == target && target_was_proxy && last_applied.is_some() {
            standins.reveal_real(target);
            prepare_effect(target, effect, standins);
            report.writes += 1;
            report.written_windows.push(target);
            let result = write_effect(
                target,
                effect,
                WriteIntent {
                    title: None,
                    kind: transition.kind,
                },
                writer,
                diagnostics,
                &mut report,
            );
            match result {
                Ok(()) => {
                    report.accepted_windows.push(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report_standin_dismissal(&mut report, target);
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Written(if last_applied == Some(effect) {
                            LayoutWindowReason::GeometryMismatch
                        } else if last_applied.is_some() {
                            LayoutWindowReason::TargetChanged
                        } else {
                            LayoutWindowReason::InitialTarget
                        }),
                    });
                }
                Err(error) => {
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    });
                }
            }
            continue;
        }

        let in_place_now = in_place(effect, live_frame);

        if in_place_now {
            if !already_applied {
                prepare_effect(window_id, effect, standins);
                finish_effect(window_id, effect, standins);
            }
            memory.clear_mismatch(window_id);
            memory.reaffirm_applied(window_id, effect);
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }

        let reason = if already_applied {
            match handle_mismatch(
                memory,
                window_id,
                effect,
                live_frame,
                MismatchReport {
                    diagnostics,
                    limits: None,
                    transition,
                },
                &mut report,
            ) {
                MismatchOutcome::Retry(reason) => reason,
                MismatchOutcome::Clamped => continue,
            }
        } else {
            memory.clear_mismatch(window_id);
            if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            }
        };

        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteIntent {
                title: None,
                kind: TransitionKind::Instant,
            },
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let accepted = result.is_ok();
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status: match result {
                Ok(()) => {
                    report.accepted_windows.push(window_id);
                    LayoutWindowStatus::Written(reason)
                }
                Err(error) => LayoutWindowStatus::Rejected {
                    reason: LayoutWindowReason::WriteRefused,
                    error: error.to_string(),
                },
            },
        });
        if accepted {
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, effect.frame());
        }
    }

    report
}

/// The settled pass with the presentation strategy (ADR-0042): one preview
/// traversal, then a landing that hands changed windows over to the chosen
/// [`LayoutPresentation`] instead of writing them. Pass
/// [`InstantPresentation`] for the plain instant path.
// The pass signature plus the strategy; the same list the plain pass carried,
// two parameters longer (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn apply_settled_layout_with_transitions(
    tree: &ContainerTree,
    facts: PassFacts,
    desktop: &dyn WindowReading,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    now: Instant,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let policy = OnScreenTransitionPolicy::new();
    let diff = preview_settled_layout(
        tree,
        facts.screen_bounds,
        desktop,
        diagnostics,
        memory,
        &policy,
        now,
    );
    apply_settled_preview_with_transitions(
        diff,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
    )
}

/// What a settled pass decided to do with one leaf window, derived before any
/// write happens. Decision and execution are the two halves of the settled
/// path: the preview reads the live facts and produces this diff, the landing
/// executes it (#117 ticket 01). ADR-0006's effect-skip and `last_applied`
/// semantics are unchanged — the landing performs the same writes, in the
/// same order, the pre-split pass issued.
#[derive(Debug, Clone, PartialEq)]
pub enum SettledDiffAction {
    /// Write the target effect through the real-window writer: the settled
    /// diff's write sink.
    Write {
        title: Option<String>,
        reason: LayoutWindowReason,
        /// Present when the write retries a frame mismatch the memory has
        /// already counted: the landing reports the retry context first.
        mismatch_retry: Option<MismatchRetryContext>,
    },
    /// The live frame already matches the target: no write this pass. The
    /// stand-in settle (prepare + finish) still runs while Layout Memory has
    /// not recorded this effect.
    SettleInPlace {
        needs_standin_settle: bool,
        state_label: &'static str,
    },
    /// No write, no presentation: the window was absent when its facts were
    /// read.
    Unavailable,
    /// No write, no presentation: the window's live facts could not be read.
    Unreadable,
    /// No write: the same target and the same readback have survived the
    /// bounded retry, so the application is clamping the write.
    Clamped {
        context: MismatchRetryContext,
        first_report: bool,
    },
}

/// The per-pass facts one stalled-write diagnostic reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MismatchRetryContext {
    pub streak: usize,
    pub live_frame: Option<Rect>,
    pub limits: Option<WindowLimits>,
}

/// One leaf window's outcome from a settled pass. Same diff form as
/// [`InteractivePreviewEntry`] — target effect, from→to transition, changed —
/// plus the settled-only action the freshly read live facts produced.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreviewEntry {
    pub window_id: WindowId,
    pub effect: LayoutEffect,
    pub transition: FrameTransition,
    pub changed: bool,
    pub had_previous: bool,
    pub action: SettledDiffAction,
}

/// The settled path's diff: what one settled pass would do, decided in one
/// traversal before anything is written. The landing ([`apply_settled_preview`])
/// is the write sink; a presentation sink consumes the same entries (ADR-0041,
/// ticket 02 onward).
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<SettledPreviewEntry>,
    /// Fact-read diagnostics the preview already reported (unreadable live
    /// facts, unreadable size limits). The landing adds this to
    /// `report.errors` so the count stays one per emitted diagnostic.
    pub fact_read_errors: usize,
}

/// The shared diff fields one leaf window contributes to every layout pass
/// (ADR-0040's one-geometry-two-sinks form, generalized to the settled path):
/// the from→to transition, whether the target effect differs from the
/// remembered one, and whether there was a remembered effect at all. Both
/// traversals build their entries from this one mapping, so the settled and
/// the interactive diff cannot drift. Each traversal supplies its own `from`:
/// the settled pass reads the live frame, the interactive pass projects the
/// remembered effect.
fn diff_fields(
    from: Option<Rect>,
    effect: LayoutEffect,
    previous: Option<LayoutEffect>,
    transition_policy: &dyn TransitionPolicy,
) -> (FrameTransition, bool, bool) {
    (
        transition_policy.transition(from, effect.frame()),
        previous != Some(effect),
        previous.is_some(),
    )
}

/// The effect a leaf with no readable facts projects: the same unconstrained
/// fallback evaluation the pass reports for it. A window whose facts cannot be
/// read has no readable `from`, so its transition starts from `None`.
fn unavailable_fallback_effect(
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> LayoutEffect {
    LayoutEffect::from_state(&evaluate_window_state_with_frame(
        WindowLimits::unconstrained(),
        None,
        container_rect,
        screen_bounds,
        config,
    ))
}

fn settled_entry(
    window_id: WindowId,
    from: Option<Rect>,
    effect: LayoutEffect,
    previous: Option<LayoutEffect>,
    transition_policy: &dyn TransitionPolicy,
    action: SettledDiffAction,
) -> SettledPreviewEntry {
    let (transition, changed, had_previous) =
        diff_fields(from, effect, previous, transition_policy);
    SettledPreviewEntry {
        window_id,
        effect,
        transition,
        changed,
        had_previous,
        action,
    }
}

/// Compute what one settled pass would do, without doing any of it. Unlike
/// the interactive preview this traversal reads the window's live facts and
/// records them in Layout Memory — that read is the settled pass's job — but
/// it never writes a window and never touches a stand-in. The landing applies
/// the decided entries through `WindowWriting`; the presentation sink (ticket
/// 02 onward) feeds the same entries to the stand-in presenter.
pub fn preview_settled_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
    now: Instant,
) -> SettledPreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    let mut fact_read_errors = 0usize;
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();

        let live = match desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    transition_policy,
                    SettledDiffAction::Unavailable,
                ));
                continue;
            }
            Err(error) => {
                emit_window_error(
                    diagnostics,
                    "window facts unreadable",
                    window_id,
                    error.to_string(),
                    None,
                );
                fact_read_errors += 1;
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    transition_policy,
                    SettledDiffAction::Unreadable,
                ));
                continue;
            }
        };
        let (limits, diagnostic_limits) = match desktop.size_limits(window_id) {
            Ok(limits) => {
                memory.record_window_facts(window_id, limits, live.frame);
                (limits, Some(limits))
            }
            Err(error) => {
                emit_window_error(
                    diagnostics,
                    "window limits unreadable",
                    window_id,
                    error.to_string(),
                    live.title.as_deref(),
                );
                fact_read_errors += 1;
                (WindowLimits::unconstrained(), None)
            }
        };
        let state = evaluate_window_state_with_frame(
            limits,
            live.frame,
            container_rect,
            screen_bounds,
            &tree.config,
        );
        let effect = LayoutEffect::from_state(&state);
        let already_applied = previous == Some(effect);
        // A window this engine wrote and the snapshot already claims in place
        // is exactly the window whose write the application may have silently
        // refused: the AX snapshot echoes the requested frame the moment the
        // write is accepted, whether or not the window moved, so judging the
        // echo alone lets a refused write read back "settled" forever
        // (engineering rule 5; diag-131b: a Chrome window sat at its pre-write
        // frame for minutes while every pass skipped it). The WindowServer
        // frame is the compositor's truth, readable without an AX snapshot
        // generation, so a written window settles only when that frame agrees
        // too; a contradiction is judged by the compositor's frame and flows
        // into the bounded mismatch retry below with its visible diagnostics.
        // An unreadable compositor frame is a missing fact, not a refusal
        // (ADR-0032): the pass keeps judging by the snapshot, and a window
        // this engine did not write has no echo to distrust at all.
        let compositor_frame =
            if already_applied && memory.compositor_check_due(window_id, effect, now) {
                desktop.window_server_frame(window_id)
            } else {
                None
            };
        let (in_place_now, readback) = match compositor_frame {
            Some(frame) if !in_place(effect, Some(frame)) => (false, Some(frame)),
            _ => (in_place(effect, live.frame), live.frame),
        };

        if in_place_now {
            memory.clear_mismatch(window_id);
            memory.reaffirm_applied(window_id, effect);
            if compositor_frame.is_some() {
                memory.confirm_compositor(window_id, effect);
            }
            entries.push(settled_entry(
                window_id,
                readback,
                effect,
                previous,
                transition_policy,
                SettledDiffAction::SettleInPlace {
                    needs_standin_settle: !already_applied,
                    state_label: state.label(),
                },
            ));
            continue;
        }

        let (reason, mismatch_retry) = if already_applied {
            match memory.record_mismatch(window_id, effect, readback) {
                MismatchProgress::Retry { streak } => (
                    LayoutWindowReason::GeometryMismatch,
                    Some(MismatchRetryContext {
                        streak,
                        live_frame: readback,
                        limits: diagnostic_limits,
                    }),
                ),
                MismatchProgress::Clamped { streak, first } => {
                    entries.push(settled_entry(
                        window_id,
                        readback,
                        effect,
                        previous,
                        transition_policy,
                        SettledDiffAction::Clamped {
                            context: MismatchRetryContext {
                                streak,
                                live_frame: readback,
                                limits: diagnostic_limits,
                            },
                            first_report: first,
                        },
                    ));
                    continue;
                }
            }
        } else {
            memory.clear_mismatch(window_id);
            let reason = if previous.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            (reason, None)
        };

        entries.push(settled_entry(
            window_id,
            readback,
            effect,
            previous,
            transition_policy,
            SettledDiffAction::Write {
                title: live.title.clone(),
                reason,
                mismatch_retry,
            },
        ));
    }
    SettledPreview {
        layouts,
        entries,
        fact_read_errors,
    }
}

/// One window a settled pass handed to the transition layer (ADR-0041,
/// ticket 02). The daemon begins (or re-targets) this window's timeline and
/// presents every animated frame through the stand-in presenter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionBegin {
    pub window_id: WindowId,
    /// Where the animation starts: the live frame for a newly covered
    /// window, the stand-in's current rect for a re-targeted one.
    pub from: Rect,
    /// The target effect the landing writes once the timeline finishes.
    pub effect: LayoutEffect,
}

/// What one already-animating window contributes to the next settled pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionHold {
    /// The rect the window's stand-in shows at this tick.
    pub current_rect: Rect,
    /// The rect the running timeline ends on.
    pub target: Rect,
}

/// The transition mechanism's decision body (ADR-0042): how one changed
/// window is presented under the daemon's `TimelineAnim` strategy. The
/// branches are the pre-strategy decision verbatim — the `TimelineAnim`
/// implementation derives `may_begin` from the pass origin and looks the
/// hold up in its own scheduler; the `InstantPresentation` strategy never
/// reaches here, which is what makes an off switch structurally off.
pub fn transition_decision(
    effect: LayoutEffect,
    transition_from: Option<Rect>,
    hold: Option<TransitionHold>,
    may_begin: bool,
    screen_bounds: Rect,
) -> PresentationDecision {
    let LayoutEffect::PlaceRealWindow(to) = effect else {
        // A park or proxy effect is its own presentation state with its own
        // cover-first semantics (`prepare_effect`); it never tweens.
        return PresentationDecision::Write;
    };
    if let Some(hold) = hold {
        if hold.target == to {
            PresentationDecision::Hold
        } else {
            PresentationDecision::Begin {
                from: hold.current_rect,
                running: true,
            }
        }
    } else {
        // App-side frame animation is retired (ticket 08, ADR-0041 decision
        // 5), so the only animation this transition can join is the stand-in
        // timeline owned by `layoutTransitionAnimation`. The tiled write path
        // is unconditionally instant, so the remaining gate is whether that
        // stand-in timeline may begin on-screen.
        let on_screen = |frame: Rect| crate::restore::frame_is_visible(frame, &[screen_bounds]);
        // Invariant: `transition_from.is_some_and(on_screen)` in the branch
        // condition guarantees `transition_from` is `Some` inside it.
        #[allow(clippy::unwrap_used)]
        if may_begin && on_screen(to) && transition_from.is_some_and(on_screen) {
            PresentationDecision::Begin {
                from: transition_from.unwrap(),
                running: false,
            }
        } else {
            PresentationDecision::Write
        }
    }
}

/// Land a settled preview's decisions through the real-window writer. This is
/// the settled diff's instant-write sink: the presentation sink (ticket 02
/// onward) consumes the same entries. The write sequence is the preview's
/// entry order — exactly the sequence the pre-split pass issued — and the
/// stand-in prepare/finish of every window still brackets that window's own
/// write. Internal convenience over
/// [`apply_settled_preview_with_transitions`] with the instant presentation;
/// callers with a presentation strategy use that entry directly.
fn apply_settled_preview(
    preview: SettledPreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    facts: PassFacts,
) -> LayoutPassReport {
    apply_settled_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        &mut InstantPresentation,
        facts,
    )
    .0
}

/// [`apply_settled_preview`] with the presentation strategy: changed windows
/// the strategy hands to its animation state are covered and parked instead
/// of written, and the caller receives the `TransitionBegin`s to hand back
/// through [`LayoutPresentation::began`].
/// One ordinary write for a changed settled window (ADR-0044 §1): the
/// size→pos→size protocol is unchanged — only the write intent differs. An
/// `Animated` intent leaves the enhanced-UI no-animation guard off so the
/// application tweens the frame over its measured bound, and stamps the
/// report's transition kind so the engine host arms the bounded
/// reconciliation exemption around the tween (ADR-0044 §4).
#[allow(clippy::too_many_arguments)]
fn write_changed_window(
    window_id: WindowId,
    effect: LayoutEffect,
    title: Option<&str>,
    reason: LayoutWindowReason,
    mismatch_retry: Option<MismatchRetryContext>,
    transition: FrameTransition,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) {
    if let Some(mismatch) = mismatch_retry {
        report_frame_mismatch(
            diagnostics,
            window_id,
            effect,
            mismatch.live_frame,
            mismatch.limits,
            mismatch.streak,
            report,
        );
    }
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = apply_effect(
        window_id,
        WriteIntent {
            title,
            kind: transition.kind,
        },
        effect,
        writer,
        diagnostics,
        standins,
        report,
    );
    let accepted = result.is_ok();
    let status = match result {
        Ok(()) => {
            report.accepted_windows.push(window_id);
            LayoutWindowStatus::Written(reason)
        }
        Err(error) => LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: error.to_string(),
        },
    };
    report.window_results.push(LayoutWindowReport {
        window_id,
        transition,
        status,
    });
    // The gate reads the remembered effect the preview saw: the landing has
    // not touched this window's record yet.
    let keeps_parked_proxy =
        !accepted && memory.parks_real_window(window_id) && !effect.parks_real_window();
    if !keeps_parked_proxy {
        memory.record_applied(window_id, effect);
    }
}

pub fn apply_settled_preview_with_transitions(
    preview: SettledPreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };
    report.errors += preview.fact_read_errors;
    let mut begins = Vec::new();
    // The still-present real-window frames this pass read (ADR-0044 §1):
    // entries whose effect keeps the real window visible, at their live
    // frames. Parked and proxy entries leave the screen and hold no frame
    // that can collide.
    let present = PresentFrames::from_iter(preview.entries.iter().filter_map(|entry| {
        match (entry.effect, entry.transition.from) {
            (LayoutEffect::PlaceRealWindow(_), Some(from)) => Some((entry.window_id, from)),
            _ => None,
        }
    }));

    for entry in preview.entries {
        let SettledPreviewEntry {
            window_id,
            effect,
            transition,
            changed: _,
            had_previous: _,
            action,
        } = entry;
        match action {
            SettledDiffAction::Write {
                title,
                reason,
                mismatch_retry,
            } => match presentation.decide(window_id, effect, transition.from, &facts, &present) {
                PresentationDecision::Hold => {
                    // The window is animating toward this same target;
                    // writing it would fight its stand-in's timeline. The
                    // write happens when the timeline finishes.
                    report.skipped += 1;
                    report.window_results.push(LayoutWindowReport {
                        window_id,
                        transition,
                        status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                    });
                }
                PresentationDecision::Begin { from, running } => {
                    if !running {
                        // ADR-0021 enter order: cover first, then park once,
                        // so the cover may leave the old rect without
                        // exposing the real window (ticket 07 semantics
                        // generalized to command transitions).
                        let to = effect.frame();
                        let aspect = if to.size.height > 0.0 {
                            to.size.width / to.size.height
                        } else {
                            1.0
                        };
                        standins.present(window_id, from, StandInContent::Snapshot(None));
                        standins.register_snapshot(
                            window_id,
                            SnapshotTarget {
                                target_aspect_ratio: aspect,
                                best_capture_size: to.size,
                            },
                        );
                        let park_at = calculate_offscreen_rect(
                            from.size,
                            facts.screen_bounds,
                            facts.offscreen_corner,
                        );
                        match writer.park(window_id, park_at) {
                            Ok(()) => {
                                begins.push(TransitionBegin {
                                    window_id,
                                    from,
                                    effect,
                                });
                            }
                            Err(error) => {
                                // The cover stays over the window where it
                                // is; no timeline starts, and the next
                                // reconcile converges the container.
                                emit_window_error(
                                    diagnostics,
                                    "transition park write refused",
                                    window_id,
                                    error.to_string(),
                                    title.as_deref(),
                                );
                                report.errors += 1;
                            }
                        }
                    } else {
                        // Already animating toward a new target: re-target
                        // from the stand-in's current rect without parking
                        // again — the real window is already offscreen.
                        begins.push(TransitionBegin {
                            window_id,
                            from,
                            effect,
                        });
                    }
                }
                PresentationDecision::Write => {
                    write_changed_window(
                        window_id,
                        effect,
                        title.as_deref(),
                        reason,
                        mismatch_retry,
                        transition,
                        writer,
                        diagnostics,
                        standins,
                        memory,
                        &mut report,
                    );
                }
                PresentationDecision::WriteAnimated => {
                    // ADR-0044 §1: the same ordinary write with animation
                    // intent — the platform leaves the enhanced-UI guard off
                    // so the application tweens, and the stamped transition
                    // kind arms the bounded reconciliation exemption
                    // (ADR-0044 §4) in the engine host.
                    write_changed_window(
                        window_id,
                        effect,
                        title.as_deref(),
                        reason,
                        mismatch_retry,
                        FrameTransition {
                            kind: TransitionKind::Animated,
                            ..transition
                        },
                        writer,
                        diagnostics,
                        standins,
                        memory,
                        &mut report,
                    );
                }
            },
            SettledDiffAction::SettleInPlace {
                needs_standin_settle,
                state_label,
            } => {
                if needs_standin_settle {
                    prepare_effect(window_id, effect, standins);
                    finish_effect(window_id, effect, standins);
                }
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                });
                if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), "already in place".into());
                    fields.insert("state".into(), state_label.into());
                    diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Debug,
                        "window left alone",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            SettledDiffAction::Unavailable => {
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
            }
            SettledDiffAction::Unreadable => {
                report.skipped += 1;
                report.unreadable_windows.push(window_id);
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
            }
            SettledDiffAction::Clamped {
                context,
                first_report,
            } => {
                if first_report {
                    report_clamped(
                        diagnostics,
                        window_id,
                        effect,
                        context.live_frame,
                        context.limits,
                        context.streak,
                        &mut report,
                    );
                }
                report.skipped += 1;
                report.clamped_windows.push(window_id);
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::ApplicationClamped),
                });
            }
        }
    }
    (report, begins)
}

/// Land one finished transition timeline: the two-leg write — resize at the
/// offscreen anchor, then one placement (ticket 08 semantics, the same legs
/// `ParkedLandingWriter` issues on the drag path) — followed by the stand-in
/// withdrawal (ADR-0021: write first, cover second).
///
/// Returns whether the write landed. A refusal keeps the cover up — it is the
/// only surface over the container — and leaves the remembered effect
/// untouched, so the next reconcile converges; the refusal and the retained
/// cover are both diagnosed, never silent (engineering rule 5).
// The two-leg landing's facts: window, effect, geometry, and the three
// ports it needs (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        LandingReach::Visible,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// [`land_transition_window`] for a window whose Space is no longer visible
/// (ticket 06): `AXWindows` does not list a background Space's windows, so
/// both legs go through the bounded off-Space locator. Everything else — the
/// two-leg order, the remembered effect, the cover-first withdrawal — is the
/// same landing, not a second mechanism.
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window_off_space(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        LandingReach::OffSpace,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// Which locator a landing's write legs use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandingReach {
    /// `AXWindows` enumerates the window (its Space is visible).
    Visible,
    /// The window belongs to a background Space: only the bounded off-Space
    /// locator can reach it.
    OffSpace,
}

impl LandingReach {
    fn write(
        self,
        writer: &dyn WindowWriting,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), crate::WindowWriteError> {
        match self {
            // The park leg uses the interactive park (the same instant place
            // the visible path issues through `park`).
            Self::Visible => writer.park(window_id, frame),
            Self::OffSpace => writer.place_off_space_instant(window_id, frame, false),
        }
    }

    fn place(
        self,
        writer: &dyn WindowWriting,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), crate::WindowWriteError> {
        match self {
            Self::Visible => writer.place(window_id, frame, false),
            Self::OffSpace => writer.place_off_space_instant(window_id, frame, false),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn land_transition_window_with_reach(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    reach: LandingReach,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    let target = effect.frame();
    let resize_at = calculate_offscreen_rect(target.size, screen_bounds, offscreen_corner);
    let result = reach
        .write(writer, window_id, resize_at)
        .and_then(|()| reach.place(writer, window_id, target));
    match result {
        Ok(()) => {
            finish_effect(window_id, effect, standins);
            memory.record_applied(window_id, effect);
            true
        }
        Err(error) => {
            emit_window_error(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                None,
            );
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "transition landing retained until reconcile converges",
                fields,
                BTreeMap::new(),
            ));
            false
        }
    }
}

/// One running layout animation an external fact interrupted (ticket 06).
///
/// It lives here rather than beside [`LayoutPresentation`] on purpose: that
/// module's structural guard (ADR-0042 decision 3) forbids it from naming any
/// animation-machinery type, so the stateless `InstantPresentation` gains only
/// the no-op default of [`InterruptibleLayoutPresentation`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionInterruption {
    pub window_id: WindowId,
    /// The frame the real window showed before this animation first covered
    /// it, preserved across re-targets.
    pub origin: Rect,
    /// The newest target the interrupted animation would have landed on.
    pub target: Rect,
}

/// One running layout animation the pointer's follow clock takes over
/// (ticket 07).
///
/// The timeline leaves without landing: the Split Handle gesture owns the
/// [`LayoutPresentation`] plus the interrupt hand-back: a strategy that owns
/// timelines answers what the caller needs to resolve one of them before its
/// next tick — land on the newest target (ADR-0032, no rollback) or restore
/// the pre-animation frame when that write cannot be made. The default
/// answers `None`, so the stateless implementation carries no interruption
/// knowledge.
pub trait InterruptibleLayoutPresentation: LayoutPresentation {
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        let _ = window_id;
        None
    }
}

impl InterruptibleLayoutPresentation for InstantPresentation {}

/// Apply tree geometry using only the previous layout effect projection. This
/// path is for continuous pointer interaction: it must not read live window
/// frames or constraints, and it never waits for AX readback.
pub fn apply_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let policy = OnScreenTransitionPolicy::new();
    apply_interactive_layout_with_policy(
        tree,
        screen_bounds,
        writer,
        diagnostics,
        standins,
        memory,
        &policy,
    )
}

/// One leaf window's outcome from the shared interactive geometry pass.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreviewEntry {
    pub window_id: WindowId,
    /// The effect an interactive landing would apply for this window, derived
    /// from the same cached facts the landing uses.
    pub effect: LayoutEffect,
    /// The transition an interactive landing would report for this window.
    pub transition: FrameTransition,
    /// Whether an interactive landing would write this window: its remembered
    /// effect differs from the preview effect.
    pub changed: bool,
    /// Whether the window had a remembered effect before this pass. The
    /// landing reports `TargetChanged` for a changed window with a previous
    /// effect and `InitialTarget` for one without.
    pub had_previous: bool,
}

/// The geometry part of an interactive pass, split from its write part: same
/// tree, same cached `LayoutMemory` constraints, same three-state evaluation
/// as [`apply_interactive_layout_with_policy`]. The traversal never writes a
/// window, never reads live window frames or constraints, never waits for AX
/// readback, and never touches memory (ADR-0014 §4 applies unchanged to the
/// preview path; ADR-0040 shares this pass between landing and drag preview).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<InteractivePreviewEntry>,
}

/// Compute what one interactive pass would do, without doing any of it. The
/// write target stays with the caller: the landing applies the changed
/// entries through `WindowWriting`, the drag preview feeds them to the
/// stand-in presenter instead.
pub fn preview_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    memory: &LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> InteractivePreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();
        let effect = if let Some(facts) = memory.window_facts(window_id) {
            let state = evaluate_window_state_with_frame(
                facts.limits,
                facts.live_frame,
                container_rect,
                screen_bounds,
                &tree.config,
            );
            LayoutEffect::from_state(&state)
        } else {
            match previous {
                Some(LayoutEffect::PlaceRealWindow(_)) | None => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::ParkedRealWindow { .. }) => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::SnapshotProxy {
                    offscreen_rect,
                    best_capture_size,
                    ..
                }) => LayoutEffect::SnapshotProxy {
                    proxy_rect: container_rect,
                    offscreen_rect,
                    target_aspect_ratio: if container_rect.size.height > 0.0 {
                        container_rect.size.width / container_rect.size.height
                    } else {
                        1.0
                    },
                    best_capture_size,
                },
            }
        };
        let (transition, changed, had_previous) = diff_fields(
            previous.map(LayoutEffect::frame),
            effect,
            previous,
            transition_policy,
        );
        entries.push(InteractivePreviewEntry {
            window_id,
            effect,
            transition,
            changed,
            had_previous,
        });
    }
    InteractivePreview { layouts, entries }
}

pub fn apply_interactive_layout_with_policy(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> LayoutPassReport {
    let preview = preview_interactive_layout(tree, screen_bounds, memory, transition_policy);
    apply_interactive_preview(preview, writer, diagnostics, standins, memory)
}

/// The interactive pass with the presentation strategy (ADR-0042, ticket 04):
/// the command-entry landing whose changed windows may begin transition
/// timelines — the Slot Drag MouseUp swap's path. `write_through` names the
/// windows whose presentation the pointer gesture already owns (its follow
/// covers), which are written through the caller's writer — a `ParkedLandingWriter`
/// when the gesture parked them — and never begin a second animation.
// The pass signature plus the strategy and the follow-write set; the settled
// pass carries the same list plus one parameter (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_layout_with_presentation(
    tree: &ContainerTree,
    facts: PassFacts,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    transition_policy: &dyn TransitionPolicy,
    write_through: &BTreeSet<WindowId>,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let preview = preview_interactive_layout(tree, facts.screen_bounds, memory, transition_policy);
    apply_interactive_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
        write_through,
    )
}

/// Apply an interactive preview with the presentation strategy (ADR-0042,
/// ticket 04): a changed window the strategy hands over begins a transition
/// timeline instead of being written, exactly like the settled landing's
/// begin branch — cover first, one park, the caller hands the returned
/// [`TransitionBegin`]s back through [`LayoutPresentation::began`].
///
/// Windows in `write_through` are written at once without consulting the
/// strategy: their presentation clock is already owned by the pointer gesture
/// that covered and parked them (ADR-0040 follow mode), and the caller wraps
/// `writer` in the two-leg landing writer those windows need. Every other
/// branch is the plain [`apply_interactive_preview`] landing.
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_preview_with_transitions(
    preview: InteractivePreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
    write_through: &BTreeSet<WindowId>,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };
    let mut begins = Vec::new();
    // The still-present real-window frames this pass read (ADR-0044 §1),
    // same contract as the settled pass.
    let present = PresentFrames::from_iter(preview.entries.iter().filter_map(|entry| {
        match (entry.effect, entry.transition.from) {
            (LayoutEffect::PlaceRealWindow(_), Some(from)) => Some((entry.window_id, from)),
            _ => None,
        }
    }));

    for entry in preview.entries {
        let InteractivePreviewEntry {
            window_id,
            effect,
            transition,
            changed,
            had_previous,
        } = entry;
        if !changed {
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }
        if write_through.contains(&window_id) {
            write_interactive_entry(
                window_id,
                effect,
                transition,
                had_previous,
                writer,
                diagnostics,
                standins,
                memory,
                &mut report,
            );
            continue;
        }
        match presentation.decide(window_id, effect, transition.from, &facts, &present) {
            PresentationDecision::Write | PresentationDecision::WriteAnimated => {
                // The animation-intent decision (ADR-0044 §1) is a settled
                // reflow concept; the interactive pass keeps its own write
                // entry (drag-follow, ticket 03) and never sees the
                // WindowGone reroute that produces it.
                write_interactive_entry(
                    window_id,
                    effect,
                    transition,
                    had_previous,
                    writer,
                    diagnostics,
                    standins,
                    memory,
                    &mut report,
                );
            }
            PresentationDecision::Hold => {
                // The window animates toward this same target; its write
                // happens when the timeline finishes (the settled landing's
                // hold branch, ADR-0041 ticket 02).
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                });
            }
            PresentationDecision::Begin { from, running } => {
                if running {
                    // Already animating toward a new target: re-target from
                    // the stand-in's current rect without parking again.
                    begins.push(TransitionBegin {
                        window_id,
                        from,
                        effect,
                    });
                    report.skipped += 1;
                    report.window_results.push(LayoutWindowReport {
                        window_id,
                        transition,
                        status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                    });
                    continue;
                }
                // ADR-0021 enter order: cover first, then park once, so the
                // cover may leave the old rect without exposing the real
                // window (ticket 07 semantics).
                let to = effect.frame();
                let aspect = if to.size.height > 0.0 {
                    to.size.width / to.size.height
                } else {
                    1.0
                };
                standins.present(window_id, from, StandInContent::Snapshot(None));
                standins.register_snapshot(
                    window_id,
                    SnapshotTarget {
                        target_aspect_ratio: aspect,
                        best_capture_size: to.size,
                    },
                );
                let park_at = calculate_offscreen_rect(
                    from.size,
                    facts.screen_bounds,
                    facts.offscreen_corner,
                );
                match writer.park(window_id, park_at) {
                    Ok(()) => {
                        begins.push(TransitionBegin {
                            window_id,
                            from,
                            effect,
                        });
                    }
                    Err(error) => {
                        // The cover stays over the window where it is; no
                        // timeline starts, and the next reconcile converges
                        // the container — the settled begin branch's refusal
                        // semantics, never silent (engineering rule 5).
                        report_error(
                            diagnostics,
                            "transition park write refused",
                            window_id,
                            error.to_string(),
                            None,
                            &mut report,
                        );
                    }
                }
            }
        }
    }
    (report, begins)
}

/// One interactive entry's instant write — the pre-strategy landing verbatim.
// Mirrors the interactive preview entry plus the three ports and the report
// it needs (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
fn write_interactive_entry(
    window_id: WindowId,
    effect: LayoutEffect,
    transition: FrameTransition,
    had_previous: bool,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) {
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = apply_effect(
        window_id,
        WriteIntent {
            title: None,
            kind: transition.kind,
        },
        effect,
        writer,
        diagnostics,
        standins,
        report,
    );
    let accepted = result.is_ok();
    let status = match result {
        Ok(()) => {
            report.accepted_windows.push(window_id);
            LayoutWindowStatus::Written(if had_previous {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            })
        }
        Err(error) => LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: error.to_string(),
        },
    };
    report.window_results.push(LayoutWindowReport {
        window_id,
        transition,
        status,
    });
    if accepted {
        memory.record_applied(window_id, effect);
        memory.record_live_frame(window_id, effect.frame());
    }
}

/// Land a preview's changed entries through the real-window writer. This is
/// the interactive landing's only write target; the drag preview consumes the
/// same entries through the stand-in presenter instead (ADR-0040).
fn apply_interactive_preview(
    preview: InteractivePreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };

    for entry in preview.entries {
        if !entry.changed {
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id: entry.window_id,
                transition: entry.transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }
        report.writes += 1;
        report.written_windows.push(entry.window_id);
        let result = apply_effect(
            entry.window_id,
            WriteIntent {
                title: None,
                kind: entry.transition.kind,
            },
            entry.effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let accepted = result.is_ok();
        let status = match result {
            Ok(()) => {
                report.accepted_windows.push(entry.window_id);
                LayoutWindowStatus::Written(if entry.had_previous {
                    LayoutWindowReason::TargetChanged
                } else {
                    LayoutWindowReason::InitialTarget
                })
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        };
        report.window_results.push(LayoutWindowReport {
            window_id: entry.window_id,
            transition: entry.transition,
            status,
        });
        if accepted {
            memory.record_applied(entry.window_id, entry.effect);
            memory.record_live_frame(entry.window_id, entry.effect.frame());
        }
    }
    report
}

/// What one settled pass should do after it read a frame the already-applied
/// target does not match.
enum MismatchOutcome {
    /// Rewrite the target: this episode has progress (a new target or a new
    /// readback) or has not reached the bound yet.
    Retry(LayoutWindowReason),
    /// The application answered the same target with the same frame
    /// [`CLAMPED_RETRY_LIMIT`] times. Leave the window alone until the target
    /// or the readback changes, or the user asks for a Manual Reconcile.
    Clamped,
}

/// The per-pass facts a stalled write needs for its diagnostics and its
/// skipped-window projection.
struct MismatchReport<'a> {
    diagnostics: &'a dyn DiagnosticsReporting,
    limits: Option<WindowLimits>,
    transition: FrameTransition,
}

/// Decide and report one stalled write. Only the Maximize path still lands
/// through this: the settled path re-decided the same shape in its preview
/// (ticket 01 of ADR-0041) and its landing does the clamp accounting.
fn handle_mismatch(
    memory: &mut LayoutMemory,
    window_id: WindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    report_context: MismatchReport<'_>,
    report: &mut LayoutPassReport,
) -> MismatchOutcome {
    let MismatchReport {
        diagnostics,
        limits,
        transition,
    } = report_context;
    match memory.record_mismatch(window_id, effect, live_frame) {
        MismatchProgress::Retry { streak } => {
            report_frame_mismatch(
                diagnostics,
                window_id,
                effect,
                live_frame,
                limits,
                streak,
                report,
            );
            MismatchOutcome::Retry(LayoutWindowReason::GeometryMismatch)
        }
        MismatchProgress::Clamped { streak, first } => {
            if first {
                report_clamped(
                    diagnostics,
                    window_id,
                    effect,
                    live_frame,
                    limits,
                    streak,
                    report,
                );
            }
            report.skipped += 1;
            report.clamped_windows.push(window_id);
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::ApplicationClamped),
            });
            MismatchOutcome::Clamped
        }
    }
}

/// The one terminal line of a stalled-write episode. Later passes of the same
/// episode report nothing: the point of the bound is to stop the log noise as
/// well as the writes.
fn report_clamped(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: WindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    limits: Option<WindowLimits>,
    retry_streak: usize,
    report: &mut LayoutPassReport,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("expectedFrame".into(), format_rect(effect.frame()));
    fields.insert(
        "actualFrame".into(),
        live_frame
            .map(format_rect)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert(
        "sizeLimits".into(),
        limits
            .map(format_limits)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert("retryStreak".into(), retry_streak.to_string());
    fields.insert("giveUpReason".into(), "application-clamped".into());
    fields.insert("retryDecision".into(), "stop".into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        "window frame stays clamped after repeated writes",
        fields,
        BTreeMap::new(),
    ));
    report.errors += 1;
}

fn report_frame_mismatch(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: WindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    limits: Option<WindowLimits>,
    retry_streak: usize,
    report: &mut LayoutPassReport,
) {
    let message = if live_frame.is_none() {
        "window frame unreadable on consecutive passes"
    } else {
        "window frame not as requested on consecutive passes"
    };
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("expectedFrame".into(), format_rect(effect.frame()));
    fields.insert(
        "actualFrame".into(),
        live_frame
            .map(format_rect)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert(
        "sizeLimits".into(),
        limits
            .map(format_limits)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert("retryStreak".into(), retry_streak.to_string());
    fields.insert("giveUpReason".into(), "none".into());
    fields.insert("retryDecision".into(), "retry".into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        BTreeMap::new(),
    ));
    report.errors += 1;
}

fn format_rect(rect: Rect) -> String {
    format!(
        "{:.1},{:.1},{:.1},{:.1}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

fn format_limits(limits: WindowLimits) -> String {
    format!(
        "min:{}x{},max:{}x{}",
        format_limit(limits.min_width, limits.min_width_known),
        format_limit(limits.min_height, limits.min_height_known),
        format_limit(limits.max_width, limits.max_width_known),
        format_limit(limits.max_height, limits.max_height_known)
    )
}

fn format_limit(value: Option<f64>, known: bool) -> String {
    match value {
        Some(value) => format!("{value:.1}"),
        None if known => "none".into(),
        None => "unknown".into(),
    }
}

fn report_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: WindowId,
    reason: String,
    title: Option<&str>,
    report: &mut LayoutPassReport,
) {
    emit_window_error(diagnostics, message, window_id, reason, title);
    report.errors += 1;
}

/// Emit one window-scoped error diagnostic without touching a pass report.
/// The settled preview runs before the report exists; its fact-read errors are
/// counted in [`SettledPreview::fact_read_errors`] and the landing adds them
/// to `report.errors`, keeping the count one per emitted diagnostic.
fn emit_window_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: WindowId,
    reason: String,
    title: Option<&str>,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    if !reason.is_empty() {
        fields.insert("reason".into(), reason);
    }
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        private_fields,
    ));
}

fn report_standin_dismissal(report: &mut LayoutPassReport, window_id: WindowId) {
    if !report.standin_dismissals.contains(&window_id) {
        report.standin_dismissals.push(window_id);
    }
}

fn in_place(effect: LayoutEffect, live_frame: Option<Rect>) -> bool {
    let Some(live) = live_frame else {
        return false;
    };
    let expected = effect.frame();
    if effect.parks_real_window() {
        return (live.origin.x - expected.origin.x).abs() <= ORIGIN_TOLERANCE
            && (live.origin.y - expected.origin.y).abs() <= ORIGIN_TOLERANCE;
    }
    rectangles_within_tolerance(expected, live)
}

/// The one presentation a settled layout pass would owe one window right now.
///
/// `None` means the pass agrees the window is already where it belongs, so a
/// write issued from here would only echo. This is the same
/// `evaluate_window_state_with_frame` plus `in_place` decision `LayoutPass`
/// makes, exposed so a caller holding one window's freshly read facts can act
/// on it without running the whole pass.
///
/// The variants mirror the two shapes `LayoutEffect` can take for one window,
/// so a caller can run the same cover-then-park order the pass does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlannedWindowWrite {
    /// Put the real window at this frame; any stand-in is dismissed.
    Place(Rect),
    /// Cover the Slot with a stand-in, then park the real window offscreen.
    Cover {
        proxy: Rect,
        park_at: Rect,
        target: crate::SnapshotTarget,
    },
}

impl PlannedWindowWrite {
    /// The frame the real window is written to, used to judge its echo.
    pub const fn frame(self) -> Rect {
        match self {
            Self::Place(frame) => frame,
            Self::Cover { park_at, .. } => park_at,
        }
    }

    /// The stand-in this presentation covers the Slot with, if any.
    pub const fn cover(self) -> Option<(Rect, crate::SnapshotTarget)> {
        match self {
            Self::Place(_) => None,
            Self::Cover { proxy, target, .. } => Some((proxy, target)),
        }
    }
}

/// The write a settled pass would owe one window, from that window's own
/// limits and live frame.
///
/// `live_frame` is the frame being judged: the WindowServer's when it can
/// answer, the Accessibility frame otherwise. Judging the target against the
/// frame the write is about to replace is what makes the following settled
/// pass skip the write instead of repeating it.
pub fn planned_window_write(
    limits: WindowLimits,
    live_frame: Option<Rect>,
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> Option<PlannedWindowWrite> {
    let state =
        evaluate_window_state_with_frame(limits, live_frame, container_rect, screen_bounds, config);
    let effect = LayoutEffect::from_state(&state);
    if in_place(effect, live_frame) {
        return None;
    }
    Some(match effect {
        LayoutEffect::PlaceRealWindow(frame) => PlannedWindowWrite::Place(frame),
        LayoutEffect::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio,
            best_capture_size,
        } => PlannedWindowWrite::Cover {
            proxy: proxy_rect,
            park_at: offscreen_rect,
            target: crate::SnapshotTarget {
                target_aspect_ratio,
                best_capture_size,
            },
        },
        // `from_state` never yields this shape: the settled pass parks only
        // through `SnapshotProxy`, and `ParkedRealWindow` belongs to Maximize.
        // Keep the arm explicit so that stays true, and cover the Slot with
        // the container the write was planned for.
        LayoutEffect::ParkedRealWindow { offscreen_rect } => PlannedWindowWrite::Cover {
            proxy: container_rect,
            park_at: offscreen_rect,
            target: crate::SnapshotTarget {
                target_aspect_ratio: if container_rect.size.height > 0.0 {
                    container_rect.size.width / container_rect.size.height
                } else {
                    1.0
                },
                best_capture_size: container_rect.size,
            },
        },
    })
}

/// Whether two rectangles agree within the layout tolerances: 1pt on each
/// origin coordinate and 2pt on each size dimension. A difference exactly at
/// the tolerance counts as equal.
pub fn rectangles_within_tolerance(expected: Rect, actual: Rect) -> bool {
    (expected.origin.x - actual.origin.x).abs() <= ORIGIN_TOLERANCE
        && (expected.origin.y - actual.origin.y).abs() <= ORIGIN_TOLERANCE
        && (expected.size.width - actual.size.width).abs() <= SIZE_TOLERANCE
        && (expected.size.height - actual.size.height).abs() <= SIZE_TOLERANCE
}

#[cfg(test)]
mod tests;
