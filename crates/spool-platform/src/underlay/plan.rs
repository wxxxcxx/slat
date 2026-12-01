use spool_domain::{
    BackdropPresentationSpec, BackdropState, BackdropStyle, BackdropSurface, BackdropSurfaceKey,
    InteractionPresentationSpec, NodeId, Rect, SplitHandlePlacement, SplitOrientation,
};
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

/// One Split Handle, keyed by the boundary it sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SplitHandleKey {
    pub(super) split_id: NodeId,
    pub(super) left_child_index: usize,
}

/// The Split Handle members of one Space's underlay, each with the engine-space
/// rectangle the panel draws and the input shape installs. The Slot Drag Handle
/// is not a member: since ADR-0043 it is a layer of the Floating Overlay
/// (its hover reveal rides the Overlay's input shape; ticket 02).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HandlePlan {
    splits: BTreeMap<SplitHandleKey, SplitHandlePlacement>,
}

impl HandlePlan {
    /// Replace the Split Handle set. Returns whether the set changed; unchanged
    /// means every key reuses its existing layer.
    pub(crate) fn replace_splits(&mut self, placements: &[SplitHandlePlacement]) -> bool {
        let next: BTreeMap<SplitHandleKey, SplitHandlePlacement> = placements
            .iter()
            .map(|placement| {
                (
                    SplitHandleKey {
                        split_id: placement.split_id,
                        left_child_index: placement.left_child_index,
                    },
                    placement.clone(),
                )
            })
            .collect();
        if next == self.splits {
            return false;
        }
        self.splits = next;
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.splits.is_empty()
    }

    pub(crate) fn splits(&self) -> impl Iterator<Item = &SplitHandlePlacement> {
        self.splits.values()
    }

    /// The engine-space rectangles the input shape installs: interactive
    /// handles only. Bands, drag outlines and the maximized border are never
    /// part of it.
    pub(crate) fn input_rects(&self) -> Vec<Rect> {
        self.splits
            .values()
            .map(|split| split.handle_rect)
            .collect()
    }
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
    pub(crate) fn focus(&self) -> Option<&UnderlayLayer> {
        self.layers
            .values()
            .find(|layer| layer.surface.state == BackdropState::Focus)
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<BackdropSurfaceKey> {
        self.layers.keys().copied().collect()
    }
}

/// The engine-space frame a panel needs: the union of every band and handle
/// rectangle.
///
/// A union needs no display inventory, so a panel can be built on any display
/// and multi-display origins need no extra lookup. The panel is transparent and
/// its input shape is handles-only, so covering the gaps between disjoint
/// members is inert. The frame must cover the handles as well as the bands;
/// otherwise a handle outside every band would be clipped.
pub(crate) fn panel_frame(plan: &UnderlayPlan, handles: &HandlePlan) -> Option<Rect> {
    let band_rects = plan.iter().map(|(_, layer)| layer.surface.rect);
    union_of(band_rects)
        .map(|bands| match union_of(handles.input_rects().into_iter()) {
            Some(handles) => union(bands, handles),
            None => bands,
        })
        .or_else(|| union_of(handles.input_rects().into_iter()))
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

/// Handle layers sit above every band layer. Band layers use their index as
/// `zPosition`, so adding the configured handle offset to the band count keeps
/// the relative order regardless of how many bands the Space paints.
pub(crate) fn handle_z(band_count: usize, handle_layer_z: f64) -> f64 {
    band_count as f64 + handle_layer_z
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

/// The thumb geometry the per-handle windows used before the overlay. The
/// vertical-boundary branch keeps its historical centering: it positions the
/// pill using the capped length, not the scaled one.
pub(crate) fn split_handle_pill_rect(
    placement: &SplitHandlePlacement,
    presentation: InteractionPresentationSpec,
) -> Rect {
    let handle = placement.handle_rect;
    let thickness = presentation.handle_thumb_thickness;
    match placement.orientation {
        SplitOrientation::Horizontal => {
            let length = handle.size.height.min(presentation.handle_thumb_max_length)
                * presentation.handle_thumb_fraction;
            Rect::new(
                handle.origin.x + (handle.size.width - thickness) / 2.0,
                handle.origin.y + (handle.size.height - length) / 2.0,
                thickness,
                length,
            )
        }
        SplitOrientation::Vertical => {
            let capped = handle.size.width.min(presentation.handle_thumb_max_length);
            Rect::new(
                handle.origin.x + (handle.size.width - capped) / 2.0,
                handle.origin.y + (handle.size.height - thickness) / 2.0,
                capped * presentation.handle_thumb_fraction,
                thickness,
            )
        }
    }
}
