use super::effect::LayoutEffect;
use super::reconcile::in_place;
use crate::legacy::{Rect, WindowLimits};
use slat_core::{LayoutConfig, PlacementOutcome, Size, SizeConstraints, evaluate_placement};

const MAX_CONSTRAINT_SENTINEL: f64 = 50_000.0;

/// The effective binding size constraints for one window: unknown minimums
/// project from the live frame, unknown maxima stay unbounded for this pass.
fn effective_constraints(limits: WindowLimits, live_frame: Option<Rect>) -> SizeConstraints {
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

    SizeConstraints {
        min: (min_width > 0.0 || min_height > 0.0).then(|| Size::new(min_width, min_height)),
        max: (max_width.is_some() || max_height.is_some()).then(|| {
            Size::new(
                max_width.unwrap_or(f64::INFINITY),
                max_height.unwrap_or(f64::INFINITY),
            )
        }),
    }
}

/// Evaluate the placement a container slot attains for one window's limits.
///
/// Converts `WindowLimits` plus the live-frame projection into binding
/// [`SizeConstraints`] and delegates the attained frame to the pure core
/// [`evaluate_placement`]. No clamping or centring math lives here.
pub fn evaluate_placement_with_limits(
    limits: WindowLimits,
    live_frame: Option<Rect>,
    container_rect: Rect,
) -> PlacementOutcome {
    evaluate_placement(container_rect, effective_constraints(limits, live_frame))
}

/// Build the API presentation effect for a core placement outcome.
///
/// `Normal` and `Centered` place the real window at the attained frame;
/// `BelowMinimum` covers the container with a stand-in snapshot proxy and
/// parks the real window at the configured offscreen anchor. `constraints` are
/// the effective constraints the outcome was evaluated under: the proxy's
/// capture target uses their minimum sizes.
pub fn layout_effect_from_placement(
    placement: PlacementOutcome,
    constraints: SizeConstraints,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> LayoutEffect {
    match placement {
        PlacementOutcome::Normal { frame } | PlacementOutcome::Centered { frame, .. } => {
            LayoutEffect::PlaceRealWindow(frame)
        }
        PlacementOutcome::BelowMinimum { container_rect } => {
            let min = constraints.min.unwrap_or_else(|| Size::new(0.0, 0.0));
            let width = container_rect.size.width;
            let height = container_rect.size.height;
            let target_aspect_ratio = if height > 0.0 { width / height } else { 1.0 };
            let base_min_width = min.width.max(50.0);
            let base_min_height = min.height.max(50.0);
            let best_capture_size = Size::new(
                base_min_width.max(base_min_height * target_aspect_ratio),
                base_min_height.max(base_min_width / target_aspect_ratio),
            );
            let offscreen_rect = slat_core::calculate_offscreen_rect(
                best_capture_size,
                screen_bounds,
                config.offscreen_corner,
            );
            LayoutEffect::SnapshotProxy {
                proxy_rect: container_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            }
        }
    }
}

/// Evaluate one slot's presentation effect and diagnostic label from the
/// window limits and live frame. The frame itself is the core placement
/// attainment; this crate only maps the outcome to its presentation state.
pub fn evaluate_layout_effect(
    limits: WindowLimits,
    live_frame: Option<Rect>,
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> (LayoutEffect, &'static str) {
    let constraints = effective_constraints(limits, live_frame);
    let placement = evaluate_placement(container_rect, constraints);
    (
        layout_effect_from_placement(placement, constraints, screen_bounds, config),
        placement_label(placement),
    )
}

/// The diagnostic label of a core placement outcome, preserving the historical
/// three-state vocabulary.
pub const fn placement_label(placement: PlacementOutcome) -> &'static str {
    match placement {
        PlacementOutcome::Normal { .. } => "normal",
        PlacementOutcome::Centered { .. } => "centered",
        PlacementOutcome::BelowMinimum { .. } => "snapshot proxy",
    }
}

/// The ADR-0044 §1 accommodation predicate (2026-12-03 Amendment, item #138):
/// can the target position hold this window — the window's own size limits
/// (min/max constraints) satisfiable at the target — independent of who
/// occupies the target right now. This is the reading that replaced the
/// 2026-12-01 intersection transcription the initial ADR gave
/// `PresentFrames::accommodates`: in an exchange the other window's frame
/// covers the target, and that is not "放不下".
///
/// A limit participates only when it is definitively known. An unknown
/// minimum or maximum is unbounded for this judgment — a bound the engine
/// has never read cannot be violated by one write, and the write's
/// convergence is owned by the existing bounded mismatch retry (failure
/// stays visible, engineering rule 5). This deliberately does **not** reuse
/// the live-frame projection [`evaluate_placement_with_limits`] uses for
/// unknown minima: projecting the live frame here would answer "放不下" for
/// every shrinking window and route it to the park path, exactly the
/// occupancy-shaped mistake the amendment removes. The persistent Snapshot
/// Proxy question for unknown-min windows (the other half of the owner's
/// shrinking-side observation) is the placement evaluation's business and
/// stays out of this predicate's scope.
///
/// A target produced by the pass's own placement evaluation satisfies the
/// known limits by construction (`Normal` is checked against them,
/// `Centered` clamps to them), so today this predicate is the invariant
/// guard ADR-0044 §1 requires before any animation ("任何窗口动画前都检查
/// 「目标能否容纳真实窗口」") — the park-path branches stay live for any
/// caller that hands over a target violating the known limits.
pub fn accommodates(limits: WindowLimits, target: Rect) -> bool {
    let min_width = if limits.min_width_known {
        limits.min_width.unwrap_or(0.0)
    } else {
        0.0
    };
    let min_height = if limits.min_height_known {
        limits.min_height.unwrap_or(0.0)
    } else {
        0.0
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
    target.size.width >= min_width
        && target.size.height >= min_height
        && max_width.is_none_or(|maximum| target.size.width <= maximum)
        && max_height.is_none_or(|maximum| target.size.height <= maximum)
}

/// The size limits a persistent stand-in's accommodation judgment reads
/// (ADR-0044 §1, 2026-12-04 Amendment; the unknown-min projection this ADR
/// leaves to the implementation ticket). An unknown minimum falls back to
/// the live frame's size — for a window parked behind a resident proxy that
/// live frame is the parked capture size, the size the application itself
/// accepted when the proxy was made — so the predicate and the placement
/// evaluation answer 放不下 together instead of the predicate admitting a
/// container the placement evaluation will immediately re-proxy. Unknown
/// maxima stay unbounded, exactly as in [`evaluate_placement_with_limits`]
/// and [`accommodates`].
pub fn persistent_stand_in_limits(limits: WindowLimits, live_frame: Option<Rect>) -> WindowLimits {
    let mut projected = limits;
    if !limits.min_width_known {
        projected.min_width = live_frame.map(|frame| frame.size.width);
        projected.min_width_known = live_frame.is_some();
    }
    if !limits.min_height_known {
        projected.min_height = live_frame.map(|frame| frame.size.height);
        projected.min_height_known = live_frame.is_some();
    }
    projected
}

fn valid_max(value: Option<f64>) -> Option<f64> {
    value.filter(|maximum| *maximum > 0.0 && *maximum < MAX_CONSTRAINT_SENTINEL)
}

/// The one presentation a settled layout pass would owe one window right now.
///
/// `None` means the pass agrees the window is already where it belongs, so a
/// write issued from here would only echo. This is the same placement
/// evaluation plus `in_place` decision the settled layout pass makes, exposed
/// so a caller holding one window's freshly read facts can act on it without
/// running the whole pass.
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
        target: crate::legacy::SnapshotTarget,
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
    pub const fn cover(self) -> Option<(Rect, crate::legacy::SnapshotTarget)> {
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
    let (effect, _) =
        evaluate_layout_effect(limits, live_frame, container_rect, screen_bounds, config);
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
            target: crate::legacy::SnapshotTarget {
                target_aspect_ratio,
                best_capture_size,
            },
        },
        // The placement evaluation never yields this shape: the settled pass
        // parks only through `SnapshotProxy`, and `ParkedRealWindow` belongs
        // to Maximize. Keep the arm explicit so that stays true, and cover the
        // Slot with the container the write was planned for.
        LayoutEffect::ParkedRealWindow { offscreen_rect } => PlannedWindowWrite::Cover {
            proxy: container_rect,
            park_at: offscreen_rect,
            target: crate::legacy::SnapshotTarget {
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
