use super::containment::WindowTileState;
use super::reconcile::report_error;
use super::report::LayoutPassReport;
use super::{FrameTransition, TransitionKind};
use crate::{
    DiagnosticsReporting, Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
    WindowWriteError, WindowWriting, WriteIntent, WriteKind,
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

    /// The offscreen park rect this effect wants the real window at:
    /// the same frame `write_effect`'s park leg uses. A
    /// `PlaceRealWindow` has none — it places the real window on screen.
    pub(super) fn snapshot_offscreen_rect(self) -> Option<Rect> {
        match self {
            Self::SnapshotProxy { offscreen_rect, .. }
            | Self::ParkedRealWindow { offscreen_rect } => Some(offscreen_rect),
            Self::PlaceRealWindow(_) => None,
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

/// Diagnostic title and animation intent for one frame write. The write
/// itself is a port [`WriteIntent`]; this label only carries what the
/// diagnostic record and the animation policy contribute.
#[derive(Debug, Clone, Copy)]
pub(super) struct WriteNote<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) kind: TransitionKind,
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
            // The tiled policy never selects Animated (ticket 08, ADR-0041
            // decision 5), so a tiled write is always instant. The Animated
            // branch stays as the write seam a future degraded policy could
            // select; Floating Move reaches an animated place directly.
            let result = match intent.kind {
                TransitionKind::Instant => {
                    writer.write(window_id, WriteIntent::place(frame, false))
                }
                TransitionKind::Animated => writer.write(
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
                        },
                    },
                ),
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
