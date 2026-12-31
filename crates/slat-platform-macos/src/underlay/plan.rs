use crate::presentation_specs::{BackdropPresentationSpec, BackdropStyle};
use slat_platform_api::legacy::{BackdropSurface, BackdropSurfaceKey, Rect};
use std::collections::BTreeMap;

/// What one Space's underlay should draw as bands: one entry per stable
/// surface key.
///
/// This half never touches AppKit, so the key rules (dedupe, stable reuse,
/// empty set) are testable without a main thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct UnderlayPlan {
    layers: BTreeMap<BackdropSurfaceKey, UnderlayLayer>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UnderlayLayer {
    pub(crate) surface: BackdropSurface,
    pub(crate) style: BackdropStyle,
}

impl UnderlayPlan {
    /// Replace the plan with `surfaces`. A surface whose state has no band
    /// paint (a Floating state or a border-only drag state) does not produce a
    /// layer. Returns whether the layer set actually changed; unchanged means
    /// every key reuses its existing layer.
    pub(crate) fn replace(
        &mut self,
        presentation: &BackdropPresentationSpec,
        surfaces: &[BackdropSurface],
    ) -> bool {
        let mut next = BTreeMap::new();
        for surface in surfaces {
            let Some(style) = presentation.band_style(surface.state) else {
                continue;
            };
            // A stable key owns exactly one layer; the last surface for a key
            // wins, so a duplicated key never creates a second layer.
            next.insert(
                surface.key,
                UnderlayLayer {
                    surface: *surface,
                    style,
                },
            );
        }
        if next == self.layers {
            return false;
        }
        self.layers = next;
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.layers.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&BackdropSurfaceKey, &UnderlayLayer)> {
        self.layers.iter()
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<BackdropSurfaceKey> {
        self.layers.keys().copied().collect()
    }
}

/// The engine-space frame a panel needs: the union of every band rectangle.
///
/// A union needs no display inventory, so a panel can be built on any display
/// and multi-display origins need no extra lookup. The panel is transparent and
/// permanently click-through, so covering the gaps between disjoint bands is
/// inert. Handles no longer extend the frame: both handle kinds live on the
/// Floating Overlay (ADR-0045).
pub(crate) fn panel_frame(plan: &UnderlayPlan) -> Option<Rect> {
    union_of(plan.iter().map(|(_, layer)| layer_panel_rect(layer)))
}

/// The panel must include the glow halo around a band, not only the layer
/// rect, or the panel window clips the shadow before it can render.
fn layer_panel_rect(layer: &UnderlayLayer) -> Rect {
    padded_panel_rect(layer.surface.rect, layer.style)
}

/// Expand `rect` by the style's soft-glow radius when present so the panel
/// backing store never clips the shadow halo.
pub(super) fn padded_panel_rect(rect: Rect, style: BackdropStyle) -> Rect {
    let Some((glow_radius, _)) = style.glow() else {
        return rect;
    };
    Rect::new(
        rect.origin.x - glow_radius,
        rect.origin.y - glow_radius,
        rect.size.width + glow_radius * 2.0,
        rect.size.height + glow_radius * 2.0,
    )
}

fn union_of(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    let mut rects = rects;
    let first = rects.next()?;
    Some(rects.fold(first, union))
}

pub(super) fn union(left: Rect, right: Rect) -> Rect {
    let x = left.origin.x.min(right.origin.x);
    let y = left.origin.y.min(right.origin.y);
    let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
    Rect::new(x, y, max_x - x, max_y - y)
}

/// Translate an engine-space rectangle into the panel's flipped layer
/// coordinate space. Engine rectangles are global with a top-left origin;
/// layers use the panel's bottom-left origin.
pub(crate) fn panel_layer_rect(rect: Rect, panel: Rect) -> Rect {
    let local_x = rect.origin.x - panel.origin.x;
    let local_top = rect.origin.y - panel.origin.y;
    Rect::new(
        local_x,
        panel.size.height - local_top - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

/// Exact inverse of [`panel_layer_rect`]: map a layer frame in `panel`'s
/// bottom-left coordinate space back to global top-left engine coordinates.
#[cfg(test)]
pub(super) fn layer_rect_to_engine(layer_rect: Rect, panel: Rect) -> Rect {
    let local_top = panel.size.height - layer_rect.origin.y - layer_rect.size.height;
    Rect::new(
        panel.origin.x + layer_rect.origin.x,
        panel.origin.y + local_top,
        layer_rect.size.width,
        layer_rect.size.height,
    )
}
