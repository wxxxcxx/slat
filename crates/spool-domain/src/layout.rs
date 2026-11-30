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
/// window's presentation from the frame the stand-in shows now. A canceled
/// gesture lands the window on the newest layout target — a cancel is not a
/// rollback (ADR-0032, ADR-0041) — and falls back to the frame the window
/// showed before the animation first covered it only when no newest target can
/// be read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FollowTakeover {
    pub window_id: WindowId,
    /// The frame the real window showed before the animation first covered
    /// it, preserved across re-targets. A canceled gesture never returns here
    /// while the layout still holds a target.
    pub origin: Rect,
}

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

    /// Ticket 07: hand `window`'s running animation to the pointer's follow
    /// clock. The timeline is dropped without landing so the gesture's
    /// per-tick presents remain the only clock on the window; `None` means
    /// there was no animation to hand over. The follow clock itself stays off
    /// the `LayoutPresentation` strategy interface (ADR-0042 decision 5): this
    /// only transfers ownership at the seam between the two clocks.
    fn take_over_for_follow(&mut self, window_id: WindowId) -> Option<FollowTakeover> {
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
mod tests {
    use super::{
        FrameTransition, LayoutEffect, LayoutMemory, LayoutPass, LayoutWindowReason,
        LayoutWindowStatus, TransitionHold, TransitionKind, TransitionPolicy, WindowTileState,
        apply_interactive_layout, apply_interactive_layout_with_presentation,
        apply_interactive_preview_with_transitions, apply_maximize_layout,
        apply_settled_layout_with_transitions, apply_settled_preview_with_transitions,
        calculate_offscreen_rect, evaluate_window_state, land_transition_window,
        land_transition_window_off_space, maximize_target_rect, preview_interactive_layout,
        preview_settled_layout, rectangles_within_tolerance,
    };
    use crate::{
        AnimationTick, ContainerNode, ContainerTree, DiagnosticEvent, DiagnosticLevel,
        DiagnosticsReporting, DisplayId, InstantPresentation, LayoutConfig, LayoutPadding,
        LayoutPresentation, LiveWindow, OffscreenCorner, OnScreenTransitionPolicy, PassFacts,
        PassOrigin, Point, PresentFrames, PresentationBegin, PresentationDecision, ProcessId,
        ReadError, Rect, Size, SnapshotTarget, StandIn, StandInContent, StandInPresenter, Window,
        WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading, WindowWriteError,
        WindowWriting,
    };
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use crate::LAYOUT_TRANSITION_ECHO_EXEMPTION;

    #[derive(Default)]
    struct DesktopState {
        windows: HashMap<WindowId, LiveWindow>,
        limits: HashMap<WindowId, WindowLimits>,
        writes: Vec<(WindowId, Rect)>,
        animated_writes: Vec<(WindowId, Rect)>,
        /// Writes that went through the bounded off-Space locator, so a test
        /// can tell a background-Space landing from the ordinary one.
        off_space_writes: Vec<(WindowId, Rect)>,
        events: Vec<String>,
        reject_writes: bool,
        rejected_window: Option<WindowId>,
        clamped_width: Option<f64>,
        unreadable_frame: bool,
        unreadable_limits: bool,
        unreadable_window_for: Option<WindowId>,
        /// The WindowServer's frame per window, injected to contradict — or
        /// confirm — what the AX snapshot echoes. Absent means unreadable,
        /// the production fake's default.
        window_server_frames: HashMap<WindowId, Rect>,
        /// How often the settled pass asked for the compositor's frame.
        compositor_reads: usize,
    }

    struct FakeDesktop(Rc<RefCell<DesktopState>>);

    impl WindowReading for FakeDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(self
                .0
                .borrow()
                .windows
                .values()
                .map(|live| live.window.clone())
                .collect())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            self.0
                .borrow_mut()
                .events
                .push(format!("read:frame:{}", window_id.0));
            let world = self.0.borrow();
            if world.unreadable_window_for == Some(window_id) {
                return Err(ReadError::Unavailable(
                    "synthetic live-window refusal".into(),
                ));
            }
            Ok(world.windows.get(&window_id).cloned().map(|mut live| {
                if world.unreadable_frame {
                    live.frame = None;
                }
                live
            }))
        }

        fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
            self.0
                .borrow_mut()
                .events
                .push(format!("read:limits:{}", window_id.0));
            let world = self.0.borrow();
            if world.unreadable_limits {
                return Err(ReadError::Unavailable("synthetic limits refusal".into()));
            }
            Ok(world
                .limits
                .get(&window_id)
                .copied()
                .unwrap_or(WindowLimits::unconstrained()))
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
            let mut world = self.0.borrow_mut();
            world.compositor_reads += 1;
            world.window_server_frames.get(&window_id).copied()
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    struct FakeWriter(Rc<RefCell<DesktopState>>);

    impl WindowWriting for FakeWriter {
        fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
            let mut state = self.0.borrow_mut();
            state.animated_writes.push((window_id, frame));
            state.writes.push((window_id, frame));
            state.events.push(format!("animated-write:{}", window_id.0));
            let mut applied = frame;
            if let Some(width) = state.clamped_width {
                applied.size.width = width;
            }
            state.windows.get_mut(&window_id).unwrap().frame = Some(applied);
            Ok(())
        }

        fn place_interactive_animated(
            &self,
            window_id: WindowId,
            frame: Rect,
        ) -> Result<(), WindowWriteError> {
            self.place_animated(window_id, frame)
        }

        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let mut state = self.0.borrow_mut();
            state.writes.push((window_id, frame));
            state.events.push(format!("write:{}", window_id.0));
            if state.reject_writes || state.rejected_window == Some(window_id) {
                return Err(WindowWriteError::Platform("synthetic refusal".into()));
            }
            let mut applied = frame;
            if let Some(width) = state.clamped_width {
                applied.size.width = width;
            }
            state.windows.get_mut(&window_id).unwrap().frame = Some(applied);
            Ok(())
        }

        fn place_off_space(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let mut state = self.0.borrow_mut();
            state.off_space_writes.push((window_id, frame));
            state.writes.push((window_id, frame));
            state
                .events
                .push(format!("off-space-write:{}", window_id.0));
            if state.reject_writes || state.rejected_window == Some(window_id) {
                return Err(WindowWriteError::Platform("synthetic refusal".into()));
            }
            let mut applied = frame;
            if let Some(width) = state.clamped_width {
                applied.size.width = width;
            }
            state.windows.get_mut(&window_id).unwrap().frame = Some(applied);
            Ok(())
        }

        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingDiagnostics {
        enabled_debug: bool,
        events: RefCell<Vec<DiagnosticEvent>>,
    }

    impl DiagnosticsReporting for RecordingDiagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug || self.enabled_debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.events.borrow_mut().push(event);
        }
    }

    #[derive(Default)]
    struct RecordingStandIns {
        state: Option<Rc<RefCell<DesktopState>>>,
        presentations: RefCell<Vec<(WindowId, Rect, StandInContent)>>,
        dismissals: RefCell<Vec<WindowId>>,
    }

    impl RecordingStandIns {
        fn attached(state: Rc<RefCell<DesktopState>>) -> Self {
            Self {
                state: Some(state),
                ..Self::default()
            }
        }

        fn note(&self, event: impl Into<String>) {
            if let Some(state) = &self.state {
                state.borrow_mut().events.push(event.into());
            }
        }
    }

    impl StandInPresenter for RecordingStandIns {
        fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
            self.note(format!("standin:present:{}", stand_in.0));
            self.presentations
                .borrow_mut()
                .push((stand_in, rect, content));
        }

        fn dismiss(&mut self, stand_in: StandIn) {
            self.note(format!("standin:dismiss:{}", stand_in.0));
            self.dismissals.borrow_mut().push(stand_in);
        }

        fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
            let _ = target;
            self.note(format!("standin:snapshot:{}", stand_in.0));
        }
    }

    struct Fixture {
        tree: ContainerTree,
        desktop: FakeDesktop,
        writer: FakeWriter,
        diagnostics: RecordingDiagnostics,
        standins: RecordingStandIns,
        state: Rc<RefCell<DesktopState>>,
        screen: Rect,
    }

    #[derive(Default)]
    struct RecordingTransitionPolicy {
        calls: RefCell<Vec<(Option<Rect>, Rect)>>,
    }

    impl TransitionPolicy for RecordingTransitionPolicy {
        fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
            self.calls.borrow_mut().push((from, to));
            FrameTransition {
                from,
                to,
                kind: TransitionKind::Instant,
            }
        }
    }

    fn fixture(window_id: WindowId, limits: WindowLimits) -> Fixture {
        fixture_for(&[window_id], limits)
    }

    fn fixture_for(window_ids: &[WindowId], limits: WindowLimits) -> Fixture {
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let config = LayoutConfig {
            space_padding: LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            container_padding: 6.0,
            // Existing layout assertions describe the instant baseline; the
            // animated policy has its own dedicated tests below.
            window_frame_animation: false,
            ..LayoutConfig::default()
        };
        let mut tree = ContainerTree::new(config);
        tree.insert_dwindle(window_ids, screen);
        let state = Rc::new(RefCell::new(DesktopState::default()));
        for window_id in window_ids {
            state
                .borrow_mut()
                .windows
                .insert(*window_id, live_window(*window_id));
            state.borrow_mut().limits.insert(*window_id, limits);
        }
        Fixture {
            tree,
            desktop: FakeDesktop(state.clone()),
            writer: FakeWriter(state.clone()),
            diagnostics: RecordingDiagnostics::default(),
            standins: RecordingStandIns::attached(state.clone()),
            state,
            screen,
        }
    }

    fn live_window(window_id: WindowId) -> LiveWindow {
        LiveWindow {
            window: Window {
                id: window_id,
                pid: ProcessId(999),
                app_name: Some("Synthetic".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            },
            frame: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            title: Some("Synthetic".into()),
            subrole: Some(["AX", "StandardWindow"].concat()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn run(fixture: &mut Fixture, memory: &mut LayoutMemory) -> super::LayoutPassReport {
        let facts = PassFacts {
            origin: PassOrigin::Background,
            screen_bounds: fixture.screen,
            offscreen_corner: fixture.tree.config.offscreen_corner,
        };
        let mut presentation = InstantPresentation;
        apply_settled_layout_with_transitions(
            &fixture.tree,
            facts,
            &fixture.desktop,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            memory,
            &mut presentation,
            Instant::now(),
        )
        .0
    }

    #[test]
    fn normal_state_places_the_real_window_at_the_container_rect() {
        let id = WindowId(5_200_001);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(100.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        let container = Rect::new(12.0, 12.0, 976.0, 776.0);
        assert_eq!(fixture.state.borrow().writes, vec![(id, container)]);
        assert_eq!(report.writes, 1);
        assert_eq!(fixture.state.borrow().windows[&id].frame, Some(container));
    }

    #[test]
    fn a_first_reconcile_skips_a_window_already_at_its_target_frame() {
        let id = WindowId(5_200_014);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(target);
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 0);
        assert_eq!(report.skipped, 1);
        assert!(fixture.state.borrow().writes.is_empty());
        assert!(fixture.standins.dismissals.borrow().contains(&id));
        assert_eq!(report.window_results.len(), 1);
        let result = &report.window_results[0];
        assert_eq!(result.transition.from, Some(target));
        assert_eq!(result.transition.to, target);
        assert_eq!(result.transition.kind, TransitionKind::Instant);
        assert_eq!(
            result.status,
            LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget)
        );
    }

    #[test]
    fn settled_layout_uses_the_injected_transition_policy() {
        let id = WindowId(5_200_017);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(target);
        let policy = RecordingTransitionPolicy::default();
        let mut memory = LayoutMemory::default();

        let report = LayoutPass::new(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &policy,
        )
        .apply(&mut memory);

        assert_eq!(policy.calls.borrow().as_slice(), &[(Some(target), target)]);
        assert_eq!(
            report.window_results[0].transition.kind,
            TransitionKind::Instant
        );
    }

    #[test]
    fn layout_report_contains_only_mismatched_windows_in_the_write_projection() {
        let settled = WindowId(5_200_015);
        let displaced = WindowId(5_200_016);
        let mut fixture = fixture_for(&[settled, displaced], WindowLimits::unconstrained());
        let layouts = fixture.tree.compute_layout(fixture.screen);
        let settled_leaf = fixture.tree.find_leaf(settled).unwrap().0;
        let displaced_leaf = fixture.tree.find_leaf(displaced).unwrap().0;
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&settled)
            .unwrap()
            .frame = Some(layouts[&settled_leaf]);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&displaced)
            .unwrap()
            .frame = Some(Rect::new(400.0, 300.0, 200.0, 100.0));
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.window_results.len(), 2);
        assert_eq!(report.written_windows, vec![displaced]);
        let settled_report = report
            .window_results
            .iter()
            .find(|result| result.window_id == settled)
            .unwrap();
        let displaced_report = report
            .window_results
            .iter()
            .find(|result| result.window_id == displaced)
            .unwrap();
        assert_eq!(
            settled_report.status,
            LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget)
        );
        assert_eq!(
            displaced_report.status,
            LayoutWindowStatus::Written(LayoutWindowReason::InitialTarget)
        );
        assert_eq!(
            displaced_report.transition.from,
            Some(Rect::new(400.0, 300.0, 200.0, 100.0))
        );
        assert_eq!(displaced_report.transition.to, layouts[&displaced_leaf]);
        assert_eq!(displaced_report.transition.kind, TransitionKind::Instant);
    }

    #[test]
    fn layout_report_still_describes_a_window_whose_facts_disappeared() {
        let settled = WindowId(5_200_018);
        let vanished = WindowId(5_200_019);
        let mut fixture = fixture_for(&[settled, vanished], WindowLimits::unconstrained());
        fixture.state.borrow_mut().windows.remove(&vanished);
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        let vanished_report = report
            .window_results
            .iter()
            .find(|result| result.window_id == vanished)
            .expect("every tree leaf remains visible in the layout result");
        assert_eq!(vanished_report.transition.from, None);
        assert_eq!(
            vanished_report.status,
            LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable)
        );
        assert!(!report.written_windows.contains(&vanished));
        assert!(
            report.unreadable_windows.is_empty(),
            "a readable absent window is not a facts-read failure"
        );
    }

    #[test]
    fn layout_report_separates_unreadable_facts_from_absent_windows() {
        let readable = WindowId(5_200_020);
        let unreadable = WindowId(5_200_021);
        let mut fixture = fixture_for(&[readable, unreadable], WindowLimits::unconstrained());
        fixture.state.borrow_mut().unreadable_window_for = Some(unreadable);
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.unreadable_windows, vec![unreadable]);
        assert!(
            !report.written_windows.contains(&unreadable),
            "the pass must not write a window whose facts it could not read"
        );
        let unreadable_report = report
            .window_results
            .iter()
            .find(|result| result.window_id == unreadable)
            .expect("the skipped window remains in the diff projection");
        assert_eq!(
            unreadable_report.status,
            LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable)
        );
    }

    #[test]
    fn interactive_layout_uses_cached_limits_for_standin_transitions() {
        let id = WindowId(5_200_010);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        let initial_screen = fixture.screen;
        run(&mut fixture, &mut memory);
        assert!(fixture.standins.presentations.borrow().is_empty());
        fixture.standins.dismissals.borrow_mut().clear();

        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
        apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert!(matches!(
            fixture.standins.presentations.borrow().last(),
            Some((window_id, _, StandInContent::Snapshot(None))) if *window_id == id
        ));

        fixture.screen = initial_screen;
        fixture.state.borrow_mut().events.clear();
        apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);
        let events = fixture.state.borrow().events.clone();
        let place = events
            .iter()
            .position(|event| event == "write:5200010")
            .expect("interactive restore wrote the real window");
        let dismiss = events
            .iter()
            .position(|event| event == "standin:dismiss:5200010")
            .expect("interactive restore dismissed the stand-in");
        assert!(
            place < dismiss,
            "interactive reveal-first ordering: {events:?}"
        );
        assert_eq!(
            fixture.state.borrow().windows[&id].frame,
            Some(Rect::new(12.0, 12.0, 976.0, 776.0))
        );
    }

    #[test]
    fn an_interactive_restore_refusal_keeps_the_standin() {
        let id = WindowId(5_200_012);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        let initial_screen = fixture.screen;
        run(&mut fixture, &mut memory);
        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
        apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        fixture.standins.dismissals.borrow_mut().clear();
        fixture.state.borrow_mut().rejected_window = Some(id);

        fixture.screen = initial_screen;
        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert_eq!(report.errors, 1);
        assert!(fixture.standins.dismissals.borrow().is_empty());
    }

    #[test]
    fn an_interactive_layout_refusal_is_not_an_accepted_write() {
        let id = WindowId(5_200_011);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        fixture.state.borrow_mut().rejected_window = Some(id);
        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);

        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert_eq!(report.written_windows, vec![id]);
        assert!(report.accepted_windows.is_empty());
        assert_eq!(report.errors, 1);
    }

    /// Ticket 08: the interactive landing (drag MouseUp, Slot Drag commit)
    /// shares the tiled policy, so its preview transitions are instant even
    /// when both endpoints are on-screen and `windowFrameAnimation` is on.
    #[test]
    fn an_interactive_preview_never_carries_application_animation() {
        let ids = [WindowId(5_200_050), WindowId(5_200_051)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        fixture.tree.config.window_frame_animation = true;
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

        let policy = OnScreenTransitionPolicy::new();
        let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);
        assert!(!preview.entries.is_empty());
        assert!(
            preview
                .entries
                .iter()
                .all(|entry| entry.transition.kind == TransitionKind::Instant),
            "the interactive tiled path never asks the application to animate"
        );
    }

    /// The shared geometry pass must predict the landing exactly: same tree,
    /// same cached constraints, so the drag preview's frames and the landing's
    /// written frames agree window for window (follow-resize ticket 01).
    #[test]
    fn preview_traversal_matches_the_following_interactive_landing() {
        let ids = [
            WindowId(5_200_040),
            WindowId(5_200_041),
            WindowId(5_200_042),
        ];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        // One drag tick: shift the root split's ratio like a handle drag does.
        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

        let policy = OnScreenTransitionPolicy::new();
        let memory_before = memory.clone();
        fixture.state.borrow_mut().events.clear();
        let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);

        // The preview is pure: no live reads, no writes, no presentations, and
        // the memory the landing will start from is untouched.
        assert!(
            fixture.state.borrow().events.is_empty(),
            "preview must not read live facts: {:?}",
            fixture.state.borrow().events
        );
        assert!(fixture.standins.presentations.borrow().is_empty());
        assert_eq!(memory, memory_before);

        assert!(!preview.entries.is_empty());
        let changed: Vec<_> = preview
            .entries
            .iter()
            .filter(|entry| entry.changed)
            .map(|entry| entry.window_id)
            .collect();
        assert!(
            !changed.is_empty(),
            "a ratio change must move at least one container"
        );

        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert_eq!(
            report.written_windows, changed,
            "landing writes the preview's changed set in tree order"
        );
        let writes = fixture.state.borrow().writes.clone();
        for entry in &preview.entries {
            if !entry.changed {
                assert!(!report.written_windows.contains(&entry.window_id));
                continue;
            }
            match entry.effect {
                LayoutEffect::PlaceRealWindow(frame) => assert!(
                    writes.contains(&(entry.window_id, frame)),
                    "landing must write the preview frame {frame:?} for {:?}; wrote {writes:?}",
                    entry.window_id
                ),
                LayoutEffect::SnapshotProxy { proxy_rect, .. } => assert!(
                    fixture
                        .standins
                        .presentations
                        .borrow()
                        .iter()
                        .any(|(window_id, rect, _)| *window_id == entry.window_id
                            && *rect == proxy_rect),
                    "landing must present the preview proxy rect {proxy_rect:?} for {:?}",
                    entry.window_id
                ),
                // A parked effect never starts an interactive pass: the
                // landing turns a remembered park back into a place.
                LayoutEffect::ParkedRealWindow { .. } => {
                    panic!("interactive landing never parks off a cached preview")
                }
            }
            let status = &report
                .window_results
                .iter()
                .find(|result| result.window_id == entry.window_id)
                .unwrap()
                .status;
            assert_eq!(
                status,
                &LayoutWindowStatus::Written(if entry.had_previous {
                    LayoutWindowReason::TargetChanged
                } else {
                    LayoutWindowReason::InitialTarget
                })
            );
        }

        // After the landing converged, the same pass previews as unchanged and
        // the next landing writes nothing.
        let settled_preview =
            preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);
        assert!(settled_preview.entries.iter().all(|entry| !entry.changed));
        fixture.state.borrow_mut().writes.clear();
        let settled_report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert_eq!(settled_report.writes, 0);
        assert_eq!(settled_report.skipped, settled_preview.entries.len());
        assert!(fixture.state.borrow().writes.is_empty());
    }

    /// The settled and the interactive traversals share one geometry: for the
    /// same layout change, both previews produce the same changed set in the
    /// same tree order and the same target effect per window — the two-sinks
    /// one-geometry guarantee generalized to the settled path (#117 ticket
    /// 01). The settled traversal reads live facts (that read is its job), so
    /// it runs first; it records no remembered effect, so the interactive
    /// preview still diffs from the same memory state.
    #[test]
    fn settled_preview_matches_the_interactive_preview_for_the_same_layout_change() {
        let ids = [
            WindowId(5_200_070),
            WindowId(5_200_071),
            WindowId(5_200_072),
        ];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        // One drag tick: shift the root split's ratio like a handle drag does.
        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

        let policy = OnScreenTransitionPolicy::new();
        let settled = preview_settled_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.diagnostics,
            &mut memory,
            &policy,
            Instant::now(),
        );
        let interactive =
            preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);

        assert_eq!(settled.entries.len(), interactive.entries.len());
        let settled_changed: Vec<_> = settled
            .entries
            .iter()
            .filter(|entry| entry.changed)
            .map(|entry| entry.window_id)
            .collect();
        let interactive_changed: Vec<_> = interactive
            .entries
            .iter()
            .filter(|entry| entry.changed)
            .map(|entry| entry.window_id)
            .collect();
        assert_eq!(
            settled_changed, interactive_changed,
            "the two traversals must agree on which windows moved"
        );
        assert!(
            !settled_changed.is_empty(),
            "a ratio change must move at least one container"
        );

        let interactive_effects: HashMap<_, _> = interactive
            .entries
            .iter()
            .map(|entry| (entry.window_id, entry.effect))
            .collect();
        for entry in &settled.entries {
            assert_eq!(
                interactive_effects.get(&entry.window_id),
                Some(&entry.effect),
                "settled and interactive previews must project the same target effect for {:?}",
                entry.window_id
            );
        }
    }

    /// The interactive landing with the presentation strategy (ticket 04):
    /// a changed on-screen window is covered at its remembered frame, parks
    /// once, and is handed over as a `TransitionBegin` — the Slot Drag
    /// MouseUp commit's slide into the new slot — instead of being written.
    #[test]
    fn the_interactive_transition_landing_covers_parks_and_hands_over_without_writing() {
        let ids = [WindowId(5_200_110), WindowId(5_200_111)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        // The remembered pre-change frames: what the timeline's `from` must be.
        let before: HashMap<_, _> = fixture
            .state
            .borrow()
            .windows
            .iter()
            .filter_map(|(window_id, live)| live.frame.map(|frame| (*window_id, frame)))
            .collect();
        // One drag tick: shift the root split's ratio like a handle drag does.
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let policy = OnScreenTransitionPolicy::new();

        let (report, begins) = apply_interactive_layout_with_presentation(
            &fixture.tree,
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            &policy,
            &BTreeSet::new(),
        );

        assert_eq!(begins.len(), 2, "every changed window starts a timeline");
        for begin in &begins {
            assert_eq!(begin.from, before[&begin.window_id]);
            let park_at = calculate_offscreen_rect(
                begin.from.size,
                fixture.screen,
                fixture.tree.config.offscreen_corner,
            );
            assert!(
                fixture
                    .state
                    .borrow()
                    .writes
                    .contains(&(begin.window_id, park_at)),
                "the real window parks once at the offscreen anchor"
            );
            assert!(
                fixture.standins.presentations.borrow().iter().any(
                    |(window_id, rect, _)| *window_id == begin.window_id && *rect == begin.from
                ),
                "the cover presents the window's remembered rect first"
            );
        }
        let targets: Vec<_> = begins
            .iter()
            .map(|begin| (begin.window_id, begin.effect.frame()))
            .collect();
        for (window_id, target) in &targets {
            assert!(
                !fixture
                    .state
                    .borrow()
                    .writes
                    .contains(&(*window_id, *target)),
                "the landing defers the real write to the finished timeline"
            );
        }
        assert_eq!(report.writes, 0, "no real-window target writes this pass");
    }

    /// The interactive landing's follow hand-off: windows the pointer gesture
    /// owns (its parked covers) are written through the caller's writer — a
    /// `ParkedLandingWriter` two-leg landing in production — and never begin
    /// a second animation on top of their follow covers (ADR-0040, decision 5).
    #[test]
    fn the_interactive_transition_landing_writes_follow_windows_through() {
        let ids = [WindowId(5_200_120), WindowId(5_200_121)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        let before: HashMap<_, _> = fixture
            .state
            .borrow()
            .windows
            .iter()
            .filter_map(|(window_id, live)| live.frame.map(|frame| (*window_id, frame)))
            .collect();
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let policy = OnScreenTransitionPolicy::new();
        let write_through: BTreeSet<WindowId> = ids.iter().copied().collect();

        let (report, begins) = apply_interactive_layout_with_presentation(
            &fixture.tree,
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            &policy,
            &write_through,
        );

        assert!(begins.is_empty(), "a follow window never begins a timeline");
        assert_eq!(report.writes, 2, "the gesture's windows write through");
        let writes = fixture.state.borrow().writes.clone();
        for window_id in ids {
            let target = memory.last_applied[&window_id].frame();
            assert!(
                writes.contains(&(window_id, target)),
                "the follow window was written to its new target"
            );
            assert_ne!(
                target, before[&window_id],
                "the ratio change moved the follow window"
            );
        }
    }

    /// A window already animating retargets from the stand-in's current rect:
    /// the interactive landing re-begins its timeline without parking again —
    /// the real window is already offscreen — and the same target holds.
    #[test]
    fn the_interactive_transition_landing_retargets_running_timelines() {
        let id = WindowId(5_200_130);
        let from = Rect::new(0.0, 0.0, 100.0, 100.0);
        let target = Rect::new(200.0, 0.0, 100.0, 100.0);
        let moved_target = Rect::new(400.0, 0.0, 100.0, 100.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        // The window rests at `from` with a remembered effect pointing at
        // `target`, as if a command pass began a transition toward it.
        memory.record_applied(id, LayoutEffect::PlaceRealWindow(target));
        let active = BTreeMap::from([(
            id,
            TransitionHold {
                current_rect: Rect::new(100.0, 0.0, 100.0, 100.0),
                target,
            },
        )]);

        // The hand-built entries below carry the effect the strategy sees;
        // `preview_interactive_layout` would diff from the remembered effect
        // (no change) instead of the moved target, so hand one changed entry.
        let preview = interactive_preview(vec![interactive_entry(id, Some(from), moved_target)]);
        let (report, begins) = apply_interactive_preview_with_transitions(
            preview,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&active),
            command_pass(screen, OffscreenCorner::BottomRight),
            &BTreeSet::new(),
        );

        assert_eq!(begins.len(), 1, "the running timeline re-begins");
        assert_eq!(begins[0].from, Rect::new(100.0, 0.0, 100.0, 100.0));
        assert_eq!(begins[0].effect.frame(), moved_target);
        assert!(report.writes == 0, "the retarget defers the real write");
        let parks: Vec<_> = fixture
            .state
            .borrow()
            .writes
            .iter()
            .filter(|(window_id, _)| *window_id == id)
            .copied()
            .collect();
        assert!(
            parks.is_empty(),
            "a retarget never parks again: the window is already offscreen"
        );

        // The same target holds: no write, no second begin.
        fixture.state.borrow_mut().writes.clear();
        let preview = interactive_preview(vec![interactive_entry(id, Some(from), target)]);
        let (report, begins) = apply_interactive_preview_with_transitions(
            preview,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&active),
            command_pass(screen, OffscreenCorner::BottomRight),
            &BTreeSet::new(),
        );
        assert!(begins.is_empty(), "the unchanged target holds");
        assert_eq!(report.writes, 0);
    }

    /// With the strategy closed (Instant), the interactive landing is the
    /// plain instant write — closing the switch is structurally off for the
    /// Slot Drag commit too (ADR-0042 decision 3, ticket 04's off switch).
    #[test]
    fn the_interactive_transition_landing_writes_instantly_under_the_instant_presentation() {
        let ids = [WindowId(5_200_140), WindowId(5_200_141)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let policy = OnScreenTransitionPolicy::new();

        let (report, begins) = apply_interactive_layout_with_presentation(
            &fixture.tree,
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut InstantPresentation,
            &policy,
            &BTreeSet::new(),
        );

        assert!(begins.is_empty());
        assert_eq!(report.writes, 2);
        for window_id in ids {
            let target = memory.last_applied[&window_id].frame();
            assert!(
                fixture.state.borrow().writes.contains(&(window_id, target)),
                "the real window is written to its new target"
            );
        }
    }

    /// A refused interactive park keeps the cover up with the diagnosed
    /// refusal and no timeline — the settled begin branch's refusal
    /// semantics on the pointer-command path (engineering rule 5).
    #[test]
    fn a_refused_interactive_park_reports_and_defers_to_reconcile() {
        let ids = [WindowId(5_200_150), WindowId(5_200_151)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let policy = OnScreenTransitionPolicy::new();
        fixture.state.borrow_mut().reject_writes = true;

        let (report, begins) = apply_interactive_layout_with_presentation(
            &fixture.tree,
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            &policy,
            &BTreeSet::new(),
        );

        assert!(begins.is_empty(), "a refused park starts no timeline");
        let messages: Vec<_> = fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .map(|event| event.message.clone())
            .collect();
        let refused = messages
            .iter()
            .filter(|message| *message == "transition park write refused")
            .count();
        assert!(
            refused > 0,
            "the refusal is diagnosed, never silent: {messages:?}"
        );
        assert_eq!(
            report.errors, refused,
            "each refused park is counted exactly once — one error per emitted diagnostic"
        );
    }

    /// A settled landing under the transition directive covers and parks each
    /// changed on-screen window once, defers its write to the timeline's
    /// landing, and reports the `TransitionBegin`s — the write sink and the
    /// presentation sink split over the same diff (ADR-0041, ticket 02).
    #[test]
    fn transition_landing_covers_and_parks_changed_windows_without_writing_them() {
        let ids = [WindowId(5_200_070), WindowId(5_200_071)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        // The pre-swap live frames: what the timeline's `from` must be.
        let before: HashMap<_, _> = fixture
            .state
            .borrow()
            .windows
            .iter()
            .filter_map(|(window_id, live)| live.frame.map(|frame| (*window_id, frame)))
            .collect();
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let preview = preview_settled_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.diagnostics,
            &mut memory,
            &OnScreenTransitionPolicy::new(),
            Instant::now(),
        );
        assert_eq!(
            preview.entries.iter().filter(|entry| entry.changed).count(),
            2,
            "a ratio change moves both leaves of the split"
        );
        let targets: HashMap<_, _> = preview
            .entries
            .iter()
            .map(|entry| (entry.window_id, entry.effect.frame()))
            .collect();

        let (report, begins) = apply_settled_preview_with_transitions(
            preview,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        );

        assert_eq!(begins.len(), 2, "every changed window starts a timeline");
        for begin in &begins {
            assert_eq!(begin.from, before[&begin.window_id]);
            assert_eq!(begin.effect.frame(), targets[&begin.window_id]);
            let park_at = calculate_offscreen_rect(
                begin.from.size,
                fixture.screen,
                fixture.tree.config.offscreen_corner,
            );
            assert!(
                fixture
                    .state
                    .borrow()
                    .writes
                    .contains(&(begin.window_id, park_at)),
                "the real window parks once at the offscreen anchor"
            );
            assert!(
                fixture.standins.presentations.borrow().iter().any(
                    |(window_id, rect, _)| *window_id == begin.window_id && *rect == begin.from
                ),
                "the cover presents the window's live rect first"
            );
        }
        let targets: Vec<_> = begins
            .iter()
            .map(|begin| (begin.window_id, begin.effect.frame()))
            .collect();
        for (window_id, target) in targets {
            assert!(
                !fixture.state.borrow().writes.contains(&(window_id, target)),
                "the landing defers the real write to the finished timeline"
            );
        }
        assert_eq!(report.writes, 0, "no real-window target writes this pass");
        assert!(
            !memory.last_applied.contains_key(&WindowId(5_200_070))
                || memory.last_applied[&WindowId(5_200_070)].frame()
                    == before[&WindowId(5_200_070)],
            "the remembered effect stays the pre-swap one until the landing"
        );
    }

    /// With the transition switch off, the same landing writes instantly —
    /// off is a real off, not a downgrade to the app-side animation.
    #[test]
    fn a_disabled_directive_writes_every_changed_window_instantly() {
        let ids = [WindowId(5_200_080), WindowId(5_200_081)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
            panic!("dwindle root is a split");
        };
        let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
        fixture
            .tree
            .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
        let preview = preview_settled_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.diagnostics,
            &mut memory,
            &OnScreenTransitionPolicy::new(),
            Instant::now(),
        );

        let (report, begins) = apply_settled_preview_with_transitions(
            preview,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut InstantPresentation,
            command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        );

        assert!(begins.is_empty());
        assert_eq!(report.writes, 2);
        for entry in report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
        {
            let target = memory.last_applied[&entry.window_id].frame();
            assert!(
                fixture
                    .state
                    .borrow()
                    .writes
                    .contains(&(entry.window_id, target)),
                "the real window is written to its new target"
            );
        }
    }

    /// A hand-built preview entry for the decision-level tests below.
    fn write_entry(
        window_id: WindowId,
        from: Option<Rect>,
        to: Rect,
    ) -> super::SettledPreviewEntry {
        super::SettledPreviewEntry {
            window_id,
            effect: LayoutEffect::PlaceRealWindow(to),
            transition: FrameTransition {
                from,
                to,
                kind: TransitionKind::Instant,
            },
            changed: true,
            had_previous: true,
            action: super::SettledDiffAction::Write {
                title: None,
                reason: LayoutWindowReason::TargetChanged,
                mismatch_retry: None,
            },
        }
    }

    fn hand_preview(entries: Vec<super::SettledPreviewEntry>) -> super::SettledPreview {
        super::SettledPreview {
            layouts: HashMap::new(),
            entries,
            fact_read_errors: 0,
        }
    }

    /// A hand-built interactive entry for the decision-level tests below.
    fn interactive_entry(
        window_id: WindowId,
        from: Option<Rect>,
        to: Rect,
    ) -> super::InteractivePreviewEntry {
        super::InteractivePreviewEntry {
            window_id,
            effect: LayoutEffect::PlaceRealWindow(to),
            transition: FrameTransition {
                from,
                to,
                kind: TransitionKind::Instant,
            },
            changed: true,
            had_previous: true,
        }
    }

    fn interactive_preview(
        entries: Vec<super::InteractivePreviewEntry>,
    ) -> super::InteractivePreview {
        super::InteractivePreview {
            layouts: HashMap::new(),
            entries,
        }
    }

    /// A presentation for the landing tests: the production decision body
    /// over hand-built holds — the state the scheduler would supply in
    /// production.
    struct ScriptedPresentation {
        active: BTreeMap<WindowId, TransitionHold>,
    }

    impl LayoutPresentation for ScriptedPresentation {
        fn decide(
            &mut self,
            window_id: WindowId,
            effect: LayoutEffect,
            from: Option<Rect>,
            pass: &PassFacts,
            _: &PresentFrames,
        ) -> PresentationDecision {
            super::transition_decision(
                effect,
                from,
                self.active.get(&window_id).copied(),
                pass.origin.begins_layout_animation(),
                pass.screen_bounds,
            )
        }

        fn began(&mut self, _: &[PresentationBegin]) {}

        fn animated_windows(&self) -> std::collections::BTreeSet<WindowId> {
            self.active.keys().copied().collect()
        }

        fn is_idle(&self) -> bool {
            self.active.is_empty()
        }

        fn advance(&mut self, _: u32) -> Vec<AnimationTick> {
            Vec::new()
        }

        fn abandon(&mut self, _: WindowId) {}

        fn abandon_all(&mut self) {}
    }

    fn animated(active: &BTreeMap<WindowId, TransitionHold>) -> ScriptedPresentation {
        ScriptedPresentation {
            active: active.clone(),
        }
    }

    fn command_pass(screen: Rect, offscreen_corner: OffscreenCorner) -> PassFacts {
        PassFacts {
            origin: PassOrigin::Command,
            screen_bounds: screen,
            offscreen_corner,
        }
    }

    /// ADR-0042 decision 3, as a structural fact: the instant presentation's
    /// module must not name any transition-machinery type — closing the
    /// switch makes the animation path type-unreachable, not merely empty.
    #[test]
    fn the_instant_presentation_module_carries_no_transition_knowledge() {
        let source = include_str!("layout_presentation.rs");
        assert!(
            !source.to_lowercase().contains("transition"),
            "the instant presentation module must not reference transition types"
        );
    }

    /// A window already animating toward the same target is held: no write,
    /// no second park, no second begin.
    #[test]
    fn a_held_window_is_left_to_its_running_timeline() {
        let id = WindowId(5_200_090);
        let from = Rect::new(0.0, 0.0, 100.0, 100.0);
        let target = Rect::new(200.0, 0.0, 100.0, 100.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let active = BTreeMap::from([(
            id,
            super::TransitionHold {
                current_rect: Rect::new(150.0, 0.0, 100.0, 100.0),
                target,
            },
        )]);

        let (report, begins) = apply_settled_preview_with_transitions(
            hand_preview(vec![write_entry(id, Some(from), target)]),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&active),
            command_pass(screen, OffscreenCorner::BottomRight),
        );

        assert!(begins.is_empty());
        assert_eq!(report.writes, 0);
        assert_eq!(report.skipped, 1);
        assert!(fixture.state.borrow().writes.is_empty());
    }

    /// A running window whose target moved re-begins from the stand-in's
    /// current rect without parking again — the real window is already
    /// offscreen (the scheduler redirects that re-begin from its current
    /// progress over half the duration; ticket 03).
    #[test]
    fn a_moved_target_rebegins_from_the_hold_rect_without_reparking() {
        let id = WindowId(5_200_091);
        let from = Rect::new(0.0, 0.0, 100.0, 100.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let current = Rect::new(150.0, 0.0, 100.0, 100.0);
        let active = BTreeMap::from([(
            id,
            super::TransitionHold {
                current_rect: current,
                target: Rect::new(200.0, 0.0, 100.0, 100.0),
            },
        )]);

        let (_, begins) = apply_settled_preview_with_transitions(
            hand_preview(vec![write_entry(
                id,
                Some(from),
                Rect::new(300.0, 0.0, 100.0, 100.0),
            )]),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&active),
            command_pass(screen, OffscreenCorner::BottomRight),
        );

        assert_eq!(begins.len(), 1);
        assert_eq!(begins[0].from, current);
        assert!(fixture.state.borrow().writes.is_empty(), "no re-park");
    }

    /// An off-screen endpoint is never a tween: the window writes instantly
    /// through the ordinary park/place semantics.
    #[test]
    fn an_off_screen_target_writes_instantly_under_the_directive() {
        let id = WindowId(5_200_092);
        let from = Rect::new(0.0, 0.0, 100.0, 100.0);
        let off_screen = Rect::new(5000.0, 0.0, 100.0, 100.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();

        let (_, begins) = apply_settled_preview_with_transitions(
            hand_preview(vec![write_entry(id, Some(from), off_screen)]),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            command_pass(screen, OffscreenCorner::BottomRight),
        );

        assert!(begins.is_empty());
        assert_eq!(fixture.state.borrow().writes, vec![(id, off_screen)]);
        assert!(memory.last_applied.contains_key(&id));
    }

    /// A refused park keeps the cover where it is and reports the refusal;
    /// no timeline starts and the reconcile converges the container.
    #[test]
    fn a_refused_park_reports_and_starts_no_timeline() {
        let id = WindowId(5_200_093);
        let from = Rect::new(0.0, 0.0, 100.0, 100.0);
        let target = Rect::new(200.0, 0.0, 100.0, 100.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        fixture.state.borrow_mut().reject_writes = true;

        let (report, begins) = apply_settled_preview_with_transitions(
            hand_preview(vec![write_entry(id, Some(from), target)]),
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
            &mut animated(&BTreeMap::new()),
            command_pass(screen, OffscreenCorner::BottomRight),
        );

        assert!(begins.is_empty());
        assert_eq!(report.errors, 1);
        assert!(
            fixture
                .diagnostics
                .events
                .borrow()
                .iter()
                .any(|event| event.message == "transition park write refused"),
            "the park refusal must be diagnosed, never silent"
        );
        assert!(
            fixture
                .standins
                .presentations
                .borrow()
                .iter()
                .any(|(window_id, rect, _)| *window_id == id && *rect == from),
            "the cover stays over the window it failed to park"
        );
        assert!(!memory.last_applied.contains_key(&id));
    }

    /// The finished timeline's landing: resize offscreen, one placement, then
    /// the cover leaves — the same two legs the drag landing issues.
    #[test]
    fn landing_writes_two_legs_then_withdraws_the_cover() {
        let id = WindowId(5_200_094);
        let target = Rect::new(200.0, 100.0, 300.0, 200.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();

        let landed = land_transition_window(
            id,
            LayoutEffect::PlaceRealWindow(target),
            screen,
            super::OffscreenCorner::BottomRight,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert!(landed);
        let resize_at =
            calculate_offscreen_rect(target.size, screen, super::OffscreenCorner::BottomRight);
        assert_eq!(
            fixture.state.borrow().writes,
            vec![(id, resize_at), (id, target)]
        );
        assert!(fixture.standins.dismissals.borrow().contains(&id));
        assert_eq!(
            memory.last_applied[&id],
            LayoutEffect::PlaceRealWindow(target)
        );
    }

    /// A landing for a window whose Space is no longer visible (ticket 06)
    /// issues the same two legs through the off-Space locator: `AXWindows`
    /// does not list a background Space's windows, so the ordinary legs could
    /// not reach it. The cover still leaves after the write (ADR-0021 order)
    /// and the remembered effect records the target.
    #[test]
    fn an_off_space_landing_writes_two_legs_through_the_off_space_locator() {
        let id = WindowId(5_200_096);
        let target = Rect::new(200.0, 100.0, 300.0, 200.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();

        let landed = land_transition_window_off_space(
            id,
            LayoutEffect::PlaceRealWindow(target),
            screen,
            super::OffscreenCorner::BottomRight,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert!(landed);
        let resize_at =
            calculate_offscreen_rect(target.size, screen, super::OffscreenCorner::BottomRight);
        assert_eq!(
            fixture.state.borrow().off_space_writes,
            vec![(id, resize_at), (id, target)],
            "both legs take the off-Space locator, in the two-phase order"
        );
        assert!(fixture.standins.dismissals.borrow().contains(&id));
        assert_eq!(
            memory.last_applied[&id],
            LayoutEffect::PlaceRealWindow(target)
        );
    }

    /// A refused landing keeps the cover up and diagnoses both the refusal
    /// and the retained state; the remembered effect stays untouched so the
    /// next reconcile converges (ticket 04 semantics).
    #[test]
    fn a_refused_landing_retains_the_cover_with_diagnostics() {
        let id = WindowId(5_200_095);
        let target = Rect::new(200.0, 100.0, 300.0, 200.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        fixture.state.borrow_mut().reject_writes = true;

        let landed = land_transition_window(
            id,
            LayoutEffect::PlaceRealWindow(target),
            screen,
            super::OffscreenCorner::BottomRight,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert!(!landed);
        let messages: Vec<_> = fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .map(|event| event.message.clone())
            .collect();
        assert!(
            messages.contains(&"window write refused".to_string()),
            "{messages:?}"
        );
        assert!(
            messages.contains(&"transition landing retained until reconcile converges".to_string()),
            "{messages:?}"
        );
        assert!(fixture.standins.dismissals.borrow().is_empty());
        assert!(!memory.last_applied.contains_key(&id));
    }

    /// The background-Space landing shares the refusal semantics: a rejected
    /// off-Space write keeps the cover up, records nothing, and never reports
    /// the target as written (ticket 04). This replaces the earlier
    /// field-echo test for the interrupt struct, which asserted only the
    /// values it had just assigned instead of driving production code.
    #[test]
    fn a_refused_off_space_landing_retains_the_cover_with_diagnostics() {
        let id = WindowId(5_200_094);
        let target = Rect::new(200.0, 100.0, 300.0, 200.0);
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        fixture.state.borrow_mut().reject_writes = true;

        let landed = land_transition_window_off_space(
            id,
            LayoutEffect::PlaceRealWindow(target),
            screen,
            super::OffscreenCorner::BottomRight,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert!(!landed, "a refused write is not a landing");
        let messages: Vec<_> = fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .map(|event| event.message.clone())
            .collect();
        assert!(
            messages.contains(&"window write refused".to_string()),
            "{messages:?}"
        );
        assert!(
            messages.contains(&"transition landing retained until reconcile converges".to_string()),
            "{messages:?}"
        );
        assert!(
            fixture.standins.dismissals.borrow().is_empty(),
            "the cover stays until reconcile converges"
        );
        assert!(
            !memory.last_applied.contains_key(&id),
            "a refused landing records no target"
        );
    }

    /// A container crossing its minimum constraint must preview the same
    /// Snapshot Proxy the landing presents — the three-state decision is part
    /// of the shared pass, not landing-only logic.
    #[test]
    fn preview_traversal_matches_the_landing_when_a_window_crosses_into_a_proxy() {
        let id = WindowId(5_200_050);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);

        let policy = OnScreenTransitionPolicy::new();
        fixture.state.borrow_mut().events.clear();
        let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);

        assert!(fixture.state.borrow().events.is_empty());
        let entry = &preview.entries[0];
        assert_eq!(entry.window_id, id);
        assert!(entry.changed);
        let LayoutEffect::SnapshotProxy { proxy_rect, .. } = entry.effect else {
            panic!(
                "shrunken container must preview as a snapshot proxy, got {:?}",
                entry.effect
            );
        };

        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert_eq!(report.written_windows, vec![id]);
        assert!(
            fixture
                .standins
                .presentations
                .borrow()
                .iter()
                .any(|(window_id, rect, content)| {
                    *window_id == id
                        && *rect == proxy_rect
                        && matches!(content, StandInContent::Snapshot(None))
                }),
            "landing must present the preview proxy rect {proxy_rect:?}"
        );
        // The landing's real-window action for a proxy crossing is the
        // offscreen park under the cover (ADR-0021); the preview predicted the
        // same park target as the effect's frame.
        assert_eq!(entry.effect.frame(), entry.transition.to);
        let status = &report.window_results[0].status;
        assert_eq!(
            status,
            &LayoutWindowStatus::Written(if entry.had_previous {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            })
        );
    }

    /// A window resting in the proxy state must cross back out through the
    /// same shared pass (follow-resize ticket 03): the preview predicts the
    /// restoring place from the cached facts, and the landing writes exactly
    /// that real frame before dismissing the stand-in (ADR-0021).
    #[test]
    fn preview_traversal_matches_the_landing_when_a_window_crosses_out_of_a_proxy() {
        let id = WindowId(5_200_051);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        // Park first: a shrunken screen pushes the container under the window's
        // minimum, so the settled pass leaves the window in the proxy state.
        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
        run(&mut fixture, &mut memory);
        assert!(
            fixture
                .standins
                .presentations
                .borrow()
                .iter()
                .any(|(window_id, _, _)| *window_id == id),
            "the settled pass covered the shrunken window with a stand-in"
        );
        assert!(
            memory
                .last_applied
                .get(&id)
                .is_some_and(|effect| matches!(effect, LayoutEffect::SnapshotProxy { .. })),
            "the window rests in the proxy state before the drag"
        );

        // Drag back out: the full-width container is over the minimum again,
        // so the shared pass must preview a restoring place ...
        fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let policy = OnScreenTransitionPolicy::new();
        fixture.state.borrow_mut().events.clear();
        let presentations_before = fixture.standins.presentations.borrow().len();
        let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);
        assert!(fixture.state.borrow().events.is_empty());
        assert_eq!(
            fixture.standins.presentations.borrow().len(),
            presentations_before,
            "the preview never presents"
        );
        let entry = &preview.entries[0];
        assert_eq!(entry.window_id, id);
        assert!(entry.changed);
        let LayoutEffect::PlaceRealWindow(frame) = entry.effect else {
            panic!(
                "a proxy crossing back over its minimum must preview a place, got {:?}",
                entry.effect
            );
        };

        // ... and the landing must write exactly that real frame and only
        // then dismiss the stand-in (ADR-0021): write event precedes dismissal.
        fixture.state.borrow_mut().writes.clear();
        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert_eq!(report.written_windows, vec![id]);
        assert_eq!(fixture.state.borrow().writes, vec![(id, frame)]);
        assert_eq!(
            fixture.state.borrow().events.as_slice(),
            [
                format!("write:{}", id.0),
                format!("standin:dismiss:{}", id.0)
            ],
            "the real frame lands before the stand-in retreats"
        );
        assert_eq!(
            memory.last_applied.get(&id),
            Some(&LayoutEffect::PlaceRealWindow(frame)),
            "the restore is remembered, so the next pass converges"
        );
    }

    /// A restore write the application refuses leaves the pre-existing proxy
    /// stand-in covering the container (ADR-0021: the stand-in is the only
    /// covering surface until a later pass converges) and the remembered
    /// proxy effect intact, so the next pass retries the same restore.
    #[test]
    fn a_refused_restore_write_leaves_the_proxy_standin_covering() {
        let id = WindowId(5_200_052);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
        run(&mut fixture, &mut memory);
        fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        fixture.state.borrow_mut().rejected_window = Some(id);
        fixture.state.borrow_mut().events.clear();

        let report = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert!(matches!(
            report.window_results[0].status,
            LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                ..
            }
        ));
        assert_eq!(
            fixture.state.borrow().events.len(),
            1,
            "only the refused write"
        );
        assert!(
            fixture
                .standins
                .dismissals
                .borrow()
                .last()
                .is_none_or(|dismissed| *dismissed != id),
            "a refused restore must not dismiss the stand-in"
        );
        assert!(
            memory
                .last_applied
                .get(&id)
                .is_some_and(|effect| matches!(effect, LayoutEffect::SnapshotProxy { .. })),
            "the refused restore leaves the remembered proxy effect for the next pass"
        );
    }

    #[test]
    fn an_unchanged_in_place_window_is_skipped_without_a_write() {
        let id = WindowId(5_200_002);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.diagnostics.enabled_debug = true;
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let report = run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 1);
        assert_eq!(report.skipped, 1);
        let events = fixture.diagnostics.events.borrow();
        assert_eq!(
            events.last().map(|event| event.level),
            Some(DiagnosticLevel::Debug)
        );
        assert_eq!(
            events
                .last()
                .and_then(|event| event.fields.get("reason"))
                .map(String::as_str),
            Some("already in place")
        );
    }

    #[test]
    fn an_external_move_is_rewritten_on_the_next_pass() {
        let id = WindowId(5_200_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(Rect::new(500.0, 400.0, 640.0, 480.0));

        let report = run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 2);
        assert_eq!(
            fixture.state.borrow().windows[&id].frame,
            Some(Rect::new(12.0, 12.0, 976.0, 776.0))
        );
        assert_eq!(
            report.window_results[0].status,
            LayoutWindowStatus::Written(LayoutWindowReason::GeometryMismatch)
        );
    }

    #[test]
    fn centered_state_clamps_only_the_window_not_the_container_geometry() {
        let limits = WindowLimits {
            min_width: Some(300.0),
            min_height: Some(200.0),
            max_width: Some(740.0),
            max_height: Some(600.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        let container = Rect::new(100.0, 100.0, 1000.0, 800.0);

        let state = evaluate_window_state(
            limits,
            container,
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &LayoutConfig::default(),
        );

        assert_eq!(
            state,
            WindowTileState::Centered {
                frame: Rect::new(230.0, 200.0, 740.0, 600.0),
                container_rect: container,
            }
        );
        assert_eq!(container.size, crate::Size::new(1000.0, 800.0));
    }

    #[test]
    fn a_refused_write_reports_an_error_with_the_title_private() {
        let id = WindowId(5_300_001);
        let title = "Untitled — secret document";
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().reject_writes = true;
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .title = Some(title.into());
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        let events = fixture.diagnostics.events.borrow();
        let error = events
            .iter()
            .find(|event| event.level == DiagnosticLevel::Error)
            .unwrap();
        assert_eq!(error.message, "window write refused");
        assert_eq!(
            error.fields.get("window").map(String::as_str),
            Some("5300001")
        );
        assert!(error.fields.contains_key("reason"));
        assert_eq!(
            error.private_fields.get("title").map(String::as_str),
            Some(title)
        );
        assert!(!error.fields.contains_key("title"));
        assert!(matches!(
            report.window_results[0].status,
            LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                ..
            }
        ));
    }

    #[test]
    fn a_write_is_one_request_without_a_readback() {
        let id = WindowId(5_300_201);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 1);
        let events = fixture.state.borrow().events.clone();
        let geometry = events
            .iter()
            .filter(|event| event.starts_with("read:") || event.starts_with("write:"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            geometry,
            vec![
                format!("read:frame:{}", id.0),
                format!("read:limits:{}", id.0),
                format!("write:{}", id.0),
            ],
            "a pass reads the live frame once per leaf before the write and never reads it back"
        );
    }

    #[test]
    fn a_refused_write_is_reported_and_the_pass_keeps_writing_the_rest() {
        let (refused, accepted) = (WindowId(5_300_202), WindowId(5_300_203));
        let mut fixture = fixture_for(&[refused, accepted], WindowLimits::unconstrained());
        fixture.state.borrow_mut().rejected_window = Some(refused);
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.written_windows, vec![refused, accepted]);
        assert_eq!(report.accepted_windows, vec![accepted]);
        assert_eq!(report.errors, 1);
        let events = fixture.diagnostics.events.borrow();
        let refusal = events
            .iter()
            .find(|event| event.message == "window write refused")
            .expect("a refused write stays visible");
        assert_eq!(
            refusal.fields.get("window").map(String::as_str),
            Some("5300202")
        );
        drop(events);
        assert_eq!(
            fixture.state.borrow().windows[&refused].frame,
            Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            "the refusing application keeps its own frame"
        );

        fixture.state.borrow_mut().rejected_window = None;
        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.written_windows, vec![refused]);
        assert!(
            fixture
                .diagnostics
                .events
                .borrow()
                .iter()
                .any(|event| event.message == "window frame not as requested on consecutive passes"),
            "the next pass observes the refused frame instead of a same-pass confirmation"
        );
        assert_eq!(
            fixture.state.borrow().windows[&refused].frame,
            Some(Rect::new(12.0, 12.0, 482.0, 776.0))
        );
    }

    #[test]
    fn a_clamped_within_tolerance_width_converges_without_rewriting() {
        let id = WindowId(5_300_002);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        // Container width 976; a 978pt readback differs by exactly SIZE_TOLERANCE.
        fixture.state.borrow_mut().clamped_width = Some(978.0);
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let report = run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 1);
        assert_eq!(report.skipped, 1);
    }

    #[test]
    fn a_fixed_size_window_near_its_minimum_stays_real_and_centers_at_the_minimum() {
        let limits = WindowLimits {
            min_width: Some(360.0),
            min_height: Some(240.0),
            max_width: Some(360.0),
            max_height: None,
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        let container = Rect::new(100.0, 100.0, 352.5, 443.0);

        let state = evaluate_window_state(
            limits,
            container,
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &LayoutConfig::default(),
        );

        assert_eq!(
            state,
            WindowTileState::Centered {
                frame: Rect::new(96.25, 100.0, 360.0, 443.0),
                container_rect: container,
            }
        );
    }

    #[test]
    fn an_unreadable_frame_is_retried_on_every_pass() {
        let id = WindowId(5_300_004);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().unreadable_frame = true;
        let mut memory = LayoutMemory::default();

        let reports = (0..4)
            .map(|_| run(&mut fixture, &mut memory))
            .collect::<Vec<_>>();

        assert!(reports.iter().all(|report| report.writes == 1));
        assert_eq!(fixture.state.borrow().writes.len(), 4);
        let events = fixture.diagnostics.events.borrow();
        let count = events
            .iter()
            .filter(|event| event.message == "window frame unreadable on consecutive passes")
            .count();
        assert_eq!(
            count, 3,
            "every pass after the initial write retries: {events:?}"
        );
    }

    #[test]
    fn a_frame_mismatch_reports_the_retry_context() {
        let id = WindowId(5_300_012);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        for _ in 0..4 {
            run(&mut fixture, &mut memory);
        }

        let events = fixture.diagnostics.events.borrow();
        let mismatches = events
            .iter()
            .filter(|event| event.message == "window frame not as requested on consecutive passes")
            .collect::<Vec<_>>();
        let mismatch = mismatches
            .first()
            .copied()
            .expect("the second pass reports the persistent mismatch");
        assert_eq!(
            mismatch.fields.get("expectedFrame").map(String::as_str),
            Some("12.0,12.0,976.0,776.0")
        );
        assert_eq!(
            mismatch.fields.get("actualFrame").map(String::as_str),
            Some("12.0,12.0,930.0,776.0")
        );
        assert_eq!(
            mismatch.fields.get("sizeLimits").map(String::as_str),
            Some("min:nonexnone,max:nonexnone")
        );
        assert_eq!(
            mismatches
                .iter()
                .map(|event| event.fields.get("retryStreak").map(String::as_str))
                .collect::<Vec<_>>(),
            vec![Some("1"), Some("2"), Some("3")]
        );
        assert_eq!(
            mismatch.fields.get("giveUpReason").map(String::as_str),
            Some("none")
        );
        assert_eq!(
            mismatch.fields.get("retryDecision").map(String::as_str),
            Some("retry")
        );
    }

    #[test]
    fn a_frame_mismatch_does_not_invent_limits_when_the_read_failed() {
        let id = WindowId(5_300_013);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        fixture.state.borrow_mut().unreadable_limits = true;
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);
        run(&mut fixture, &mut memory);

        let events = fixture.diagnostics.events.borrow();
        let mismatch = events
            .iter()
            .find(|event| event.message == "window frame not as requested on consecutive passes")
            .expect("the second pass reports the persistent mismatch");
        assert_eq!(
            mismatch.fields.get("sizeLimits").map(String::as_str),
            Some("unreadable")
        );
    }

    // The compositor cross-check (diag-131b Fix A): a window this engine wrote
    // and the AX snapshot already claims in place is exactly the window whose
    // write the application may have silently refused — the snapshot echoes the
    // requested frame the moment the write is accepted, whether or not the
    // window moved. The tests below judge that echo by the WindowServer frame.

    /// After a write the application refused to apply, the AX snapshot echoes
    /// the requested frame while the WindowServer still reports the old one:
    /// the pass must not settle in place, must rewrite through the bounded
    /// mismatch path, and must say so.
    #[test]
    fn a_written_window_the_window_server_refutes_is_not_settled_by_the_ax_echo() {
        let id = WindowId(5_300_018);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

        run(&mut fixture, &mut memory);
        assert_eq!(
            fixture.state.borrow().windows[&id].frame,
            Some(Rect::new(12.0, 12.0, 976.0, 776.0)),
            "the write is accepted and the snapshot echoes it"
        );
        fixture
            .state
            .borrow_mut()
            .window_server_frames
            .insert(id, stuck);

        let report = run(&mut fixture, &mut memory);

        assert_eq!(
            report.writes, 1,
            "the echoed frame is not in place: the pass rewrites"
        );
        assert_eq!(report.skipped, 0, "not a SettleInPlace pass");
        assert!(report.clamped_windows.is_empty());
        let events = fixture.diagnostics.events.borrow();
        let mismatch = events
            .iter()
            .find(|event| event.message == "window frame not as requested on consecutive passes")
            .expect("the refused write is diagnosed, not swallowed");
        assert_eq!(
            mismatch.fields.get("expectedFrame").map(String::as_str),
            Some("12.0,12.0,976.0,776.0")
        );
        assert_eq!(
            mismatch.fields.get("actualFrame").map(String::as_str),
            Some("500.0,400.0,640.0,480.0"),
            "the diagnostic reports the compositor's frame, the one that contradicts"
        );
        assert_eq!(
            mismatch.fields.get("retryStreak").map(String::as_str),
            Some("1")
        );
    }

    /// A compositor frame that agrees with the write settles in place as
    /// before — the effect-skip must not regress — and the confirmation
    /// latches: one readable answer is all the pass asks for.
    #[test]
    fn a_window_server_frame_that_agrees_settles_in_place_and_is_asked_once() {
        let id = WindowId(5_300_019);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let target = Rect::new(12.0, 12.0, 976.0, 776.0);

        run(&mut fixture, &mut memory);
        fixture
            .state
            .borrow_mut()
            .window_server_frames
            .insert(id, target);

        let first = run(&mut fixture, &mut memory);
        assert_eq!(first.writes, 0);
        assert_eq!(first.skipped, 1);
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            1,
            "one written window is cross-checked once"
        );

        let second = run(&mut fixture, &mut memory);
        assert_eq!(second.writes, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            1,
            "the agreeing answer settles the check until the next write"
        );
        assert!(
            !fixture
                .diagnostics
                .events
                .borrow()
                .iter()
                .any(|event| event.message.starts_with("window frame")),
            "an agreeing compositor never diagnoses a mismatch"
        );
    }

    /// An unreadable compositor frame is a missing fact, not a refusal and not
    /// an agreement: the pass judges by the AX frame as before and asks again
    /// on the next pass.
    #[test]
    fn an_unreadable_window_server_frame_keeps_the_accessibility_judgment() {
        let id = WindowId(5_300_020);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);
        let first = run(&mut fixture, &mut memory);
        assert_eq!(first.writes, 0);
        assert_eq!(first.skipped, 1);
        assert_eq!(fixture.state.borrow().compositor_reads, 1);

        let second = run(&mut fixture, &mut memory);
        assert_eq!(second.writes, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            2,
            "no answer is never remembered as agreement"
        );
        assert!(
            !fixture
                .diagnostics
                .events
                .borrow()
                .iter()
                .any(|event| event.message.starts_with("window frame")),
            "the AX judgment stands: no mismatch is reported"
        );
    }

    /// The echo the WindowServer keeps refuting is rewritten through the same
    /// bound as any other mismatch, and the give-up is reported once.
    #[test]
    fn a_refuted_echo_is_rewritten_a_bounded_number_of_times() {
        let id = WindowId(5_300_021);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

        run(&mut fixture, &mut memory);
        fixture
            .state
            .borrow_mut()
            .window_server_frames
            .insert(id, stuck);
        let reports = (0..9)
            .map(|_| run(&mut fixture, &mut memory))
            .collect::<Vec<_>>();

        assert_eq!(
            fixture.state.borrow().writes.len(),
            super::CLAMPED_RETRY_LIMIT,
            "the initial write plus three corrective rewrites, then nothing"
        );
        assert!(
            reports[super::CLAMPED_RETRY_LIMIT - 1..]
                .iter()
                .all(|report| report.writes == 0 && report.skipped == 1),
            "every pass after the bound leaves the clamped window alone"
        );

        let events = fixture.diagnostics.events.borrow();
        assert_eq!(
            events
                .iter()
                .filter(
                    |event| event.message == "window frame not as requested on consecutive passes"
                )
                .count(),
            super::CLAMPED_RETRY_LIMIT - 1
        );
        let terminals = events
            .iter()
            .filter(|event| event.message == "window frame stays clamped after repeated writes")
            .collect::<Vec<_>>();
        assert_eq!(
            terminals.len(),
            1,
            "the give-up is reported once, not on every later pass: {events:?}"
        );
        assert_eq!(
            terminals[0].fields.get("retryStreak").map(String::as_str),
            Some("4")
        );
        assert_eq!(
            terminals[0].fields.get("actualFrame").map(String::as_str),
            Some("500.0,400.0,640.0,480.0")
        );
        assert_eq!(
            terminals[0].fields.get("giveUpReason").map(String::as_str),
            Some("application-clamped")
        );
    }

    // Ticket 02 (ADR-0044 §4): the daemon arms a bounded tween exemption on
    // the memory after an animation-intent write. While it runs, the
    // compositor cross-check waits — the application is still tweening the
    // frame toward the written target, so the compositor's intermediate
    // frame must not be judged a mismatch. At expiry the check resumes and
    // judges the settled frame through the existing bounded retry.

    /// An exempt window is not cross-checked: the pass settles by the AX
    /// echo exactly as if the compositor had agreed, and no compositor read
    /// happens. At expiry the same refuting frame is judged: the check asks
    /// once, the mismatch path rewrites, retry streak 1.
    #[test]
    fn a_tween_exemption_delays_the_compositor_cross_check_until_it_expires() {
        let id = WindowId(5_300_022);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

        run(&mut fixture, &mut memory);
        memory.arm_tween_exemption(id, Instant::now() + LAYOUT_TRANSITION_ECHO_EXEMPTION);
        fixture
            .state
            .borrow_mut()
            .window_server_frames
            .insert(id, stuck);

        let exempt = run(&mut fixture, &mut memory);
        assert_eq!(
            exempt.writes, 0,
            "the tween is in flight: the refuting frame is not judged"
        );
        assert_eq!(
            exempt.skipped, 1,
            "the AX echo still settles the pass in place"
        );
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            0,
            "the exempt window is not asked for the compositor's frame"
        );
        assert!(
            !fixture
                .diagnostics
                .events
                .borrow()
                .iter()
                .any(|event| event.message.starts_with("window frame")),
            "a mid-tween frame never diagnoses a mismatch"
        );

        // Expiry: the deadline passes, the check resumes and judges the
        // settled frame — the existing bounded retry converges from here.
        memory.arm_tween_exemption(id, Instant::now() - Duration::from_millis(1));
        let expired = run(&mut fixture, &mut memory);
        assert_eq!(
            expired.writes, 1,
            "the settled frame contradicts the write: the bounded retry rewrites"
        );
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            1,
            "the resumed check asks the compositor once"
        );
        let events = fixture.diagnostics.events.borrow();
        let mismatch = events
            .iter()
            .find(|event| event.message == "window frame not as requested on consecutive passes")
            .expect("expiry judges the frame the tween left behind");
        assert_eq!(
            mismatch.fields.get("retryStreak").map(String::as_str),
            Some("1")
        );
    }

    /// The exemption delays the compositor judgment, never a needed write: a
    /// window whose AX frame genuinely differs from the target is written
    /// while exempt, and the fresh write supersedes the old deadline.
    #[test]
    fn a_tween_exemption_never_blocks_a_needed_write() {
        let id = WindowId(5_300_023);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let displaced = Rect::new(480.0, 380.0, 600.0, 450.0);

        run(&mut fixture, &mut memory);
        memory.arm_tween_exemption(id, Instant::now() + LAYOUT_TRANSITION_ECHO_EXEMPTION);
        // The AX frame itself moved: this is a real change, exempt or not.
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .expect("the fixture tracks the window")
            .frame = Some(displaced);

        let report = run(&mut fixture, &mut memory);
        assert_eq!(
            report.writes, 1,
            "the exemption delays the cross-check, not the write"
        );
    }

    /// The cross-check distrusts only this engine's own echo: a window found
    /// already at its target that nobody wrote is judged by the AX frame and
    /// never asked for the compositor's.
    #[test]
    fn an_unwritten_window_is_never_judged_by_the_window_server_frame() {
        let id = WindowId(5_300_022);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(target);
        fixture
            .state
            .borrow_mut()
            .window_server_frames
            .insert(id, Rect::new(500.0, 400.0, 640.0, 480.0));
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 0);
        assert_eq!(report.skipped, 1);
        assert_eq!(
            fixture.state.borrow().compositor_reads,
            0,
            "no write, no echo to distrust, no compositor read"
        );
    }

    #[test]
    fn a_frame_that_never_matches_is_rewritten_a_bounded_number_of_times() {
        let id = WindowId(5_300_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        let reports = (0..10)
            .map(|_| run(&mut fixture, &mut memory))
            .collect::<Vec<_>>();

        assert_eq!(
            fixture.state.borrow().writes.len(),
            super::CLAMPED_RETRY_LIMIT,
            "the initial write plus three corrective rewrites, then nothing"
        );
        assert_eq!(
            reports
                .iter()
                .take(super::CLAMPED_RETRY_LIMIT)
                .filter(|report| report.writes == 1)
                .count(),
            super::CLAMPED_RETRY_LIMIT
        );
        assert!(
            reports[super::CLAMPED_RETRY_LIMIT..]
                .iter()
                .all(|report| report.writes == 0 && report.skipped == 1),
            "every pass after the bound leaves the clamped window alone"
        );

        let events = fixture.diagnostics.events.borrow();
        let retries = events
            .iter()
            .filter(|event| event.message == "window frame not as requested on consecutive passes")
            .count();
        assert_eq!(retries, super::CLAMPED_RETRY_LIMIT - 1);
        let terminals = events
            .iter()
            .filter(|event| event.message == "window frame stays clamped after repeated writes")
            .collect::<Vec<_>>();
        assert_eq!(
            terminals.len(),
            1,
            "the give-up is reported once, not on every later pass: {events:?}"
        );
        let terminal = terminals[0];
        assert_eq!(
            terminal.fields.get("retryStreak").map(String::as_str),
            Some("4")
        );
        assert_eq!(
            terminal.fields.get("giveUpReason").map(String::as_str),
            Some("application-clamped")
        );
        assert_eq!(
            terminal.fields.get("retryDecision").map(String::as_str),
            Some("stop")
        );
        assert_eq!(
            terminal.fields.get("expectedFrame").map(String::as_str),
            Some("12.0,12.0,976.0,776.0")
        );
        assert_eq!(
            terminal.fields.get("actualFrame").map(String::as_str),
            Some("12.0,12.0,930.0,776.0")
        );
    }

    #[test]
    fn a_mismatch_that_lands_on_the_next_write_stops_without_a_terminal_report() {
        let id = WindowId(5_300_014);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);
        fixture.state.borrow_mut().clamped_width = None;
        let second = run(&mut fixture, &mut memory);

        assert_eq!(second.writes, 1);
        assert!(second.clamped_windows.is_empty());
        let third = run(&mut fixture, &mut memory);
        assert_eq!(third.writes, 0, "a landed second write stops the episode");

        let events = fixture.diagnostics.events.borrow();
        assert_eq!(
            events
                .iter()
                .filter(
                    |event| event.message == "window frame not as requested on consecutive passes"
                )
                .count(),
            1
        );
        assert!(
            !events
                .iter()
                .any(|event| event.message == "window frame stays clamped after repeated writes"),
            "one retry is progress, not a clamp: {events:?}"
        );
    }

    #[test]
    fn manual_reconcile_rearms_a_clamped_window() {
        let id = WindowId(5_300_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        for _ in 0..=super::CLAMPED_RETRY_LIMIT {
            run(&mut fixture, &mut memory);
        }
        assert_eq!(
            fixture.state.borrow().writes.len(),
            super::CLAMPED_RETRY_LIMIT,
            "the episode has stopped rewriting"
        );

        fixture.state.borrow_mut().clamped_width = None;
        memory.rearm_clamped_windows();
        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 1);
        assert_eq!(
            fixture.state.borrow().windows[&id].frame,
            Some(Rect::new(12.0, 12.0, 976.0, 776.0)),
            "the pass after the manual re-arm must correct the frame"
        );
    }

    #[test]
    fn a_clamped_window_starts_over_when_its_target_changes() {
        let id = WindowId(5_300_015);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        for _ in 0..=super::CLAMPED_RETRY_LIMIT {
            run(&mut fixture, &mut memory);
        }
        let writes_before = fixture.state.borrow().writes.len();

        fixture.screen = Rect::new(0.0, 0.0, 1100.0, 800.0);
        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 1, "a new target is progress and rewrites");
        assert_eq!(fixture.state.borrow().writes.len(), writes_before + 1);
        assert!(report.clamped_windows.is_empty());
    }

    #[test]
    fn a_clamped_window_starts_over_when_the_application_moves_it() {
        let id = WindowId(5_300_016);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        for _ in 0..=super::CLAMPED_RETRY_LIMIT {
            run(&mut fixture, &mut memory);
        }
        let writes_before = fixture.state.borrow().writes.len();

        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(Rect::new(100.0, 100.0, 930.0, 776.0));
        let report = run(&mut fixture, &mut memory);

        assert_eq!(
            report.writes, 1,
            "a changed readback is a new geometry fact, so the window is retried"
        );
        assert_eq!(fixture.state.borrow().writes.len(), writes_before + 1);
        assert!(report.clamped_windows.is_empty());
    }

    #[test]
    fn a_clamped_window_stays_stopped_when_the_readback_only_jitters() {
        let id = WindowId(5_300_017);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();
        let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];

        for _ in 0..=super::CLAMPED_RETRY_LIMIT {
            run(&mut fixture, &mut memory);
        }
        let writes_before = fixture.state.borrow().writes.len();

        // The application answers with the same clamp, off by less than the
        // layout tolerances. That is not a new geometry fact: a window the
        // application quantizes to its own grid would otherwise restart the
        // episode on every pass and never reach the bound.
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(Rect::new(
            target.origin.x + super::ORIGIN_TOLERANCE - 0.5,
            target.origin.y,
            930.0 + super::SIZE_TOLERANCE - 0.5,
            target.size.height,
        ));
        let report = run(&mut fixture, &mut memory);

        assert_eq!(
            report.writes, 0,
            "sub-tolerance jitter is the same answer, not progress"
        );
        assert_eq!(fixture.state.borrow().writes.len(), writes_before);
        assert_eq!(report.clamped_windows, vec![id]);
    }

    #[test]
    fn a_parked_window_stays_stopped_when_only_its_size_changes() {
        let id = WindowId(5_300_018);
        let mut memory = LayoutMemory::default();
        let effect = super::LayoutEffect::ParkedRealWindow {
            offscreen_rect: Rect::new(-700.0, -600.0, 640.0, 480.0),
        };

        for _ in 0..super::CLAMPED_RETRY_LIMIT {
            assert!(matches!(
                memory.record_mismatch(id, effect, Some(effect.frame())),
                super::MismatchProgress::Retry { .. } | super::MismatchProgress::Clamped { .. }
            ));
        }
        assert!(matches!(
            memory.record_mismatch(id, effect, Some(effect.frame())),
            super::MismatchProgress::Clamped { .. }
        ));

        // The capture worker owns a parked window's size, so a size-only change
        // is not progress on the write the engine is repeating.
        let observed =
            memory.record_mismatch(id, effect, Some(Rect::new(-700.0, -600.0, 713.0, 624.0)));
        assert!(
            matches!(observed, super::MismatchProgress::Clamped { streak, .. } if streak == super::CLAMPED_RETRY_LIMIT),
            "a size-only change must not restart a parked window's episode, and the streak stays bounded: {observed:?}"
        );

        // Moving the parked window is progress and starts the episode over.
        let moved =
            memory.record_mismatch(id, effect, Some(Rect::new(-650.0, -600.0, 713.0, 624.0)));
        assert!(matches!(
            moved,
            super::MismatchProgress::Retry { streak: 1 }
        ));
    }

    #[test]
    fn snapshot_proxy_uses_the_container_ratio_and_offscreen_anchor() {
        let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let config = LayoutConfig::default();
        let limits = WindowLimits {
            min_width: Some(500.0),
            min_height: Some(400.0),
            ..WindowLimits::unconstrained()
        };

        let snapshot = evaluate_window_state(
            limits,
            Rect::new(100.0, 100.0, 300.0, 300.0),
            screen,
            &config,
        );
        let WindowTileState::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio,
            best_capture_size,
        } = snapshot
        else {
            panic!("expected snapshot proxy, got {snapshot:?}");
        };
        assert_eq!(proxy_rect, Rect::new(100.0, 100.0, 300.0, 300.0));
        assert_eq!(target_aspect_ratio, 1.0);
        assert_eq!(best_capture_size, crate::Size::new(500.0, 500.0));
        assert_eq!(offscreen_rect.origin, Point::new(1919.0, 1079.0));

        // A container below the old icon-only threshold still renders the same
        // snapshot proxy and keeps its capture target.
        let small =
            evaluate_window_state(limits, Rect::new(50.0, 50.0, 150.0, 120.0), screen, &config);
        assert_eq!(
            small,
            WindowTileState::SnapshotProxy {
                proxy_rect: Rect::new(50.0, 50.0, 150.0, 120.0),
                offscreen_rect: Rect::new(1919.0, 1079.0, 500.0, 400.0),
                target_aspect_ratio: 1.25,
                best_capture_size: crate::Size::new(500.0, 400.0),
            }
        );
    }

    #[test]
    fn memory_projects_a_snapshot_target_only_while_the_window_is_a_proxy() {
        let window_id = WindowId(1);
        let mut memory = LayoutMemory::default();
        memory.record_applied(
            window_id,
            super::LayoutEffect::SnapshotProxy {
                proxy_rect: Rect::new(100.0, 100.0, 300.0, 200.0),
                offscreen_rect: Rect::new(1919.0, 1079.0, 500.0, 400.0),
                target_aspect_ratio: 1.5,
                best_capture_size: crate::Size::new(600.0, 400.0),
            },
        );
        assert_eq!(
            memory.projected_snapshot_target(window_id),
            Some(SnapshotTarget {
                target_aspect_ratio: 1.5,
                best_capture_size: crate::Size::new(600.0, 400.0),
            })
        );

        memory.record_applied(
            window_id,
            super::LayoutEffect::PlaceRealWindow(Rect::new(100.0, 100.0, 300.0, 200.0)),
        );
        assert_eq!(memory.projected_snapshot_target(window_id), None);
        assert_eq!(memory.projected_snapshot_target(WindowId(2)), None);
    }

    #[test]
    fn a_container_within_eight_points_of_the_minimum_stays_centered() {
        let state = evaluate_window_state(
            WindowLimits {
                min_width: Some(360.0),
                min_height: Some(240.0),
                ..WindowLimits::unconstrained()
            },
            Rect::new(100.0, 100.0, 352.5, 443.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &LayoutConfig::default(),
        );

        assert_eq!(
            state,
            WindowTileState::Centered {
                frame: Rect::new(96.25, 100.0, 360.0, 443.0),
                container_rect: Rect::new(100.0, 100.0, 352.5, 443.0),
            }
        );
    }

    #[test]
    fn proxy_offscreen_anchor_obeys_each_configured_corner() {
        let size = crate::Size::new(400.0, 300.0);
        let screen = Rect::new(10.0, 20.0, 1000.0, 800.0);
        assert_eq!(
            super::calculate_offscreen_rect(size, screen, crate::OffscreenCorner::BottomRight),
            Rect::new(1009.0, 819.0, 400.0, 300.0)
        );
        assert_eq!(
            super::calculate_offscreen_rect(size, screen, crate::OffscreenCorner::BottomLeft),
            Rect::new(-389.0, 819.0, 400.0, 300.0)
        );
        assert_eq!(
            super::calculate_offscreen_rect(size, screen, crate::OffscreenCorner::Right),
            Rect::new(1009.0, 270.0, 400.0, 300.0)
        );
        assert_eq!(
            super::calculate_offscreen_rect(size, screen, crate::OffscreenCorner::Left),
            Rect::new(-389.0, 270.0, 400.0, 300.0)
        );
    }

    #[test]
    fn restoring_a_real_window_places_it_before_dismissing_the_standin() {
        let id = WindowId(5_300_103);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);
        fixture.state.borrow_mut().events.clear();
        fixture
            .state
            .borrow_mut()
            .limits
            .insert(id, WindowLimits::unconstrained());

        let report = run(&mut fixture, &mut memory);

        assert_eq!(report.writes, 1);
        assert!(report.accepted_windows.contains(&id));
        let events = fixture.state.borrow().events.clone();
        let place = events
            .iter()
            .position(|event| event == "write:5300103")
            .expect("real window was placed");
        let dismiss = events
            .iter()
            .position(|event| event == "standin:dismiss:5300103")
            .expect("stand-in was dismissed");
        assert!(place < dismiss, "reveal-first ordering: {events:?}");
    }

    #[test]
    fn a_refused_real_window_write_keeps_the_standin_visible() {
        let id = WindowId(5_300_104);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        assert_eq!(fixture.standins.presentations.borrow().len(), 1);

        fixture
            .state
            .borrow_mut()
            .limits
            .insert(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().rejected_window = Some(id);
        let report = run(&mut fixture, &mut memory);

        assert!(report.accepted_windows.is_empty());
        assert_eq!(report.errors, 1);
        assert!(fixture.standins.dismissals.borrow().is_empty());
        assert_eq!(fixture.standins.presentations.borrow().len(), 1);
    }

    #[test]
    fn proxy_to_real_uses_the_injected_transition_policy() {
        let id = WindowId(5_300_105);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        let previous = memory
            .last_applied
            .get(&id)
            .copied()
            .expect("proxy effect recorded")
            .frame();
        fixture
            .state
            .borrow_mut()
            .limits
            .insert(id, WindowLimits::unconstrained());
        let policy = RecordingTransitionPolicy::default();

        let report = LayoutPass::new(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &policy,
        )
        .apply(&mut memory);

        assert_eq!(
            policy.calls.borrow().as_slice(),
            &[(
                Some(previous),
                report.layouts[&fixture.tree.all_leaves()[0].0]
            )]
        );
        assert_eq!(
            report.window_results[0].transition.kind,
            TransitionKind::Instant
        );
    }

    #[test]
    fn proxy_states_cover_before_parking_and_repeat_only_when_the_effect_changes() {
        let id = WindowId(5_300_101);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();

        let first = run(&mut fixture, &mut memory);
        assert_eq!(first.writes, 1);
        assert_eq!(fixture.state.borrow().writes.len(), 1);
        let events = fixture.state.borrow().events.clone();
        let present = events
            .iter()
            .position(|event| event == "standin:present:5300101")
            .expect("snapshot proxy presented");
        let park = events
            .iter()
            .position(|event| event == "write:5300101")
            .expect("real window parked");
        assert!(present < park, "cover-first ordering: {events:?}");
        assert_eq!(
            fixture.standins.presentations.borrow()[0].2,
            StandInContent::Snapshot(None)
        );

        let second = run(&mut fixture, &mut memory);
        assert_eq!(second.skipped, 1);
        assert_eq!(fixture.state.borrow().writes.len(), 1);
        assert_eq!(fixture.standins.presentations.borrow().len(), 1);

        fixture
            .state
            .borrow_mut()
            .limits
            .insert(id, WindowLimits::unconstrained());
        let third = run(&mut fixture, &mut memory);
        assert_eq!(third.writes, 1);
        assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);

        let fourth = run(&mut fixture, &mut memory);
        assert_eq!(fourth.skipped, 1);
        assert_eq!(
            fixture.standins.dismissals.borrow().len(),
            1,
            "a fitting window dismisses its old stand-in exactly once"
        );
    }

    #[test]
    fn a_small_container_proxy_presents_snapshot_content_and_registers_capture() {
        let id = WindowId(5_300_102);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(500.0),
                min_height: Some(400.0),
                ..WindowLimits::unconstrained()
            },
        );
        fixture.screen = Rect::new(0.0, 0.0, 180.0, 140.0);
        fixture.tree = ContainerTree::new(LayoutConfig {
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            ..LayoutConfig::default()
        });
        fixture.tree.insert_dwindle(&[id], fixture.screen);
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);

        assert_eq!(
            fixture.standins.presentations.borrow()[0].2,
            StandInContent::Snapshot(None),
            "a container below the minimum still presents snapshot content"
        );
        let events = &fixture.state.borrow().events;
        assert!(
            events
                .iter()
                .any(|event| event == "standin:present:5300102")
        );
        assert!(
            events
                .iter()
                .any(|event| event == "standin:snapshot:5300102"),
            "every proxy state registers the capture target: {events:?}"
        );
    }

    #[test]
    fn best_capture_size_respects_minimums_and_container_ratio() {
        let state = evaluate_window_state(
            WindowLimits {
                min_width: Some(500.0),
                min_height: Some(400.0),
                ..WindowLimits::unconstrained()
            },
            Rect::new(0.0, 0.0, 300.0, 200.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &LayoutConfig::default(),
        );
        let WindowTileState::SnapshotProxy {
            target_aspect_ratio,
            best_capture_size,
            ..
        } = state
        else {
            panic!("expected snapshot proxy, got {state:?}");
        };
        assert_eq!(target_aspect_ratio, 1.5);
        assert_eq!(best_capture_size, crate::Size::new(600.0, 400.0));
    }

    #[test]
    fn a_refused_interactive_restore_retries_next_frame_and_dismisses_once_accepted() {
        let id = WindowId(5_300_204);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(600.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();
        let initial_screen = fixture.screen;
        run(&mut fixture, &mut memory);

        fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
        apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert!(memory.parks_real_window(id));
        fixture.standins.dismissals.borrow_mut().clear();

        fixture.state.borrow_mut().rejected_window = Some(id);
        fixture.screen = initial_screen;
        let refused = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert_eq!(refused.errors, 1);
        assert!(memory.parks_real_window(id));
        assert!(fixture.standins.dismissals.borrow().is_empty());

        fixture.state.borrow_mut().rejected_window = None;
        let retried = apply_interactive_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );
        assert_eq!(retried.writes, 1);
        assert!(retried.accepted_windows.contains(&id));
        assert!(!memory.parks_real_window(id));
        assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);
    }

    #[test]
    fn dirty_reconcile_converges_park_writes_idempotently_without_readback() {
        let id = WindowId(5_300_205);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        fixture.state.borrow_mut().rejected_window = Some(id);
        let mut memory = LayoutMemory::default();

        let first = run(&mut fixture, &mut memory);
        assert_eq!(first.writes, 1);
        assert_eq!(first.errors, 1);
        assert!(fixture.standins.dismissals.borrow().is_empty());

        fixture.state.borrow_mut().rejected_window = None;
        let second = run(&mut fixture, &mut memory);
        assert_eq!(second.writes, 1);
        assert!(second.accepted_windows.contains(&id));
        assert!(fixture.standins.dismissals.borrow().is_empty());

        let third = run(&mut fixture, &mut memory);
        assert_eq!(third.writes, 0);
        assert_eq!(third.skipped, 1);
        assert!(fixture.standins.dismissals.borrow().is_empty());
    }
    #[test]
    fn maximize_target_rect_insets_all_four_sides_without_negative_sizes() {
        // A primary display: 1920x1080 inset by the default 6pt ring.
        assert_eq!(
            maximize_target_rect(Rect::new(0.0, 0.0, 1920.0, 1080.0), 6.0),
            Rect::new(6.0, 6.0, 1908.0, 1068.0)
        );
        // A secondary display left of and above the main one keeps its
        // negative origin; every side still moves inward.
        assert_eq!(
            maximize_target_rect(Rect::new(-1920.0, -200.0, 1920.0, 1080.0), 6.0),
            Rect::new(-1914.0, -194.0, 1908.0, 1068.0)
        );
        // A ring of zero reproduces the old full-visible-frame target.
        let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
        assert_eq!(maximize_target_rect(visible, 0.0), visible);
        // An extremely narrow display clamps the inset per axis instead of
        // producing a negative width or height.
        assert_eq!(
            maximize_target_rect(Rect::new(10.0, 20.0, 8.0, 4.0), 6.0),
            Rect::new(14.0, 22.0, 0.0, 0.0)
        );
        // A ring larger than the display collapses to a zero-size rect centred
        // on the visible frame.
        assert_eq!(
            maximize_target_rect(Rect::new(0.0, 0.0, 100.0, 80.0), 1000.0),
            Rect::new(50.0, 40.0, 0.0, 0.0)
        );
        // A negative ring is not a wider target.
        assert_eq!(
            maximize_target_rect(visible, -6.0),
            maximize_target_rect(visible, 0.0)
        );
    }

    #[test]
    fn maximize_layout_insets_the_target_by_the_space_padding_ring() {
        let ids = [WindowId(5_400_020), WindowId(5_400_021)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        fixture.tree = ContainerTree::new(LayoutConfig {
            space_padding: LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            offscreen_corner: crate::OffscreenCorner::BottomRight,
            ..LayoutConfig::default()
        });
        fixture.tree.insert_dwindle(&ids, fixture.screen);
        let mut memory = LayoutMemory::default();
        let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
        fixture.screen = screen;
        fixture.state.borrow_mut().events.clear();
        let mut parked_return_frames = BTreeMap::new();

        apply_maximize_layout(
            super::MaximizeLayoutContext {
                window_ids: &ids,
                target: ids[0],
                screen_bounds: screen,
                config: &fixture.tree.config,
                desktop: &fixture.desktop,
                writer: &fixture.writer,
                diagnostics: &fixture.diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut memory,
            &mut fixture.standins,
        );

        let target = Rect::new(6.0, 31.0, 988.0, 738.0);
        assert_eq!(fixture.state.borrow().windows[&ids[0]].frame, Some(target));
        assert_eq!(target, maximize_target_rect(screen, 6.0));
        // Parking, the visibility check and the returned frames still use the
        // un-inset screen bounds.
        let other_size = fixture.state.borrow().windows[&ids[1]]
            .frame
            .expect("other window had a frame")
            .size;
        assert_eq!(
            fixture.state.borrow().windows[&ids[1]].frame,
            Some(super::calculate_offscreen_rect(
                other_size,
                screen,
                crate::OffscreenCorner::BottomRight,
            ))
        );
        assert_eq!(
            parked_return_frames.get(&ids[1]).copied(),
            Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            "the parked window keeps its pre-maximize frame for exit"
        );
    }

    #[test]
    fn maximize_layout_places_the_target_on_the_visible_frame_and_parks_others_at_the_configured_corner()
     {
        let ids = [WindowId(5_400_001), WindowId(5_400_002)];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        fixture.tree = ContainerTree::new(LayoutConfig {
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            offscreen_corner: crate::OffscreenCorner::BottomRight,
            ..LayoutConfig::default()
        });
        fixture.tree.insert_dwindle(&ids, fixture.screen);
        let mut memory = LayoutMemory::default();
        let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
        fixture.screen = screen;
        fixture.state.borrow_mut().events.clear();
        let mut parked_return_frames = BTreeMap::new();

        let report = apply_maximize_layout(
            super::MaximizeLayoutContext {
                window_ids: &ids,
                target: ids[0],
                screen_bounds: screen,
                config: &fixture.tree.config,
                desktop: &fixture.desktop,
                writer: &fixture.writer,
                diagnostics: &fixture.diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut memory,
            &mut fixture.standins,
        );

        assert_eq!(fixture.state.borrow().windows[&ids[0]].frame, Some(screen));
        let other_size = fixture.state.borrow().windows[&ids[1]]
            .frame
            .expect("other window had a frame")
            .size;
        let expected_park = super::calculate_offscreen_rect(
            other_size,
            screen,
            crate::OffscreenCorner::BottomRight,
        );
        assert_eq!(
            fixture.state.borrow().windows[&ids[1]].frame,
            Some(expected_park)
        );
        assert_eq!(report.writes, 2);
        assert!(
            report
                .window_results
                .iter()
                .all(|result| result.transition.kind == TransitionKind::Instant)
        );
        let events = fixture.state.borrow().events.clone();
        let target = events
            .iter()
            .position(|event| event == "write:5400001")
            .expect("maximize target written first");
        let park = events
            .iter()
            .position(|event| event == "write:5400002")
            .expect("non-target parked");
        assert!(
            target < park,
            "target owns visible frame before parking others: {events:?}"
        );
        assert_eq!(
            parked_return_frames.get(&ids[1]).copied(),
            Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            "the parked window keeps its pre-maximize frame for exit"
        );
    }

    #[test]
    fn maximize_layout_retries_a_refused_target_without_reading_back() {
        let id = WindowId(5_400_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
        fixture.screen = screen;
        fixture.state.borrow_mut().rejected_window = Some(id);
        let mut parked_return_frames = BTreeMap::new();

        let first = apply_maximize_layout(
            super::MaximizeLayoutContext {
                window_ids: &[id],
                target: id,
                screen_bounds: screen,
                config: &fixture.tree.config,
                desktop: &fixture.desktop,
                writer: &fixture.writer,
                diagnostics: &fixture.diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut memory,
            &mut fixture.standins,
        );
        assert_eq!(first.writes, 1);
        assert_eq!(first.errors, 1);
        fixture.state.borrow_mut().rejected_window = None;
        fixture.state.borrow_mut().events.clear();

        let second = apply_maximize_layout(
            super::MaximizeLayoutContext {
                window_ids: &[id],
                target: id,
                screen_bounds: screen,
                config: &fixture.tree.config,
                desktop: &fixture.desktop,
                writer: &fixture.writer,
                diagnostics: &fixture.diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut memory,
            &mut fixture.standins,
        );

        assert_eq!(second.writes, 1);
        assert!(second.accepted_windows.contains(&id));
        assert!(
            fixture
                .state
                .borrow()
                .events
                .iter()
                .all(|event| event != "read:frame:5400003"),
            "maximize retry uses the recorded effect, not a frame readback"
        );
    }

    #[test]
    fn maximize_layout_leaves_a_dialog_and_open_panel_visible() {
        let ids = [
            WindowId(5_400_010),
            WindowId(5_400_011),
            WindowId(5_400_012),
        ];
        let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
        let dialog_frame = Rect::new(300.0, 200.0, 420.0, 180.0);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&ids[1])
            .unwrap()
            .subrole = Some(["AX", "Dialog"].concat());
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&ids[1])
            .unwrap()
            .frame = Some(dialog_frame);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&ids[2])
            .unwrap()
            .frame = Some(dialog_frame);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&ids[2])
            .unwrap()
            .identifier = Some("save-panel".into());
        let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
        let mut memory = LayoutMemory::default();
        let mut parked_return_frames = BTreeMap::new();

        let report = apply_maximize_layout(
            super::MaximizeLayoutContext {
                window_ids: &ids,
                target: ids[0],
                screen_bounds: screen,
                config: &fixture.tree.config,
                desktop: &fixture.desktop,
                writer: &fixture.writer,
                diagnostics: &fixture.diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut memory,
            &mut fixture.standins,
        );

        assert_eq!(report.writes, 1, "only the target is written");
        assert_eq!(
            fixture.state.borrow().windows[&ids[1]].frame,
            Some(dialog_frame),
            "a dialog keeps its frame"
        );
        assert_eq!(
            fixture.state.borrow().windows[&ids[2]].frame,
            Some(dialog_frame),
            "an open/save panel keeps its frame even with a standard-window subrole"
        );
        for passed in [ids[1], ids[2]] {
            assert_eq!(
                report
                    .window_results
                    .iter()
                    .find(|result| result.window_id == passed)
                    .map(|result| result.status.clone()),
                Some(LayoutWindowStatus::Skipped(
                    LayoutWindowReason::MaximizeWindowPassedThrough
                ))
            );
            assert!(
                !parked_return_frames.contains_key(&passed),
                "passed-through panels are not recorded as parked"
            );
        }
    }

    #[test]
    fn rectangle_tolerance_counts_the_exact_boundary_as_equal() {
        let expected = Rect::new(10.0, 20.0, 300.0, 400.0);

        assert!(rectangles_within_tolerance(expected, expected));
        assert!(
            rectangles_within_tolerance(expected, Rect::new(11.0, 19.0, 302.0, 398.0)),
            "1pt of origin drift and exactly 2pt of size drift is consistent"
        );
        assert!(!rectangles_within_tolerance(
            expected,
            Rect::new(11.5, 20.0, 300.0, 400.0)
        ));
        assert!(!rectangles_within_tolerance(
            expected,
            Rect::new(10.0, 20.0, 302.5, 400.0)
        ));
        assert!(!rectangles_within_tolerance(
            expected,
            Rect::new(10.0, 20.0, 300.0, 402.5)
        ));
    }

    /// macOS 27 never reports `AXMinSize` / `AXMaxSize`, so most windows carry
    /// unknown constraints. This locks the fallback this crate already had and
    /// that the probe-once change deliberately does not alter:
    ///
    /// - an unknown minimum projects from the live frame, so a container
    ///   smaller than the window still becomes a Snapshot Proxy (the window is
    ///   not assumed to shrink);
    /// - an unknown maximum is unbounded for this pass only, so a large
    ///   container keeps the real window.
    #[test]
    fn unknown_limits_keep_the_live_frame_projection_and_stay_unbounded() {
        use super::evaluate_window_state_with_frame;
        use crate::{Size, WindowLimits};

        let config = LayoutConfig::default();
        let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);

        // Unknown minimum, live frame wider than the slot: the window would
        // have to shrink below its current size, so it is parked as a proxy.
        let parked = evaluate_window_state_with_frame(
            WindowLimits::unknown(),
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
            Rect::new(0.0, 0.0, 400.0, 600.0),
            screen,
            &config,
        );
        assert!(
            matches!(parked, WindowTileState::SnapshotProxy { .. }),
            "an unknown minimum must not assume the window can shrink: {parked:?}"
        );

        // Unknown minimum, live frame fits: nothing is parked.
        let normal = evaluate_window_state_with_frame(
            WindowLimits::unknown(),
            Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
            Rect::new(0.0, 0.0, 400.0, 600.0),
            screen,
            &config,
        );
        assert!(matches!(normal, WindowTileState::Normal { .. }));

        // Unknown maximum: a container larger than any plausible bound is not
        // rejected, because the pass treats the maximum as unbounded.
        let unbounded = evaluate_window_state_with_frame(
            WindowLimits {
                min_width: None,
                min_height: None,
                max_width: None,
                max_height: None,
                min_width_known: true,
                min_height_known: true,
                max_width_known: false,
                max_height_known: false,
            },
            Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
            Rect::new(0.0, 0.0, 1900.0, 1000.0),
            screen,
            &config,
        );
        assert!(
            matches!(unbounded, WindowTileState::Normal { .. }),
            "an unknown maximum is unbounded for this pass: {unbounded:?}"
        );

        // Sanity: a known finite maximum still clamps.
        let clamped = evaluate_window_state(
            WindowLimits::from_sizes(None, Some(Size::new(800.0, 600.0))),
            Rect::new(0.0, 0.0, 1900.0, 1000.0),
            screen,
            &config,
        );
        assert!(!matches!(clamped, WindowTileState::Normal { .. }));
    }
    /// Ticket 08 retired the application's own animation for the tiled path:
    /// an on-screen real→real move is instant even with `windowFrameAnimation`
    /// on. Park and proxy→real legs never animate either.
    #[test]
    fn tiled_on_screen_writes_stay_instant_even_with_the_app_side_switch_on() {
        let id = WindowId(5_400_001);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.tree.config.window_frame_animation = true;
        // The fixture's default live frame overhangs the display; put it fully
        // on-screen so this is a genuinely real→real on-screen move.
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(Rect::new(100.0, 100.0, 300.0, 200.0));
        let mut memory = LayoutMemory::default();

        let on_screen = run(&mut fixture, &mut memory);
        assert_eq!(
            on_screen.window_results[0].transition.kind,
            TransitionKind::Instant
        );
        assert_eq!(fixture.state.borrow().animated_writes.len(), 0);
        assert!(
            !fixture
                .state
                .borrow()
                .events
                .iter()
                .any(|event| event.starts_with("animated-write:"))
        );

        // A display change that keeps both endpoints on-screen stays instant
        // too: the tiled path never consults the app-side switch.
        fixture.screen = Rect::new(0.0, 0.0, 1200.0, 900.0);
        fixture.tree = ContainerTree::new(LayoutConfig {
            window_frame_animation: true,
            ..LayoutConfig::default()
        });
        fixture.tree.insert_dwindle(&[id], fixture.screen);
        fixture.state.borrow_mut().events.clear();
        let moved = run(&mut fixture, &mut memory);
        assert_eq!(
            moved.window_results[0].transition.kind,
            TransitionKind::Instant
        );
        assert_eq!(fixture.state.borrow().animated_writes.len(), 0);

        // With the switch off the same on-screen change is instant as well.
        fixture.tree.config.window_frame_animation = false;
        fixture.state.borrow_mut().events.clear();
        fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        fixture.tree = ContainerTree::new(LayoutConfig {
            window_frame_animation: false,
            ..LayoutConfig::default()
        });
        fixture.tree.insert_dwindle(&[id], fixture.screen);
        let instant = run(&mut fixture, &mut memory);
        assert_eq!(
            instant.window_results[0].transition.kind,
            TransitionKind::Instant
        );
        assert_eq!(fixture.state.borrow().animated_writes.len(), 0);
    }

    /// A park (real→off-screen) and a proxy→real reveal stay instant even with
    /// the animation switch on. The historical no-flash contract is red line.
    #[test]
    fn park_and_proxy_reveal_stay_instant_with_animation_enabled() {
        let id = WindowId(5_400_002);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(1500.0),
                min_height: Some(1200.0),
                ..WindowLimits::unconstrained()
            },
        );
        fixture.tree.config.window_frame_animation = true;
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);
        assert_eq!(
            fixture.state.borrow().animated_writes.len(),
            0,
            "parking an oversized window must not animate"
        );
        assert_eq!(fixture.state.borrow().writes.len(), 1);

        fixture
            .state
            .borrow_mut()
            .limits
            .insert(id, WindowLimits::unconstrained());
        let reveal = run(&mut fixture, &mut memory);
        assert_eq!(
            reveal.window_results[0].transition.kind,
            TransitionKind::Instant
        );
        assert_eq!(
            fixture.state.borrow().animated_writes.len(),
            0,
            "proxy→real restore must never animate"
        );
    }
}

/// Ticket 06: the interrupt hand-back contract.
#[cfg(test)]
mod interruption_tests {
    use super::InterruptibleLayoutPresentation;
    use crate::{InstantPresentation, LayoutPresentation, WindowId};

    /// The stateless strategy never has an interrupted animation to resolve:
    /// it holds no timeline, so it answers `None` through the default.
    #[test]
    fn the_instant_presentation_has_no_interrupted_animation() {
        let mut instant = InstantPresentation;
        assert_eq!(instant.interrupt(WindowId(1)), None);
        assert!(instant.is_idle());
    }

    /// The stateless strategy has no timeline to hand to the pointer's follow
    /// clock either (ticket 07): the default keeps the closed-switch path
    /// structurally free of the follow hand-over.
    #[test]
    fn the_instant_presentation_has_nothing_to_hand_to_the_follow_clock() {
        let mut instant = InstantPresentation;
        assert_eq!(instant.take_over_for_follow(WindowId(1)), None);
        assert!(instant.is_idle());
    }
}
