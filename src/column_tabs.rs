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

/// One Column Tabs column's bar rectangle and the window viewport it leaves.
///
/// Both rectangles use the column's own x extent, so the bar is exactly as wide
/// as its column and the items keep the column's horizontal placement. They are
/// disjoint: the bar occupies `bar.height` points that the window viewport does
/// not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsBarSlot {
    /// The bar's own rectangle, in the same slot space as the column.
    pub bar: SlotRect,
    /// The window viewport: the column's x extent and the height left after the
    /// bar.
    pub content: SlotRect,
}

/// Why a Column Tabs column keeps its full-height window viewport and shows no
/// bar. Reported as a diagnostic; it never changes authored layout intent and
/// never demotes an item to floating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarSuppressed<I> {
    /// The configured bar leaves no positive window height.
    NoContentHeight {
        /// Configured bar height in slot points.
        bar_height: i64,
        /// The column's usable viewport height.
        viewport_height: i64,
    },
    /// One item's padded native minimum is taller than the height left after the
    /// bar, so reducing the viewport would produce a frame macOS would refuse.
    NativeMinimumExceedsContent {
        /// The item with the smallest blocking minimum, in stable order.
        item: I,
        /// That item's padded native minimum height.
        minimum: i64,
        /// Height left after the bar.
        content_height: i64,
    },
}

/// The result of placing one Column Tabs bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsBarPlacement<I> {
    /// The bar is placed and the window viewport is reduced by its height.
    Placed(TabsBarSlot),
    /// The bar is not shown and windows keep the full-height viewport.
    Suppressed(TabsBarSuppressed<I>),
}

/// Places one Column Tabs bar against its column and the display viewport.
///
/// `column` supplies the x extent only; `viewport` supplies the usable y extent
/// the column occupies. `item_minimums` is every stack item's padded native
/// minimum height, so a bar that would leave less room than an item needs is
/// suppressed instead of producing a frame macOS refuses.
///
/// The bar is never drawn over a window: the returned `content` rectangle always
/// excludes the bar's height on the requested side.
#[must_use]
pub fn place_tabs_bar<I: Copy>(
    column: SlotRect,
    viewport: SlotRect,
    bar_height: i64,
    position: TabsBarPosition,
    item_minimums: &[(I, i64)],
) -> TabsBarPlacement<I> {
    let content_height = viewport.height.saturating_sub(bar_height);
    if bar_height <= 0 || content_height <= 0 || column.width <= 0 {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentHeight {
            bar_height,
            viewport_height: viewport.height,
        });
    }
    if let Some((item, minimum)) = item_minimums
        .iter()
        .copied()
        .filter(|(_, minimum)| *minimum > content_height)
        .min_by_key(|(_, minimum)| *minimum)
    {
        return TabsBarPlacement::Suppressed(TabsBarSuppressed::NativeMinimumExceedsContent {
            item,
            minimum,
            content_height,
        });
    }

    let (bar_y, content_y) = match position {
        TabsBarPosition::Bottom => (
            viewport.origin.y.saturating_add(content_height),
            viewport.origin.y,
        ),
        TabsBarPosition::Top => (
            viewport.origin.y,
            viewport.origin.y.saturating_add(bar_height),
        ),
    };
    TabsBarPlacement::Placed(TabsBarSlot {
        bar: SlotRect {
            origin: SlotPoint {
                x: column.origin.x,
                y: bar_y,
            },
            width: column.width,
            height: bar_height,
        },
        content: SlotRect {
            origin: SlotPoint {
                x: column.origin.x,
                y: content_y,
            },
            width: column.width,
            height: content_height,
        },
    })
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

    const NO_MINIMUMS: &[(StackItemId, i64)] = &[];

    fn item_minimums(pairs: &[(StackItemId, i64)]) -> Vec<(StackItemId, i64)> {
        pairs.to_vec()
    }

    #[test]
    fn a_bottom_bar_keeps_the_column_width_and_shrinks_the_window_viewport() {
        let column = slot(300, 0, 512, 900);
        let viewport = slot(0, 100, 1_440, 900);
        let placement = place_tabs_bar(
            column,
            viewport,
            28,
            TabsBarPosition::Bottom,
            item_minimums(&[(ITEM_A, 400)]).as_slice(),
        );
        let TabsBarPlacement::Placed(placed) = placement else {
            panic!("a 28pt bar over a 900pt viewport must be placed: {placement:?}");
        };
        // The bar is exactly as wide as its column and sits at the viewport's
        // bottom edge.
        assert_eq!(placed.bar.width, column.width);
        assert_eq!(placed.bar.origin.x, column.origin.x);
        assert_eq!(placed.bar.height, 28);
        assert_eq!(placed.bar.origin.y, 100 + 900 - 28);
        // The window viewport keeps the column width and loses exactly the bar.
        assert_eq!(placed.content.width, column.width);
        assert_eq!(placed.content.origin.x, column.origin.x);
        assert_eq!(placed.content.height, 900 - 28);
        assert_eq!(placed.content.origin.y, 100);
        // Bar below content, no shared row.
        assert_eq!(
            placed.content.origin.y + placed.content.height,
            placed.bar.origin.y
        );
    }

    #[test]
    fn a_top_bar_sits_first_and_the_window_viewport_starts_below_it() {
        let column = slot(300, 0, 512, 900);
        let viewport = slot(0, 100, 1_440, 900);
        let placement = place_tabs_bar(
            column,
            viewport,
            28,
            TabsBarPosition::Top,
            item_minimums(&[(ITEM_A, 400)]).as_slice(),
        );
        let TabsBarPlacement::Placed(placed) = placement else {
            panic!("a 28pt bar over a 900pt viewport must be placed: {placement:?}");
        };
        assert_eq!(placed.bar.origin.y, 100);
        assert_eq!(placed.bar.height, 28);
        assert_eq!(placed.bar.width, column.width);
        assert_eq!(placed.content.origin.y, 100 + 28);
        assert_eq!(placed.content.height, 900 - 28);
        assert_eq!(placed.content.width, column.width);
        // Bar above content, no shared row.
        assert_eq!(
            placed.bar.origin.y + placed.bar.height,
            placed.content.origin.y
        );
    }

    #[test]
    fn the_two_bar_positions_differ_only_in_which_edge_they_take() {
        let column = slot(0, 0, 400, 600);
        let viewport = slot(0, 0, 1_000, 600);
        let minimums = item_minimums(&[(ITEM_A, 100), (ITEM_B, 200)]);
        let bottom = place_tabs_bar(column, viewport, 40, TabsBarPosition::Bottom, &minimums);
        let top = place_tabs_bar(column, viewport, 40, TabsBarPosition::Top, &minimums);
        let (TabsBarPlacement::Placed(bottom), TabsBarPlacement::Placed(top)) = (bottom, top)
        else {
            panic!("both positions must place a 40pt bar in a 600pt viewport");
        };
        assert_eq!(bottom.content.height, top.content.height);
        assert_eq!(bottom.bar.height, top.bar.height);
        assert_eq!(bottom.bar.width, top.bar.width);
        assert_eq!(bottom.bar.origin.x, top.bar.origin.x);
        assert_ne!(bottom.bar.origin.y, top.bar.origin.y);
    }

    #[test]
    fn another_columns_width_never_leaks_into_the_bar() {
        let viewport = slot(0, 0, 1_000, 600);
        let minimums = item_minimums(&[(ITEM_A, 100)]);
        let narrow = place_tabs_bar(
            slot(0, 0, 200, 600),
            viewport,
            28,
            TabsBarPosition::Bottom,
            &minimums,
        );
        let wide = place_tabs_bar(
            slot(200, 0, 800, 600),
            viewport,
            28,
            TabsBarPosition::Top,
            &minimums,
        );
        let (TabsBarPlacement::Placed(narrow), TabsBarPlacement::Placed(wide)) = (narrow, wide)
        else {
            panic!("both columns must be placed");
        };
        assert_eq!(narrow.bar.width, 200);
        assert_eq!(narrow.bar.origin.x, 0);
        assert_eq!(wide.bar.width, 800);
        assert_eq!(wide.bar.origin.x, 200);
        assert_eq!(
            wide.bar.origin.x + wide.bar.width,
            viewport.origin.x + viewport.width
        );
    }

    #[test]
    fn a_bar_that_leaves_no_window_height_is_suppressed() {
        let column = slot(0, 0, 400, 40);
        let viewport = slot(0, 0, 1_000, 40);
        assert_eq!(
            place_tabs_bar(column, viewport, 40, TabsBarPosition::Bottom, NO_MINIMUMS),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentHeight {
                bar_height: 40,
                viewport_height: 40,
            })
        );
        assert_eq!(
            place_tabs_bar(column, viewport, 0, TabsBarPosition::Top, NO_MINIMUMS),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NoContentHeight {
                bar_height: 0,
                viewport_height: 40,
            })
        );
    }

    #[test]
    fn an_item_taller_than_the_reduced_viewport_suppresses_the_bar() {
        let column = slot(0, 0, 400, 600);
        let viewport = slot(0, 0, 1_000, 600);
        // 600 - 28 = 572; this item's native minimum is 400, so it fits and the
        // bar is placed.
        assert!(matches!(
            place_tabs_bar(
                column,
                viewport,
                28,
                TabsBarPosition::Bottom,
                &item_minimums(&[(ITEM_A, 400)]),
            ),
            TabsBarPlacement::Placed(_)
        ));
        // 600 - 28 = 572 < 580: the bar would leave this item less height than
        // its native minimum, so the column keeps the full-height viewport and
        // hides the bar instead of writing a frame macOS refuses.
        assert_eq!(
            place_tabs_bar(
                column,
                viewport,
                28,
                TabsBarPosition::Bottom,
                &item_minimums(&[(ITEM_A, 580), (ITEM_B, 590)]),
            ),
            TabsBarPlacement::Suppressed(TabsBarSuppressed::NativeMinimumExceedsContent {
                item: ITEM_A,
                minimum: 580,
                content_height: 572,
            })
        );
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
