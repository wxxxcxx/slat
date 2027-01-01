use super::FrameTransition;
use super::containment::WindowTileState;
use super::reconcile::report_error;
use super::report::LayoutPassReport;
use crate::legacy::{
    DiagnosticsReporting, LogicalWindowId, Rect, Size, SnapshotTarget, StandInContent,
    StandInPresenter, WindowWriteError, WindowWriting, WriteAxes, WriteIntent,
    ids::legacy_logical_to_surface,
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

impl slat_core::LayoutRecord for LayoutEffect {
    fn frame(self) -> Rect {
        LayoutEffect::frame(self)
    }

    fn visible_rect(self) -> Option<Rect> {
        self.flight_target()
    }

    fn hides_real_window(self) -> bool {
        self.parks_real_window()
    }

    fn reanchor_offscreen(self, frame: Rect) -> Option<Self> {
        match self {
            Self::ParkedRealWindow { .. } => Some(Self::ParkedRealWindow {
                offscreen_rect: frame,
            }),
            Self::SnapshotProxy {
                proxy_rect,
                target_aspect_ratio,
                best_capture_size,
                ..
            } => Some(Self::SnapshotProxy {
                proxy_rect,
                offscreen_rect: frame,
                target_aspect_ratio,
                best_capture_size,
            }),
            Self::PlaceRealWindow(_) => None,
        }
    }
}

pub(super) fn prepare_effect(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    standins: &mut dyn StandInPresenter,
) {
    match effect {
        LayoutEffect::SnapshotProxy { proxy_rect, .. } => {
            // Cover first, then park: the user must never see an empty
            // container or the real window jump across the display.
            standins.present(window_id, proxy_rect, StandInContent::Snapshot(None));
            if let Some(target) = effect.snapshot_target() {
                standins.register_snapshot(window_id, target);
            }
        }
        LayoutEffect::PlaceRealWindow(_) | LayoutEffect::ParkedRealWindow { .. } => {}
    }
}

pub(super) fn finish_effect(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    standins: &mut dyn StandInPresenter,
    fade_out_ms: u32,
) {
    // Write first, cover second (ADR-0021): a placed window dismisses the
    // cover it landed under, and a parked window dismisses the cover only
    // after its park write succeeded — never before, which would expose the
    // real window. Only a visible real-window restore fades out; an offscreen
    // park keeps the immediate hide.
    if !matches!(effect, LayoutEffect::SnapshotProxy { .. }) {
        if matches!(effect, LayoutEffect::PlaceRealWindow(_)) && fade_out_ms > 0 {
            standins.dismiss_with_fade(window_id, u64::from(fade_out_ms));
        } else {
            standins.dismiss(window_id);
        }
        standins.unregister_snapshot(window_id);
    }
}

/// Whether two frames disagree beyond their per-axis tolerances
/// ([`crate::legacy::ORIGIN_TOLERANCE`], [`crate::legacy::SIZE_TOLERANCE`]).
fn axes_off(from: Rect, to: Rect) -> (bool, bool) {
    let origin_off = (from.origin.x - to.origin.x).abs() > crate::legacy::ORIGIN_TOLERANCE
        || (from.origin.y - to.origin.y).abs() > crate::legacy::ORIGIN_TOLERANCE;
    let size_off = (from.size.width - to.size.width).abs() > crate::legacy::SIZE_TOLERANCE
        || (from.size.height - to.size.height).abs() > crate::legacy::SIZE_TOLERANCE;
    (origin_off, size_off)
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

/// Diagnostic title and axes for one frame write. The write itself is a port
/// [`WriteIntent`]; this label only carries what the diagnostic record and
/// axes-narrowing contribute.
#[derive(Debug, Clone, Copy)]
pub(super) struct WriteNote<'a> {
    pub(super) title: Option<&'a str>,
    /// The axes an `Instant` write sends. Defaults to [`WriteAxes::Full`].
    pub(super) axes: WriteAxes,
}

impl<'a> WriteNote<'a> {
    pub(super) fn whole_frame(title: Option<&'a str>) -> Self {
        Self {
            title,
            axes: WriteAxes::Full,
        }
    }

    /// Narrow this note to `axes`.
    pub(super) fn with_axes(mut self, axes: WriteAxes) -> Self {
        self.axes = axes;
        self
    }
}

pub(super) fn write_effect(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    intent: WriteNote<'_>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    write_effect_with(
        window_id,
        effect,
        intent,
        writer,
        diagnostics,
        report,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_effect_with(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    intent: WriteNote<'_>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
    unpark: bool,
) -> Result<(), WindowWriteError> {
    match effect {
        LayoutEffect::PlaceRealWindow(frame) if unpark => writer
            .write(
                legacy_logical_to_surface(window_id),
                WriteIntent::unpark(frame),
            )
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
        LayoutEffect::PlaceRealWindow(frame) => {
            // A whole-frame write, narrowed only by a tween settle check
            // (ADR-0044 Amendment 6). Real-window writes are always instant:
            // visible motion is carried by stand-in frame animation.
            writer
                .write(
                    legacy_logical_to_surface(window_id),
                    WriteIntent::place(frame, false).with_axes(intent.axes),
                )
                .inspect_err(|error| {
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
            .write(
                legacy_logical_to_surface(window_id),
                WriteIntent::park(offscreen_rect),
            )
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

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_and_write_effect(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    prepare_effect(window_id, effect, standins);
    write_effect(window_id, effect, intent, writer, diagnostics, report)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_effect(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
    fade_out_ms: u32,
) -> Result<(), WindowWriteError> {
    let result = prepare_and_write_effect(
        window_id,
        intent,
        effect,
        writer,
        diagnostics,
        standins,
        report,
    );
    if result.is_ok() {
        finish_effect(window_id, effect, standins, fade_out_ms);
    }
    result
}

/// Where a restore moves the real window before it resizes it (Item #164).
///
/// A window this engine parked comes back through the unpark arm: the real
/// window leaves the visible area at the landing size's off-screen anchor,
/// and only then does the placement resize it on screen. Writing the placement
/// straight at the parked window's old origin issues its first `AXSize` there,
/// and macOS pulls a resized off-screen window back on screen — the visible
/// shrink the owner reported before the stand-in appears.
///
/// `None` when the effect does not place the real window: a park (or a proxy)
/// owns the off-screen leg itself and owes no arm.
pub(super) fn unpark_arm(
    effect: LayoutEffect,
    screen_bounds: Rect,
    corner: slat_core::OffscreenCorner,
) -> Option<Rect> {
    effect
        .place_real_window()
        .map(|frame| slat_core::calculate_offscreen_rect(frame.size, screen_bounds, corner))
}

/// [`write_effect`] after the unpark arm: the park write, then the placement.
/// A refused arm is reported once and the placement never runs, so the cover
/// stays up exactly as it does after a refused placement.
pub(super) fn write_effect_from_park(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    park_at: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    writer
        .write(
            legacy_logical_to_surface(window_id),
            WriteIntent::park(park_at),
        )
        .inspect_err(|error| {
            report_error(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                intent.title,
                report,
            );
        })
        .and_then(|()| {
            write_effect_with(window_id, effect, intent, writer, diagnostics, report, true)
        })
}

/// [`prepare_and_write_effect`] with the unpark arm in front of the placement.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_and_write_effect_from_park(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    park_at: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    prepare_effect(window_id, effect, standins);
    write_effect_from_park(
        window_id,
        intent,
        effect,
        park_at,
        writer,
        diagnostics,
        report,
    )
}

/// [`apply_effect`] with the unpark arm in front of the placement.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_effect_from_park(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    park_at: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
    fade_out_ms: u32,
) -> Result<(), WindowWriteError> {
    let result = prepare_and_write_effect_from_park(
        window_id,
        intent,
        effect,
        park_at,
        writer,
        diagnostics,
        standins,
        report,
    );
    if result.is_ok() {
        finish_effect(window_id, effect, standins, fade_out_ms);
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
