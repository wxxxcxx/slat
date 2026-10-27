//! Pure tiling qualification, column-width, and alignment rules.
//!
//! This module is deliberately independent of ECS, `AppKit`, `Bevy`, and native
//! window effects. Native membership must stay explicit: callers provide each
//! member's own axis padding to native eligibility classification rather than
//! merging raw native points under one shared padding. Only a native minimum
//! height that cannot fit the viewport makes an item too large: horizontal
//! overflow is carried by the strip's scrollable extent, not used to reject a
//! window from tiling.
//!
//! Native evidence is never interpreted as layout intent. Unknown or unusable
//! evidence remains pending, while [`MergedAxisEvidence::KnownUnbounded`] is an
//! explicit statement that an axis has no bound.

#![allow(
    dead_code,
    reason = "the pure tiling-core slice is tested before runtime integration"
)]

use crate::axis_fit::{
    MergedAxisEvidence, NativeAxisConversion, NativeAxisEvidence, NativeAxisObservation,
    convert_native_axis_observation, merge_axis_evidence,
};

/// The whole usable screen viewport in integer slot coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TilingViewport {
    /// Usable viewport width in slot points.
    pub width: i64,
    /// Usable viewport height in slot points.
    pub height: i64,
}

/// One native member's observation and its own padding on a single axis.
///
/// Horizontal members carry horizontal padding and vertical members carry
/// vertical padding. Callers must not collapse multiple native members into one
/// observation before classification, because each member may use different
/// padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeAxisMemberObservation {
    /// The member's native extent observation on this axis.
    pub observation: NativeAxisObservation,
    /// The member's padding on this axis, added once on each side.
    pub padding: i64,
}

/// The merged native size evidence for one tiling item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemTilingEvidence {
    /// Horizontal evidence after all native members were merged.
    pub horizontal: MergedAxisEvidence,
    /// Vertical evidence after all native members were merged.
    pub vertical: MergedAxisEvidence,
}

/// The one native minimum that can make an item ineligible for tiling.
///
/// Width is deliberately absent. A column may be wider than the display
/// viewport, and the strip's horizontal scroll carries that overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooLargeAxis {
    /// The native minimum height exceeds the display viewport height.
    Height,
}

/// The pure tiling qualification of one merged item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TilingEligibility {
    /// Evidence is usable and the native minimum height fits the viewport.
    Eligible,
    /// The known native minimum height exceeds the viewport height.
    TooLarge(TooLargeAxis),
    /// No axis is known to be oversized, but an axis still lacks usable evidence.
    PendingUnknown,
    /// A known axis interval is inverted (`min > max`).
    ConstraintConflict,
    /// An input extent is non-positive or otherwise cannot be represented.
    Unrepresentable,
}

/// A sticky diagnosis explaining why an item remains floating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingReason {
    /// The item was diagnosed as having an unshrinkable height.
    TooLarge(TooLargeAxis),
    /// The item's own native constraint interval was contradictory.
    ConstraintConflict,
}

/// The pure tiling lifecycle state of one merged item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TilingState {
    /// A newly observed item with no trusted size yet.
    NewWindow,
    /// A new item explicitly waiting for usable native size evidence.
    PendingSize,
    /// The item is tiled.
    Tiled,
    /// The item floats because its native minimum height exceeds the viewport.
    FloatingTooLarge(TooLargeAxis),
    /// The item floats because its native size interval is contradictory.
    FloatingConstraintConflict,
    /// The item previously floated and is now size-eligible, but remains floating
    /// until an explicit retile request.
    FloatingFitRecovered(FloatingReason),
}

/// The result of an explicit request to retile an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetileOutcome {
    /// The current evidence is eligible and the item is now tiled.
    Retiled(TilingState),
    /// The request was refused and the prior state and floating reason were kept.
    Rejected {
        /// The unchanged current state.
        state: TilingState,
        /// The evidence that refused the request.
        observed: TilingEligibility,
    },
}

/// A resolved column-width range and its current/full-width targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnWidth {
    /// The current width after clamping to the resolved range.
    pub actual: i64,
    /// The content-aware width used by full-width commands.
    pub full_width: i64,
    /// The inclusive lower bound.
    pub lower: i64,
    /// The inclusive upper bound: a viewport-height soft cap for width, raised
    /// when content's native minimum is wider than the viewport.
    pub upper: i64,
}

/// The pure result of resolving a column width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnWidthOutcome {
    /// A representable range and target were resolved.
    Resolved(ColumnWidth),
    /// At least one item still lacks usable width evidence.
    PendingUnknown,
    /// At least one item interval is inverted (`min > max`).
    ConstraintConflict,
    /// An input is non-positive or a checked calculation cannot be represented.
    Unrepresentable,
}

/// The leading offset for a frame inside one axis of a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisAlignment {
    /// Space before the frame. Any odd remainder is left trailing.
    pub offset: i64,
}

/// The pure result of aligning a frame within one axis of an available slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisAlignmentOutcome {
    /// The frame fits and has a representable leading offset.
    Aligned(AxisAlignment),
    /// An extent is non-positive or checked arithmetic overflowed.
    Unrepresentable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisFact {
    Usable,
    TooLarge,
    Unknown,
    Conflict,
    Unrepresentable,
}

struct NativeAxisFacts {
    state: NativeAxisState,
    evidence: Vec<NativeAxisEvidence>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeAxisState {
    Usable,
    TooLarge,
    Unknown,
    Conflict,
    Unrepresentable,
}

/// Classifies one merged item against the whole usable screen viewport.
///
/// A known oversized height wins over pending width evidence. Width overflow is
/// not ineligible: the strip carries a column wider than the viewport with its
/// existing horizontal scroll. Known conflicts and unrepresentable inputs are
/// still checked first, so an inverted interval is never used to guess a frame.
/// Equality with the viewport is eligible; only a strict minimum height above
/// the viewport is too large.
#[must_use]
pub fn classify_tiling_eligibility(
    viewport: TilingViewport,
    evidence: ItemTilingEvidence,
) -> TilingEligibility {
    if viewport.width <= 0 || viewport.height <= 0 {
        return TilingEligibility::Unrepresentable;
    }

    let horizontal = classify_axis(evidence.horizontal, viewport.width, false);
    let vertical = classify_axis(evidence.vertical, viewport.height, true);

    if matches!(horizontal, AxisFact::Conflict) || matches!(vertical, AxisFact::Conflict) {
        return TilingEligibility::ConstraintConflict;
    }
    if matches!(horizontal, AxisFact::Unrepresentable)
        || matches!(vertical, AxisFact::Unrepresentable)
    {
        return TilingEligibility::Unrepresentable;
    }

    if matches!(vertical, AxisFact::TooLarge) {
        return TilingEligibility::TooLarge(TooLargeAxis::Height);
    }
    if matches!(horizontal, AxisFact::Unknown) || matches!(vertical, AxisFact::Unknown) {
        return TilingEligibility::PendingUnknown;
    }

    TilingEligibility::Eligible
}

/// Classifies an item directly from every native member observation.
///
/// Each axis converts each member once with its own padding, then preserves
/// member-local conflicts and confirmed overflow while merging only usable
/// evidence. The result priority is unrepresentable, constraint conflict,
/// confirmed height-too-large, pending unknown, then the merged usable evidence.
/// Horizontal overflow never produces too-large, while horizontal conflicts,
/// unrepresentable inputs, and unknown evidence keep their existing priority.
#[must_use]
pub fn classify_native_item_eligibility(
    viewport: TilingViewport,
    horizontal_members: &[NativeAxisMemberObservation],
    vertical_members: &[NativeAxisMemberObservation],
) -> TilingEligibility {
    if viewport.width <= 0 || viewport.height <= 0 {
        return TilingEligibility::Unrepresentable;
    }

    let horizontal = classify_native_axis(horizontal_members, viewport.width, false);
    let vertical = classify_native_axis(vertical_members, viewport.height, true);

    if matches!(horizontal.state, NativeAxisState::Unrepresentable)
        || matches!(vertical.state, NativeAxisState::Unrepresentable)
    {
        return TilingEligibility::Unrepresentable;
    }
    if matches!(horizontal.state, NativeAxisState::Conflict)
        || matches!(vertical.state, NativeAxisState::Conflict)
    {
        return TilingEligibility::ConstraintConflict;
    }

    if matches!(vertical.state, NativeAxisState::TooLarge) {
        return TilingEligibility::TooLarge(TooLargeAxis::Height);
    }
    if matches!(horizontal.state, NativeAxisState::Unknown)
        || matches!(vertical.state, NativeAxisState::Unknown)
    {
        return TilingEligibility::PendingUnknown;
    }

    let horizontal = merge_axis_evidence(&horizontal.evidence);
    let vertical = merge_axis_evidence(&vertical.evidence);
    if matches!(
        horizontal,
        MergedAxisEvidence::Known { min, max } if min > max
    ) || matches!(
        vertical,
        MergedAxisEvidence::Known { min, max } if min > max
    ) {
        return TilingEligibility::ConstraintConflict;
    }

    TilingEligibility::Eligible
}

/// Advances one item's pure tiling state after a new evidence observation.
///
/// A new item auto-tiles once it reaches [`TilingEligibility::Eligible`]. Once
/// tiled, temporary unknown evidence keeps the item tiled. A previously floating
/// item that becomes eligible moves to [`TilingState::FloatingFitRecovered`], not
/// directly back to tiled; only [`request_retile`] can do that.
#[must_use]
pub fn observe_tiling_state(current: TilingState, observed: TilingEligibility) -> TilingState {
    match current {
        TilingState::NewWindow | TilingState::PendingSize => match observed {
            TilingEligibility::Eligible => TilingState::Tiled,
            TilingEligibility::TooLarge(axis) => TilingState::FloatingTooLarge(axis),
            TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable => {
                TilingState::PendingSize
            }
            TilingEligibility::ConstraintConflict => TilingState::FloatingConstraintConflict,
        },
        TilingState::Tiled => match observed {
            TilingEligibility::TooLarge(axis) => TilingState::FloatingTooLarge(axis),
            TilingEligibility::ConstraintConflict => TilingState::FloatingConstraintConflict,
            TilingEligibility::Eligible
            | TilingEligibility::PendingUnknown
            | TilingEligibility::Unrepresentable => TilingState::Tiled,
        },
        TilingState::FloatingTooLarge(axis) => match observed {
            TilingEligibility::Eligible => {
                TilingState::FloatingFitRecovered(FloatingReason::TooLarge(axis))
            }
            TilingEligibility::TooLarge(axis) => TilingState::FloatingTooLarge(axis),
            TilingEligibility::ConstraintConflict => TilingState::FloatingConstraintConflict,
            TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable => current,
        },
        TilingState::FloatingConstraintConflict => match observed {
            TilingEligibility::Eligible => {
                TilingState::FloatingFitRecovered(FloatingReason::ConstraintConflict)
            }
            TilingEligibility::TooLarge(axis) => TilingState::FloatingTooLarge(axis),
            TilingEligibility::ConstraintConflict => TilingState::FloatingConstraintConflict,
            TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable => current,
        },
        TilingState::FloatingFitRecovered(reason) => match observed {
            TilingEligibility::Eligible => TilingState::FloatingFitRecovered(reason),
            TilingEligibility::TooLarge(axis) => TilingState::FloatingTooLarge(axis),
            TilingEligibility::ConstraintConflict => TilingState::FloatingConstraintConflict,
            TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable => current,
        },
    }
}

/// Applies an explicit retile request against current merged evidence.
///
/// The request is accepted only for [`TilingEligibility::Eligible`]. Any other
/// evidence is refused without changing the current state, including its sticky
/// floating diagnosis.
#[must_use]
pub fn request_retile(current: TilingState, observed: TilingEligibility) -> RetileOutcome {
    if observed == TilingEligibility::Eligible {
        RetileOutcome::Retiled(TilingState::Tiled)
    } else {
        RetileOutcome::Rejected {
            state: current,
            observed,
        }
    }
}

/// Resolves a column's width range and target from eligible item evidence.
///
/// Every item must already have passed [`classify_tiling_eligibility`]; this
/// function does not silently discard ineligible items. The lower bound is at
/// least [`MIN_COLUMN_WIDTH`], and the upper bound is the largest finite content
/// ceiling when every item is bounded. An item without a finite maximum raises
/// the pre-cap ceiling to the viewport. The viewport is a soft cap: if the
/// content's lower bound is wider, the upper bound is raised to that lower
/// bound rather than reporting a conflict. Width above the viewport is legal and
/// carried by the strip's horizontal scroll.
///
/// `current_width` is an input only. The returned target is its clamp into the
/// current range, so a value previously clamped lower is not restored when the
/// range later widens. `full_width` is the final upper bound, which can be a
/// content ceiling below the viewport or the content lower bound above it.
#[must_use]
pub fn resolve_column_width(
    current_width: i64,
    viewport_width: i64,
    items: &[MergedAxisEvidence],
) -> ColumnWidthOutcome {
    if current_width <= 0 || viewport_width <= 0 || items.is_empty() {
        return ColumnWidthOutcome::Unrepresentable;
    }
    if items.iter().any(|item| {
        matches!(
            item,
            MergedAxisEvidence::Known { min, max } if min > max
        )
    }) {
        return ColumnWidthOutcome::ConstraintConflict;
    }
    if items.iter().any(|item| match *item {
        MergedAxisEvidence::Known { min, max } => min <= 0 || max <= 0,
        MergedAxisEvidence::KnownMinUnboundedMax { min } => min <= 0,
        MergedAxisEvidence::Unknown | MergedAxisEvidence::KnownUnbounded => false,
    }) {
        return ColumnWidthOutcome::Unrepresentable;
    }
    if items
        .iter()
        .any(|item| matches!(item, MergedAxisEvidence::Unknown))
    {
        return ColumnWidthOutcome::PendingUnknown;
    }

    let mut lower = MIN_COLUMN_WIDTH;
    let mut content_upper = None;
    let mut saw_unbounded = false;
    for item in items {
        match *item {
            MergedAxisEvidence::Unknown => return ColumnWidthOutcome::PendingUnknown,
            MergedAxisEvidence::KnownUnbounded => saw_unbounded = true,
            MergedAxisEvidence::KnownMinUnboundedMax { min } => {
                lower = lower.max(min);
                saw_unbounded = true;
            }
            MergedAxisEvidence::Known { min, max } => {
                lower = lower.max(min);
                content_upper = Some(content_upper.map_or(max, |upper: i64| upper.max(max)));
            }
        }
    }

    let content_or_cap = if saw_unbounded {
        viewport_width
    } else {
        content_upper.unwrap_or(viewport_width)
    };
    let upper = lower.max(content_or_cap.min(viewport_width));

    ColumnWidthOutcome::Resolved(ColumnWidth {
        actual: current_width.clamp(lower, upper),
        full_width: upper,
        lower,
        upper,
    })
}

/// Aligns a frame extent within one available axis.
///
/// A smaller frame is centered. Equality and an oversized frame use offset zero,
/// the leading edge. For an odd remainder, integer division puts the extra point
/// on the trailing side, so the result is deterministic and does not jitter.
#[must_use]
pub fn align_axis(frame_extent: i64, available_extent: i64) -> AxisAlignmentOutcome {
    if frame_extent <= 0 || available_extent <= 0 {
        return AxisAlignmentOutcome::Unrepresentable;
    }
    if frame_extent >= available_extent {
        return AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 0 });
    }

    let Some(remainder) = available_extent.checked_sub(frame_extent) else {
        return AxisAlignmentOutcome::Unrepresentable;
    };
    AxisAlignmentOutcome::Aligned(AxisAlignment {
        offset: remainder / 2,
    })
}

/// The minimum representable width of a column.
pub const MIN_COLUMN_WIDTH: i64 = 1;

fn classify_axis(
    evidence: MergedAxisEvidence,
    viewport_extent: i64,
    viewport_can_reject: bool,
) -> AxisFact {
    match evidence {
        MergedAxisEvidence::Unknown => AxisFact::Unknown,
        MergedAxisEvidence::KnownUnbounded => AxisFact::Usable,
        MergedAxisEvidence::KnownMinUnboundedMax { min } => {
            if min <= 0 {
                AxisFact::Unrepresentable
            } else if viewport_can_reject && min > viewport_extent {
                AxisFact::TooLarge
            } else {
                AxisFact::Usable
            }
        }
        MergedAxisEvidence::Known { min, max } => {
            if min > max {
                AxisFact::Conflict
            } else if min <= 0 || max <= 0 {
                AxisFact::Unrepresentable
            } else if viewport_can_reject && min > viewport_extent {
                AxisFact::TooLarge
            } else {
                AxisFact::Usable
            }
        }
    }
}

fn classify_native_axis(
    members: &[NativeAxisMemberObservation],
    viewport_extent: i64,
    viewport_can_reject: bool,
) -> NativeAxisFacts {
    let mut facts = NativeAxisFacts {
        state: NativeAxisState::Usable,
        evidence: Vec::new(),
    };
    if members.is_empty() {
        facts.state = NativeAxisState::Unknown;
        return facts;
    }

    for member in members {
        match convert_native_axis_observation(member.observation, member.padding) {
            NativeAxisConversion::Unrepresentable => {
                facts.state = NativeAxisState::Unrepresentable;
            }
            NativeAxisConversion::Evidence(NativeAxisEvidence::Unknown) => {
                if matches!(facts.state, NativeAxisState::Usable) {
                    facts.state = NativeAxisState::Unknown;
                }
            }
            NativeAxisConversion::Evidence(NativeAxisEvidence::KnownUnbounded) => {
                if matches!(facts.state, NativeAxisState::Usable) {
                    facts.evidence.push(NativeAxisEvidence::KnownUnbounded);
                }
            }
            NativeAxisConversion::Evidence(NativeAxisEvidence::KnownMinUnboundedMax { min }) => {
                if viewport_can_reject && min > viewport_extent {
                    if matches!(
                        facts.state,
                        NativeAxisState::Usable | NativeAxisState::Unknown
                    ) {
                        facts.state = NativeAxisState::TooLarge;
                    }
                } else if matches!(facts.state, NativeAxisState::Usable) {
                    facts
                        .evidence
                        .push(NativeAxisEvidence::KnownMinUnboundedMax { min });
                }
            }
            NativeAxisConversion::Evidence(NativeAxisEvidence::Known { min, max }) => {
                if min > max {
                    if !matches!(facts.state, NativeAxisState::Unrepresentable) {
                        facts.state = NativeAxisState::Conflict;
                    }
                } else if viewport_can_reject && min > viewport_extent {
                    if matches!(
                        facts.state,
                        NativeAxisState::Usable | NativeAxisState::Unknown
                    ) {
                        facts.state = NativeAxisState::TooLarge;
                    }
                } else if matches!(facts.state, NativeAxisState::Usable) {
                    facts.evidence.push(NativeAxisEvidence::Known { min, max });
                }
            }
        }
    }

    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(min: i64, max: i64) -> MergedAxisEvidence {
        MergedAxisEvidence::Known { min, max }
    }

    fn native_known(min: i64, max: i64) -> NativeAxisObservation {
        NativeAxisObservation::Known { min, max }
    }

    fn native_member(
        observation: NativeAxisObservation,
        padding: i64,
    ) -> NativeAxisMemberObservation {
        NativeAxisMemberObservation {
            observation,
            padding,
        }
    }

    fn evidence(
        horizontal: MergedAxisEvidence,
        vertical: MergedAxisEvidence,
    ) -> ItemTilingEvidence {
        ItemTilingEvidence {
            horizontal,
            vertical,
        }
    }

    fn too_large_height() -> TilingEligibility {
        TilingEligibility::TooLarge(TooLargeAxis::Height)
    }

    fn viewport_700_by_500() -> TilingViewport {
        TilingViewport {
            width: 700,
            height: 500,
        }
    }

    fn expect_resolved(outcome: ColumnWidthOutcome) -> ColumnWidth {
        match outcome {
            ColumnWidthOutcome::Resolved(width) => Some(width),
            ColumnWidthOutcome::PendingUnknown
            | ColumnWidthOutcome::ConstraintConflict
            | ColumnWidthOutcome::Unrepresentable => None,
        }
        .expect("expected a resolved column width")
    }

    #[test]
    fn item_wider_than_viewport_is_eligible() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(800, 900), known(300, 400))
            ),
            TilingEligibility::Eligible,
            "horizontal overflow is carried by the strip, not used to float"
        );
    }

    #[test]
    fn item_taller_than_viewport_is_too_large_by_height() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(650, 700), known(600, 700))
            ),
            too_large_height(),
            "a 600-point minimum must not fit a 500-point viewport"
        );
    }

    #[test]
    fn item_too_large_on_both_axes_reports_only_height() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(800, 900), known(600, 700))
            ),
            too_large_height(),
            "width overflow stays eligible; only height can float"
        );
    }

    #[test]
    fn horizontal_unknown_with_vertical_overflow_is_still_too_large_height() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(MergedAxisEvidence::Unknown, known(600, 700))
            ),
            too_large_height(),
            "confirmed height overflow outranks pending width evidence"
        );
    }

    #[test]
    fn horizontal_unknown_without_vertical_overflow_remains_pending() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(MergedAxisEvidence::Unknown, known(400, 500))
            ),
            TilingEligibility::PendingUnknown,
            "width overflow is legal, but unknown width evidence is not evidence"
        );
    }

    #[test]
    fn horizontal_conflict_and_unrepresentable_still_take_priority() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(900, 800), known(200, 300))
            ),
            TilingEligibility::ConstraintConflict
        );
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(0, 100), known(200, 300))
            ),
            TilingEligibility::Unrepresentable
        );
    }

    #[test]
    fn known_height_overflow_wins_over_unknown_width() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(MergedAxisEvidence::Unknown, known(600, 700)),
            ),
            too_large_height(),
            "known vertical overflow is enough to reject without waiting for width"
        );
    }

    #[test]
    fn unknown_height_without_known_overflow_is_pending() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(400, 600), MergedAxisEvidence::Unknown),
            ),
            TilingEligibility::PendingUnknown,
            "unknown evidence must not be guessed as unbounded"
        );
    }

    #[test]
    fn inverted_interval_is_a_constraint_conflict() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(500, 400), known(200, 300))
            ),
            TilingEligibility::ConstraintConflict,
            "an inverted interval cannot produce a frame"
        );
    }

    #[test]
    fn equality_with_viewport_is_eligible() {
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(known(700, 700), known(500, 500))
            ),
            TilingEligibility::Eligible,
            "equality with the viewport is eligible on both axes"
        );
        assert_eq!(
            classify_tiling_eligibility(
                viewport_700_by_500(),
                evidence(
                    MergedAxisEvidence::KnownUnbounded,
                    MergedAxisEvidence::KnownUnbounded
                ),
            ),
            TilingEligibility::Eligible,
            "known unbounded evidence is explicitly usable"
        );
    }

    #[test]
    fn native_vertical_overflow_wins_over_unknown_horizontal_members() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(NativeAxisObservation::Unknown, 0)],
                &[native_member(native_known(600, 700), 0)],
            ),
            too_large_height(),
            "a confirmed vertical overflow must not wait for horizontal evidence"
        );
    }

    #[test]
    fn native_horizontal_overflow_with_unknown_sibling_is_pending() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(681, 800), 10),
                    native_member(NativeAxisObservation::Unknown, 0),
                ],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::PendingUnknown,
            "a width overflow does not supply the missing sibling evidence"
        );
    }

    #[test]
    fn native_horizontal_overflow_with_usable_member_is_eligible() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(680, 800), 10),
                    native_member(native_known(680, 900), 0),
                ],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::Eligible,
            "a usable member does not turn horizontal overflow into a constraint conflict"
        );
    }

    #[test]
    fn native_separately_padded_widths_can_still_intersect() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(680, 800), 10),
                    native_member(native_known(680, 800), 11),
                ],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::Eligible,
            "horizontal padded minima do not reject an otherwise eligible item"
        );
    }

    #[test]
    fn native_second_member_width_overflow_does_not_reject() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(680, 700), 10),
                    native_member(native_known(681, 800), 10),
                ],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::Eligible,
            "a sibling's horizontal overflow is carried by the strip"
        );
    }

    #[test]
    fn native_constraint_conflict_precedes_confirmed_overflow() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(800, 900), 0),
                    native_member(native_known(600, 500), 0),
                ],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::ConstraintConflict,
            "an inverted interval has priority over another member's overflow"
        );
    }

    #[test]
    fn native_member_padding_is_added_exactly_once_and_only_to_the_axis() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(native_known(680, 680), 10)],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::Eligible,
            "padding once makes the width exactly equal to the viewport"
        );
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(native_known(681, 681), 10)],
                &[native_member(native_known(100, 200), 0)],
            ),
            TilingEligibility::Eligible,
            "padding is not doubled and the horizontal padding does not enlarge height"
        );
    }

    #[test]
    fn native_both_oversized_axes_report_only_height() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(native_known(701, 800), 0)],
                &[native_member(native_known(501, 600), 0)],
            ),
            too_large_height(),
            "both oversized minima produce only the height rejection"
        );
    }

    #[test]
    fn native_unknown_without_confirmed_overflow_is_pending() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(native_known(100, 200), 0)],
                &[native_member(NativeAxisObservation::Unknown, 0)],
            ),
            TilingEligibility::PendingUnknown,
            "unknown evidence is pending when no member confirms overflow"
        );
    }

    #[test]
    fn native_unbounded_evidence_is_usable_but_does_not_mask_unknown() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(NativeAxisObservation::KnownUnbounded, 0),
                    native_member(NativeAxisObservation::Unknown, 0),
                ],
                &[native_member(NativeAxisObservation::KnownUnbounded, 0)],
            ),
            TilingEligibility::PendingUnknown,
            "explicit unbounded evidence does not make an unknown sibling usable"
        );
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(
                    NativeAxisObservation::KnownUnbounded,
                    i64::MAX / 2,
                )],
                &[native_member(NativeAxisObservation::KnownUnbounded, 10)],
            ),
            TilingEligibility::Eligible,
            "unbounded members require no numeric padding calculation"
        );
    }

    #[test]
    fn native_member_paddings_merge_existing_intersection_evidence() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(100, 300), 5),
                    native_member(native_known(200, 400), 10),
                ],
                &[
                    native_member(native_known(100, 300), 0),
                    native_member(native_known(200, 400), 0),
                ],
            ),
            TilingEligibility::Eligible,
            "different member paddings convert first, then preserve the existing intersection merge"
        );
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(100, 300), 5),
                    native_member(native_known(400, 500), 10),
                ],
                &[native_member(native_known(100, 300), 0)],
            ),
            TilingEligibility::ConstraintConflict,
            "separately padded usable members can still merge to an empty intersection"
        );
    }

    #[test]
    fn native_different_members_and_axes_use_independent_paddings() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(100, 600), 10),
                    native_member(native_known(200, 500), 5),
                ],
                &[
                    native_member(native_known(100, 400), 10),
                    native_member(native_known(200, 300), 5),
                ],
            ),
            TilingEligibility::Eligible,
            "each member uses its own horizontal and vertical padding before merging"
        );
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[
                    native_member(native_known(680, 680), 10),
                    native_member(native_known(680, 680), 10),
                ],
                &[
                    native_member(native_known(480, 480), 10),
                    native_member(native_known(480, 480), 11),
                ],
            ),
            too_large_height(),
            "one member's vertical padding can independently confirm vertical overflow"
        );
    }

    #[test]
    fn native_horizontal_padding_does_not_enlarge_vertical_extent() {
        assert_eq!(
            classify_native_item_eligibility(
                viewport_700_by_500(),
                &[native_member(native_known(681, 681), 10)],
                &[native_member(native_known(490, 490), 0)],
            ),
            TilingEligibility::Eligible,
            "horizontal padding causes width overflow without changing height"
        );
    }

    #[test]
    fn native_empty_member_lists_are_pending_unknown() {
        assert_eq!(
            classify_native_item_eligibility(viewport_700_by_500(), &[], &[]),
            TilingEligibility::PendingUnknown,
            "an empty member list has no usable evidence and is not unbounded"
        );
    }

    #[test]
    fn native_unrepresentable_inputs_precede_constraint_conflict() {
        for (horizontal, vertical) in [
            (
                vec![native_member(native_known(600, 500), -1)],
                vec![native_member(native_known(100, 200), 0)],
            ),
            (
                vec![native_member(native_known(600, 500), 0)],
                vec![native_member(native_known(i64::MAX, i64::MAX), 1)],
            ),
        ] {
            assert_eq!(
                classify_native_item_eligibility(viewport_700_by_500(), &horizontal, &vertical,),
                TilingEligibility::Unrepresentable,
                "unrepresentable conversion must outrank an inverted interval"
            );
        }
    }

    #[test]
    fn new_window_waits_for_size_then_auto_tiles_when_eligible() {
        let pending =
            observe_tiling_state(TilingState::NewWindow, TilingEligibility::PendingUnknown);
        assert_eq!(
            pending,
            TilingState::PendingSize,
            "a new window without trusted size must wait"
        );
        assert_eq!(
            observe_tiling_state(pending, TilingEligibility::Eligible),
            TilingState::Tiled,
            "a pending new window that becomes eligible auto-tiles"
        );
    }

    #[test]
    fn too_large_floating_window_recovers_but_does_not_auto_retile() {
        let floating = observe_tiling_state(TilingState::PendingSize, too_large_height());
        assert_eq!(
            floating,
            TilingState::FloatingTooLarge(TooLargeAxis::Height),
            "the initial oversized diagnosis floats the window"
        );
        let recovered = observe_tiling_state(floating, TilingEligibility::Eligible);
        assert_eq!(
            recovered,
            TilingState::FloatingFitRecovered(FloatingReason::TooLarge(TooLargeAxis::Height)),
            "recovery records fit but keeps the item floating"
        );
    }

    #[test]
    fn tiled_window_stays_tiled_through_temporary_unknown() {
        assert_eq!(
            observe_tiling_state(TilingState::Tiled, TilingEligibility::PendingUnknown),
            TilingState::Tiled,
            "missing evidence must not eject a tiled window"
        );
    }

    #[test]
    fn tiled_window_moves_to_the_corresponding_floating_state() {
        assert_eq!(
            observe_tiling_state(TilingState::Tiled, too_large_height()),
            TilingState::FloatingTooLarge(TooLargeAxis::Height),
            "a confirmed oversized tiled window floats"
        );
        assert_eq!(
            observe_tiling_state(TilingState::Tiled, TilingEligibility::ConstraintConflict),
            TilingState::FloatingConstraintConflict,
            "a tiled window with a contradictory interval floats"
        );
    }

    #[test]
    fn explicit_retile_requires_current_eligibility() {
        let recovered =
            TilingState::FloatingFitRecovered(FloatingReason::TooLarge(TooLargeAxis::Height));
        assert_eq!(
            request_retile(recovered, TilingEligibility::Eligible),
            RetileOutcome::Retiled(TilingState::Tiled),
            "an eligible floating item can be explicitly retiled"
        );

        for observed in [
            TilingEligibility::PendingUnknown,
            TilingEligibility::ConstraintConflict,
        ] {
            assert_eq!(
                request_retile(recovered, observed),
                RetileOutcome::Rejected {
                    state: recovered,
                    observed,
                },
                "ineligible evidence must preserve the floating state: {observed:?}"
            );
        }
    }

    #[test]
    fn bounded_column_uses_largest_content_max_and_centers_a_smaller_frame() {
        let width = expect_resolved(resolve_column_width(
            600,
            1_000,
            &[known(300, 600), known(400, 900)],
        ));
        assert_eq!(
            width,
            ColumnWidth {
                actual: 600,
                full_width: 900,
                lower: 400,
                upper: 900,
            },
            "the largest finite content ceiling controls the full width"
        );
        assert_eq!(
            align_axis(600, 900),
            AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 150 }),
            "a smaller frame centers within the wider viewport"
        );
    }

    #[test]
    fn any_unbounded_item_raises_upper_to_viewport() {
        assert_eq!(
            resolve_column_width(
                700,
                900,
                &[known(300, 600), MergedAxisEvidence::KnownUnbounded],
            ),
            ColumnWidthOutcome::Resolved(ColumnWidth {
                actual: 700,
                full_width: 900,
                lower: 300,
                upper: 900,
            }),
            "explicit unbounded evidence permits the whole viewport"
        );
    }

    #[test]
    fn finite_content_ceiling_is_capped_to_viewport() {
        assert_eq!(
            resolve_column_width(1_000, 900, &[known(300, 1_200)]),
            ColumnWidthOutcome::Resolved(ColumnWidth {
                actual: 900,
                full_width: 900,
                lower: 300,
                upper: 900,
            }),
            "a content maximum above the viewport is capped"
        );
    }

    #[test]
    fn actual_width_is_derived_from_current_without_restoring_old_targets() {
        let narrower = expect_resolved(resolve_column_width(900, 1_000, &[known(300, 600)]));
        assert_eq!(
            narrower.actual, 600,
            "the old 900-point target must be clamped to the new ceiling"
        );

        let widened = expect_resolved(resolve_column_width(
            narrower.actual,
            1_000,
            &[known(300, 900)],
        ));
        assert_eq!(
            widened.actual, 600,
            "a later constraint relaxation must not recover the old 900-point target"
        );
    }

    #[test]
    fn actual_width_is_raised_to_the_column_lower_bound() {
        assert_eq!(
            resolve_column_width(400, 1_000, &[known(700, 900)]),
            ColumnWidthOutcome::Resolved(ColumnWidth {
                actual: 700,
                full_width: 900,
                lower: 700,
                upper: 900,
            }),
            "the largest item minimum is the column lower bound"
        );
    }

    #[test]
    fn soft_cap_examples_cover_floor_cap_and_content_ceiling() {
        for (viewport, item, expected) in [
            (
                900,
                known(1_000, 1_100),
                ColumnWidth {
                    actual: 1_000,
                    full_width: 1_000,
                    lower: 1_000,
                    upper: 1_000,
                },
            ),
            (
                900,
                known(300, 1_200),
                ColumnWidth {
                    actual: 500,
                    full_width: 900,
                    lower: 300,
                    upper: 900,
                },
            ),
            (
                900,
                known(300, 600),
                ColumnWidth {
                    actual: 500,
                    full_width: 600,
                    lower: 300,
                    upper: 600,
                },
            ),
        ] {
            assert_eq!(
                resolve_column_width(500, viewport, &[item]),
                ColumnWidthOutcome::Resolved(expected),
                "viewport={viewport}, item={item:?}"
            );
        }
    }

    #[test]
    fn column_width_reports_unknown_conflict_and_invalid_inputs() {
        assert_eq!(
            resolve_column_width(500, 900, &[known(300, 600), MergedAxisEvidence::Unknown]),
            ColumnWidthOutcome::PendingUnknown,
            "unknown item evidence must not be silently dropped"
        );
        assert_eq!(
            resolve_column_width(500, 900, &[known(700, 600)]),
            ColumnWidthOutcome::ConstraintConflict,
            "an inverted item interval is a conflict"
        );
        assert_eq!(
            resolve_column_width(500, 900, &[known(1_000, 1_100)]),
            ColumnWidthOutcome::Resolved(ColumnWidth {
                actual: 1_000,
                full_width: 1_000,
                lower: 1_000,
                upper: 1_000,
            }),
            "the viewport is a soft cap raised by the content's lower bound"
        );
        for (current, viewport) in [(0, 900), (-1, 900), (500, 0), (500, -1)] {
            assert_eq!(
                resolve_column_width(current, viewport, &[known(300, 600)]),
                ColumnWidthOutcome::Unrepresentable,
                "non-positive extents are unrepresentable: current={current}, viewport={viewport}"
            );
        }
        assert_eq!(
            resolve_column_width(i64::MIN, i64::MIN, &[known(300, 600)]),
            ColumnWidthOutcome::Unrepresentable,
            "extreme negative values must not use saturating arithmetic"
        );
    }

    #[test]
    fn full_width_is_content_aware_and_viewport_capped() {
        for (items, expected) in [
            (vec![known(100, 600)], 600),
            (vec![MergedAxisEvidence::KnownUnbounded], 900),
            (
                vec![MergedAxisEvidence::KnownMinUnboundedMax { min: 100 }],
                900,
            ),
            (vec![known(100, 1_200)], 900),
        ] {
            let width = expect_resolved(resolve_column_width(500, 900, &items));
            assert_eq!(
                width.full_width, expected,
                "full-width target mismatch for {items:?}"
            );
        }
    }

    #[test]
    fn native_finite_min_unbounded_max_keeps_its_floor() {
        let horizontal = [native_member(
            NativeAxisObservation::KnownMinUnboundedMax { min: 691 },
            5,
        )];
        let vertical = [native_member(native_known(100, 200), 0)];
        assert_eq!(
            classify_native_item_eligibility(viewport_700_by_500(), &horizontal, &vertical),
            TilingEligibility::Eligible,
            "a retained width floor above the viewport remains eligible"
        );

        let width = expect_resolved(resolve_column_width(
            500,
            900,
            &[MergedAxisEvidence::KnownMinUnboundedMax { min: 700 }],
        ));
        assert_eq!(width.actual, 700);
        assert_eq!(width.full_width, 900);
    }

    #[test]
    fn axis_alignment_is_centered_deterministic_and_leading_when_oversized() {
        assert_eq!(
            align_axis(700, 600),
            AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 0 }),
            "an oversized frame sticks to the leading edge"
        );
        assert_eq!(
            align_axis(600, 600),
            AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 0 }),
            "an exact frame has no offset"
        );
        assert_eq!(
            align_axis(600, 700),
            AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 50 }),
            "a 100-point remainder splits evenly"
        );
        assert_eq!(
            align_axis(600, 701),
            AxisAlignmentOutcome::Aligned(AxisAlignment { offset: 50 }),
            "an odd remainder leaves the extra point on the trailing side"
        );
        for (frame, available) in [(0, 100), (-1, 100), (100, 0), (100, -1)] {
            assert_eq!(
                align_axis(frame, available),
                AxisAlignmentOutcome::Unrepresentable,
                "non-positive alignment inputs are unrepresentable: frame={frame}, available={available}"
            );
        }
    }

    #[test]
    fn production_contains_no_saturating_float_or_panicking_operations() {
        let source = include_str!("tiling_core.rs");
        let production = source
            .find("#[cfg(test)]")
            .map_or(source, |tests_start| &source[..tests_start]);
        for forbidden in [
            concat!("saturating", "_"),
            "f32",
            "f64",
            concat!("un", "wrap("),
            concat!("pan", "ic!"),
            concat!("un", "reachable!"),
        ] {
            assert!(
                !production.contains(forbidden),
                "production tiling core contains forbidden operation: {forbidden}"
            );
        }
    }
}
