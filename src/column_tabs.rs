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
use crate::config::column_tabs::TabsBarPosition;
use crate::presentation::{
    ActivePresentation, AxisFitStep, BlockedCause, ColumnPresentationSummary, PendingCause,
    SlotPoint, SlotRect, StackItemId,
};
use crate::tiling_core::{
    AxisAlignmentOutcome, ColumnWidth, ColumnWidthOutcome, ItemTilingEvidence, TilingEligibility,
    TilingViewport, TooLargeAxes, align_axis, classify_tiling_eligibility, resolve_column_width,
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

/// One Column Tabs column's bar rectangle and the window content beside it.
///
/// The bar is **additive** chrome
/// ([ADR 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)):
/// the content rectangle keeps the width and the full height its column was
/// given, and the bar occupies `bar_width` points next to it. The two rectangles
/// are disjoint, and together they are the column's
/// [`column_extent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsBarSlot {
    /// The bar's own rectangle, in the same slot space as the column.
    pub bar: SlotRect,
    /// The window content rectangle: the bar never changes it.
    pub content: SlotRect,
}

/// The horizontal space one column occupies in its strip.
///
/// A Stack column occupies its content width alone; a Tabs column adds its bar
/// width beside the content. Column positions, the strip's total extent and its
/// horizontal scroll bounds all read this sum, while window frames read only the
/// content width.
#[must_use]
pub fn column_extent(content_width: i64, bar_width: i64) -> Option<i64> {
    content_width.checked_add(bar_width)
}

/// Why a Column Tabs column shows no bar. Reported as a diagnostic; it never
/// changes authored layout intent, never demotes an item to floating, and never
/// resizes a window.
///
/// Only genuinely undrawable states are here: the bar no longer depends on a
/// window's native minimum size, because it no longer takes height from the
/// window content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarSuppressed {
    /// The configured bar has no positive width, so there is nothing to draw.
    NoBarWidth {
        /// Configured bar width in slot points.
        bar_width: i64,
    },
    /// The column has no positive content width, so it has no content edge for a
    /// bar to sit beside.
    NoContentWidth {
        /// The column's content width in slot points.
        content_width: i64,
    },
    /// The bar's x coordinate does not fit slot points.
    Unrepresentable {
        /// The content's left edge in slot points.
        content_x: i64,
        /// The bar width in slot points.
        bar_width: i64,
    },
}

/// The result of placing one Column Tabs bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarPlacement {
    /// The bar is placed beside the content.
    Placed(TabsBarSlot),
    /// The bar is not shown; the content keeps the whole column.
    Suppressed(TabsBarSuppressed),
}

/// Places one Column Tabs bar beside its column's window content.
///
/// `content` is the window content rectangle the column was laid out with: its
/// width is the resolved content width and its height is the column viewport
/// height. The bar takes the same height on the requested side, so the two
/// rectangles can never overlap and the bar never takes height from the content.
#[must_use]
pub fn place_tabs_bar(
    content: SlotRect,
    bar_width: i64,
    position: TabsBarPosition,
) -> TabsBarPlacement {
    if bar_width <= 0 {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarWidth { bar_width });
    }
    if content.width <= 0 {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentWidth {
            content_width: content.width,
        });
    }
    let bar_x = match position {
        TabsBarPosition::Right => content.origin.x.checked_add(content.width),
        TabsBarPosition::Left => content.origin.x.checked_sub(bar_width),
    };
    let Some(bar_x) = bar_x else {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::Unrepresentable {
            content_x: content.origin.x,
            bar_width,
        });
    };
    TabsBarPlacement::Placed(TabsBarSlot {
        bar: SlotRect {
            origin: SlotPoint {
                x: bar_x,
                y: content.origin.y,
            },
            width: bar_width,
            height: content.height,
        },
        content,
    })
}

#[cfg(test)]
mod side_chrome_tests {
    use super::*;

    const CONTENT: SlotRect = SlotRect {
        origin: SlotPoint { x: 400, y: 0 },
        width: 300,
        height: 800,
    };

    fn placed(content: SlotRect, bar_width: i64, position: TabsBarPosition) -> TabsBarSlot {
        match place_tabs_bar(content, bar_width, position) {
            TabsBarPlacement::Placed(slot) => slot,
            other @ TabsBarPlacement::Suppressed(_) => {
                panic!("expected a placed bar, got {other:?}")
            }
        }
    }

    #[test]
    fn a_right_bar_sits_after_the_content_at_the_same_full_height() {
        let slot = placed(CONTENT, 28, TabsBarPosition::Right);
        assert_eq!(slot.content, CONTENT, "the bar never edits the content");
        assert_eq!(
            slot.bar,
            SlotRect {
                origin: SlotPoint { x: 700, y: 0 },
                width: 28,
                height: 800,
            }
        );
        assert_eq!(
            slot.bar.origin.x,
            slot.content.origin.x + slot.content.width
        );
        assert_eq!(slot.bar.origin.y, slot.content.origin.y);
        assert_eq!(slot.bar.height, slot.content.height);
    }

    #[test]
    fn a_left_bar_sits_before_the_content_at_the_same_full_height() {
        let slot = placed(CONTENT, 28, TabsBarPosition::Left);
        assert_eq!(slot.content, CONTENT);
        assert_eq!(
            slot.bar,
            SlotRect {
                origin: SlotPoint { x: 372, y: 0 },
                width: 28,
                height: 800,
            }
        );
        assert_eq!(
            slot.bar.origin.x + slot.bar.width,
            slot.content.origin.x,
            "a left bar ends where the content starts"
        );
    }

    #[test]
    fn the_two_rectangles_never_overlap_and_add_up_to_the_column_extent() {
        for position in [TabsBarPosition::Left, TabsBarPosition::Right] {
            let slot = placed(CONTENT, 28, position);
            let left = slot.bar.origin.x.min(slot.content.origin.x);
            let right = (slot.bar.origin.x + slot.bar.width)
                .max(slot.content.origin.x + slot.content.width);
            assert_eq!(
                right - left,
                column_extent(CONTENT.width, 28).expect("extent"),
                "content plus bar is the whole column extent"
            );
            let overlap = (slot.bar.origin.x + slot.bar.width)
                .min(slot.content.origin.x + slot.content.width)
                - slot.bar.origin.x.max(slot.content.origin.x);
            assert!(overlap <= 0, "the bar and the content never overlap");
        }
    }

    #[test]
    fn a_bar_without_width_or_content_is_suppressed_and_the_content_is_unchanged() {
        assert_eq!(
            place_tabs_bar(CONTENT, 0, TabsBarPosition::Right),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarWidth { bar_width: 0 })
        );
        let narrow = SlotRect {
            width: 0,
            ..CONTENT
        };
        assert_eq!(
            place_tabs_bar(narrow, 28, TabsBarPosition::Right),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentWidth { content_width: 0 })
        );
    }

    #[test]
    fn a_narrow_content_and_a_wide_bar_are_both_legal() {
        // 40pt of content beside a 72pt bar: the bar is wider than the window, and
        // that is a legal column; only the strip's horizontal scroll absorbs it.
        let narrow = SlotRect {
            origin: SlotPoint { x: 0, y: 0 },
            width: 40,
            height: 800,
        };
        let slot = placed(narrow, 72, TabsBarPosition::Right);
        assert_eq!(slot.bar.origin.x, 40);
        assert_eq!(slot.bar.width, 72);
        assert_eq!(column_extent(40, 72), Some(112));
    }

    #[test]
    fn content_plus_bar_extent_is_checked() {
        assert_eq!(column_extent(i64::MAX, 1), None);
        assert_eq!(column_extent(-1, 0), Some(-1));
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
        /// Axes on which the item's native minimum exceeds the viewport.
        axes: TooLargeAxes,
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
            TilingEligibility::TooLarge(axes) => {
                return Err(ColumnGeometryOutcome::InvalidInput(
                    GeometryInputError::IneligibleItem { id: item.id, axes },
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

fn ineligible_item(id: StackItemId, axes: TooLargeAxes) -> ColumnGeometryOutcome {
    ColumnGeometryOutcome::InvalidInput(GeometryInputError::IneligibleItem { id, axes })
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

    fn ineligible(id: StackItemId, horizontal: bool, vertical: bool) -> ColumnGeometryOutcome {
        ColumnGeometryOutcome::InvalidInput(GeometryInputError::IneligibleItem {
            id,
            axes: TooLargeAxes {
                horizontal,
                vertical,
            },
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

        assert_eq!(
            derive_column_geometry(&geometry_input),
            ineligible(ITEM_A, false, true)
        );
    }

    #[test]
    fn horizontal_too_large_uses_strip_width_and_is_an_explicit_ineligible_item() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 500))], Some(ITEM_A));
        geometry_input.viewport.strip_width = 700;
        geometry_input.items[0].horizontal_evidence = known(800, 900);

        assert_eq!(
            derive_column_geometry(&geometry_input),
            ineligible(ITEM_A, true, false)
        );
        assert!(!matches!(
            derive_column_geometry(&geometry_input),
            ColumnGeometryOutcome::Derived(ColumnGeometry {
                mode: ColumnPresentationMode::TabsFill,
                ..
            })
        ));
    }

    #[test]
    fn too_large_on_both_axes_reports_both_axes() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(600, 700))], Some(ITEM_A));
        geometry_input.viewport.height = 500;
        geometry_input.viewport.strip_width = 700;
        geometry_input.items[0].horizontal_evidence = known(800, 900);

        assert_eq!(
            derive_column_geometry(&geometry_input),
            ineligible(ITEM_A, true, true)
        );
    }

    #[test]
    fn known_vertical_too_large_wins_over_horizontal_unknown() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(600, 700))], Some(ITEM_A));
        geometry_input.viewport.height = 500;
        geometry_input.items[0].horizontal_evidence = MergedAxisEvidence::Unknown;

        assert_eq!(
            derive_column_geometry(&geometry_input),
            ineligible(ITEM_A, false, true)
        );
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

    fn slot(x: i64, y: i64, width: i64, height: i64) -> SlotRect {
        SlotRect {
            origin: SlotPoint { x, y },
            width,
            height,
        }
    }

    #[test]
    fn a_right_bar_is_additive_and_leaves_the_window_content_untouched() {
        // A 512pt column whose content is a full-height 900pt viewport: the bar
        // adds 28pt beside it, and the window keeps every point of its width and
        // height.
        let content = slot(300, 100, 512, 900);
        let placement = place_tabs_bar(content, 28, TabsBarPosition::Right);
        let TabsBarPlacement::Placed(placed) = placement else {
            panic!("a 28pt bar beside 512pt content must be placed: {placement:?}");
        };
        assert_eq!(
            placed.content, content,
            "the bar never resizes or moves the window content"
        );
        assert_eq!(placed.bar.origin.x, 300 + 512);
        assert_eq!(placed.bar.origin.y, 100);
        assert_eq!(placed.bar.width, 28);
        assert_eq!(placed.bar.height, 900);
        assert_eq!(
            column_extent(content.width, 28),
            Some(540),
            "the column extent is content plus bar"
        );
    }

    #[test]
    fn a_left_bar_is_additive_and_sits_before_the_content() {
        let content = slot(300, 100, 512, 900);
        let TabsBarPlacement::Placed(placed) = place_tabs_bar(content, 28, TabsBarPosition::Left)
        else {
            panic!("a left bar must be placed");
        };
        assert_eq!(placed.content, content);
        assert_eq!(placed.bar.origin.x, 300 - 28);
        assert_eq!(placed.bar.height, 900);
        assert_eq!(
            placed.bar.origin.x + placed.bar.width,
            placed.content.origin.x
        );
    }

    #[test]
    fn the_two_sides_differ_only_in_which_side_the_bar_takes() {
        let content = slot(0, 0, 400, 600);
        let right = place_tabs_bar(content, 40, TabsBarPosition::Right);
        let left = place_tabs_bar(content, 40, TabsBarPosition::Left);
        let (TabsBarPlacement::Placed(right), TabsBarPlacement::Placed(left)) = (right, left)
        else {
            panic!("both sides must place a 40pt bar beside 400pt content");
        };
        assert_eq!(right.content, left.content);
        assert_eq!(right.bar.height, left.bar.height);
        assert_eq!(right.bar.width, left.bar.width);
        assert_eq!(
            right.bar.origin.x,
            right.content.origin.x + right.content.width,
            "the right bar starts at the content's right edge"
        );
        assert_eq!(
            left.bar.origin.x + left.bar.width,
            left.content.origin.x,
            "the left bar ends at the content's left edge"
        );
        assert_eq!(
            right.bar.origin.x - left.bar.origin.x,
            right.content.width + right.bar.width,
            "the two sides differ by exactly one column extent"
        );
    }

    #[test]
    fn one_bar_only_ever_reads_its_own_column() {
        let narrow = place_tabs_bar(slot(0, 0, 200, 600), 28, TabsBarPosition::Right);
        let wide = place_tabs_bar(slot(228, 0, 800, 600), 28, TabsBarPosition::Right);
        let (TabsBarPlacement::Placed(narrow), TabsBarPlacement::Placed(wide)) = (narrow, wide)
        else {
            panic!("both columns must be placed");
        };
        assert_eq!(narrow.bar.origin.x, 200);
        assert_eq!(narrow.bar.width, 28);
        assert_eq!(wide.bar.origin.x, 228 + 800);
        assert_eq!(wide.bar.width, 28);
        assert_eq!(
            narrow.bar.origin.x + narrow.bar.width,
            wide.content.origin.x,
            "the narrow column's bar ends exactly where the next column's content starts"
        );
    }

    #[test]
    fn a_bar_with_no_width_or_no_content_is_suppressed() {
        let content = slot(0, 0, 400, 600);
        assert_eq!(
            place_tabs_bar(content, 0, TabsBarPosition::Right),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoBarWidth { bar_width: 0 })
        );
        assert_eq!(
            place_tabs_bar(slot(0, 0, 0, 600), 28, TabsBarPosition::Right),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentWidth { content_width: 0 })
        );
        // Nothing about a window's native minimum size can suppress a bar now:
        // the bar takes no height, so there is no height conflict to avoid.
        assert!(matches!(
            place_tabs_bar(content, 28, TabsBarPosition::Right),
            TabsBarPlacement::Placed(_)
        ));
    }

    #[test]
    fn a_narrow_column_with_a_wide_bar_is_a_legal_column() {
        // 60pt of content beside a 72pt bar overflows nothing: the column extent is
        // 132pt, which the strip's horizontal scroll carries.
        let content = slot(0, 0, 60, 600);
        let TabsBarPlacement::Placed(placed) = place_tabs_bar(content, 72, TabsBarPosition::Right)
        else {
            panic!("a wide bar beside narrow content is legal");
        };
        assert_eq!(placed.bar.width, 72);
        assert_eq!(column_extent(60, 72), Some(132));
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
