//! Stack height intent is owned by independent frame items, never observations.
use bevy::ecs::entity::Entity;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::errors::{Error, Result};

use super::WindowItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StackItemId(pub u64);

impl StackItemId {
    pub(crate) fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("runtime stack item identity exhausted"),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HeightPolicy {
    #[default]
    Balanced,
    Custom,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeightConstraint {
    pub min: i32,
    pub max: i32,
}

// Per-item height state is not a second record: `StackItemId`, authored
// weight, height intent revision, and the native height observation all live on
// the `WindowItem` they describe (see `ecs::layout::WindowItem` and ADR 0028).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightProjectionBlocked {
    UnknownViewport,
    InvalidIntent,
    InvalidConstraint,
    ConflictingConstraints,
    Unrepresentable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StackProjection {
    pub heights: Vec<EffectiveStackHeight>,
    pub content_height: i32,
    pub quality: BalanceQuality,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnHeightProjection {
    pub heights: Vec<(StackItemId, EffectiveStackHeight)>,
    pub content_height: i32,
    pub quality: BalanceQuality,
}

impl std::ops::Deref for ColumnHeightProjection {
    type Target = [(StackItemId, EffectiveStackHeight)];

    fn deref(&self) -> &Self::Target {
        &self.heights
    }
}

impl std::ops::Deref for StackProjection {
    type Target = [EffectiveStackHeight];

    fn deref(&self) -> &Self::Target {
        &self.heights
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BalanceQuality {
    Balanced,
    Constrained,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectiveStackHeight {
    /// Unconstrained normalized allocation in logical slot points.
    pub requested: f64,
    pub slot: i32,
    pub constrained: bool,
}

pub(crate) fn validate_weight(weight: f64) -> Result<()> {
    if weight.is_finite() && weight > 0.0 {
        Ok(())
    } else {
        Err(Error::InvalidInput(
            "stack height weight must be positive and finite".into(),
        ))
    }
}

fn height_projection_error(reason: HeightProjectionBlocked) -> Error {
    Error::InvalidInput(format!("stack height projection blocked: {reason:?}"))
}

/// The edited item must leave at least one point for every sibling; the
/// redistribution total itself is content height, not the viewport.
fn stack_height_policy_floor(count: i32) -> i32 {
    if count == 1 { 1 } else { 200 }
}

fn validate_adopted_points(points: f64, content_height: i32) -> Result<()> {
    let total = f64::from(content_height);
    if !points.is_finite() || points <= 0.0 || points >= total {
        return Err(Error::InvalidInput(
            "stack item height must be inside the column content".into(),
        ));
    }
    Ok(())
}

/// Convert a native outer-frame height interval into padded stack points.
pub(crate) fn native_height_constraint(
    min: i32,
    max: i32,
    padding: i32,
) -> Option<HeightConstraint> {
    if padding < 0 || max < min {
        return None;
    }
    Some(HeightConstraint {
        min: min.max(0).saturating_add(2 * padding).max(1),
        max: max.saturating_add(2 * padding),
    })
}

/// Pin a stack item's slot height to the height its window already presents.
///
/// This is the height twin of [`crate::ecs::layout_intent::pinned_width_constraint`],
/// used when the `WindowServer` reports that the window declares no constraint
/// package. The only height the layout may then claim is the one the window
/// currently has, so the projection reproduces it instead of inferring a bound
/// (ADR 0032).
pub(crate) fn pinned_height_constraint(points: i32) -> Option<HeightConstraint> {
    (points > 0).then_some(HeightConstraint {
        min: points,
        max: points,
    })
}

pub(crate) fn normalized_weights(weights: &[f64]) -> Result<Vec<f64>> {
    for weight in weights {
        validate_weight(*weight)?;
    }
    let maximum = weights.iter().copied().fold(0.0_f64, f64::max);
    let scaled = weights
        .iter()
        .map(|weight| weight / maximum)
        .collect::<Vec<_>>();
    let total = scaled.iter().sum::<f64>();
    if !total.is_finite() || total <= 0.0 || scaled.iter().any(|weight| *weight <= 0.0) {
        return Err(Error::InvalidInput(
            "stack height proportions are not representable".into(),
        ));
    }
    Ok(scaled.into_iter().map(|weight| weight / total).collect())
}

/// The 200-point minimum is layout policy, not a discovered native constraint.
/// Single-item columns do not impose that stack minimum.
#[cfg(test)]
pub fn project_stack_heights(
    weights: &[f64],
    viewport: Option<i32>,
    constraints: &[Option<HeightConstraint>],
    policy: HeightPolicy,
) -> std::result::Result<StackProjection, HeightProjectionBlocked> {
    project_stack_heights_with_custom_content(weights, viewport, constraints, policy, None)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::float_cmp,
    clippy::too_many_lines,
    reason = "validated bounded allocations are rounded to exact integer slot coordinates"
)]
fn project_stack_heights_with_custom_content(
    weights: &[f64],
    viewport: Option<i32>,
    constraints: &[Option<HeightConstraint>],
    policy: HeightPolicy,
    custom_content_height: Option<i32>,
) -> std::result::Result<StackProjection, HeightProjectionBlocked> {
    use HeightProjectionBlocked as Blocked;
    let height = viewport
        .filter(|height| *height > 0)
        .ok_or(Blocked::UnknownViewport)?;
    if weights.is_empty() {
        if !constraints.is_empty() {
            return Err(Blocked::InvalidConstraint);
        }
        return Ok(StackProjection {
            heights: Vec::new(),
            content_height: 0,
            quality: match policy {
                HeightPolicy::Balanced => BalanceQuality::Balanced,
                HeightPolicy::Custom => BalanceQuality::Custom,
            },
        });
    }
    if constraints.len() != weights.len() {
        return Err(Blocked::InvalidConstraint);
    }
    let count = i32::try_from(weights.len()).map_err(|_| Blocked::Unrepresentable)?;
    let policy_floor = stack_height_policy_floor(count);
    let mut floors = Vec::with_capacity(weights.len());
    let mut ceilings = Vec::with_capacity(weights.len());
    for constraint in constraints {
        let (floor, ceiling) = match constraint {
            Some(constraint) if constraint.min > 0 && constraint.max >= constraint.min => {
                (constraint.min.max(policy_floor), constraint.max)
            }
            Some(_) => return Err(Blocked::InvalidConstraint),
            None => (policy_floor, i32::MAX),
        };
        if floor > ceiling {
            return Err(Blocked::ConflictingConstraints);
        }
        floors.push(floor);
        ceilings.push(ceiling);
    }

    let proportions = match policy {
        HeightPolicy::Balanced => vec![1.0 / f64::from(count); weights.len()],
        HeightPolicy::Custom => normalized_weights(weights).map_err(|_| Blocked::InvalidIntent)?,
    };

    let (target_total, quality, equal_height) = match policy {
        HeightPolicy::Balanced => {
            let common_low = floors.iter().copied().max().unwrap_or(1);
            let common_high = ceilings.iter().copied().min().unwrap_or(i32::MAX);
            if common_low <= common_high {
                let equal = (f64::from(height) / f64::from(count))
                    .max(f64::from(common_low))
                    .min(f64::from(common_high));
                let total = (equal * f64::from(count)).round();
                if total > f64::from(i32::MAX) {
                    return Err(Blocked::Unrepresentable);
                }
                (total as i32, BalanceQuality::Balanced, Some(equal))
            } else {
                let total = floors.iter().try_fold(0_i32, |sum, floor| {
                    sum.checked_add(*floor).ok_or(Blocked::Unrepresentable)
                })?;
                (height.max(total), BalanceQuality::Constrained, None)
            }
        }
        HeightPolicy::Custom => {
            let floor_total = floors.iter().try_fold(0_i32, |sum, floor| {
                sum.checked_add(*floor).ok_or(Blocked::Unrepresentable)
            })?;
            let content_total = custom_content_height
                .filter(|height| *height > 0)
                .unwrap_or(height);
            (content_total.max(floor_total), BalanceQuality::Custom, None)
        }
    };

    let effective = if let Some(equal) = equal_height {
        vec![equal; weights.len()]
    } else {
        distribute_with_bounds(&proportions, target_total, &floors, &ceilings)?
    };
    let requested = proportions
        .iter()
        .map(|proportion| proportion * f64::from(target_total))
        .collect::<Vec<_>>();
    let slots = round_to_bounded_total(&effective, &floors, &ceilings)?;
    let content_height = slots
        .iter()
        .try_fold(0_i32, |sum, value| sum.checked_add(*value))
        .ok_or(Blocked::Unrepresentable)?;
    let heights = requested
        .into_iter()
        .zip(effective)
        .zip(slots)
        .map(|((requested, effective), slot)| EffectiveStackHeight {
            requested,
            slot,
            constrained: (effective - requested).abs() > 0.000_001,
        })
        .collect();
    Ok(StackProjection {
        heights,
        content_height,
        quality,
    })
}

#[allow(clippy::cast_possible_truncation)]
fn distribute_with_bounds(
    proportions: &[f64],
    total: i32,
    floors: &[i32],
    ceilings: &[i32],
) -> std::result::Result<Vec<f64>, HeightProjectionBlocked> {
    use HeightProjectionBlocked as Blocked;
    let mut effective = vec![0.0; proportions.len()];
    let mut remaining = f64::from(total);
    let mut active = (0..effective.len()).collect::<Vec<_>>();
    while !active.is_empty() {
        let weight_sum = active.iter().map(|index| proportions[*index]).sum::<f64>();
        if !weight_sum.is_finite() || weight_sum <= 0.0 {
            return Err(Blocked::InvalidIntent);
        }
        let floor_pinned = active
            .iter()
            .copied()
            .filter(|index| {
                remaining * proportions[*index] / weight_sum < f64::from(floors[*index])
            })
            .collect::<Vec<_>>();
        let mut pinned = floor_pinned;
        if pinned.is_empty() {
            pinned = active
                .iter()
                .copied()
                .filter(|index| {
                    remaining * proportions[*index] / weight_sum > f64::from(ceilings[*index])
                })
                .collect();
        }
        for index in &active {
            if pinned.contains(index) {
                effective[*index] =
                    if remaining * proportions[*index] / weight_sum < f64::from(floors[*index]) {
                        f64::from(floors[*index])
                    } else {
                        f64::from(ceilings[*index])
                    };
                remaining -= effective[*index];
            }
        }
        if pinned.is_empty() {
            for index in &active {
                effective[*index] += remaining * proportions[*index] / weight_sum;
            }
            remaining = 0.0;
            break;
        }
        active.retain(|index| !pinned.contains(index));
        if remaining <= 0.0 {
            break;
        }
    }
    // A floor-pinned item may still have headroom after every other item hits
    // its ceiling. Give that leftover back to the remaining capacity instead of
    // leaving avoidable slack.
    while remaining > 0.0 {
        let capacity = (0..effective.len())
            .filter(|index| effective[*index] < f64::from(ceilings[*index]))
            .collect::<Vec<_>>();
        if capacity.is_empty() {
            break;
        }
        let weight_sum = capacity
            .iter()
            .map(|index| proportions[*index])
            .sum::<f64>();
        if !weight_sum.is_finite() || weight_sum <= 0.0 {
            return Err(Blocked::InvalidIntent);
        }
        let mut capped = Vec::new();
        for index in &capacity {
            let room = f64::from(ceilings[*index]) - effective[*index];
            let proposed = remaining * proportions[*index] / weight_sum;
            if proposed >= room {
                effective[*index] += room;
                remaining -= room;
                capped.push(*index);
            }
        }
        if capped.is_empty() {
            for index in &capacity {
                effective[*index] += remaining * proportions[*index] / weight_sum;
            }
            break;
        }
    }
    Ok(effective)
}

#[allow(clippy::cast_possible_truncation)]
fn round_to_bounded_total(
    effective: &[f64],
    floors: &[i32],
    ceilings: &[i32],
) -> std::result::Result<Vec<i32>, HeightProjectionBlocked> {
    use HeightProjectionBlocked as Blocked;
    let mut slots = effective
        .iter()
        .map(|value| (value.floor().round() as i32).max(0))
        .collect::<Vec<_>>();
    let target_total = effective.iter().sum::<f64>().round();
    if !target_total.is_finite() || target_total < 0.0 || target_total > f64::from(i32::MAX) {
        return Err(Blocked::Unrepresentable);
    }
    let target_total = target_total as i32;
    let mut allocated = slots
        .iter()
        .try_fold(0_i32, |sum, value| sum.checked_add(*value))
        .ok_or(Blocked::Unrepresentable)?;
    while allocated < target_total {
        let candidate = (0..slots.len())
            .filter(|index| slots[*index] < ceilings[*index])
            .max_by(|left, right| {
                let left_fraction = effective[*left] - f64::from(slots[*left]);
                let right_fraction = effective[*right] - f64::from(slots[*right]);
                if (left_fraction - right_fraction).abs() <= 0.000_000_001 {
                    right.cmp(left)
                } else {
                    right_fraction.total_cmp(&left_fraction)
                }
            });
        let Some(index) = candidate else {
            break;
        };
        slots[index] += 1;
        allocated += 1;
    }
    while allocated > target_total {
        let candidate = (0..slots.len())
            .filter(|index| slots[*index] > floors[*index])
            .min_by(|left, right| {
                (effective[*left] - f64::from(slots[*left]))
                    .total_cmp(&(effective[*right] - f64::from(slots[*right])))
                    .then_with(|| left.cmp(right))
            });
        let Some(index) = candidate else {
            break;
        };
        slots[index] -= 1;
        allocated -= 1;
    }
    Ok(slots)
}

impl super::LayoutStrip {
    /// One column's intent state, for the height edits that resolved `index`
    /// from `index_of` or a bounded loop first.
    fn column_state_at(&self, index: usize) -> &super::ColumnState {
        self.columns
            .get(index)
            .map(super::Column::state)
            .expect("height state exists for a column the caller resolved")
    }

    fn column_state_at_mut(&mut self, index: usize) -> &mut super::ColumnState {
        self.columns
            .get_mut(index)
            .map(super::Column::state_mut)
            .expect("height state exists for a column the caller resolved")
    }

    /// The logical item backing `entity`, with its authored height state. This
    /// is the item itself, not a parallel record, so membership, weight, and
    /// revision cannot disagree.
    pub fn height_state(&self, entity: Entity) -> Option<&WindowItem> {
        self.columns
            .get(self.index_of(entity).ok()?)?
            .item_containing(entity)
    }

    /// One column's items in top-to-bottom order: the cohort height projection
    /// walks. It is the same list the layout reads, because there is only one.
    pub fn column_height_items(&self, index: usize) -> Option<&[WindowItem]> {
        Some(self.columns.get(index)?.items())
    }

    /// The frame-intent triple for `entity`: its item identity, that item's
    /// height intent revision, and its column's height revision.
    pub fn height_context(&self, entity: Entity) -> Option<(StackItemId, u64, u64)> {
        let index = self.index_of(entity).ok()?;
        let column = self.columns.get(index)?;
        let item = column.item_containing(entity)?;
        Some((
            item.id(),
            item.height_intent_revision(),
            column.state().height_revision,
        ))
    }

    pub fn initialize_height_policy(&mut self, index: usize, balanced: bool) -> Result<bool> {
        let state = self
            .columns
            .get_mut(index)
            .map(super::Column::state_mut)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.height_policy_initialized {
            return Ok(false);
        }
        state.height_policy_initialized = true;
        state.height_policy = if balanced {
            HeightPolicy::Balanced
        } else {
            HeightPolicy::Custom
        };
        self.bump_height_revision(index)
    }

    /// Apply a height policy using only the cohort that currently participates
    /// in projection. A transition into Custom adopts the pre-edit content
    /// extent; an existing Custom total is authored state and is never rebuilt
    /// from transient native observations.
    fn set_height_policy_for_cohort(
        &mut self,
        entity: Entity,
        policy: HeightPolicy,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Result<bool> {
        let index = self.index_of(entity)?;
        let current_policy = self.column_state_at(index).height_policy;
        let needs_content_height = policy == HeightPolicy::Custom
            && (current_policy != HeightPolicy::Custom
                || self.column_state_at(index).custom_content_height.is_none());
        let current_content_height = needs_content_height
            .then(|| {
                self.effective_stack_heights_for(index, viewport_height, eligible)
                    .ok()
                    .map(|projection| projection.content_height)
            })
            .flatten();
        let state = self.column_state_at_mut(index);
        state.height_policy_initialized = true;
        match policy {
            HeightPolicy::Custom => {
                if let Some(content_height) = current_content_height {
                    state.custom_content_height = Some(content_height);
                }
            }
            HeightPolicy::Balanced => state.custom_content_height = None,
        }
        if state.height_policy == policy {
            return Ok(false);
        }
        state.height_policy = policy;
        self.bump_height_revision(index)
    }

    pub(crate) fn set_native_height_constraint(
        &mut self,
        item_id: StackItemId,
        constraint: Option<HeightConstraint>,
    ) -> Result<bool> {
        let index = self
            .columns
            .iter()
            .position(|column| column.items().iter().any(|item| item.id() == item_id))
            .ok_or_else(|| Error::NotFound("stack item identity no longer exists".into()))?;
        let item = self
            .columns
            .get_mut(index)
            .and_then(|column| {
                column
                    .items_mut()
                    .iter_mut()
                    .find(|item| item.id() == item_id)
            })
            .ok_or_else(|| Error::NotFound("stack item identity no longer exists".into()))?;
        if item.native_height_constraint() == constraint {
            return Ok(false);
        }
        item.set_native_height_constraint(constraint);
        self.bump_height_revision(index)
    }

    pub fn scroll_offset_y(&self, index: usize) -> Option<i32> {
        Some(self.columns.get(index)?.state().scroll_offset_y)
    }

    pub fn set_scroll_offset_y(&mut self, index: usize, offset: i32) -> Result<bool> {
        let state = self
            .columns
            .get_mut(index)
            .map(super::Column::state_mut)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.scroll_offset_y == offset {
            return Ok(false);
        }
        state.scroll_offset_y = offset;
        Ok(true)
    }

    /// Offset that keeps `entity` visible in its column. A notification-style
    /// mode is ignored; `center` centers the item, every other mode performs the
    /// smallest scroll needed to intersect the viewport.
    pub fn column_scroll_target(
        &self,
        entity: Entity,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
        center: bool,
    ) -> Result<Option<i32>> {
        let viewport = viewport_height
            .filter(|height| *height > 0)
            .ok_or_else(|| Error::InvalidInput("stack height viewport is unknown".into()))?;
        let index = self.index_of(entity)?;
        let item_id = self
            .height_state(entity)
            .ok_or_else(|| Error::NotFound("stack item identity no longer exists".into()))?
            .id();
        let projection = self
            .effective_stack_heights_for(index, Some(viewport), eligible)
            .map_err(height_projection_error)?;
        let mut item_top = 0_i64;
        let mut item_height = None;
        for &(id, height) in projection.iter() {
            if id == item_id {
                item_height = Some(i64::from(height.slot));
                break;
            }
            item_top += i64::from(height.slot);
        }
        let item_height = item_height
            .ok_or_else(|| Error::NotFound("stack item projection is missing".into()))?;
        let max_scroll = i64::from(projection.content_height)
            .saturating_sub(i64::from(viewport))
            .max(0);
        let current = i64::from(self.column_state_at(index).scroll_offset_y).clamp(0, max_scroll);
        let target = if center {
            item_top - (i64::from(viewport) - item_height) / 2
        } else if item_top < current {
            item_top
        } else if item_top + item_height > current + i64::from(viewport) {
            item_top + item_height - i64::from(viewport)
        } else {
            current
        }
        .clamp(0, max_scroll);
        let target = i32::try_from(target)
            .map_err(|_| Error::InvalidInput("column scroll offset is not representable".into()))?;
        let current = i32::try_from(current)
            .map_err(|_| Error::InvalidInput("column scroll offset is not representable".into()))?;
        Ok((target != current).then_some(target))
    }

    pub fn clamped_scroll_offset(
        &self,
        index: usize,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Result<Option<i32>> {
        let viewport = viewport_height
            .filter(|height| *height > 0)
            .ok_or_else(|| Error::InvalidInput("stack height viewport is unknown".into()))?;
        let projection = self
            .effective_stack_heights_for(index, Some(viewport), eligible)
            .map_err(height_projection_error)?;
        let max_scroll = projection.content_height.saturating_sub(viewport).max(0);
        let stored = self.column_state_at(index).scroll_offset_y;
        let current = stored.clamp(0, max_scroll);
        Ok((current != stored).then_some(current))
    }

    fn bump_height_revision(&mut self, index: usize) -> Result<bool> {
        let state = self.column_state_at_mut(index);
        state.height_revision = state
            .height_revision
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("stack height revision exhausted".into()))?;
        Ok(true)
    }

    pub fn set_height_context(&mut self, viewport: Option<i32>) -> bool {
        if self.viewport_height == viewport {
            return false;
        }
        self.viewport_height = viewport;
        true
    }

    pub fn height_viewport(&self) -> Option<i32> {
        self.viewport_height
    }

    /// Projection over every retained item, with no participation filter.
    ///
    /// This is the retained view: an ordered-out item keeps intent without
    /// reserving space, and a member in flight keeps its slot. Runtime members
    /// project through [`Self::effective_stack_heights_for`]; the retained view
    /// answers two questions that must not depend on this frame's participants:
    /// diagnostics, and the stack content height the column-extent rule compares
    /// against the viewport.
    fn retained_stack_projection(
        &self,
        index: usize,
        viewport: Option<i32>,
    ) -> std::result::Result<StackProjection, HeightProjectionBlocked> {
        let items = self
            .column_height_items(index)
            .ok_or(HeightProjectionBlocked::InvalidIntent)?;
        project_stack_heights_with_custom_content(
            &items.iter().map(WindowItem::weight).collect::<Vec<_>>(),
            viewport,
            &items
                .iter()
                .map(WindowItem::native_height_constraint)
                .collect::<Vec<_>>(),
            self.column_state_at(index).height_policy,
            (items.len() > 1)
                .then_some(self.column_state_at(index).custom_content_height)
                .flatten(),
        )
    }

    #[cfg(test)]
    pub fn effective_stack_heights(
        &self,
        index: usize,
        viewport: Option<i32>,
    ) -> std::result::Result<StackProjection, HeightProjectionBlocked> {
        self.retained_stack_projection(index, viewport)
    }

    /// The column's stack content height over every retained item.
    ///
    /// This is the number the mode rule compares against the viewport to decide
    /// whether the column presents in Tabs mode ([ADR
    /// 0044](../../docs/adr/0044-column-mode-is-one-decision-with-one-override.md)).
    /// It drives no horizontal geometry: a floating Column Tabs bar reserves no
    /// width ([ADR
    /// 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)).
    /// It is deliberately not filtered by this frame's participants, so it cannot
    /// drift from one caller's view of who participates.
    pub fn retained_stack_content_height(
        &self,
        index: usize,
        viewport: Option<i32>,
    ) -> Option<i32> {
        self.retained_stack_projection(index, viewport)
            .ok()
            .map(|projection| projection.content_height)
    }

    pub fn effective_stack_heights_for(
        &self,
        index: usize,
        viewport: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> std::result::Result<ColumnHeightProjection, HeightProjectionBlocked> {
        let items = self
            .column_height_items(index)
            .ok_or(HeightProjectionBlocked::InvalidIntent)?
            .iter()
            .filter(|item| item.members().iter().any(|entity| eligible(*entity)))
            .collect::<Vec<_>>();
        let projection = project_stack_heights_with_custom_content(
            &items.iter().map(|item| item.weight()).collect::<Vec<_>>(),
            viewport,
            &items
                .iter()
                .map(|item| item.native_height_constraint())
                .collect::<Vec<_>>(),
            self.column_state_at(index).height_policy,
            (items.len() > 1)
                .then_some(self.column_state_at(index).custom_content_height)
                .flatten(),
        )?;
        Ok(ColumnHeightProjection {
            heights: items
                .into_iter()
                .zip(projection.heights)
                .map(|(item, height)| (item.id(), height))
                .collect(),
            content_height: projection.content_height,
            quality: projection.quality,
        })
    }

    pub fn height_projection_is_blocked_for_column(
        &self,
        index: usize,
        eligible: &impl Fn(Entity) -> bool,
    ) -> bool {
        self.effective_stack_heights_for(index, self.viewport_height, eligible)
            .is_err()
    }

    /// Test seam for a user-authored height weight. Selecting `Custom` is part
    /// of the edit's meaning; readback alignment uses the policy-preserving
    /// method below instead.
    #[cfg(test)]
    pub fn set_height_weight(&mut self, entity: Entity, weight: f64) -> Result<bool> {
        let changed = self.set_height_weight_for_alignment(entity, weight)?;
        let viewport_height = self.viewport_height;
        self.set_height_policy_for_cohort(entity, HeightPolicy::Custom, viewport_height, &|_| {
            true
        })?;
        Ok(changed)
    }

    /// Correct a stack item's authored weight to match a failed round's stable
    /// display without changing the column's height policy. This is alignment,
    /// not a user edit, so it must not select `Custom`.
    pub(crate) fn set_height_weight_for_alignment(
        &mut self,
        entity: Entity,
        weight: f64,
    ) -> Result<bool> {
        validate_weight(weight)?;
        let index = self.index_of(entity)?;
        let mut weights = self
            .column_height_items(index)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?
            .iter()
            .map(WindowItem::weight)
            .collect::<Vec<_>>();
        let position = self.height_position(index, entity)?;
        weights[position] = weight;
        self.replace_height_weights(index, &weights)
    }

    pub fn equalize_heights(&mut self, entity: Entity) -> Result<bool> {
        let index = self.index_of(entity)?;
        let count = self.columns[index].items().len();
        let changed = self.replace_height_weights(index, &vec![1.0; count])?;
        let policy_changed =
            self.set_height_policy_for_cohort(entity, HeightPolicy::Balanced, None, &|_| true)?;
        Ok(changed || policy_changed)
    }

    /// Position of the item owning `entity` inside its column cohort.
    fn height_position(&self, index: usize, entity: Entity) -> Result<usize> {
        self.columns[index]
            .position_of(entity)
            .ok_or_else(|| Error::NotFound("stack item identity no longer exists".into()))
    }

    /// Eligible positions inside one column cohort. An item is eligible when at
    /// least one member currently participates in projection, matching the
    /// filter documented by [`Self::effective_stack_heights_for`].
    fn eligible_positions(&self, index: usize, eligible: &impl Fn(Entity) -> bool) -> Vec<usize> {
        self.columns[index]
            .items()
            .iter()
            .enumerate()
            .filter(|(_, item)| item.members().iter().any(|entity| eligible(*entity)))
            .map(|(position, _)| position)
            .collect()
    }

    /// Replace the cohort weights needed to honor `points` for one target
    /// position, redistributing `1 - fraction` over `yield_positions` only.
    /// Excluded items keep their exact raw weight, and the edited cohort keeps
    /// its exact total weight units so a rejoining sibling resumes its share.
    fn replace_eligible_points(
        &mut self,
        index: usize,
        target: usize,
        points: f64,
        viewport: i32,
        yield_positions: &[usize],
    ) -> Result<bool> {
        let fraction = points / f64::from(viewport);
        if !fraction.is_finite() || fraction <= 0.0 || fraction >= 1.0 {
            return Err(Error::InvalidInput(
                "stack item height must be inside the viewport".into(),
            ));
        }
        let cohort = {
            let mut cohort = yield_positions.to_vec();
            cohort.push(target);
            cohort
        };
        let items = self.columns[index].items();
        let normalized = normalized_weights(
            &cohort
                .iter()
                .map(|at| items[*at].weight())
                .collect::<Vec<_>>(),
        )?;
        let mut raw = vec![0.0_f64; items.len()];
        for (ordinal, at) in cohort.iter().enumerate() {
            raw[*at] = normalized[ordinal];
        }
        let yielded = yield_positions.iter().map(|at| raw[*at]).sum::<f64>();
        if !yielded.is_finite() || yielded <= 0.0 {
            return Err(Error::InvalidInput(
                "stack height shares are not representable".into(),
            ));
        }
        // `fraction` and the yields are shares of the viewport, so the new
        // cohort proportions sum to exactly 1. Re-expressing them in the
        // cohort's existing weight units therefore preserves that total, which
        // is what lets a default-1 item joining later resume its relative
        // share. Every excluded item keeps its exact raw weight.
        let units = cohort.iter().map(|at| items[*at].weight()).sum::<f64>();
        if !units.is_finite() || units <= 0.0 {
            return Err(Error::InvalidInput(
                "stack height weight units are not representable".into(),
            ));
        }
        let shares = cohort
            .iter()
            .map(|at| {
                if *at == target {
                    fraction
                } else {
                    raw[*at] / yielded * (1.0 - fraction)
                }
            })
            .collect::<Vec<_>>();
        let mut next = items.iter().map(WindowItem::weight).collect::<Vec<_>>();
        for (share, at) in shares.iter().zip(&cohort) {
            next[*at] = share * units;
        }
        self.replace_height_weights(index, &next)
    }

    /// Adjust raw shares, never the rounded/constrained or observed frame.
    pub fn resize_height(
        &mut self,
        entity: Entity,
        delta_points: f64,
        viewport_height: Option<i32>,
    ) -> Result<bool> {
        self.resize_height_for(entity, delta_points, viewport_height, &|_| true)
    }

    /// [`Self::resize_height`] restricted to the cohort that currently
    /// participates in projection. Retained-but-ordered-out items neither move
    /// nor reserve space.
    pub fn resize_height_for(
        &mut self,
        entity: Entity,
        delta_points: f64,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Result<bool> {
        if !delta_points.is_finite() {
            return Err(Error::InvalidInput("height delta must be finite".into()));
        }
        let index = self.index_of(entity)?;
        let positions = self.eligible_positions(index, eligible);
        let position = self.height_position(index, entity)?;
        if !positions.contains(&position) || positions.len() < 2 {
            return Ok(false);
        }
        let item_id = self
            .height_state(entity)
            .ok_or_else(|| Error::NotFound("stack item identity no longer exists".into()))?
            .id();
        let projection = self
            .effective_stack_heights_for(index, viewport_height, eligible)
            .map_err(height_projection_error)?;
        let content_height = projection.content_height;
        let current = projection
            .iter()
            .find(|(id, _)| *id == item_id)
            .map(|(_, height)| height.slot)
            .ok_or_else(|| Error::NotFound("stack item projection is missing".into()))?;
        let maximum = f64::from(content_height)
            - f64::from(
                i32::try_from(positions.len() - 1)
                    .map_err(|_| Error::InvalidInput("too many stack items".into()))?,
            );
        if maximum < 1.0 {
            return Err(Error::InvalidInput(
                "stack height viewport is too small".into(),
            ));
        }
        let points = (f64::from(current) + delta_points).clamp(1.0, maximum);
        if (points - f64::from(current)).abs() <= f64::EPSILON * f64::from(content_height) {
            return Ok(false);
        }
        let yielded = positions
            .iter()
            .copied()
            .filter(|candidate| *candidate != position)
            .collect::<Vec<_>>();
        let changed =
            self.replace_eligible_points(index, position, points, content_height, &yielded)?;
        let policy_changed = self.set_height_policy_for_cohort(
            entity,
            HeightPolicy::Custom,
            viewport_height,
            eligible,
        )?;
        Ok(changed || policy_changed)
    }

    /// Accept an evidenced user height by editing this item and sibling shares
    /// restricted to the cohort that currently participates in projection. The
    /// redistribution total is content height, which may exceed the viewport.
    /// Excluded siblings keep their exact raw weight, and the participating
    /// cohort keeps its exact total weight units, so a later reappearance
    /// resumes its intended share.
    pub fn adopt_height_for(
        &mut self,
        entity: Entity,
        points: f64,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Result<bool> {
        let index = self.index_of(entity)?;
        let positions = self.eligible_positions(index, eligible);
        let position = self.height_position(index, entity)?;
        if !positions.contains(&position) || positions.len() < 2 {
            return Ok(false);
        }
        let content_height = self
            .effective_stack_heights_for(index, viewport_height, eligible)
            .map_err(height_projection_error)?
            .content_height;
        validate_adopted_points(points, content_height)?;
        let yielded = positions
            .iter()
            .copied()
            .filter(|candidate| *candidate != position)
            .collect::<Vec<_>>();
        let changed =
            self.replace_eligible_points(index, position, points, content_height, &yielded)?;
        let policy_changed = self.set_height_policy_for_cohort(
            entity,
            HeightPolicy::Custom,
            viewport_height,
            eligible,
        )?;
        Ok(changed || policy_changed)
    }

    /// Honor an evidenced height for `entity` by taking the whole remainder
    /// from its immediate predecessor in the participating cohort. An external
    /// top-edge resize moves that neighbour's boundary, so redistributing
    /// across every sibling would silently re-share untouched items.
    pub fn adopt_height_from_previous_for(
        &mut self,
        entity: Entity,
        points: f64,
        viewport_height: Option<i32>,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Result<bool> {
        let index = self.index_of(entity)?;
        let positions = self.eligible_positions(index, eligible);
        let position = self.height_position(index, entity)?;
        let Some(ordinal) = positions
            .iter()
            .position(|candidate| *candidate == position)
        else {
            return Ok(false);
        };
        if ordinal == 0 {
            return Ok(false);
        }
        let content_height = self
            .effective_stack_heights_for(index, viewport_height, eligible)
            .map_err(height_projection_error)?
            .content_height;
        validate_adopted_points(points, content_height)?;
        let donor = vec![positions[ordinal - 1]];
        let changed =
            self.replace_eligible_points(index, position, points, content_height, &donor)?;
        let policy_changed = self.set_height_policy_for_cohort(
            entity,
            HeightPolicy::Custom,
            viewport_height,
            eligible,
        )?;
        Ok(changed || policy_changed)
    }

    #[allow(
        clippy::float_cmp,
        reason = "same-value raw intent edits must not advance revision"
    )]
    fn replace_height_weights(&mut self, index: usize, weights: &[f64]) -> Result<bool> {
        normalized_weights(weights)?;
        let column = self
            .columns
            .get_mut(index)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if column
            .items()
            .iter()
            .zip(weights)
            .all(|(item, weight)| item.weight() == *weight)
        {
            return Ok(false);
        }
        let next = column
            .state()
            .height_revision
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("stack height revision exhausted".into()))?;
        if column.items().iter().zip(weights).any(|(item, weight)| {
            item.weight() != *weight && item.height_intent_revision() == u64::MAX
        }) {
            return Err(Error::InvalidInput("stack item revision exhausted".into()));
        }
        for (item, weight) in column.items_mut().iter_mut().zip(weights) {
            if item.weight() != *weight {
                item.set_authored_weight(*weight);
            }
        }
        column.state_mut().height_revision = next;
        Ok(true)
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    reason = "tests verify exact preservation of raw weight values"
)]
mod tests {
    use super::*;
    use crate::ecs::layout::{Column, LayoutStrip, WidthIntent, WindowItem};
    use bevy::ecs::world::World;
    use bevy::math::IRect;

    fn stacked(count: usize) -> (LayoutStrip, Vec<Entity>) {
        let mut world = World::new();
        let entities = (0..count)
            .map(|_| world.spawn_empty().id())
            .collect::<Vec<_>>();
        let mut strip = LayoutStrip::new(7);
        for entity in &entities {
            strip.append(*entity);
        }
        for entity in entities.iter().skip(1) {
            strip.stack(*entity).unwrap();
        }
        strip.set_width_context(Some(1200), WidthIntent::Absolute(500.0));
        strip.set_height_context(Some(1000));
        (strip, entities)
    }

    #[test]
    fn weights_project_with_exact_sum_and_layout_minimum_without_changing_raw_intent() {
        for viewport in [600, 601, 1000, 2000, i32::MAX] {
            let heights = project_stack_heights(
                &[1.0, 2.0, 7.0],
                Some(viewport),
                &[None, None, None],
                HeightPolicy::Custom,
            )
            .unwrap();
            assert_eq!(
                heights.iter().map(|height| height.slot).sum::<i32>(),
                viewport
            );
            assert!(heights.iter().all(|height| height.slot >= 200));
        }
        let limited =
            project_stack_heights(&[1.0, 9.0], Some(1000), &[None, None], HeightPolicy::Custom)
                .unwrap();
        assert_eq!(
            limited.iter().map(|height| height.slot).collect::<Vec<_>>(),
            [200, 800]
        );
        assert!(limited.iter().all(|height| height.constrained));
        assert!((limited[0].requested - 100.0).abs() < 0.000_001);
        assert_eq!(
            project_stack_heights(
                &[1.0, 1.0, 1.0],
                Some(601),
                &[None, None, None],
                HeightPolicy::Custom,
            )
            .unwrap()
            .iter()
            .map(|height| height.slot)
            .collect::<Vec<_>>(),
            [201, 200, 200]
        );
        assert_eq!(
            project_stack_heights(
                &[1.0, 9.0],
                Some(399),
                &[None, None],
                HeightPolicy::Balanced,
            )
            .unwrap()
            .content_height,
            400
        );
        assert_eq!(
            project_stack_heights(&[1.0], Some(100), &[None], HeightPolicy::Balanced).unwrap()[0]
                .slot,
            100
        );
        assert_eq!(
            project_stack_heights(&[1.0, 1.0], None, &[None, None], HeightPolicy::Balanced),
            Err(HeightProjectionBlocked::UnknownViewport)
        );
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                project_stack_heights(&[bad, 1.0], Some(1000), &[None, None], HeightPolicy::Custom),
                Err(HeightProjectionBlocked::InvalidIntent)
            );
        }
        assert!(
            project_stack_heights(
                &[f64::MAX, f64::MAX],
                Some(1000),
                &[None, None],
                HeightPolicy::Custom
            )
            .is_ok()
        );
    }

    #[test]
    fn balanced_minimum_raises_the_common_height_and_scroll_extent() {
        let projection = project_stack_heights(
            &[1.0, 1.0],
            Some(748),
            &[
                Some(HeightConstraint {
                    min: 500,
                    max: i32::MAX,
                }),
                Some(HeightConstraint {
                    min: 100,
                    max: i32::MAX,
                }),
            ],
            HeightPolicy::Balanced,
        )
        .unwrap();
        assert_eq!(projection.quality, BalanceQuality::Balanced);
        assert_eq!(
            projection
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [500, 500]
        );
        assert_eq!(projection.content_height, 1000);
    }

    #[test]
    fn balanced_ceiling_caps_the_common_height_and_underfills_the_viewport() {
        let projection = project_stack_heights(
            &[1.0, 1.0],
            Some(748),
            &[
                Some(HeightConstraint { min: 100, max: 300 }),
                Some(HeightConstraint { min: 100, max: 300 }),
            ],
            HeightPolicy::Balanced,
        )
        .unwrap();
        assert_eq!(projection.quality, BalanceQuality::Balanced);
        assert_eq!(
            projection
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [300, 300]
        );
        assert_eq!(projection.content_height, 600);
    }

    #[test]
    fn custom_content_total_is_capped_by_effective_item_ceilings() {
        let projection = project_stack_heights_with_custom_content(
            &[1.0, 1.0],
            Some(914),
            &[
                Some(HeightConstraint {
                    min: 240,
                    max: 1_000,
                }),
                Some(HeightConstraint { min: 200, max: 500 }),
            ],
            HeightPolicy::Custom,
            Some(1_680),
        )
        .unwrap();
        assert_eq!(projection.content_height, 1_500);
        assert_eq!(
            projection
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [1_000, 500]
        );
    }

    #[test]
    fn impossible_common_height_falls_back_to_constrained_balance() {
        let projection = project_stack_heights(
            &[1.0, 1.0],
            Some(748),
            &[
                Some(HeightConstraint {
                    min: 500,
                    max: i32::MAX,
                }),
                Some(HeightConstraint { min: 100, max: 300 }),
            ],
            HeightPolicy::Balanced,
        )
        .unwrap();
        assert_eq!(projection.quality, BalanceQuality::Constrained);
        assert_eq!(
            projection
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [500, 248]
        );
        assert_eq!(projection.content_height, 748);
    }

    #[test]
    fn contradictory_per_item_height_is_rejected() {
        assert_eq!(
            project_stack_heights(
                &[1.0],
                Some(748),
                &[Some(HeightConstraint { min: 600, max: 500 })],
                HeightPolicy::Balanced,
            ),
            Err(HeightProjectionBlocked::InvalidConstraint)
        );
    }

    #[test]
    fn last_item_resize_uses_the_displayed_height_as_its_base() {
        let (mut strip, entities) = stacked(2);
        strip.set_height_weight(entities[1], 9.0).unwrap();
        let before = strip.height_context(entities[1]).unwrap();
        strip
            .resize_height(entities[1], -100.0, Some(1000))
            .unwrap();
        let heights = strip.effective_stack_heights(0, Some(1000)).unwrap();
        assert!((heights[1].requested - 700.0).abs() < 0.000_001);
        assert_ne!(strip.height_context(entities[1]).unwrap(), before);
        let edited = strip.height_context(entities[1]).unwrap();
        let weight = strip.height_state(entities[1]).unwrap().weight;
        assert!(!strip.set_height_weight(entities[1], weight).unwrap());
        assert_eq!(strip.height_context(entities[1]).unwrap(), edited);
        assert!(strip.resize_height(entities[1], 50.0, None).is_err());
        assert!(strip.equalize_heights(entities[1]).unwrap());
        assert!(
            strip
                .column_height_items(0)
                .unwrap()
                .iter()
                .all(|item| item.weight == 1.0)
        );
    }

    #[test]
    fn relative_resize_preserves_weight_units_for_later_default_item_join() {
        let (mut strip, entities) = stacked(2);
        strip.resize_height(entities[0], 100.0, Some(1000)).unwrap();
        let total = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(|item| item.weight)
            .sum::<f64>();
        assert!((total - 2.0).abs() < 0.000_001);
        let new = Entity::from_bits(123);
        strip.append(new);
        strip.stack(new).unwrap();
        let last = strip.effective_stack_heights(0, Some(1200)).unwrap()[2];
        assert!((last.requested - 1000.0 / 3.0).abs() < 0.000_001);
    }

    #[test]
    fn participant_cohort_edits_preserve_excluded_raw_weights_and_total_units() {
        let (mut strip, entities) = stacked(4);
        // B is retained but ordered out, so only A and C participate (1000 -> 500/500).
        let participating = [entities[0], entities[2]]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        let eligible = |entity: Entity| participating.contains(&entity);
        let viewport = strip.height_viewport();
        let before = strip
            .effective_stack_heights_for(0, viewport, &eligible)
            .unwrap();
        assert_eq!(
            before
                .iter()
                .map(|(_, height)| height.slot)
                .collect::<Vec<_>>(),
            [500, 500]
        );
        // Dragging C's bottom edge must not readmit B; B keeps weight 1.0 exactly.
        strip
            .adopt_height_for(entities[2], 700.0, viewport, &eligible)
            .unwrap();
        let weights = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(|item| item.weight)
            .collect::<Vec<_>>();
        assert_eq!(weights[1].to_bits(), 1.0_f64.to_bits());
        assert_eq!(weights[3].to_bits(), 1.0_f64.to_bits());
        assert!((weights[0] + weights[2] - 2.0).abs() < 0.000_001);
        let after_effective = strip
            .effective_stack_heights_for(0, viewport, &eligible)
            .unwrap();
        assert_eq!(
            after_effective
                .iter()
                .map(|(_, height)| height.slot)
                .collect::<Vec<_>>(),
            [300, 700]
        );
        let retained = strip.effective_stack_heights(0, viewport).unwrap();
        assert_ne!(
            retained
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [300, 700]
        );
    }

    #[test]
    fn participant_resize_moves_only_eligible_siblings_and_reports_nonparticipants() {
        let (mut strip, entities) = stacked(4);
        let participating = [entities[0], entities[2]]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        let eligible = |entity: Entity| participating.contains(&entity);
        let viewport = strip.height_viewport();
        strip
            .resize_height_for(entities[2], 200.0, viewport, &eligible)
            .unwrap();
        let effective = strip
            .effective_stack_heights_for(0, viewport, &eligible)
            .unwrap();
        assert_eq!(
            effective
                .iter()
                .map(|(_, height)| height.slot)
                .collect::<Vec<_>>(),
            [300, 700]
        );
        let eligible_ids = participating
            .iter()
            .map(|entity| strip.height_state(*entity).unwrap().id)
            .collect::<Vec<_>>();
        let excluded = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .filter(|item| !eligible_ids.contains(&item.id))
            .all(|item| item.weight == 1.0);
        assert!(excluded);
        // An ordered-out item cannot be edited through the participant cohort.
        assert!(
            !strip
                .resize_height_for(entities[1], 100.0, viewport, &eligible)
                .unwrap()
        );
        assert!(
            !strip
                .adopt_height_for(entities[1], 400.0, viewport, &eligible)
                .unwrap()
        );
    }

    #[test]
    fn external_adoption_preserves_constrained_content_height_and_realizes_target() {
        let (mut strip, entities) = stacked(2);
        strip.set_height_context(Some(914));
        let viewport = strip.height_viewport();
        let item_ids = entities
            .iter()
            .map(|entity| strip.height_state(*entity).unwrap().id)
            .collect::<Vec<_>>();
        for (id, min) in item_ids.into_iter().zip([240, 840]) {
            strip
                .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                .unwrap();
        }
        let before = strip.effective_stack_heights(0, viewport).unwrap();
        assert_eq!(before.content_height, 1680);
        assert_eq!(
            before.iter().map(|height| height.slot).collect::<Vec<_>>(),
            [840, 840]
        );

        // This is the feasible live top-edge target: the item grows above the
        // 914-point viewport while its donor remains well above its 240 floor.
        assert!(
            strip
                .adopt_height_from_previous_for(entities[1], 922.0, viewport, &|_| true)
                .unwrap()
        );
        let after = strip.effective_stack_heights(0, viewport).unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Custom
        );
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );
        assert_eq!(after.content_height, 1680);
        assert_eq!(after.iter().map(|height| height.slot).sum::<i32>(), 1680);
        assert!(
            after[1].slot.abs_diff(922) <= 1,
            "integer remainder assignment may move one point across the boundary: {after:?}"
        );
        assert!(
            (after[0].requested - 758.0).abs() < 0.000_001
                && (after[1].requested - 922.0).abs() < 0.000_001,
            "the adopted boundary must survive the viewport being smaller than the content: {after:?}"
        );

        assert!(strip.equalize_heights(entities[1]).unwrap());
        let equalized = strip.effective_stack_heights(0, viewport).unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Balanced
        );
        assert_eq!(strip.column_state(0).unwrap().custom_content_height, None);
        assert_eq!(equalized.content_height, 1680);
        assert_eq!(
            equalized
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [840, 840]
        );

        // A second Balanced -> Custom round starts from the balanced content
        // extent rather than the viewport.
        assert!(
            strip
                .adopt_height_from_previous_for(entities[1], 900.0, viewport, &|_| true)
                .unwrap()
        );
        let second = strip.effective_stack_heights(0, viewport).unwrap();
        assert_eq!(second.content_height, 1680);
        assert_eq!(second.iter().map(|height| height.slot).sum::<i32>(), 1680);
        assert!(second[1].slot.abs_diff(900) <= 1);
    }

    #[test]
    fn alignment_weight_edits_preserve_balanced_and_custom_policy() {
        let (mut strip, entities) = stacked(2);
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Balanced
        );

        assert!(
            strip
                .set_height_weight_for_alignment(entities[1], 3.0)
                .unwrap()
        );
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Balanced,
            "readback alignment is not a user edit and must not select Custom"
        );
        assert_eq!(strip.height_state(entities[1]).unwrap().weight, 3.0);

        strip.set_height_weight(entities[0], 3.0).unwrap();
        let custom_content_height = strip.column_state(0).unwrap().custom_content_height;
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Custom
        );
        assert!(
            strip
                .set_height_weight_for_alignment(entities[1], 2.0)
                .unwrap()
        );
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Custom
        );
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            custom_content_height,
            "alignment corrects the displayed split without rewriting the authored content total"
        );
    }

    #[test]
    fn balanced_to_custom_uses_explicit_viewport_and_participating_cohort() {
        let (mut strip, entities) = stacked(3);
        // Stored context can be stale. The participating cohort needs 2000
        // points at the stored context but only 1680 at the incoming viewport.
        let stored_viewport = Some(2_000);
        let explicit_viewport = Some(914);
        strip.set_height_context(stored_viewport);
        let ids = entities
            .iter()
            .map(|entity| strip.height_state(*entity).unwrap().id)
            .collect::<Vec<_>>();
        for (id, min) in ids.iter().copied().zip([240, 2_000, 840]) {
            strip
                .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                .unwrap();
        }
        let participating = [entities[0], entities[2]]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        let eligible = |entity: Entity| participating.contains(&entity);
        let stored_projection = strip
            .effective_stack_heights_for(0, stored_viewport, &eligible)
            .unwrap();
        let explicit_projection = strip
            .effective_stack_heights_for(0, explicit_viewport, &eligible)
            .unwrap();
        assert_eq!(stored_projection.content_height, 2_000);
        assert_eq!(explicit_projection.content_height, 1_680);

        assert!(
            strip
                .adopt_height_for(entities[2], 922.0, explicit_viewport, &eligible)
                .unwrap()
        );
        let adopted = strip
            .effective_stack_heights_for(0, explicit_viewport, &eligible)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().height_policy,
            HeightPolicy::Custom
        );
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680),
            "the excluded middle item must not contribute a 2000-point floor"
        );
        assert_eq!(adopted.content_height, 1680);
        let adopted_slots = adopted
            .iter()
            .map(|(_, height)| height.slot)
            .collect::<Vec<_>>();
        assert!((adopted[0].1.requested - 758.0).abs() < 0.000_001);
        assert!((adopted[1].1.requested - 922.0).abs() < 0.000_001);
        assert!(adopted_slots[0].abs_diff(758) <= 1, "{adopted_slots:?}");
        assert!(adopted_slots[1].abs_diff(922) <= 1, "{adopted_slots:?}");
        assert_eq!(strip.height_state(entities[1]).unwrap().weight, 1.0);

        assert!(strip.equalize_heights(entities[2]).unwrap());
        assert!(
            strip
                .resize_height_for(entities[2], 82.0, explicit_viewport, &eligible)
                .unwrap()
        );
        let resized = strip
            .effective_stack_heights_for(0, explicit_viewport, &eligible)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );
        assert_eq!(resized.content_height, 1680);
        let resized_slots = resized
            .iter()
            .map(|(_, height)| height.slot)
            .collect::<Vec<_>>();
        assert!((resized[0].1.requested - 758.0).abs() < 0.000_001);
        assert!((resized[1].1.requested - 922.0).abs() < 0.000_001);
        assert!(resized_slots[0].abs_diff(758) <= 1, "{resized_slots:?}");
        assert!(resized_slots[1].abs_diff(922) <= 1, "{resized_slots:?}");
    }

    #[test]
    fn custom_content_height_survives_unstack_and_restack() {
        let (mut strip, entities) = stacked(2);
        strip.set_height_context(Some(914));
        let ids = entities
            .iter()
            .map(|entity| strip.height_state(*entity).unwrap().id)
            .collect::<Vec<_>>();
        for (id, min) in ids.into_iter().zip([240, 840]) {
            strip
                .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                .unwrap();
        }
        strip
            .adopt_height_from_previous_for(entities[1], 922.0, Some(914), &|_| true)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );

        strip.unstack(entities[1]).unwrap();
        assert_eq!(strip.len(), 2);
        assert!(
            strip
                .column_states()
                .all(|state| state.custom_content_height == Some(1680)),
            "both split columns retain the Custom content extent"
        );

        strip.stack(entities[1]).unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );
    }

    #[test]
    fn eligible_native_floors_raise_then_drop_without_rewriting_custom_content() {
        let (mut strip, entities) = stacked(3);
        strip.set_height_context(Some(914));
        let ids = entities
            .iter()
            .map(|entity| strip.height_state(*entity).unwrap().id)
            .collect::<Vec<_>>();
        for (id, min) in ids.iter().copied().zip([240, 2_000, 840]) {
            strip
                .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                .unwrap();
        }
        let participating = [entities[0], entities[2]]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        let eligible = |entity: Entity| participating.contains(&entity);
        strip
            .adopt_height_for(entities[2], 922.0, Some(914), &eligible)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );
        let weights_before = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(|item| item.weight)
            .collect::<Vec<_>>();

        strip
            .set_native_height_constraint(
                ids[0],
                Some(HeightConstraint {
                    min: 900,
                    max: i32::MAX,
                }),
            )
            .unwrap();
        let raised = strip
            .effective_stack_heights_for(0, Some(914), &eligible)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680),
            "an excluded native floor must not rewrite the authored total"
        );
        assert_eq!(raised.content_height, 1740);
        assert_eq!(
            raised.iter().map(|(_, height)| height.slot).sum::<i32>(),
            1740
        );

        strip
            .set_native_height_constraint(
                ids[0],
                Some(HeightConstraint {
                    min: 240,
                    max: i32::MAX,
                }),
            )
            .unwrap();
        let dropped = strip
            .effective_stack_heights_for(0, Some(914), &eligible)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().custom_content_height,
            Some(1680)
        );
        assert_eq!(dropped.content_height, 1680);
        let dropped_slots = dropped
            .iter()
            .map(|(_, height)| height.slot)
            .collect::<Vec<_>>();
        assert!(dropped_slots[0].abs_diff(758) <= 1, "{dropped_slots:?}");
        assert!(dropped_slots[1].abs_diff(922) <= 1, "{dropped_slots:?}");
        assert_eq!(
            strip
                .column_height_items(0)
                .unwrap()
                .iter()
                .map(|item| item.weight)
                .collect::<Vec<_>>(),
            weights_before
        );
    }

    #[test]
    fn weighted_participant_cohort_redistributes_proportionally_among_eligible_siblings() {
        let (mut strip, entities) = stacked(4);
        strip.set_height_weight(entities[0], 3.0).unwrap();
        // B stays ordered out; A and C participate with raw 3:1.
        let participating = [entities[0], entities[2]]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        let eligible = |entity: Entity| participating.contains(&entity);
        let viewport = strip.height_viewport();
        strip
            .adopt_height_for(entities[2], 400.0, viewport, &eligible)
            .unwrap();
        let effective = strip
            .effective_stack_heights_for(0, viewport, &eligible)
            .unwrap();
        assert_eq!(
            effective
                .iter()
                .map(|(_, height)| height.slot)
                .collect::<Vec<_>>(),
            [600, 400]
        );
        assert_eq!(
            strip.height_state(entities[1]).unwrap().weight.to_bits(),
            1.0_f64.to_bits()
        );
    }

    #[test]
    fn geometry_observations_do_not_own_height_and_unavailable_items_reserve_no_space() {
        let (mut strip, entities) = stacked(3);
        strip.set_height_weight(entities[0], 2.0).unwrap();
        let first = strip
            .relative_positions(1000, &|_| Some(IRect::new(0, 0, 500, 800)))
            .collect::<Vec<_>>();
        let second = strip
            .relative_positions(1000, &|_| Some(IRect::new(0, 0, 500, 222)))
            .collect::<Vec<_>>();
        assert_eq!(first, second);
        let only = strip
            .relative_positions(100, &|entity| {
                (entity == entities[0]).then_some(IRect::new(0, 0, 500, 800))
            })
            .collect::<Vec<_>>();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].1.height(), 100);
        assert_eq!(strip.height_state(entities[0]).unwrap().weight, 2.0);
        let constrained = strip.effective_stack_heights(0, Some(599)).unwrap();
        assert_eq!(constrained.content_height, 1000);
        assert_eq!(
            constrained
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
            [500, 250, 250]
        );
    }

    /// One logical item owns its membership, its authored weight, and its own
    /// height intent revision. Every structural edit either moves that item
    /// value or splits it; none of them rebuilds the height state from
    /// membership, so the four facts cannot drift apart (ADR 0028).
    #[test]
    fn structural_edits_carry_an_items_identity_membership_weight_and_revision() {
        let (mut strip, entities) = stacked(3);
        strip.initialize_height_policy(0, false).unwrap();
        strip.set_height_weight(entities[1], 3.0).unwrap();

        let authored = strip.height_state(entities[1]).unwrap().clone();
        let column_id = strip.column_state(0).unwrap().id;
        let width_intent = strip.column_state(0).unwrap().width;
        let width_revision = strip.column_state(0).unwrap().intent_revision;
        let height_revision = strip.column_state(0).unwrap().height_revision;
        let policy = strip.column_state(0).unwrap().height_policy;
        assert_eq!(authored.weight(), 3.0);
        assert_eq!(authored.height_intent_revision(), 1);

        // split out, then merge back: the same item value moves both ways.
        strip.unstack(entities[1]).unwrap();
        assert_eq!(strip.height_state(entities[1]).unwrap(), &authored);
        assert_eq!(strip.column_state(0).unwrap().id, column_id);
        strip.stack(entities[1]).unwrap();
        assert_eq!(strip.height_state(entities[1]).unwrap(), &authored);
        assert_eq!(strip.column_state(0).unwrap().id, column_id);

        // Reordering inside the column moves items, not height records.
        strip.edit_column(0, |column| column.swap_items(0, 2));
        assert_eq!(strip.height_state(entities[1]).unwrap(), &authored);

        // Regrouping rewrites membership only; identity, weight, and revision
        // stay with the item.
        let follower = Entity::from_bits(4242);
        strip.convert_to_tab_group(entities[1], follower).unwrap();
        assert_eq!(strip.height_state(follower).unwrap().id(), authored.id());
        assert_eq!(strip.height_state(follower).unwrap().weight(), 3.0);
        assert_eq!(
            strip
                .height_state(follower)
                .unwrap()
                .height_intent_revision(),
            1
        );

        // Losing a member leaves the same logical item behind.
        strip.remove(entities[1]);
        assert_eq!(strip.height_state(follower).unwrap().id(), authored.id());
        assert_eq!(strip.height_state(follower).unwrap().weight(), 3.0);

        // A window that comes back is a new logical item with default height
        // intent, not a re-associated copy of the old one.
        strip.insert_at(0, entities[1]);
        assert_ne!(strip.height_state(entities[1]).unwrap().id(), authored.id());
        assert_eq!(strip.height_state(entities[1]).unwrap().weight(), 1.0);

        // Structural edits never reinterpret width intent or the height
        // policy, and only authored height edits advance the height revision.
        let column = strip
            .column_state(0)
            .filter(|state| state.id == column_id)
            .or_else(|| strip.column_states().find(|state| state.id == column_id))
            .expect("the first column keeps its identity");
        assert_eq!(column.width, width_intent);
        assert_eq!(column.intent_revision, width_revision);
        assert_eq!(column.height_revision, height_revision);
        assert_eq!(column.height_policy, policy);
    }

    /// The deleted `sync_height_items` had a membership fallback: an item whose
    /// id did not match inherited the height state of any previous item that
    /// shared a backing window. A rebuilt item is a new logical item, so it must
    /// start at the default weight instead.
    #[test]
    fn a_rebuilt_item_does_not_inherit_a_shared_members_weight() {
        let (mut strip, entities) = stacked(2);
        strip.set_height_weight(entities[0], 4.0).unwrap();
        let other = Entity::from_bits(77);
        strip.edit_column(0, |column| {
            *column.items_mut() = vec![WindowItem::group(&[entities[0], other]).unwrap()];
        });
        let item = strip.height_state(entities[0]).unwrap();
        assert_eq!(item.weight(), 1.0, "membership is not an identity signal");
        assert_eq!(item.height_intent_revision(), 0);
        assert_eq!(item.native_height_constraint(), None);
    }

    /// The Lua layout operations move and exchange the item value itself, so
    /// each item keeps its own authored weight with its own identity.
    #[cfg(feature = "lua")]
    #[test]
    fn lua_layout_ops_move_the_item_value_with_its_height_state() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let mut strip = LayoutStrip::new(7);
        strip.append(first);
        strip.append(second);
        strip.set_height_weight(first, 2.0).unwrap();

        assert!(strip.stack_onto(first, second).unwrap());
        assert_eq!(strip.len(), 1);
        assert_eq!(strip.height_state(first).unwrap().weight(), 2.0);
        assert_eq!(strip.height_state(second).unwrap().weight(), 1.0);

        assert!(strip.swap_items(first, second).unwrap());
        assert_eq!(strip.height_state(first).unwrap().weight(), 2.0);
        assert_eq!(strip.height_state(second).unwrap().weight(), 1.0);
    }

    #[test]
    fn item_identity_and_weight_follow_stack_unstack_swap_and_native_tabs() {
        let (mut strip, entities) = stacked(3);
        strip.set_height_weight(entities[1], 3.0).unwrap();
        let item = strip.height_state(entities[1]).unwrap().clone();
        strip.unstack(entities[1]).unwrap();
        assert_eq!(strip.height_state(entities[1]).unwrap(), &item);
        strip.stack(entities[1]).unwrap();
        assert_eq!(strip.height_state(entities[1]).unwrap(), &item);
        strip.edit_column(0, |column| column.swap_items(0, 1));
        assert_eq!(strip.height_state(entities[1]).unwrap(), &item);
        let follower = Entity::from_bits(123);
        strip.convert_to_tab_group(entities[1], follower).unwrap();
        let tab_id = strip.height_state(entities[1]).unwrap().id;
        assert_eq!(strip.height_state(follower).unwrap().id, tab_id);
        assert_eq!(tab_id, item.id);
        strip.remove(entities[1]);
        assert_eq!(strip.height_state(follower).unwrap().id, tab_id);
        assert_eq!(strip.height_state(follower).unwrap().weight, 3.0);
    }

    #[test]
    fn partial_native_cohort_split_gets_independent_item_identities_with_raw_weight() {
        let (mut strip, entities) = stacked(2);
        strip.edit_column(0, |column| {
            *column = Column::of_items(vec![WindowItem::group(&entities).unwrap()]);
        });
        strip.set_height_weight(entities[0], 3.0).unwrap();
        let old = strip.height_state(entities[0]).unwrap().id;
        let extracted =
            strip.take_windows_preserving_layout(&std::collections::HashSet::from([entities[0]]));
        let a = extracted.height_state(entities[0]).unwrap();
        let b = strip.height_state(entities[1]).unwrap();
        assert_ne!(a.id, old);
        assert_ne!(b.id, old);
        assert_ne!(a.id, b.id);
        assert_eq!(a.weight, 3.0);
        assert_eq!(b.weight, 3.0);
    }

    #[test]
    fn tab_regrouping_preserves_shared_state_and_exact_frames() {
        let (mut strip, entities) = stacked(3);
        strip.set_height_weight(entities[0], 2.0).unwrap();
        let id = strip.height_state(entities[0]).unwrap().id;
        strip.insert_tab_group_at(0, &[entities[0], entities[1]]);
        strip.stack(entities[2]).unwrap();
        assert_eq!(strip.height_state(entities[1]).unwrap().id, id);
        let out = strip
            .relative_positions(1000, &|_| Some(IRect::new(0, 0, 500, 100)))
            .collect::<Vec<_>>();
        assert_eq!(out[0].1, out[1].1);
        assert_eq!(out[0].1.height() + out[2].1.height(), 1000);
    }
}
