use super::containment::WindowTileState;
use super::reconcile::report_error;
use super::report::LayoutPassReport;
use super::{FrameTransition, TransitionKind};
use crate::{
    DiagnosticsReporting, Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
    WindowWriteError, WindowWriting, WriteAxes, WriteIntent, WriteKind,
};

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
    pub(super) fn to_state(self) -> WindowTileState {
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

    pub(super) fn from_state(state: &WindowTileState) -> Self {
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

    /// The visible frame a flight would animate for this effect, `None` when
    /// the effect has no visible motion (ADR-0044 §1, 2026-12-04 Amendment).
    /// The Snapshot Proxy's visible face is its `proxy_rect`; a fitting
    /// real-window placement's visible face is the container frame itself —
    /// the stand-in (in flight or resident) tweens there before the
    /// two-phase landing switches identity at the size-matched endpoint.
    /// `ParkedRealWindow` is a pure offscreen leg: invisible, nothing to fly.
    pub const fn flight_target(self) -> Option<Rect> {
        match self {
            Self::SnapshotProxy { proxy_rect, .. } => Some(proxy_rect),
            Self::PlaceRealWindow(frame) => Some(frame),
            Self::ParkedRealWindow { .. } => None,
        }
    }

    /// The real-window frame this effect places, `None` when the effect
    /// parks the real window offscreen instead (`SnapshotProxy`'s park leg
    /// and `ParkedRealWindow`). The real-window start of the four-branch
    /// predicate (ADR-0044 §1) judges this frame; the park legs write
    /// instantly.
    pub const fn place_real_window(self) -> Option<Rect> {
        match self {
            Self::PlaceRealWindow(frame) => Some(frame),
            Self::SnapshotProxy { .. } | Self::ParkedRealWindow { .. } => None,
        }
    }

    /// The snapshot registration this effect implies. `prepare_effect`
    /// registers it during a layout pass, and a rebuild reads it back through
    /// `LayoutMemory` from the remembered effect, so both paths share this
    /// single mapping instead of copying the fields.
    pub(super) fn snapshot_target(self) -> Option<SnapshotTarget> {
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

    pub(super) const fn parks_real_window(self) -> bool {
        !matches!(self, Self::PlaceRealWindow(_))
    }
}

pub(super) fn prepare_effect(
    window_id: WindowId,
    effect: LayoutEffect,
    standins: &mut dyn StandInPresenter,
) {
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

pub(super) fn finish_effect(
    window_id: WindowId,
    effect: LayoutEffect,
    standins: &mut dyn StandInPresenter,
) {
    if matches!(effect, LayoutEffect::PlaceRealWindow(_)) {
        standins.dismiss(window_id);
        standins.unregister_snapshot(window_id);
    }
}

/// Which axes an `Animated` direct write sends first, and whether it owes a
/// second stage (Item #145 ticket 2, ADR-0044 Amendment).
///
/// An application tween cannot interpolate a frame whose origin and size both
/// change in one write: the size component lands at once while the position
/// still animates, or the two components fight each other. So an animated
/// write is split by axes. A change on one axis only is written as that axis
/// alone. A change on both is written serially: the position first
/// ([`WriteAxes::PositionOnly`]), then the size once the WindowServer reports
/// the origin arrived ([`WriteAxes::SizeOnly`], `needs_size_stage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimatedWritePlan {
    pub initial_axes: WriteAxes,
    pub needs_size_stage: bool,
}

/// Whether two frames disagree beyond their per-axis tolerances
/// ([`crate::ORIGIN_TOLERANCE`], [`crate::SIZE_TOLERANCE`]). Both axis
/// classifiers below share this one judgment so they cannot drift.
fn axes_off(from: Rect, to: Rect) -> (bool, bool) {
    let origin_off = (from.origin.x - to.origin.x).abs() > crate::ORIGIN_TOLERANCE
        || (from.origin.y - to.origin.y).abs() > crate::ORIGIN_TOLERANCE;
    let size_off = (from.size.width - to.size.width).abs() > crate::SIZE_TOLERANCE
        || (from.size.height - to.size.height).abs() > crate::SIZE_TOLERANCE;
    (origin_off, size_off)
}

/// Classify an animated frame write `from` → `to` into its axes plan.
///
/// Each axis counts as changed when it differs by more than its tolerance
/// ([`crate::ORIGIN_TOLERANCE`] for the origin, [`crate::SIZE_TOLERANCE`] for
/// the size). A `None` start has no known frame to compare, so the write is a
/// whole-frame write; no size stage follows it.
pub fn classify_animated_write_axes(from: Option<Rect>, to: Rect) -> AnimatedWritePlan {
    let Some(from) = from else {
        return AnimatedWritePlan {
            initial_axes: WriteAxes::Full,
            needs_size_stage: false,
        };
    };
    let (pos_changed, size_changed) = axes_off(from, to);
    let (initial_axes, needs_size_stage) = match (pos_changed, size_changed) {
        (true, false) => (WriteAxes::PositionOnly, false),
        (false, true) => (WriteAxes::SizeOnly, false),
        (true, true) => (WriteAxes::PositionOnly, true),
        (false, false) => (WriteAxes::Full, false),
    };
    AnimatedWritePlan {
        initial_axes,
        needs_size_stage,
    }
}

/// Classify the axes a tween settle check must rewrite (ADR-0044 Amendment
/// 6): the target the last write asked for against the frame the
/// WindowServer settled at. Each axis is rewritten only when it missed by
/// more than its tolerance; a frame that landed gets `None`, so the caller
/// keeps its default whole-frame write.
pub fn classify_settle_write_axes(expected: Rect, observed: Rect) -> Option<WriteAxes> {
    match axes_off(expected, observed) {
        (true, false) => Some(WriteAxes::PositionOnly),
        (false, true) => Some(WriteAxes::SizeOnly),
        (true, true) => Some(WriteAxes::Full),
        (false, false) => None,
    }
}

/// Diagnostic title and animation intent for one frame write. The write
/// itself is a port [`WriteIntent`]; this label only carries what the
/// diagnostic record and the animation policy contribute.
#[derive(Debug, Clone, Copy)]
pub(super) struct WriteNote<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) kind: TransitionKind,
    /// The frame the write starts from, when the pass knew one. It decides
    /// the axes of an animated write (see [`classify_animated_write_axes`]).
    pub(super) from: Option<Rect>,
    /// The axes an `Instant` write sends. Only a tween settle check narrows
    /// it (ADR-0044 Amendment 6); every other constructor leaves the default
    /// [`WriteAxes::Full`]. The Animated branch ignores it and classifies its
    /// own axes from `from`.
    pub(super) axes: WriteAxes,
}

impl<'a> WriteNote<'a> {
    pub(super) fn whole_frame(
        title: Option<&'a str>,
        kind: TransitionKind,
        from: Option<Rect>,
    ) -> Self {
        Self {
            title,
            kind,
            from,
            axes: WriteAxes::Full,
        }
    }

    /// Narrow this note to `axes` (a tween settle check, ADR-0044 Amendment 6).
    pub(super) fn with_axes(mut self, axes: WriteAxes) -> Self {
        self.axes = axes;
        self
    }
}

pub(super) fn write_effect(
    window_id: WindowId,
    effect: LayoutEffect,
    intent: WriteNote<'_>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    match effect {
        LayoutEffect::PlaceRealWindow(frame) => {
            // A tiled or Maximize write carries the transition its policy
            // selected (ADR-0044 §5); every park and proxy below still writes
            // an instant park. The Animated branch is the one seam that leaves
            // the enhanced-UI guard off so the application can interpolate.
            let result = match intent.kind {
                TransitionKind::Instant => {
                    // A whole-frame write, narrowed only by a tween settle
                    // check (ADR-0044 Amendment 6).
                    writer.write(
                        window_id,
                        WriteIntent::place(frame, false).with_axes(intent.axes),
                    )
                }
                TransitionKind::Animated => {
                    // Item #145 ticket 2: an animated write sends only the
                    // axes that changed. A both-axes change is written as the
                    // position leg here; the engine host sends the size leg
                    // once the origin arrives (its staged size stage).
                    let plan = classify_animated_write_axes(intent.from, frame);
                    writer.write(
                        window_id,
                        WriteIntent {
                            frame,
                            kind: WriteKind::Place {
                                transition: TransitionKind::Animated,
                                reach: crate::Reach::Visible,
                                clamping: false,
                                pid: None,
                                // The interactive pass's writer stack rewrites
                                // this flag at its assembly point.
                                interactive: false,
                                axes: plan.initial_axes,
                            },
                        },
                    )
                }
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
        | LayoutEffect::ParkedRealWindow { offscreen_rect } => writer
            .write(window_id, WriteIntent::park(offscreen_rect))
            .inspect_err(|error| {
                report_error(
                    diagnostics,
                    "window write refused",
                    window_id,
                    error.to_string(),
                    intent.title,
                    report,
                );
            }),
    }
}

pub(super) fn apply_effect(
    window_id: WindowId,
    intent: WriteNote<'_>,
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

/// The shared diff fields one leaf window contributes to every layout pass
/// (ADR-0040's one-geometry-two-sinks form, generalized to the settled path):
/// the from→to transition, whether the target effect differs from the
/// remembered one, and whether there was a remembered effect at all. Both
/// traversals build their entries from this one mapping, so the settled and
/// the interactive diff cannot drift. Each traversal supplies its own `from`:
/// the settled pass reads the live frame, the interactive pass projects the
/// remembered effect.
pub(super) fn diff_fields(
    from: Option<Rect>,
    effect: LayoutEffect,
    previous: Option<LayoutEffect>,
) -> (FrameTransition, bool, bool) {
    (
        FrameTransition::instant(from, effect.frame()),
        previous != Some(effect),
        previous.is_some(),
    )
}
