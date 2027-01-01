use super::effect::LayoutEffect;
use super::reconcile::in_place;
use crate::legacy::{Rect, Size, WindowLimits};
use slat_core::{LayoutConfig, OffscreenCorner};

pub const ORIGIN_TOLERANCE: f64 = 1.0;
pub const SIZE_TOLERANCE: f64 = 2.0;
const MAX_CONSTRAINT_SENTINEL: f64 = 50_000.0;
const MINIMUM_SIZE_SHRINK_SLACK: f64 = 8.0;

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
/// the live-frame projection [`evaluate_window_state_with_frame`] uses for
/// unknown minima: projecting the live frame here would answer "放不下" for
/// every shrinking window and route it to the park path, exactly the
/// occupancy-shaped mistake the amendment removes. The persistent Snapshot
/// Proxy question for unknown-min windows (the other half of the owner's
/// shrinking-side observation) is the three-state evaluation's business and
/// stays out of this predicate's scope.
///
/// A target produced by the pass's own three-state evaluation satisfies the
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
/// accepted when the proxy was made — so the predicate and the three-state
/// evaluation answer 放不下 together instead of the predicate admitting a
/// container the three-state evaluation will immediately re-proxy. Unknown
/// maxima stay unbounded, exactly as in [`evaluate_window_state_with_frame`]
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

/// The one presentation a settled layout pass would owe one window right now.
///
/// `None` means the pass agrees the window is already where it belongs, so a
/// write issued from here would only echo. This is the same
/// `evaluate_window_state_with_frame` plus `in_place` decision the settled
/// layout pass makes, exposed so a caller holding one window's freshly read
/// facts can act on it without running the whole pass.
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
            target: crate::legacy::SnapshotTarget {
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

/// Whether two rectangles agree within the layout tolerances: 1pt on each
/// origin coordinate and 2pt on each size dimension. A difference exactly at
/// the tolerance counts as equal.
pub fn rectangles_within_tolerance(expected: Rect, actual: Rect) -> bool {
    (expected.origin.x - actual.origin.x).abs() <= ORIGIN_TOLERANCE
        && (expected.origin.y - actual.origin.y).abs() <= ORIGIN_TOLERANCE
        && (expected.size.width - actual.size.width).abs() <= SIZE_TOLERANCE
        && (expected.size.height - actual.size.height).abs() <= SIZE_TOLERANCE
}
