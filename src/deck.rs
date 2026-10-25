//! Pure geometry derivation for Stack and Deck column presentation.
//!
//! This module operates only on already-trusted, padded slot values. It does
//! not observe native windows, touch ECS state, or write frames. Horizontal and
//! vertical projections share [`project_axis`], while mode selection and active
//! completeness remain separate facts as required by ADR 0023.

#![allow(
    dead_code,
    reason = "the pure Deck geometry slice is tested before runtime integration"
)]

use std::collections::HashSet;

use crate::axis_fit::project_axis;
use crate::axis_fit::{AxisClassification, AxisFit, AxisProjectionOutcome, MergedAxisEvidence};
use crate::presentation::{
    ActiveCompleteness, ActivePresentation, AxisFitStep, BlockedCause, ColumnPresentationSummary,
    OversizedAxes, PendingCause, SlotPoint, SlotRect, StackItemId,
};

/// The presentation mode selected for one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnPresentationMode {
    /// Items retain their original requested heights and are laid out vertically.
    Stack,
    /// Every item requests the complete viewport height and shares one origin.
    DeckFill,
    /// At least one item has a native minimum height above the viewport.
    DeckOversized,
}

/// One stack item's trusted geometry inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckItemInput {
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
    /// The merged native width constraint shared by the column slot.
    pub column_width_evidence: MergedAxisEvidence,
    /// Stack items in their stable presentation order.
    pub items: Vec<DeckItemInput>,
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
    /// Shared column-width projection against the current slot width.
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
pub struct DeckProjectionStep {
    /// Stage that produced this projection.
    pub stage: ProjectionStage,
    /// Item projected, or `None` for a column-wide projection.
    pub item: Option<StackItemId>,
    /// The exact input and result of the projection.
    pub fit: AxisFitStep,
}

/// Final geometry and projection evidence for one stack item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckItemGeometry {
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
    /// Effective shared column width after native minimum expansion and maximum slack.
    pub effective_column_width: i64,
    /// Column-wide horizontal and vertical oversized facts.
    pub summary: ColumnPresentationSummary,
    /// Completeness of the explicitly selected active item.
    pub active: ActivePresentation,
    /// Final frames in their original stable order.
    pub items: Vec<DeckItemGeometry>,
    /// Ordered projection evidence used to derive the geometry.
    pub projection_chain: Vec<DeckProjectionStep>,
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

/// Derives Stack or Deck geometry from trusted numeric inputs.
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
    if input_has_unknown_evidence(input) {
        return ColumnGeometryOutcome::Pending(PendingCause::NativeEvidenceUnknown);
    }

    let column_width = match non_conflicting_projection(project_axis(
        input.viewport.slot_width,
        input.viewport.slot_width,
        input.column_width_evidence,
    )) {
        Ok(classification) => classification,
        Err(failure) => return failure,
    };
    let Some(effective_column_width) = column_width.effective else {
        return ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable);
    };

    let stack_vertical = match project_stack_heights(input) {
        Ok(projections) => projections,
        Err(failure) => return failure,
    };
    let mode = match select_mode(input, &stack_vertical) {
        Ok(mode) => mode,
        Err(failure) => return failure,
    };
    let items = match project_item_geometries(input, effective_column_width, mode, &stack_vertical)
    {
        Ok(items) => items,
        Err(failure) => return failure,
    };

    let has_oversized_vertical = stack_vertical
        .iter()
        .any(|classification| classification.fit == AxisFit::Oversized);
    let summary = ColumnPresentationSummary {
        has_oversized_horizontal: effective_column_width > input.viewport.strip_width,
        has_oversized_vertical,
    };
    let active = active_presentation(input.active_item, &items, &input.viewport);
    let projection_chain = build_projection_chain(input, column_width, &stack_vertical, &items);

    ColumnGeometryOutcome::Derived(ColumnGeometry {
        mode,
        effective_column_width,
        summary,
        active,
        items,
        projection_chain,
    })
}

fn project_stack_heights(
    input: &ColumnGeometryInput,
) -> Result<Vec<AxisClassification>, ColumnGeometryOutcome> {
    input
        .items
        .iter()
        .map(|item| {
            non_conflicting_projection(project_axis(
                input.viewport.height,
                item.requested_height,
                item.vertical_evidence,
            ))
        })
        .collect()
}

fn select_mode(
    input: &ColumnGeometryInput,
    stack_vertical: &[AxisClassification],
) -> Result<ColumnPresentationMode, ColumnGeometryOutcome> {
    if stack_vertical
        .iter()
        .any(|classification| classification.fit == AxisFit::Oversized)
    {
        return Ok(ColumnPresentationMode::DeckOversized);
    }

    let stack_heights = stack_vertical
        .iter()
        .filter_map(|classification| classification.effective);
    let Some(stack_content_height) = checked_sum_extents(stack_heights) else {
        return Err(ColumnGeometryOutcome::Blocked(
            BlockedCause::Unrepresentable,
        ));
    };
    if stack_content_height <= input.viewport.height {
        Ok(ColumnPresentationMode::Stack)
    } else {
        Ok(ColumnPresentationMode::DeckFill)
    }
}

fn project_item_geometries(
    input: &ColumnGeometryInput,
    effective_column_width: i64,
    mode: ColumnPresentationMode,
    stack_vertical: &[AxisClassification],
) -> Result<Vec<DeckItemGeometry>, ColumnGeometryOutcome> {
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

        let requested_height = match mode {
            ColumnPresentationMode::Stack => stack_classification.requested,
            ColumnPresentationMode::DeckFill | ColumnPresentationMode::DeckOversized => {
                input.viewport.height
            }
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

        let origin = SlotPoint {
            x: input.viewport.origin.x,
            y: next_y,
        };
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

        items.push(DeckItemGeometry {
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
    column_width: AxisClassification,
    stack_vertical: &[AxisClassification],
    items: &[DeckItemGeometry],
) -> Vec<DeckProjectionStep> {
    let mut projection_chain = Vec::new();
    projection_chain.push(DeckProjectionStep {
        stage: ProjectionStage::ColumnWidth,
        item: None,
        fit: fit_step(column_width),
    });
    for (item, classification) in input.items.iter().zip(stack_vertical) {
        projection_chain.push(DeckProjectionStep {
            stage: ProjectionStage::StackHeight,
            item: Some(item.id),
            fit: fit_step(*classification),
        });
    }
    for item in items {
        projection_chain.push(DeckProjectionStep {
            stage: ProjectionStage::FrameWidth,
            item: Some(item.id),
            fit: item.horizontal,
        });
        projection_chain.push(DeckProjectionStep {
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

fn input_has_unknown_evidence(input: &ColumnGeometryInput) -> bool {
    input.column_width_evidence == MergedAxisEvidence::Unknown
        || input.items.iter().any(|item| {
            item.horizontal_evidence == MergedAxisEvidence::Unknown
                || item.vertical_evidence == MergedAxisEvidence::Unknown
        })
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
    items: &[DeckItemGeometry],
    viewport: &ColumnViewport,
) -> ActivePresentation {
    let Some(item_id) = active_item else {
        return ActivePresentation::empty();
    };
    let Some(item) = items.iter().find(|item| item.id == item_id) else {
        return ActivePresentation::empty();
    };
    let axes = OversizedAxes {
        horizontal: item.frame.width > viewport.strip_width,
        vertical: item.vertical.fit == AxisFit::Oversized && item.frame.height > viewport.height,
    };
    let completeness = if axes.any() {
        ActiveCompleteness::Incomplete { axes }
    } else {
        ActiveCompleteness::Complete
    };
    ActivePresentation {
        item: Some(item_id),
        completeness,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn item(id: StackItemId, requested_height: i64, vertical: MergedAxisEvidence) -> DeckItemInput {
        DeckItemInput {
            id,
            requested_height,
            horizontal_evidence: known(1, 10_000),
            vertical_evidence: vertical,
        }
    }

    fn input(items: Vec<DeckItemInput>, active_item: Option<StackItemId>) -> ColumnGeometryInput {
        ColumnGeometryInput {
            viewport: viewport(),
            column_width_evidence: known(1, 10_000),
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

    fn incomplete_axes(active: ActivePresentation) -> OversizedAxes {
        match active.completeness {
            ActiveCompleteness::Complete => OversizedAxes::default(),
            ActiveCompleteness::Incomplete { axes } => axes,
        }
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
    fn column_width_max_below_slot_caps_effective_width_and_summary() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        geometry_input.viewport.slot_width = 600;
        geometry_input.viewport.strip_width = 500;
        geometry_input.column_width_evidence = known(1, 450);

        let geometry = derived(&geometry_input);
        let column_width = geometry
            .projection_chain
            .iter()
            .find(|step| step.stage == ProjectionStage::ColumnWidth)
            .expect("derived geometry must retain its column-width projection");
        let horizontal = geometry
            .projection_chain
            .iter()
            .find(|step| step.stage == ProjectionStage::FrameWidth && step.item == Some(ITEM_A))
            .expect("derived geometry must retain the item's frame-width projection");

        assert_eq!(geometry.effective_column_width, 450);
        assert_eq!(geometry.items[0].frame.width, 450);
        assert_eq!(
            column_width.fit,
            AxisFitStep {
                available: 600,
                requested: 600,
                effective: Some(450),
                fit: AxisFit::Slack,
            }
        );
        assert_eq!(
            horizontal.fit,
            AxisFitStep {
                available: 450,
                requested: 450,
                effective: Some(450),
                fit: AxisFit::Fill,
            }
        );
        assert!(!geometry.summary.has_oversized_horizontal);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn projection_chain_matches_every_item_projection_and_frame() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 250, known(50, 200)),
                item(ITEM_B, 300, MergedAxisEvidence::KnownUnbounded),
            ],
            Some(ITEM_B),
        );
        geometry_input.column_width_evidence = MergedAxisEvidence::KnownUnbounded;
        geometry_input.items[0].horizontal_evidence = known(50, 350);
        geometry_input.items[1].horizontal_evidence = MergedAxisEvidence::KnownUnbounded;

        let geometry = derived(&geometry_input);
        assert_eq!(geometry.mode, ColumnPresentationMode::Stack);
        assert_eq!(
            geometry.projection_chain.len(),
            1 + 3 * geometry.items.len()
        );

        let column_width_steps: Vec<_> = geometry
            .projection_chain
            .iter()
            .filter(|step| step.stage == ProjectionStage::ColumnWidth)
            .collect();
        assert_eq!(column_width_steps.len(), 1);
        let column_width = column_width_steps
            .first()
            .expect("one column-width step was asserted");
        assert_eq!(column_width.item, None);
        assert_eq!(
            column_width.fit.effective,
            Some(geometry.effective_column_width)
        );
        assert_eq!(
            column_width.fit,
            AxisFitStep {
                available: geometry_input.viewport.slot_width,
                requested: geometry_input.viewport.slot_width,
                effective: Some(geometry.effective_column_width),
                fit: AxisFit::Fill,
            }
        );

        for item in &geometry.items {
            let item_steps: Vec<_> = geometry
                .projection_chain
                .iter()
                .filter(|step| step.item == Some(item.id))
                .collect();
            assert_eq!(item_steps.len(), 3, "item {item:?} must have three stages");

            let stack_height_steps: Vec<_> = item_steps
                .iter()
                .copied()
                .filter(|step| step.stage == ProjectionStage::StackHeight)
                .collect();
            assert_eq!(stack_height_steps.len(), 1);
            let stack_height = stack_height_steps
                .first()
                .expect("one stack-height step per item was asserted");
            assert_eq!(stack_height.fit, item.stack_vertical);

            let frame_width_steps: Vec<_> = item_steps
                .iter()
                .copied()
                .filter(|step| step.stage == ProjectionStage::FrameWidth)
                .collect();
            assert_eq!(frame_width_steps.len(), 1);
            let frame_width = frame_width_steps
                .first()
                .expect("one frame-width step per item was asserted");
            assert_eq!(frame_width.fit, item.horizontal);
            assert_eq!(frame_width.fit.available, geometry.effective_column_width);
            assert_eq!(frame_width.fit.effective, Some(item.frame.width));

            let frame_height_steps: Vec<_> = item_steps
                .iter()
                .copied()
                .filter(|step| step.stage == ProjectionStage::FrameHeight)
                .collect();
            assert_eq!(frame_height_steps.len(), 1);
            let frame_height = frame_height_steps
                .first()
                .expect("one frame-height step per item was asserted");
            assert_eq!(frame_height.fit, item.vertical);
            assert_eq!(frame_height.fit.available, geometry_input.viewport.height);
            assert_eq!(frame_height.fit.effective, Some(item.frame.height));
            assert_eq!(item.frame.origin.x, geometry_input.viewport.origin.x);
        }
    }

    #[test]
    fn effective_column_width_overflow_is_unrepresentable_after_slot_validation() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        geometry_input.viewport.origin.x = i64::MAX - 100;
        geometry_input.viewport.slot_width = 100;
        geometry_input.column_width_evidence = known(200, 300);

        assert_eq!(
            geometry_input
                .viewport
                .origin
                .x
                .checked_add(geometry_input.viewport.slot_width),
            Some(i64::MAX)
        );
        assert_eq!(
            geometry_input.viewport.origin.x.checked_add(200),
            None,
            "the expanded effective column width must overflow"
        );
        assert_eq!(
            derive_column_geometry(&geometry_input),
            ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable)
        );
    }

    #[test]
    fn stack_keeps_order_and_accumulates_effective_heights() {
        let geometry = derived(&input(
            vec![
                item(ITEM_A, 100, known(1, 10_000)),
                item(ITEM_B, 200, known(1, 10_000)),
            ],
            Some(ITEM_B),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::Stack);
        assert_eq!(geometry.items.len(), 2);
        assert_eq!(geometry.items[0].id, ITEM_A);
        assert_eq!(geometry.items[0].frame.origin, ORIGIN);
        assert_eq!(geometry.items[0].frame.height, 100);
        assert_eq!(
            geometry.items[1].frame.origin,
            SlotPoint {
                x: ORIGIN.x,
                y: ORIGIN.y + 100
            }
        );
        assert_eq!(geometry.items[1].frame.height, 200);
        assert_eq!(geometry.active.item, Some(ITEM_B));
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn stack_overflow_selects_deck_fill_with_shared_origin_and_viewport_heights() {
        let geometry = derived(&input(
            vec![
                item(ITEM_A, 400, known(1, 10_000)),
                item(ITEM_B, 300, known(1, 10_000)),
            ],
            Some(ITEM_A),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::DeckFill);
        assert!(
            geometry.items.iter().all(|item| {
                item.frame.origin == ORIGIN && item.frame.height == geometry_height()
            })
        );
        assert!(!geometry.summary.has_oversized_vertical);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
        assert!(geometry.projection_chain.iter().any(|step| {
            step.stage == ProjectionStage::StackHeight
                && step.item == Some(ITEM_A)
                && step.fit.requested == 400
        }));
        assert!(geometry.projection_chain.iter().any(|step| {
            step.stage == ProjectionStage::FrameHeight
                && step.item == Some(ITEM_A)
                && step.fit.requested == 600
        }));
    }

    #[test]
    fn one_vertical_minimum_above_viewport_selects_top_anchored_deck_oversized() {
        let geometry = derived(&input(
            vec![
                item(ITEM_A, 600, known(700, 900)),
                item(ITEM_B, 300, known(1, 10_000)),
            ],
            Some(ITEM_A),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::DeckOversized);
        assert_eq!(geometry.items[0].frame.origin, ORIGIN);
        assert_eq!(geometry.items[0].frame.height, 700);
        assert_eq!(geometry.items[1].frame.origin, ORIGIN);
        assert_eq!(geometry.items[1].frame.height, 600);
        assert_eq!(geometry.items[0].vertical.fit, AxisFit::Oversized);
        assert!(geometry.summary.has_oversized_vertical);
        let axes = incomplete_axes(geometry.active);
        assert_eq!(
            axes,
            OversizedAxes {
                horizontal: false,
                vertical: true
            }
        );
    }

    #[test]
    fn native_max_slack_stays_stack_and_uses_the_maximum() {
        let geometry = derived(&input(
            vec![item(ITEM_A, 600, known(50, 400))],
            Some(ITEM_A),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::Stack);
        assert_eq!(geometry.items[0].vertical.fit, AxisFit::Slack);
        assert_eq!(geometry.items[0].frame.height, 400);
        assert!(!geometry.summary.has_oversized_vertical);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn mixed_fit_slack_and_oversized_keep_summary_and_active_separate() {
        let geometry = derived(&input(
            vec![
                item(ITEM_A, 300, known(1, 10_000)),
                item(ITEM_B, 600, known(100, 500)),
                item(ITEM_C, 600, known(700, 900)),
            ],
            Some(ITEM_B),
        ));

        assert_eq!(geometry.mode, ColumnPresentationMode::DeckOversized);
        assert!(geometry.summary.has_oversized_vertical);
        assert_eq!(geometry.items[0].frame.height, 600);
        assert_eq!(geometry.items[1].frame.height, 500);
        assert_eq!(geometry.items[2].frame.height, 700);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn expanded_column_below_strip_width_is_scrollable_not_horizontally_oversized() {
        let mut geometry_input = input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        geometry_input.viewport.slot_width = 300;
        geometry_input.viewport.strip_width = 1_000;
        geometry_input.column_width_evidence = known(600, 900);
        geometry_input.items[0].horizontal_evidence = known(600, 900);

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.effective_column_width, 600);
        assert_eq!(geometry.items[0].frame.width, 600);
        assert!(!geometry.summary.has_oversized_horizontal);
        assert_eq!(geometry.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn column_and_active_horizontal_overflow_use_effective_widths_independently() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 100, known(1, 10_000)),
                item(ITEM_B, 100, known(1, 10_000)),
            ],
            Some(ITEM_A),
        );
        geometry_input.viewport.slot_width = 300;
        geometry_input.viewport.strip_width = 500;
        geometry_input.column_width_evidence = known(600, 900);
        geometry_input.items[0].horizontal_evidence = known(600, 900);
        geometry_input.items[1].horizontal_evidence = known(100, 400);

        let active_wide = derived(&geometry_input);
        assert_eq!(active_wide.effective_column_width, 600);
        assert!(active_wide.summary.has_oversized_horizontal);
        assert_eq!(active_wide.items[0].frame.width, 600);
        assert_eq!(active_wide.items[1].frame.width, 400);
        assert_eq!(
            incomplete_axes(active_wide.active),
            OversizedAxes {
                horizontal: true,
                vertical: false
            }
        );

        geometry_input.active_item = Some(ITEM_B);
        let active_narrow = derived(&geometry_input);
        assert!(active_narrow.summary.has_oversized_horizontal);
        assert_eq!(
            active_narrow.active.completeness,
            ActiveCompleteness::Complete
        );
    }

    #[test]
    fn horizontal_and_vertical_oversized_facts_do_not_trigger_each_other() {
        let mut horizontal_input = input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        horizontal_input.viewport.slot_width = 300;
        horizontal_input.viewport.strip_width = 500;
        horizontal_input.column_width_evidence = known(600, 900);
        horizontal_input.items[0].horizontal_evidence = known(600, 900);
        let horizontal = derived(&horizontal_input);
        assert_eq!(horizontal.mode, ColumnPresentationMode::Stack);
        assert!(horizontal.summary.has_oversized_horizontal);
        assert!(!horizontal.summary.has_oversized_vertical);

        let vertical = derived(&input(
            vec![item(ITEM_A, 600, known(700, 900))],
            Some(ITEM_A),
        ));
        assert_eq!(vertical.mode, ColumnPresentationMode::DeckOversized);
        assert!(!vertical.summary.has_oversized_horizontal);
        assert!(vertical.summary.has_oversized_vertical);
    }

    #[test]
    fn fixed_sizes_equal_to_available_fill_and_smaller_sizes_leave_slack() {
        let exact = derived(&input(
            vec![item(ITEM_A, 600, known(600, 600))],
            Some(ITEM_A),
        ));
        assert_eq!(exact.items[0].vertical.fit, AxisFit::Fill);
        assert_eq!(exact.items[0].frame.height, 600);
        assert_eq!(exact.active.completeness, ActiveCompleteness::Complete);

        let slack = derived(&input(
            vec![item(ITEM_A, 600, known(500, 500))],
            Some(ITEM_A),
        ));
        assert_eq!(slack.items[0].vertical.fit, AxisFit::Slack);
        assert_eq!(slack.items[0].frame.height, 500);
        assert_eq!(slack.active.completeness, ActiveCompleteness::Complete);
    }

    #[test]
    fn any_unknown_axis_evidence_makes_the_whole_column_pending() {
        let mut column_unknown = input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        column_unknown.column_width_evidence = MergedAxisEvidence::Unknown;
        assert_eq!(
            derive_column_geometry(&column_unknown),
            ColumnGeometryOutcome::Pending(PendingCause::NativeEvidenceUnknown)
        );

        let mut item_horizontal_unknown =
            input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        item_horizontal_unknown.items[0].horizontal_evidence = MergedAxisEvidence::Unknown;
        assert_eq!(
            derive_column_geometry(&item_horizontal_unknown),
            ColumnGeometryOutcome::Pending(PendingCause::NativeEvidenceUnknown)
        );

        let mut item_vertical_unknown =
            input(vec![item(ITEM_A, 100, known(1, 10_000))], Some(ITEM_A));
        item_vertical_unknown.items[0].vertical_evidence = MergedAxisEvidence::Unknown;
        assert_eq!(
            derive_column_geometry(&item_vertical_unknown),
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

        let mut oversized_request = input(
            vec![item(ITEM_A, i64::MAX, MergedAxisEvidence::KnownUnbounded)],
            Some(ITEM_A),
        );
        oversized_request.viewport.height = i64::MAX;
        assert_eq!(
            derive_column_geometry(&oversized_request),
            ColumnGeometryOutcome::Blocked(BlockedCause::Unrepresentable)
        );
    }

    #[test]
    fn stack_sum_overflow_is_unrepresentable() {
        assert_eq!(checked_sum_extents([i64::MAX, 1]), None);

        let overflow_heights = [
            AxisClassification {
                available: 600,
                requested: 1,
                effective: Some(i64::MAX),
                fit: AxisFit::Fill,
                evidence: MergedAxisEvidence::KnownUnbounded,
            },
            AxisClassification {
                available: 600,
                requested: 2,
                effective: Some(1),
                fit: AxisFit::Fill,
                evidence: MergedAxisEvidence::KnownUnbounded,
            },
        ];
        assert_eq!(
            select_mode(
                &input(vec![item(ITEM_A, 1, known(1, 10_000))], Some(ITEM_A)),
                &overflow_heights,
            ),
            Err(ColumnGeometryOutcome::Blocked(
                BlockedCause::Unrepresentable
            ))
        );
    }

    #[test]
    fn deck_items_share_the_exact_top_left_and_never_get_negative_y() {
        let mut geometry_input = input(
            vec![
                item(ITEM_A, 400, known(1, 10_000)),
                item(ITEM_B, 400, known(1, 10_000)),
                item(ITEM_C, 400, known(1, 10_000)),
            ],
            Some(ITEM_B),
        );
        geometry_input.viewport.origin = SlotPoint { x: -25, y: 0 };

        let geometry = derived(&geometry_input);

        assert_eq!(geometry.mode, ColumnPresentationMode::DeckFill);
        assert!(geometry.items.iter().all(|item| {
            item.frame.origin == geometry_input.viewport.origin && item.frame.origin.y >= 0
        }));
    }

    #[test]
    fn exact_boundaries_remain_stack_fill_and_not_oversized() {
        let equal_stack_content = derived(&input(
            vec![
                item(ITEM_A, 300, known(1, 10_000)),
                item(ITEM_B, 300, known(1, 10_000)),
            ],
            Some(ITEM_A),
        ));
        assert_eq!(equal_stack_content.mode, ColumnPresentationMode::Stack);

        let max_equals_available =
            derived(&input(vec![item(ITEM_A, 600, known(1, 600))], Some(ITEM_A)));
        assert_eq!(max_equals_available.items[0].vertical.fit, AxisFit::Fill);

        let min_equals_available = derived(&input(
            vec![item(ITEM_A, 600, known(600, 10_000))],
            Some(ITEM_A),
        ));
        assert_eq!(min_equals_available.items[0].vertical.fit, AxisFit::Fill);
        assert_eq!(min_equals_available.mode, ColumnPresentationMode::Stack);
    }

    fn geometry_height() -> i64 {
        viewport().height
    }
}
