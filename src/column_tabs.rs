//! Pure geometry derivation for Stack and Tabs column presentation.
//!
//! This module operates only on already-trusted, padded slot values. It does
//! not observe native windows, touch ECS state, or write frames. Horizontal and
//! vertical projections share [`project_axis`], while mode selection and active
//! completeness remain separate facts as required by ADR 0023.

#![allow(
    dead_code,
    reason = "the pure Tabs geometry slice is tested before runtime integration"
)]

use serde::{Deserialize, Serialize};

use std::collections::HashSet;

use crate::axis_fit::project_axis;
use crate::axis_fit::{AxisClassification, AxisFit, AxisProjectionOutcome, MergedAxisEvidence};
use crate::config::column_tabs::{ColumnTabsPreferences, TabsBarAlignment, TabsBarPosition};
use crate::presentation::{
    ActivePresentation, AxisFitStep, BlockedCause, ColumnPresentationSummary, PendingCause,
    SlotPoint, SlotRect, StackItemId,
};
use crate::tiling_core::{
    AxisAlignmentOutcome, ColumnWidth, ColumnWidthOutcome, ItemTilingEvidence, TilingEligibility,
    TilingViewport, TooLargeAxis, align_axis, classify_tiling_eligibility, resolve_column_width,
};

/// The presentation mode selected for one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnPresentationMode {
    /// Items retain their original requested heights and are laid out vertically.
    Stack,
    /// Every item requests the complete viewport height and is vertically centered.
    TabsFill,
}

/// The single stack-versus-Tabs boundary rule: content exactly equal to the
/// viewport remains Stack; only strict overflow selects `TabsFill`.
#[must_use]
pub(crate) fn presentation_mode_for_stack_content(
    stack_content_height: i64,
    viewport_height: i64,
) -> ColumnPresentationMode {
    if stack_content_height <= viewport_height {
        ColumnPresentationMode::Stack
    } else {
        ColumnPresentationMode::TabsFill
    }
}

/// The two real presentation modes one column can be in.
///
/// This is the *decision* a column states; [`ColumnPresentationMode`] is the
/// geometry that decision produces. `Auto` is deliberately absent: it is not a
/// mode a column can be in, only the absence of an override.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnMode {
    /// Items keep their requested heights and are laid out vertically.
    Stack,
    /// Every item fills the visible viewport.
    Tabs,
}

impl ColumnMode {
    /// The stable spelling used by configuration, inspection, and messages.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stack => "stack",
            Self::Tabs => "tabs",
        }
    }

    /// The mode this is the opposite of.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Stack => Self::Tabs,
            Self::Tabs => Self::Stack,
        }
    }
}

/// What a column does when it states no [`ColumnMode`] override of its own.
///
/// Configuration only: `Auto` is not a mode, it is the instruction to derive the
/// mode from the column's content, so it never reaches the geometry layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnDefaultMode {
    /// Follow the content: Stack while it fits, Tabs once it overflows.
    #[default]
    Auto,
    /// Start every column in Stack, even when its content overflows.
    Stack,
    /// Start every column in Tabs, even when its content fits.
    Tabs,
}

impl ColumnDefaultMode {
    /// The stable spelling used by configuration and messages.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Stack => "stack",
            Self::Tabs => "tabs",
        }
    }

    /// The fixed mode this default states, or `None` when it derives one.
    #[must_use]
    pub const fn fixed_mode(self) -> Option<ColumnMode> {
        match self {
            Self::Auto => None,
            Self::Stack => Some(ColumnMode::Stack),
            Self::Tabs => Some(ColumnMode::Tabs),
        }
    }
}

/// The one owner of "which mode does this column present in?".
///
/// An explicit override wins outright, so a column that was told Stack stays
/// Stack however tall its content is, and a column told Tabs stays Tabs however
/// small its content is. Without an override the configured default decides, and
/// `Auto` falls back to the single content boundary rule.
#[must_use]
pub fn resolve_column_mode(
    mode_override: Option<ColumnMode>,
    default: ColumnDefaultMode,
    stack_content_height: i64,
    viewport_height: i64,
) -> ColumnMode {
    if let Some(mode) = mode_override {
        return mode;
    }
    if let Some(mode) = default.fixed_mode() {
        return mode;
    }
    match presentation_mode_for_stack_content(stack_content_height, viewport_height) {
        ColumnPresentationMode::Stack => ColumnMode::Stack,
        ColumnPresentationMode::TabsFill => ColumnMode::Tabs,
    }
}

/// One Column Tabs bar's rectangle and the column content it belongs to.
///
/// The bar is a **floating** component outside the column
/// ([ADR 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)):
/// the column's content rectangle is the whole column, so the bar takes no width
/// and no height from it and contributes nothing to the column's extent, to the
/// strip's horizontal scroll range, or to a focus reveal. A floating bar may
/// therefore cover another window, a padding band, a gap, or extend past a screen
/// edge; Spool deliberately moves nothing out of its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsBarSlot {
    /// The bar's own rectangle, in the same slot space as the column.
    pub bar: SlotRect,
    /// The column's content rectangle. Placing a bar never changes it.
    pub content: SlotRect,
}

/// Why a Column Tabs column shows no bar. Reported as a diagnostic; it never
/// changes authored layout intent, never demotes an item to floating, and never
/// resizes a window.
///
/// Only genuinely undrawable states are here: a floating bar takes nothing from
/// the column, so no window constraint and no column width can suppress it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarSuppressed {
    /// The configured bar thickness is not positive, so there is nothing to draw.
    NoBarThickness {
        /// Configured thickness in slot points.
        bar_thickness: i64,
    },
    /// The bar's length along the column edge rounds to zero, so there is nothing
    /// to draw.
    NoBarLength {
        /// The column edge's length in slot points.
        content_length: i64,
    },
    /// The column has no content edge on the axis the bar would follow.
    NoContentExtent {
        /// The configured side, which picks the axis.
        position: TabsBarPosition,
        /// The column's content width in slot points.
        width: i64,
        /// The column's content height in slot points.
        height: i64,
    },
    /// The bar's rectangle does not fit slot points.
    Unrepresentable {
        /// The content's origin in slot points.
        content_origin: SlotPoint,
        /// The configured bar thickness in slot points.
        bar_thickness: i64,
        /// The configured outward bar offset in slot points.
        bar_offset: i64,
    },
}

/// The result of placing one Column Tabs bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarPlacement {
    /// The bar has a rectangle of its own, outside the column's layout.
    Placed(TabsBarSlot),
    /// The bar is not shown; the content keeps the whole column.
    Suppressed(TabsBarSuppressed),
}

/// Places one Column Tabs bar beside its column's window content.
///
/// `content` is the column's own content rectangle, in the same slot space the
/// window frames use. The bar is derived from that rectangle and the
/// preferences, and from nothing else:
///
/// * `bar_position` picks the side: `left`/`right` place a vertical bar
///   `bar_thickness` wide, `top`/`bottom` a horizontal bar `bar_thickness` tall;
/// * `bar_length_ratio` scales the bar along that edge (a left bar follows the
///   column's height, a top bar its width);
/// * `bar_alignment` places the shortened bar along the edge;
/// * `bar_offset` moves it outward by that many points, and a negative offset
///   deliberately overlaps the content.
///
/// The returned [`TabsBarSlot::content`] is always the argument unchanged: this
/// function is the whole proof that a bar cannot resize, move, or rescale a
/// column.
#[must_use]
pub fn place_tabs_bar(content: SlotRect, preferences: ColumnTabsPreferences) -> TabsBarPlacement {
    let position = preferences.bar_position;
    let thickness = i64::from(preferences.bar_thickness_points());
    if thickness <= 0 {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarThickness {
            bar_thickness: thickness,
        });
    }
    if content.width <= 0 || content.height <= 0 {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentExtent {
            position,
            width: content.width,
            height: content.height,
        });
    }
    let vertical = position.is_vertical();
    let edge_length = if vertical {
        content.height
    } else {
        content.width
    };
    let Some(bar_length) = scaled_bar_length(edge_length, preferences.bar_length_ratio) else {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarLength {
            content_length: edge_length,
        });
    };
    let offset = i64::from(preferences.bar_offset_points());
    let suppressed = || {
        TabsBarPlacement::Suppressed(TabsBarSuppressed::Unrepresentable {
            content_origin: content.origin,
            bar_thickness: thickness,
            bar_offset: offset,
        })
    };
    let Some(along_start) = alignment_offset(edge_length, bar_length, preferences.bar_alignment)
    else {
        return suppressed();
    };
    let across = match position {
        TabsBarPosition::Left => content
            .origin
            .x
            .checked_sub(thickness)
            .and_then(|x| x.checked_sub(offset)),
        TabsBarPosition::Right => content
            .origin
            .x
            .checked_add(content.width)
            .and_then(|x| x.checked_add(offset)),
        TabsBarPosition::Top => content
            .origin
            .y
            .checked_sub(thickness)
            .and_then(|y| y.checked_sub(offset)),
        TabsBarPosition::Bottom => content
            .origin
            .y
            .checked_add(content.height)
            .and_then(|y| y.checked_add(offset)),
    };
    let Some(across) = across else {
        return suppressed();
    };
    let (origin, width, height) = if vertical {
        let Some(y) = content.origin.y.checked_add(along_start) else {
            return suppressed();
        };
        (SlotPoint { x: across, y }, thickness, bar_length)
    } else {
        let Some(x) = content.origin.x.checked_add(along_start) else {
            return suppressed();
        };
        (SlotPoint { x, y: across }, bar_length, thickness)
    };
    TabsBarPlacement::Placed(TabsBarSlot {
        bar: SlotRect {
            origin,
            width,
            height,
        },
        content,
    })
}

/// The bar's length along its column edge: `ratio` of `edge_length`, rounded, and
/// never longer than the edge it follows. `None` when nothing visible is left.
fn scaled_bar_length(edge_length: i64, ratio: f64) -> Option<i64> {
    if edge_length <= 0 || !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "the length is rounded in points and clamped against the edge first"
    )]
    let rounded = (edge_length as f64 * ratio).round();
    #[allow(
        clippy::cast_precision_loss,
        reason = "the edge length is compared as f64 only to bound the rounding result"
    )]
    let edge = edge_length as f64;
    if rounded < 1.0 {
        return None;
    }
    if rounded >= edge {
        return Some(edge_length);
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the value is finite, at least 1.0, and strictly below the edge length"
    )]
    let length = rounded as i64;
    Some(length)
}

/// How far the bar starts from the column edge's own start, on the flow axis.
fn alignment_offset(edge_length: i64, bar_length: i64, alignment: TabsBarAlignment) -> Option<i64> {
    match alignment {
        TabsBarAlignment::Start => Some(0),
        TabsBarAlignment::Center => edge_length.checked_sub(bar_length).map(|rest| rest / 2),
        TabsBarAlignment::End => edge_length.checked_sub(bar_length),
    }
}

#[cfg(test)]
mod floating_bar_tests {
    use super::*;

    const CONTENT: SlotRect = SlotRect {
        origin: SlotPoint { x: 400, y: 100 },
        width: 300,
        height: 800,
    };

    fn preferences() -> ColumnTabsPreferences {
        ColumnTabsPreferences::default()
    }

    fn placed(content: SlotRect, preferences: ColumnTabsPreferences) -> TabsBarSlot {
        match place_tabs_bar(content, preferences) {
            TabsBarPlacement::Placed(slot) => slot,
            other @ TabsBarPlacement::Suppressed(_) => {
                panic!("expected a placed bar, got {other:?}")
            }
        }
    }

    fn bar(preferences: ColumnTabsPreferences) -> SlotRect {
        placed(CONTENT, preferences).bar
    }

    fn rect(x: i64, y: i64, width: i64, height: i64) -> SlotRect {
        SlotRect {
            origin: SlotPoint { x, y },
            width,
            height,
        }
    }

    #[test]
    fn the_default_bar_sits_outside_each_of_the_four_edges() {
        for (position, expected) in [
            (TabsBarPosition::Left, rect(372, 100, 28, 800)),
            (TabsBarPosition::Right, rect(700, 100, 28, 800)),
            (TabsBarPosition::Top, rect(400, 72, 300, 28)),
            (TabsBarPosition::Bottom, rect(400, 900, 300, 28)),
        ] {
            let preferences = ColumnTabsPreferences {
                bar_position: position,
                ..preferences()
            };
            let slot = placed(CONTENT, preferences);
            assert_eq!(slot.bar, expected, "{position:?} bar rectangle");
            assert_eq!(
                slot.content, CONTENT,
                "{position:?} bar never changes the content rectangle"
            );
        }
    }

    #[test]
    fn a_left_and_right_bar_follow_the_column_height_and_a_top_and_bottom_bar_its_width() {
        for position in [TabsBarPosition::Left, TabsBarPosition::Right] {
            let slot = bar(ColumnTabsPreferences {
                bar_position: position,
                ..preferences()
            });
            assert_eq!((slot.width, slot.height), (28, CONTENT.height));
        }
        for position in [TabsBarPosition::Top, TabsBarPosition::Bottom] {
            let slot = bar(ColumnTabsPreferences {
                bar_position: position,
                ..preferences()
            });
            assert_eq!((slot.width, slot.height), (CONTENT.width, 28));
        }
    }

    #[test]
    fn thickness_moves_only_the_bar_and_never_the_content() {
        let mut rects = Vec::new();
        for thickness in [16.0, 28.0, 72.0] {
            let slot = placed(
                CONTENT,
                ColumnTabsPreferences {
                    bar_thickness: thickness,
                    bar_position: TabsBarPosition::Left,
                    ..preferences()
                },
            );
            assert_eq!(slot.content, CONTENT);
            rects.push((slot.bar.origin.x, slot.bar.width));
        }
        assert_eq!(rects, vec![(384, 16), (372, 28), (328, 72)]);
    }

    #[test]
    fn the_length_ratio_shortens_the_bar_along_the_column_edge() {
        let left = bar(ColumnTabsPreferences {
            bar_length_ratio: 0.5,
            ..preferences()
        });
        assert_eq!(
            left,
            rect(372, 300, 28, 400),
            "half of 800pt, centered: 200pt of blank edge above and below"
        );
        let top = bar(ColumnTabsPreferences {
            bar_position: TabsBarPosition::Top,
            bar_length_ratio: 0.5,
            ..preferences()
        });
        assert_eq!(top, rect(475, 72, 150, 28), "half of 300pt, centered");
        let whole = bar(ColumnTabsPreferences {
            bar_length_ratio: 1.0,
            ..preferences()
        });
        assert_eq!(whole.height, CONTENT.height);
    }

    #[test]
    fn alignment_places_the_shortened_bar_along_the_edge() {
        for (alignment, left_y, top_x) in [
            (TabsBarAlignment::Start, 100, 400),
            (TabsBarAlignment::Center, 300, 475),
            (TabsBarAlignment::End, 500, 550),
        ] {
            let vertical = bar(ColumnTabsPreferences {
                bar_length_ratio: 0.5,
                bar_alignment: alignment,
                ..preferences()
            });
            assert_eq!(vertical.origin.y, left_y, "{alignment:?} left bar y");
            let horizontal = bar(ColumnTabsPreferences {
                bar_position: TabsBarPosition::Top,
                bar_length_ratio: 0.5,
                bar_alignment: alignment,
                ..preferences()
            });
            assert_eq!(horizontal.origin.x, top_x, "{alignment:?} top bar x");
        }
    }

    #[test]
    fn the_offset_moves_the_bar_outward_and_a_negative_offset_overlaps_the_content() {
        for (offset, left_x, right_x, top_y, bottom_y) in [
            (0.0, 372, 700, 72, 900),
            (10.0, 362, 710, 62, 910),
            (-6.0, 378, 694, 78, 894),
        ] {
            let slot = |position| {
                bar(ColumnTabsPreferences {
                    bar_position: position,
                    bar_offset: offset,
                    ..preferences()
                })
            };
            assert_eq!(
                slot(TabsBarPosition::Left).origin.x,
                left_x,
                "left {offset}"
            );
            assert_eq!(
                slot(TabsBarPosition::Right).origin.x,
                right_x,
                "right {offset}"
            );
            assert_eq!(slot(TabsBarPosition::Top).origin.y, top_y, "top {offset}");
            assert_eq!(
                slot(TabsBarPosition::Bottom).origin.y,
                bottom_y,
                "bottom {offset}"
            );
        }
    }

    #[test]
    fn a_bar_may_be_wider_than_the_content_and_never_counter_scales_it() {
        // 28pt of content with the maximum thickness and a negative offset: the
        // bar covers the content completely and that is a legal, drawable bar.
        let sliver = rect(0, 0, 28, 40);
        let slot = placed(
            sliver,
            ColumnTabsPreferences {
                bar_thickness: 72.0,
                bar_offset: -72.0,
                ..preferences()
            },
        );
        assert_eq!(slot.content, sliver);
        assert_eq!(slot.bar, rect(0, 0, 72, 40));
    }

    #[test]
    fn an_undrawable_bar_is_suppressed_and_the_content_is_unchanged() {
        assert_eq!(
            place_tabs_bar(
                CONTENT,
                ColumnTabsPreferences {
                    bar_thickness: 0.0,
                    ..preferences()
                }
            ),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarThickness { bar_thickness: 0 })
        );
        assert_eq!(
            place_tabs_bar(
                CONTENT,
                ColumnTabsPreferences {
                    bar_length_ratio: 0.000_1,
                    ..preferences()
                }
            ),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarLength {
                content_length: 800
            })
        );
        assert_eq!(
            place_tabs_bar(
                rect(0, 0, 300, 0),
                ColumnTabsPreferences {
                    bar_position: TabsBarPosition::Top,
                    ..preferences()
                }
            ),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentExtent {
                position: TabsBarPosition::Top,
                width: 300,
                height: 0,
            })
        );
    }

    #[test]
    fn an_unrepresentable_bar_is_suppressed_instead_of_wrapping() {
        let right_edge = rect(i64::MAX - 10, 0, 300, 800);
        assert!(matches!(
            place_tabs_bar(
                right_edge,
                ColumnTabsPreferences {
                    bar_position: TabsBarPosition::Right,
                    ..preferences()
                }
            ),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::Unrepresentable { .. })
        ));
        let left_edge = rect(i64::MIN + 10, 0, 300, 800);
        assert!(matches!(
            place_tabs_bar(left_edge, preferences()),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::Unrepresentable { .. })
        ));
    }

    #[test]
    fn the_scaled_length_never_exceeds_the_edge_it_follows() {
        assert_eq!(scaled_bar_length(800, 1.0), Some(800));
        assert_eq!(scaled_bar_length(800, 0.1), Some(80));
        assert_eq!(scaled_bar_length(800, 0.000_1), None);
        assert_eq!(
            scaled_bar_length(800, 4.0),
            Some(800),
            "an unvalidated ratio cannot make the bar overhang its edge"
        );
        assert_eq!(scaled_bar_length(0, 1.0), None);
        assert_eq!(scaled_bar_length(800, f64::NAN), None);
    }
}

/// One stack item's trusted geometry inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsItemInput {
    /// Stable stack item identity.
    pub id: StackItemId,
    /// Height requested by the item's original height policy, in slot points.
    ///
    /// This value is resolved before entering this pure slice. It is not
    /// recomputed from weights or totals here.
    pub requested_height: i64,
    /// The item's merged horizontal native constraint in padded slot points.
    pub horizontal_evidence: MergedAxisEvidence,
    /// The item's merged vertical native constraint in padded slot points.
    pub vertical_evidence: MergedAxisEvidence,
}

/// Inputs for deriving one column's pure presentation geometry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnGeometryInput {
    /// Column origin and the viewport extents used for classification.
    pub viewport: ColumnViewport,
    /// Stack items in their stable presentation order.
    pub items: Vec<TabsItemInput>,
    /// Explicit local active item. When present, it must identify one input item.
    pub active_item: Option<StackItemId>,
}

/// Slot-space viewport facts needed to derive a column presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnViewport {
    /// Top-left origin of the column viewport.
    pub origin: SlotPoint,
    /// Current authored/common column slot width.
    pub slot_width: i64,
    /// Visible height available to the column.
    pub height: i64,
    /// Width of the whole strip viewport, used only for horizontal overflow.
    pub strip_width: i64,
}

/// The purpose of one retained axis projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionStage {
    /// Resolved column width, reported against the current slot width.
    ColumnWidth,
    /// Initial height projection from the item's original height policy.
    StackHeight,
    /// Final item-width projection against the effective column width.
    FrameWidth,
    /// Final item-height projection using the selected presentation mode.
    FrameHeight,
}

/// One axis projection retained in a column's projection chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsProjectionStep {
    /// Stage that produced this projection.
    pub stage: ProjectionStage,
    /// Item projected, or `None` for a column-wide projection.
    pub item: Option<StackItemId>,
    /// The exact input and result of the projection.
    pub fit: AxisFitStep,
}

/// Final geometry and projection evidence for one stack item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsItemGeometry {
    /// Stable stack item identity.
    pub id: StackItemId,
    /// Final slot-space frame.
    pub frame: SlotRect,
    /// Width projection against the effective column width.
    pub horizontal: AxisFitStep,
    /// Final height projection used by the selected mode.
    pub vertical: AxisFitStep,
    /// Height projection from the original height policy before mode selection.
    pub stack_vertical: AxisFitStep,
}

/// Fully derived geometry for one column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnGeometry {
    /// Selected presentation mode.
    pub mode: ColumnPresentationMode,
    /// Current column width plus its resolved range and content-aware full width.
    pub column_width: ColumnWidth,
    /// Column-wide horizontal and vertical oversized facts.
    pub summary: ColumnPresentationSummary,
    /// Completeness of the explicitly selected active item.
    pub active: ActivePresentation,
    /// Final frames in their original stable order.
    pub items: Vec<TabsItemGeometry>,
    /// Ordered projection evidence used to derive the geometry.
    pub projection_chain: Vec<TabsProjectionStep>,
}

/// A structural input error that makes column geometry undefined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryInputError {
    /// The column contains no stack items.
    EmptyItems,
    /// The named stack item identity appears more than once.
    DuplicateItem(StackItemId),
    /// The explicitly active item is absent from the input items.
    MissingActiveItem(StackItemId),
    /// The named item is not tiling-eligible against the column viewport.
    IneligibleItem {
        /// Stable identity of the ineligible item.
        id: StackItemId,
        /// Native minimum axis that makes the item ineligible.
        axis: TooLargeAxis,
    },
}

/// The result of pure column geometry derivation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnGeometryOutcome {
    /// All required evidence was representable and geometry was derived.
    Derived(ColumnGeometry),
    /// Trusted native evidence is not yet available.
    Pending(PendingCause),
    /// A known constraint or numeric representation prevents geometry.
    Blocked(BlockedCause),
    /// The input topology cannot define a column presentation.
    InvalidInput(GeometryInputError),
}

/// Derives Stack or Tabs geometry from trusted numeric inputs.
///
/// Missing evidence returns [`PendingCause::NativeEvidenceUnknown`]. Inverted
/// constraints return [`BlockedCause::ConstraintConflict`], while invalid
/// numeric geometry, failed checked arithmetic, or non-representable frames
/// return [`BlockedCause::Unrepresentable`]. Empty items, duplicate item
/// identities, and a missing active item return
/// [`ColumnGeometryOutcome::InvalidInput`]. The function has no side effects.
#[must_use]
pub fn derive_column_geometry(input: &ColumnGeometryInput) -> ColumnGeometryOutcome {
    if let Err(failure) = validate_inputs(input) {
        return failure;
    }
    if let Err(failure) = validate_tiling_eligibility(input) {
        return failure;
    }

    let horizontal_evidence: Vec<_> = input
        .items
        .iter()
        .map(|item| item.horizontal_evidence)
        .collect();
    let column_width = match resolve_column_width(
        input.viewport.slot_width,
        input.viewport.strip_width,
        &horizontal_evidence,
    ) {
        ColumnWidthOutcome::Resolved(width) => width,
        ColumnWidthOutcome::PendingUnknown => {
            return ColumnGeometryOutcome::Pending(PendingCause::NativeEvidenceUnknown);
        }
        ColumnWidthOutcome::ConstraintConflict => {
            return ColumnGeometryOutcome::Blocked(BlockedCause::ConstraintConflict);
        }
        ColumnWidthOutcome::Unrepresentable => {
            return ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable);
        }
    };

    let stack_vertical = match project_stack_heights(input) {
        Ok(projections) => projections,
        Err(failure) => return failure,
    };
    let mode = match select_mode(input, &stack_vertical) {
        Ok(mode) => mode,
        Err(failure) => return failure,
    };
    let items = match project_item_geometries(input, column_width.actual, mode, &stack_vertical) {
        Ok(items) => items,
        Err(failure) => return failure,
    };

    let summary = ColumnPresentationSummary::default();
    let active = active_presentation(input.active_item, &items);
    let projection_chain = build_projection_chain(input, column_width, &stack_vertical, &items);

    ColumnGeometryOutcome::Derived(ColumnGeometry {
        mode,
        column_width,
        summary,
        active,
        items,
        projection_chain,
    })
}

fn validate_tiling_eligibility(input: &ColumnGeometryInput) -> Result<(), ColumnGeometryOutcome> {
    let viewport = TilingViewport {
        width: input.viewport.strip_width,
        height: input.viewport.height,
    };
    let mut pending_unknown = false;
    let mut constraint_conflict = false;
    let mut unrepresentable = false;

    for item in &input.items {
        match classify_tiling_eligibility(
            viewport,
            ItemTilingEvidence {
                horizontal: item.horizontal_evidence,
                vertical: item.vertical_evidence,
            },
        ) {
            TilingEligibility::Eligible => {}
            TilingEligibility::TooLarge(axis) => {
                return Err(ColumnGeometryOutcome::InvalidInput(
                    GeometryInputError::IneligibleItem { id: item.id, axis },
                ));
            }
            TilingEligibility::PendingUnknown => pending_unknown = true,
            TilingEligibility::ConstraintConflict => constraint_conflict = true,
            TilingEligibility::Unrepresentable => unrepresentable = true,
        }
    }

    if pending_unknown {
        return Err(ColumnGeometryOutcome::Pending(
            PendingCause::NativeEvidenceUnknown,
        ));
    }
    if constraint_conflict {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::ConstraintConflict,
        ));
    }
    if unrepresentable {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        ));
    }
    Ok(())
}

fn project_stack_heights(
    input: &ColumnGeometryInput,
) -> Result<Vec<AxisClassification>, ColumnGeometryOutcome> {
    input
        .items
        .iter()
        .map(|item| {
            let classification = non_conflicting_projection(project_axis(
                input.viewport.height,
                item.requested_height,
                item.vertical_evidence,
            ))?;
            if classification.fit == AxisFit::Oversized {
                return Err(ColumnGeometryOutcome::Blocked(
                    BlockedCause::Unrepresentable,
                ));
            }
            Ok(classification)
        })
        .collect()
}

fn select_mode(
    input: &ColumnGeometryInput,
    stack_vertical: &[AxisClassification],
) -> Result<ColumnPresentationMode, ColumnGeometryOutcome> {
    for classification in stack_vertical {
        if classification.fit == AxisFit::Oversized {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        }
    }

    let stack_heights = stack_vertical
        .iter()
        .filter_map(|classification| classification.effective);
    let Some(stack_content_height) = checked_sum_extents(stack_heights) else {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        ));
    };
    Ok(presentation_mode_for_stack_content(
        stack_content_height,
        input.viewport.height,
    ))
}

fn project_item_geometries(
    input: &ColumnGeometryInput,
    effective_column_width: i64,
    mode: ColumnPresentationMode,
    stack_vertical: &[AxisClassification],
) -> Result<Vec<TabsItemGeometry>, ColumnGeometryOutcome> {
    let mut items = Vec::with_capacity(input.items.len());
    let mut next_y = input.viewport.origin.y;
    for (item, stack_classification) in input.items.iter().zip(stack_vertical) {
        let frame_width = non_conflicting_projection(project_axis(
            effective_column_width,
            effective_column_width,
            item.horizontal_evidence,
        ))?;
        let Some(width) = frame_width.effective else {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        };
        if width > effective_column_width {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        }
        let x_offset = centered_offset(width, effective_column_width)?;

        let requested_height = match mode {
            ColumnPresentationMode::Stack => stack_classification.requested,
            ColumnPresentationMode::TabsFill => input.viewport.height,
        };
        let frame_height = non_conflicting_projection(project_axis(
            input.viewport.height,
            requested_height,
            item.vertical_evidence,
        ))?;
        let Some(height) = frame_height.effective else {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        };
        if height > input.viewport.height {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        }

        let base_y = match mode {
            ColumnPresentationMode::Stack => next_y,
            ColumnPresentationMode::TabsFill => input
                .viewport
                .origin
                .y
                .checked_add(centered_offset(height, input.viewport.height)?)
                .ok_or(ColumnGeometryOutcome::Blocked(
                    BlockedCause::Unrepresentable,
                ))?,
        };
        let Some(x) = input.viewport.origin.x.checked_add(x_offset) else {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        };
        let y = base_y;
        let origin = SlotPoint { x, y };
        let Some(frame) = checked_frame(origin, width, height) else {
            return Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable,
            ));
        };
        if mode == ColumnPresentationMode::Stack {
            let Some(y) = next_y.checked_add(height) else {
                return Err(ColumnGeometryOutcome::Blocked(
                    BlockedCause::Unrepresentable,
                ));
            };
            next_y = y;
        }

        items.push(TabsItemGeometry {
            id: item.id,
            frame,
            horizontal: fit_step(frame_width),
            vertical: fit_step(frame_height),
            stack_vertical: fit_step(*stack_classification),
        });
    }
    Ok(items)
}

fn build_projection_chain(
    input: &ColumnGeometryInput,
    column_width: ColumnWidth,
    stack_vertical: &[AxisClassification],
    items: &[TabsItemGeometry],
) -> Vec<TabsProjectionStep> {
    let mut projection_chain = Vec::new();
    projection_chain.push(TabsProjectionStep {
        stage: ProjectionStage::ColumnWidth,
        item: None,
        fit: column_width_step(input.viewport.slot_width, column_width.actual),
    });
    for (item, classification) in input.items.iter().zip(stack_vertical) {
        projection_chain.push(TabsProjectionStep {
            stage: ProjectionStage::StackHeight,
            item: Some(item.id),
            fit: fit_step(*classification),
        });
    }
    for item in items {
        projection_chain.push(TabsProjectionStep {
            stage: ProjectionStage::FrameWidth,
            item: Some(item.id),
            fit: item.horizontal,
        });
        projection_chain.push(TabsProjectionStep {
            stage: ProjectionStage::FrameHeight,
            item: Some(item.id),
            fit: item.vertical,
        });
    }
    projection_chain
}

fn validate_inputs(input: &ColumnGeometryInput) -> Result<(), ColumnGeometryOutcome> {
    if input.items.is_empty() {
        return Err(ColumnGeometryOutcome::InvalidInput(
            GeometryInputError::EmptyItems,
        ));
    }

    let mut seen_items = HashSet::with_capacity(input.items.len());
    for item in &input.items {
        if !seen_items.insert(item.id) {
            return Err(ColumnGeometryOutcome::InvalidInput(
                GeometryInputError::DuplicateItem(item.id),
            ));
        }
    }

    if let Some(active_item) = input.active_item
        && !seen_items.contains(&active_item)
    {
        return Err(ColumnGeometryOutcome::InvalidInput(
            GeometryInputError::MissingActiveItem(active_item),
        ));
    }

    let invalid_viewport = input.viewport.origin.y < 0
        || input.viewport.slot_width <= 0
        || input.viewport.height <= 0
        || input.viewport.strip_width <= 0
        || input
            .viewport
            .origin
            .y
            .checked_add(input.viewport.height)
            .is_none()
        || input
            .viewport
            .origin
            .x
            .checked_add(input.viewport.slot_width)
            .is_none();
    if invalid_viewport || input.items.iter().any(|item| item.requested_height <= 0) {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        ));
    }
    Ok(())
}

fn non_conflicting_projection(
    outcome: AxisProjectionOutcome,
) -> Result<AxisClassification, ColumnGeometryOutcome> {
    match outcome {
        AxisProjectionOutcome::Classified(classification)
            if classification.fit == AxisFit::Conflict =>
        {
            Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::ConstraintConflict,
            ))
        }
        AxisProjectionOutcome::Classified(classification) => Ok(classification),
        AxisProjectionOutcome::UnknownEvidence => Err(ColumnGeometryOutcome::Pending(
            PendingCause::NativeEvidenceUnknown,
        )),
        AxisProjectionOutcome::Unrepresentable => Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        )),
    }
}

fn ineligible_item(id: StackItemId, axis: TooLargeAxis) -> ColumnGeometryOutcome {
    ColumnGeometryOutcome::InvalidInput(GeometryInputError::IneligibleItem { id, axis })
}

fn centered_offset(frame_extent: i64, available_extent: i64) -> Result<i64, ColumnGeometryOutcome> {
    if frame_extent > available_extent {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        ));
    }
    match align_axis(frame_extent, available_extent) {
        AxisAlignmentOutcome::Aligned(alignment) => Ok(alignment.offset),
        AxisAlignmentOutcome::Unrepresentable => Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        )),
    }
}

fn column_width_step(available: i64, actual: i64) -> AxisFitStep {
    let fit = match actual.cmp(&available) {
        std::cmp::Ordering::Greater => AxisFit::Oversized,
        std::cmp::Ordering::Less => AxisFit::Slack,
        std::cmp::Ordering::Equal => AxisFit::Fill,
    };
    AxisFitStep {
        available,
        requested: available,
        effective: Some(actual),
        fit,
    }
}

fn fit_step(classification: AxisClassification) -> AxisFitStep {
    AxisFitStep {
        available: classification.available,
        requested: classification.requested,
        effective: classification.effective,
        fit: classification.fit,
    }
}

fn checked_frame(origin: SlotPoint, width: i64, height: i64) -> Option<SlotRect> {
    origin.y.checked_add(height)?;
    origin.x.checked_add(width)?;
    (origin.y >= 0).then_some(SlotRect {
        origin,
        width,
        height,
    })
}

fn checked_sum_extents(extents: impl IntoIterator<Item = i64>) -> Option<i64> {
    extents.into_iter().try_fold(0_i64, i64::checked_add)
}

fn active_presentation(
    active_item: Option<StackItemId>,
    items: &[TabsItemGeometry],
) -> ActivePresentation {
    let Some(item_id) = active_item else {
        return ActivePresentation::empty();
    };
    let Some(item) = items.iter().find(|item| item.id == item_id) else {
        return ActivePresentation::empty();
    };
    ActivePresentation::from_item_fits(item_id, item.horizontal.fit, item.vertical.fit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::ActiveCompleteness;

    const ORIGIN: SlotPoint = SlotPoint { x: 100, y: 50 };
    const ITEM_A: StackItemId = StackItemId(1);
    const ITEM_B: StackItemId = StackItemId(2);
    const ITEM_C: StackItemId = StackItemId(3);

    fn known(min: i64, max: i64) -> MergedAxisEvidence {
        MergedAxisEvidence::Known { min, max }
    }

    fn viewport() -> ColumnViewport {
        ColumnViewport {
            origin: ORIGIN,
            slot_width: 400,
            height: 600,
            strip_width: 1_000,
        }
    }

    fn item(id: StackItemId, requested_height: i64, vertical: MergedAxisEvidence) -> TabsItemInput {
        TabsItemInput {
            id,
            requested_height,
            horizontal_evidence: known(1, 1_000),
            vertical_evidence: vertical,
        }
    }

    fn input(items: Vec<TabsItemInput>, active_item: Option<StackItemId>) -> ColumnGeometryInput {
        ColumnGeometryInput {
            viewport: viewport(),
            items,
            active_item,
        }
    }

    fn derived(input: &ColumnGeometryInput) -> ColumnGeometry {
        match derive_column_geometry(input) {
            ColumnGeometryOutcome::Derived(geometry) => geometry,
            other => panic!("expected derived geometry, got {other:?}"),
        }
    }

    fn ineligible(id: StackItemId) -> ColumnGeometryOutcome {
        ColumnGeometryOutcome::InvalidInput(GeometryInputError::IneligibleItem {
            id,
            axis: TooLargeAxis::Height,
        })
    }

    #[test]
    fn empty_items_are_invalid_input() {
        assert_eq!(
            derive_column_geometry(&input(Vec::new(), None)),
            ColumnGeometryOutcome::InvalidInput(GeometryInputError::EmptyItems)
        );
    }

    #[test]
    fn duplicate_stack_item_ids_are_invalid_input() {
        let duplicate_items = input(
            vec![
                item(ITEM_A, 100, known(1, 10_000)),
                item(ITEM_A, 200, known(1, 10_000)),
            ],
            Some(ITEM_A),
        );

        assert_eq!(
            derive_column_geometry(&duplicate_items),
            ColumnGeometryOutcome::InvalidInput(GeometryInputError::DuplicateItem(ITEM_A))
        );
    }

    #[test]
    fn active_item_missing_from_items_is_invalid_input() {
        let missing_active = input(
            vec![
                item(ITEM_A, 100, known(1, 10_000)),
                item(ITEM_B, 100, known(1, 10_000)),
            ],
            Some(ITEM_C),
        );

        assert_eq!(
            derive_column_geometry(&missing_active),
            ColumnGeometryOutcome::InvalidInput(GeometryInputError::MissingActiveItem(ITEM_C))
        );
    }

    #[test]
    fn no_active_selection_remains_valid_with_items() {
        let geometry = derived(&input(vec![item(ITEM_A, 100, known(1, 10_000))], None));

        assert_eq!(geometry.items.len(), 1);
        assert_eq!(geometry.active, ActivePresentation::empty());
    }

    #[test]
    fn individually_fitting_items_switch_to_tabs_when_stack_sum_exceeds_viewport() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 300, known(1, 500)),
                item(ITEM_B, 300, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.slot_width = 700;
        geometry_input.viewport.strip_width = 700;
        geometry_input.viewport.height = 500;
        for item in &mut geometry_input.items {
            item.horizontal_evidence = known(1, 700);
        }

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.mode, ColumnPresentationMode::TabsFill);
        assert_eq!(
            geometry.items[0].frame,
            SlotRect {
                origin: ORIGIN,
                width: 700,
                height: 500,
            }
        );
        assert_eq!(geometry.items[1].frame, geometry.items[0].frame);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn vertical_too_large_is_an_explicit_ineligible_item() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(600, 700))], Some(ITEM_A));
        geometry_input.viewport.height = 500;

        assert_eq!(derive_column_geometry(&geometry_input), ineligible(ITEM_A));
    }

    #[test]
    fn horizontal_overflow_is_eligible_and_raises_the_column_width() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 500))], Some(ITEM_A));
        geometry_input.viewport.strip_width = 700;
        geometry_input.items[0].horizontal_evidence = known(800, 900);

        let geometry = derived(&geometry_input);
        assert_eq!(geometry.column_width.lower, 800);
        assert_eq!(geometry.column_width.actual, 800);
        assert_eq!(geometry.column_width.full_width, 800);
        assert_eq!(geometry.items[0].frame.width, 800);
    }

    #[test]
    fn too_large_on_both_axes_reports_only_height() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(600, 700))], Some(ITEM_A));
        geometry_input.viewport.height = 500;
        geometry_input.viewport.strip_width = 700;
        geometry_input.items[0].horizontal_evidence = known(800, 900);

        assert_eq!(derive_column_geometry(&geometry_input), ineligible(ITEM_A));
    }

    #[test]
    fn known_vertical_too_large_wins_over_horizontal_unknown() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(600, 700))], Some(ITEM_A));
        geometry_input.viewport.height = 500;
        geometry_input.items[0].horizontal_evidence = MergedAxisEvidence::Unknown;

        assert_eq!(derive_column_geometry(&geometry_input), ineligible(ITEM_A));
    }

    #[test]
    fn any_unknown_eligible_item_is_pending() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 100, known(1, 500)),
                item(ITEM_B, 100, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.items[1].horizontal_evidence = MergedAxisEvidence::Unknown;

        assert_eq!(
            derive_column_geometry(&geometry_input),
            ColumnGeometryOutcome::Pending(PendingCause::NativeEvidenceUnknown)
        );
    }

    #[test]
    fn inverted_known_range_is_a_constraint_conflict() {
        let conflict = input(vec![item(ITEM_A, 100, known(800, 700))], Some(ITEM_A));
        assert_eq!(
            derive_column_geometry(&conflict),
            ColumnGeometryOutcome::Blocked(BlockedCause::ConstraintConflict)
        );
    }

    #[test]
    fn column_width_uses_all_item_maxima_and_centers_narrow_items() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 100, known(1, 500)),
                item(ITEM_B, 100, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.slot_width = 900;
        geometry_input.viewport.strip_width = 900;
        geometry_input.items[0].horizontal_evidence = known(100, 600);
        geometry_input.items[1].horizontal_evidence = known(100, 900);

        let geometry = derived(&geometry_input);

        assert_eq!(
            geometry.column_width,
            ColumnWidth {
                actual: 900,
                full_width: 900,
                lower: 100,
                upper: 900,
            }
        );
        assert_eq!(
            geometry.items[0].frame,
            SlotRect {
                origin: SlotPoint { x: 250, y: 50 },
                width: 600,
                height: 100,
            }
        );
        assert_eq!(geometry.items[1].frame.width, 900);
        assert_eq!(geometry.items[1].frame.origin.x, ORIGIN.x);
        assert!(!geometry.summary.has_oversized_horizontal);
        assert!(!geometry.summary.has_oversized_vertical);
    }

    #[test]
    fn known_unbounded_anywhere_makes_full_width_the_viewport() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 100, known(1, 500)),
                item(ITEM_B, 100, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.strip_width = 700;
        geometry_input.items[0].horizontal_evidence = MergedAxisEvidence::KnownUnbounded;

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.column_width.full_width, 700);
        assert_eq!(geometry.column_width.actual, 400);
        assert_eq!(geometry.items[0].frame.width, 400);
    }

    #[test]
    fn content_max_above_viewport_caps_full_width_to_viewport() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 500))], Some(ITEM_A));
        geometry_input.viewport.slot_width = 900;
        geometry_input.viewport.strip_width = 900;
        geometry_input.items[0].horizontal_evidence = known(100, 1_200);

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.column_width.full_width, 900);
        assert_eq!(geometry.column_width.actual, 900);
    }

    #[test]
    fn narrower_upper_bound_clamps_current_width_without_restoring_it_later() {
        let make_input = || {
            let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 500))], Some(ITEM_A));
            geometry_input.viewport.slot_width = 900;
            geometry_input.viewport.strip_width = 900;
            geometry_input
        };

        let mut narrowed = make_input();
        narrowed.items[0].horizontal_evidence = known(100, 600);
        assert_eq!(derived(&narrowed).column_width.actual, 600);

        let mut widened = make_input();
        widened.viewport.slot_width = 600;
        widened.items[0].horizontal_evidence = known(100, 900);
        let widened_geometry = derived(&widened);
        assert_eq!(widened_geometry.column_width.actual, 600);
        assert_eq!(widened_geometry.column_width.full_width, 900);
    }

    #[test]
    fn lower_bound_expands_current_width_to_the_native_minimum() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 500))], Some(ITEM_A));
        geometry_input.viewport.slot_width = 400;
        geometry_input.viewport.strip_width = 900;
        geometry_input.items[0].horizontal_evidence = known(700, 900);

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.column_width.actual, 700);
        assert_eq!(geometry.column_width.lower, 700);
        assert_eq!(geometry.items[0].frame.width, 700);
        assert_eq!(geometry.items[0].frame.origin.x, ORIGIN.x);
    }

    #[test]
    fn stack_stays_top_aligned_and_leaves_surplus_at_the_bottom() {
        let geometry = derived(&input(
            vec![
                item(ITEM_A, 200, known(1, 600)),
                item(ITEM_B, 300, known(1, 600)),
            ],
            Some(ITEM_A),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::Stack);
        assert_eq!(
            geometry.items[0].frame,
            SlotRect {
                origin: ORIGIN,
                width: 400,
                height: 200,
            }
        );
        assert_eq!(
            geometry.items[1].frame,
            SlotRect {
                origin: SlotPoint { x: 100, y: 250 },
                width: 400,
                height: 300,
            }
        );
        assert_eq!(
            geometry.items[1].frame.origin.y + geometry.items[1].frame.height,
            550
        );
    }

    #[test]
    fn tabs_centers_axis_slacks_for_height_and_width() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 300, known(1, 400)),
                item(ITEM_B, 300, known(1, 500)),
                item(ITEM_C, 300, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.slot_width = 900;
        geometry_input.viewport.strip_width = 900;
        geometry_input.viewport.height = 500;
        geometry_input.items[0].horizontal_evidence = known(100, 600);
        geometry_input.items[1].horizontal_evidence = known(100, 900);
        geometry_input.items[2].horizontal_evidence = known(100, 900);

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.mode, ColumnPresentationMode::TabsFill);
        assert_eq!(
            geometry.items[0].frame,
            SlotRect {
                origin: SlotPoint { x: 250, y: 100 },
                width: 600,
                height: 400,
            }
        );
    }

    #[test]
    fn odd_alignment_remainder_is_consistently_trailing_on_both_axes() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 300, known(1, 499)),
                item(ITEM_B, 300, known(1, 500)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.slot_width = 900;
        geometry_input.viewport.strip_width = 900;
        geometry_input.viewport.height = 500;
        geometry_input.items[0].horizontal_evidence = known(100, 599);
        geometry_input.items[1].horizontal_evidence = known(100, 900);

        let geometry = derived(&geometry_input);
        let frame = geometry.items[0].frame;
        let right_space = (ORIGIN.x + 900) - (frame.origin.x + frame.width);
        let bottom_space = (ORIGIN.y + 500) - (frame.origin.y + frame.height);

        assert_eq!(geometry.mode, ColumnPresentationMode::TabsFill);
        assert_eq!(frame.origin, SlotPoint { x: 250, y: 50 });
        assert_eq!((frame.width, frame.height), (599, 499));
        assert_eq!((right_space, bottom_space), (151, 1));
    }

    #[test]
    fn projection_chain_reflects_actual_column_width_and_every_final_frame_axis() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 300, known(1, 500)),
                item(ITEM_B, 300, known(1, 500)),
            ],
            Some(ITEM_B),
        );
        geometry_input.viewport.slot_width = 400;
        geometry_input.viewport.strip_width = 900;
        geometry_input.viewport.height = 500;
        geometry_input.items[0].horizontal_evidence = known(100, 600);
        geometry_input.items[1].horizontal_evidence = known(100, 900);

        let geometry = derived(&geometry_input);
        let column_steps: Vec<_> = geometry
            .projection_chain
            .iter()
            .filter(|step| step.stage == ProjectionStage::ColumnWidth)
            .collect();
        let stack_steps: Vec<_> = geometry
            .projection_chain
            .iter()
            .filter(|step| step.stage == ProjectionStage::StackHeight)
            .collect();
        let width_steps: Vec<_> = geometry
            .projection_chain
            .iter()
            .filter(|step| step.stage == ProjectionStage::FrameWidth)
            .collect();
        let height_steps: Vec<_> = geometry
            .projection_chain
            .iter()
            .filter(|step| step.stage == ProjectionStage::FrameHeight)
            .collect();

        assert_eq!(column_steps.len(), 1);
        assert_eq!(
            column_steps[0].fit.effective,
            Some(geometry.column_width.actual)
        );
        assert_eq!(stack_steps.len(), geometry.items.len());
        assert_eq!(width_steps.len(), geometry.items.len());
        assert_eq!(height_steps.len(), geometry.items.len());
        for item in &geometry.items {
            let width = width_steps
                .iter()
                .find(|step| step.item == Some(item.id))
                .expect("every item has a frame-width step");
            let height = height_steps
                .iter()
                .find(|step| step.item == Some(item.id))
                .expect("every item has a frame-height step");
            assert_eq!(width.fit, item.horizontal);
            assert_eq!(height.fit, item.vertical);
            assert_eq!(width.fit.effective, Some(item.frame.width));
            assert_eq!(height.fit.effective, Some(item.frame.height));
        }
        assert_eq!(geometry.active.item, Some(ITEM_B));
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn exact_boundaries_remain_stack_and_fill() {
        let equal_stack_content = derived(&input(
            vec![
                item(ITEM_A, 300, known(1, 600)),
                item(ITEM_B, 300, known(1, 600)),
            ],
            Some(ITEM_A),
        ));
        assert_eq!(equal_stack_content.mode, ColumnPresentationMode::Stack);

        let max_equals_available =
            derived(&input(vec![item(ITEM_A, 600, known(1, 600))], Some(ITEM_A)));
        assert_eq!(max_equals_available.items[0].vertical.fit, AxisFit::Fill);

        let min_equals_available = derived(&input(
            vec![item(ITEM_A, 600, known(600, 1_000))],
            Some(ITEM_A),
        ));
        assert_eq!(min_equals_available.items[0].vertical.fit, AxisFit::Fill);
        assert_eq!(min_equals_available.mode, ColumnPresentationMode::Stack);
    }

    #[test]
    fn fixed_sizes_and_unbounded_evidence_keep_projection_invariants() {
        let mut fixed = input(vec![item(ITEM_A, 500, known(500, 500))], Some(ITEM_A));
        fixed.items[0].horizontal_evidence = known(300, 300);
        let fixed_geometry = derived(&fixed);
        assert_eq!(
            fixed_geometry.items[0].frame,
            SlotRect {
                origin: SlotPoint { x: 100, y: 50 },
                width: 300,
                height: 500,
            }
        );

        let unbounded = derived(&input(
            vec![item(ITEM_A, 100, MergedAxisEvidence::KnownUnbounded)],
            Some(ITEM_A),
        ));
        assert_eq!(unbounded.items[0].horizontal.fit, AxisFit::Fill);
        assert_eq!(unbounded.items[0].vertical.fit, AxisFit::Fill);
        assert_eq!(unbounded.column_width.full_width, 1_000);
    }

    #[test]
    fn invalid_or_unrepresentable_values_are_never_saturated() {
        let mut nonpositive_viewport =
            input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        nonpositive_viewport.viewport.height = 0;
        assert_eq!(
            derive_column_geometry(&nonpositive_viewport),
            ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable)
        );

        let mut overflowing_viewport =
            input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        overflowing_viewport.viewport.origin.y = i64::MAX;
        assert_eq!(
            derive_column_geometry(&overflowing_viewport),
            ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable)
        );

        let nonpositive_request = input(vec![item(ITEM_A, 0, known(1, 10_000))], Some(ITEM_A));
        assert_eq!(
            derive_column_geometry(&nonpositive_request),
            ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable)
        );
    }
}
