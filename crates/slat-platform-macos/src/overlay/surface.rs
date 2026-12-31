use crate::presentation_specs::{BackdropOverlayPaint, BackdropPresentationSpec};
use objc2::rc::Retained;
use objc2_quartz_core::CALayer;
use slat_platform_api::legacy::{BackdropState, BackdropSurface, BackdropSurfaceKey, Rect};
use std::collections::BTreeMap;

pub(super) struct DecorationLayer {
    pub(super) layer: Retained<CALayer>,
    pub(super) state: BackdropState,
    pub(super) rect: Rect,
}

/// One transient decoration resolved from a surface: the outline paint, the
/// engine-space rectangle and its corner radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DecorationSpec {
    pub(crate) state: BackdropState,
    pub(crate) rect: Rect,
    pub(crate) corner_radius: f64,
    pub(crate) paint: BackdropOverlayPaint,
}

/// The decorations one presentation should draw, keyed by surface.
///
/// Pure, so "no surfaces means no Overlay layer" is a deterministic fact rather
/// than an AppKit observation. Band-only states (focus, split resize, the
/// maximized border) resolve to nothing: they belong to the Underlay. Drag
/// states resolve to their outline.
pub(crate) fn overlay_decorations(
    presentation: &BackdropPresentationSpec,
    surfaces: &[BackdropSurface],
) -> BTreeMap<BackdropSurfaceKey, DecorationSpec> {
    let mut plan = BTreeMap::new();
    for surface in surfaces {
        let Some(paint) = presentation.overlay_paint(surface.state) else {
            continue;
        };
        plan.insert(
            surface.key,
            DecorationSpec {
                state: surface.state,
                rect: surface.rect,
                corner_radius: surface.corner_radius,
                paint,
            },
        );
    }
    plan
}

/// Theoretical backing-store size of one full-screen overlay surface.
///
/// 1470x956 at 2x is about 21 MiB, 3008x1692 at 2x (6K) about 78 MiB. The
/// resident model costs that much per Space, so the number is reported next to
/// the process footprint instead of being estimated after the fact.
pub(super) fn estimated_surface_bytes(frame: Rect, backing_scale: f64) -> u64 {
    let width = (frame.size.width * backing_scale).max(0.0);
    let height = (frame.size.height * backing_scale).max(0.0);
    (width * height * 4.0) as u64
}
