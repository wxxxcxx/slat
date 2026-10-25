//! Pure axis fitting for native window constraints.
//!
//! This module turns one axis of trusted native size evidence into an
//! [`AxisFit`] classification and an effective slot extent. It deliberately has
//! no `ECS`, `Bevy`, `AppKit`, or `WindowServer` dependency: width and height use the
//! same projection, and callers provide the padding for the axis they project.
//!
//! Native evidence is not layout intent. In particular, [`NativeAxisObservation::Unknown`]
//! and [`NativeAxisObservation::Unusable`] remain unknown after merging; they
//! never become an unbounded native constraint.

#![allow(
    dead_code,
    reason = "the pure AxisFit slice is tested before presentation and runtime integration"
)]

/// The smallest extent representable in slot coordinates.
pub const MIN_SLOT_EXTENT: i64 = 1;

/// One axis of a native window-size observation.
///
/// `Unknown` covers an absent observation, `Unusable` covers one that was
/// present but malformed or could not be trusted, and `KnownUnbounded` is a
/// positive native statement that the axis has no bound. The last distinction
/// matters: missing evidence must not be treated as an unbounded window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeAxisObservation {
    /// No current native observation is available.
    Unknown,
    /// A current observation exists but cannot be used.
    Unusable,
    /// Native explicitly reports no bound on this axis.
    KnownUnbounded,
    /// Native declares a finite lower bound but no upper bound.
    KnownMinUnboundedMax { min: i64 },
    /// A usable native outer-frame range, before padding is converted to slots.
    Known { min: i64, max: i64 },
}

impl NativeAxisObservation {
    /// Converts finite native points into a bounded observation.
    ///
    /// Midpoints round away from zero with [`f64::round`]. Non-finite values and
    /// values outside the representable `i64` range are unusable observations,
    /// not unbounded ones.
    #[must_use]
    pub fn bounded_from_points(min: f64, max: f64) -> Self {
        match (round_points_to_i64(min), round_points_to_i64(max)) {
            (Some(min), Some(max)) => Self::Known { min, max },
            _ => Self::Unusable,
        }
    }
}

/// Evidence supplied by one native member on one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeAxisEvidence {
    /// The member has no usable answer for this axis.
    Unknown,
    /// The member explicitly has no native bound on this axis.
    KnownUnbounded,
    /// The member has a finite padded lower bound and no upper bound.
    KnownMinUnboundedMax { min: i64 },
    /// The member's usable native bound in padded slot coordinates.
    Known { min: i64, max: i64 },
}

/// The per-axis evidence of all native members of a stack item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergedAxisEvidence {
    /// At least one member is unknown or unusable.
    Unknown,
    /// Every member explicitly declares this axis unbounded.
    KnownUnbounded,
    /// The merged lower bound is finite while the upper bound is unbounded.
    KnownMinUnboundedMax { min: i64 },
    /// The intersection of all bounded member constraints and the slot floor.
    Known { min: i64, max: i64 },
}

/// The result of converting an observation from native to slot coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeAxisConversion {
    /// The observation was converted once. `Unknown` and `Unusable` map to
    /// [`NativeAxisEvidence::Unknown`].
    Evidence(NativeAxisEvidence),
    /// Padding arithmetic or a final slot conversion overflowed.
    Unrepresentable,
}

/// The result of converting and merging all members on one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergedAxisEvidenceOutcome {
    /// All usable member evidence was merged.
    Evidence(MergedAxisEvidence),
    /// A checked conversion failed, so no trustworthy merged range exists.
    Unrepresentable,
}

/// The four satisfiable/conflicting classifications of known evidence.
///
/// `UnknownEvidence` and `Unrepresentable` are projection outcomes, not fit
/// classifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisFit {
    /// The available extent lies inside the known feasible interval.
    Fill,
    /// The native maximum is below the available extent.
    Slack,
    /// The native minimum is above the available extent.
    Oversized,
    /// The known native interval itself is inverted (`min > max`).
    Conflict,
}

/// A concrete classification with both the authored request and effective size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisClassification {
    /// The available extent in integer slot points.
    pub available: i64,
    /// The requested authored extent. This is retained, never overwritten.
    pub requested: i64,
    /// The effective result in integer slot points.
    ///
    /// This is `None` for [`AxisFit::Conflict`], where no frame should be
    /// derived. For [`AxisFit::Oversized`], it may exceed `available`.
    pub effective: Option<i64>,
    /// The fit derived from the merged evidence.
    pub fit: AxisFit,
    /// The merged evidence used for the classification.
    pub evidence: MergedAxisEvidence,
}

/// The pure result of projecting one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisProjectionOutcome {
    /// The evidence produced a usable classification.
    Classified(AxisClassification),
    /// The member evidence was missing, malformed, or otherwise unusable.
    UnknownEvidence,
    /// An input, padded conversion, or final frame representation is invalid.
    Unrepresentable,
}

/// The result of converting an effective `i64` slot extent to a frame integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameAxisOutcome {
    /// The effective extent fits the final frame type.
    Representable(i32),
    /// The effective extent cannot be represented by the final frame type.
    Unrepresentable,
}

/// Rounds finite point values to `i64`, with midpoints away from zero.
///
/// Returns `None` for non-finite values and values outside the inclusive
/// `i64` range. The explicit bounds avoid relying on a saturating float cast.
#[must_use]
pub fn round_points_to_i64(points: f64) -> Option<i64> {
    const I64_LOWER: f64 = -9_223_372_036_854_775_808.0;
    const I64_UPPER_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;

    let rounded = points.round();
    if !rounded.is_finite() || !(I64_LOWER..I64_UPPER_EXCLUSIVE).contains(&rounded) {
        return None;
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the explicit range check above guarantees the rounded value fits i64"
    )]
    let rounded = rounded as i64;
    Some(rounded)
}

/// Adds the axis's padding to one native extent exactly once.
///
/// `padding` is the padding for this axis only (`horizontal` for width,
/// `vertical` for height). The helper computes `native + 2 * padding`, clamps
/// the padded slot extent to at least [`MIN_SLOT_EXTENT`], and uses checked
/// arithmetic throughout.
#[must_use]
pub fn convert_native_axis_observation(
    observation: NativeAxisObservation,
    padding: i64,
) -> NativeAxisConversion {
    let Some(evidence) = convert_observation_with_padding(observation, padding) else {
        return NativeAxisConversion::Unrepresentable;
    };
    NativeAxisConversion::Evidence(evidence)
}

/// Converts each member's observation and merges the item's constraints.
///
/// Padding is applied once to every finite native extent. If any member is
/// unknown or unusable, the item is unknown even when another member is
/// explicitly unbounded. An empty member list has no trustworthy evidence and
/// is therefore unknown. Checked padding overflow is unrepresentable.
#[must_use]
pub fn merge_native_axis_observations(
    observations: &[NativeAxisObservation],
    padding: i64,
) -> MergedAxisEvidenceOutcome {
    if padding < 0 {
        return MergedAxisEvidenceOutcome::Unrepresentable;
    }
    let Some(padding_points) = padding.checked_mul(2) else {
        return MergedAxisEvidenceOutcome::Unrepresentable;
    };

    if observations.is_empty()
        || observations.iter().any(|observation| {
            matches!(
                observation,
                NativeAxisObservation::Unknown | NativeAxisObservation::Unusable
            ) || matches!(
            observation,
                NativeAxisObservation::KnownMinUnboundedMax { min } if *min < 0
            ) || matches!(
                observation,
                NativeAxisObservation::Known { min, max } if *min < 0 || *max < 0
            )
        })
    {
        return MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown);
    }

    let mut saw_finite_evidence = false;
    let mut saw_finite_maximum = false;
    let mut floor = MIN_SLOT_EXTENT;
    let mut ceiling = i64::MAX;

    for observation in observations {
        match *observation {
            NativeAxisObservation::Unknown | NativeAxisObservation::Unusable => {
                return MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown);
            }
            NativeAxisObservation::KnownUnbounded => {}
            NativeAxisObservation::KnownMinUnboundedMax { min } => {
                let Some(padded_min) = min
                    .checked_add(padding_points)
                    .map(|extent| extent.max(MIN_SLOT_EXTENT))
                else {
                    return MergedAxisEvidenceOutcome::Unrepresentable;
                };
                saw_finite_evidence = true;
                floor = floor.max(padded_min);
            }
            NativeAxisObservation::Known { min, max } => {
                let Some(padded_min) = min
                    .checked_add(padding_points)
                    .map(|extent| extent.max(MIN_SLOT_EXTENT))
                else {
                    return MergedAxisEvidenceOutcome::Unrepresentable;
                };
                let Some(padded_max) = max
                    .checked_add(padding_points)
                    .map(|extent| extent.max(MIN_SLOT_EXTENT))
                else {
                    return MergedAxisEvidenceOutcome::Unrepresentable;
                };
                saw_finite_evidence = true;
                saw_finite_maximum = true;
                floor = floor.max(padded_min);
                ceiling = ceiling.min(padded_max);
            }
        }
    }

    let evidence = if saw_finite_maximum {
        MergedAxisEvidence::Known {
            min: floor,
            max: ceiling,
        }
    } else if saw_finite_evidence {
        MergedAxisEvidence::KnownMinUnboundedMax { min: floor }
    } else {
        MergedAxisEvidence::KnownUnbounded
    };
    MergedAxisEvidenceOutcome::Evidence(evidence)
}

/// Merges already-converted member evidence on one axis.
///
/// Unknown dominates explicit unbounded evidence. Known-unbounded members add
/// no numeric bound, but the bounded members still contribute their floor and
/// ceiling independently on each axis. The bounded floor is clamped to the slot
/// floor; an inverted result remains known so projection can report
/// [`AxisFit::Conflict`].
#[must_use]
pub fn merge_axis_evidence(evidence: &[NativeAxisEvidence]) -> MergedAxisEvidence {
    if evidence.is_empty()
        || evidence
            .iter()
            .any(|member| matches!(member, NativeAxisEvidence::Unknown))
    {
        return MergedAxisEvidence::Unknown;
    }

    let mut saw_finite_evidence = false;
    let mut saw_finite_maximum = false;
    let mut floor = MIN_SLOT_EXTENT;
    let mut ceiling = i64::MAX;

    for member in evidence {
        match *member {
            NativeAxisEvidence::Unknown | NativeAxisEvidence::KnownUnbounded => {}
            NativeAxisEvidence::KnownMinUnboundedMax { min } => {
                saw_finite_evidence = true;
                floor = floor.max(min.max(MIN_SLOT_EXTENT));
            }
            NativeAxisEvidence::Known { min, max } => {
                saw_finite_evidence = true;
                saw_finite_maximum = true;
                floor = floor.max(min.max(MIN_SLOT_EXTENT));
                ceiling = ceiling.min(max);
            }
        }
    }

    if saw_finite_maximum {
        MergedAxisEvidence::Known {
            min: floor,
            max: ceiling,
        }
    } else if saw_finite_evidence {
        MergedAxisEvidence::KnownMinUnboundedMax { min: floor }
    } else {
        MergedAxisEvidence::KnownUnbounded
    }
}

/// Projects one axis from available, requested, and merged native evidence.
///
/// Non-positive `available` or `requested` values are unrepresentable. Unknown
/// evidence stays unknown. Known evidence is classified in the fixed order
/// conflict, oversized, slack, fill. The requested intent is copied into the
/// result so callers retain it alongside the effective extent.
#[must_use]
pub fn project_axis(
    available: i64,
    requested: i64,
    evidence: MergedAxisEvidence,
) -> AxisProjectionOutcome {
    if available <= 0 || requested <= 0 {
        return AxisProjectionOutcome::Unrepresentable;
    }

    let (fit, effective) = match evidence {
        MergedAxisEvidence::Unknown => return AxisProjectionOutcome::UnknownEvidence,
        MergedAxisEvidence::KnownUnbounded => (
            AxisFit::Fill,
            Some(requested.clamp(MIN_SLOT_EXTENT, available)),
        ),
        MergedAxisEvidence::KnownMinUnboundedMax { min } => {
            if min > available {
                (AxisFit::Oversized, Some(requested.max(min)))
            } else {
                (AxisFit::Fill, Some(requested.clamp(min, i64::MAX)))
            }
        }
        MergedAxisEvidence::Known { min, max } => {
            if min > max {
                (AxisFit::Conflict, None)
            } else if min > available {
                (AxisFit::Oversized, Some(requested.clamp(min, max)))
            } else if max < available {
                (
                    AxisFit::Slack,
                    Some(requested.clamp(min, max.min(available))),
                )
            } else {
                (AxisFit::Fill, Some(requested.clamp(min, available)))
            }
        }
    };

    let classification = AxisClassification {
        available,
        requested,
        effective,
        fit,
        evidence,
    };
    if classification.effective.is_some_and(|extent| {
        matches!(frame_axis_extent(extent), FrameAxisOutcome::Unrepresentable)
    }) {
        AxisProjectionOutcome::Unrepresentable
    } else {
        AxisProjectionOutcome::Classified(classification)
    }
}

/// Converts an effective projected extent to the final frame integer type.
///
/// This is the last representation boundary; failure is unrepresentable rather
/// than a clamped frame.
#[must_use]
pub fn frame_axis_extent(effective: i64) -> FrameAxisOutcome {
    if effective <= 0 {
        return FrameAxisOutcome::Unrepresentable;
    }

    match i32::try_from(effective) {
        Ok(extent) => FrameAxisOutcome::Representable(extent),
        Err(_) => FrameAxisOutcome::Unrepresentable,
    }
}

fn convert_observation_with_padding(
    observation: NativeAxisObservation,
    padding: i64,
) -> Option<NativeAxisEvidence> {
    if padding < 0 {
        return None;
    }
    let padding_points = padding.checked_mul(2)?;

    match observation {
        NativeAxisObservation::Unknown | NativeAxisObservation::Unusable => {
            Some(NativeAxisEvidence::Unknown)
        }
        NativeAxisObservation::KnownUnbounded => Some(NativeAxisEvidence::KnownUnbounded),
        NativeAxisObservation::KnownMinUnboundedMax { min } if min < 0 => {
            Some(NativeAxisEvidence::Unknown)
        }
        NativeAxisObservation::KnownMinUnboundedMax { min } => {
            let min = min.checked_add(padding_points)?.max(MIN_SLOT_EXTENT);
            Some(NativeAxisEvidence::KnownMinUnboundedMax { min })
        }
        NativeAxisObservation::Known { min, max } if min < 0 || max < 0 => {
            Some(NativeAxisEvidence::Unknown)
        }
        NativeAxisObservation::Known { min, max } => {
            let min = min.checked_add(padding_points)?.max(MIN_SLOT_EXTENT);
            let max = max.checked_add(padding_points)?.max(MIN_SLOT_EXTENT);
            Some(NativeAxisEvidence::Known { min, max })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(min: i64, max: i64) -> MergedAxisEvidence {
        MergedAxisEvidence::Known { min, max }
    }

    fn known_expect(outcome: AxisProjectionOutcome) -> AxisClassification {
        match outcome {
            AxisProjectionOutcome::Classified(classification) => classification,
            other => panic!("expected classification, got {other:?}"),
        }
    }

    #[test]
    fn fill_keeps_requested_intent_and_effective_extent() {
        let classification = known_expect(project_axis(800, 700, known(500, 900)));

        assert_eq!(classification.fit, AxisFit::Fill);
        assert_eq!(classification.available, 800);
        assert_eq!(classification.requested, 700);
        assert_eq!(classification.effective, Some(700));
        assert_eq!(classification.evidence, known(500, 900));
    }

    #[test]
    fn fill_clamps_request_up_to_the_native_floor() {
        let classification = known_expect(project_axis(800, 300, known(500, 900)));

        assert_eq!(classification.fit, AxisFit::Fill);
        assert_eq!(classification.requested, 300);
        assert_eq!(classification.effective, Some(500));
    }

    #[test]
    fn slack_keeps_the_native_ceiling_instead_of_filling_available() {
        let classification = known_expect(project_axis(900, 950, known(500, 800)));

        assert_eq!(classification.fit, AxisFit::Slack);
        assert_eq!(classification.requested, 950);
        assert_eq!(classification.effective, Some(800));
    }

    #[test]
    fn oversized_may_produce_an_effective_extent_beyond_available() {
        let classification = known_expect(project_axis(400, 500, known(450, 700)));

        assert_eq!(classification.fit, AxisFit::Oversized);
        assert_eq!(classification.requested, 500);
        assert_eq!(classification.effective, Some(500));
        assert!(
            classification
                .effective
                .is_some_and(|effective| effective > 400)
        );
    }

    #[test]
    fn conflict_takes_precedence_over_oversized_and_has_no_effective_frame() {
        let classification = known_expect(project_axis(100, 500, known(800, 700)));

        assert_eq!(classification.fit, AxisFit::Conflict);
        assert_eq!(classification.requested, 500);
        assert_eq!(classification.effective, None);
    }

    #[test]
    fn fixed_window_fits_only_the_available_extent_and_is_slack_when_space_remains() {
        let exact = known_expect(project_axis(600, 700, known(600, 600)));
        assert_eq!(exact.fit, AxisFit::Fill);
        assert_eq!(exact.effective, Some(600));

        let slack = known_expect(project_axis(700, 700, known(600, 600)));
        assert_eq!(slack.fit, AxisFit::Slack);
        assert_eq!(slack.requested, 700);
        assert_eq!(slack.effective, Some(600));
    }

    #[test]
    fn unknown_and_unusable_observations_project_unknown_evidence() {
        for observation in [
            NativeAxisObservation::Unknown,
            NativeAxisObservation::Unusable,
        ] {
            let merged = merge_native_axis_observations(&[observation], 0);
            assert_eq!(
                merged,
                MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown)
            );

            if let MergedAxisEvidenceOutcome::Evidence(evidence) = merged {
                assert_eq!(
                    project_axis(800, 700, evidence),
                    AxisProjectionOutcome::UnknownEvidence
                );
            }
        }
    }

    #[test]
    fn known_unbounded_is_a_real_fill_not_i64_max() {
        let classification = known_expect(
            match merge_native_axis_observations(&[NativeAxisObservation::KnownUnbounded], 0) {
                MergedAxisEvidenceOutcome::Evidence(evidence) => project_axis(640, 1_000, evidence),
                other @ MergedAxisEvidenceOutcome::Unrepresentable => {
                    panic!("expected evidence, got {other:?}")
                }
            },
        );

        assert_eq!(classification.fit, AxisFit::Fill);
        assert_eq!(classification.effective, Some(640));
        assert_ne!(classification.effective, Some(i64::MAX));
    }

    #[test]
    fn horizontal_and_vertical_projection_share_the_same_rules() {
        let cases = [
            (800, 700, known(500, 900), AxisFit::Fill, Some(700)),
            (900, 950, known(500, 800), AxisFit::Slack, Some(800)),
            (400, 500, known(450, 700), AxisFit::Oversized, Some(500)),
            (100, 500, known(800, 700), AxisFit::Conflict, None),
        ];

        for (available, requested, evidence, expected_fit, expected_effective) in cases {
            let horizontal = known_expect(project_axis(available, requested, evidence));
            let vertical = known_expect(project_axis(available, requested, evidence));

            assert_eq!(horizontal, vertical);
            assert_eq!(horizontal.fit, expected_fit);
            assert_eq!(horizontal.effective, expected_effective);
        }
    }

    #[test]
    fn member_merge_uses_per_axis_floor_and_ceiling() {
        let width = merge_native_axis_observations(
            &[
                NativeAxisObservation::Known { min: 100, max: 900 },
                NativeAxisObservation::Known { min: 200, max: 700 },
                NativeAxisObservation::KnownUnbounded,
            ],
            0,
        );
        let height = merge_native_axis_observations(
            &[
                NativeAxisObservation::Known { min: 200, max: 800 },
                NativeAxisObservation::Known { min: 100, max: 600 },
                NativeAxisObservation::KnownUnbounded,
            ],
            0,
        );

        assert_eq!(width, MergedAxisEvidenceOutcome::Evidence(known(200, 700)));
        assert_eq!(height, MergedAxisEvidenceOutcome::Evidence(known(200, 600)));
    }

    #[test]
    fn one_unknown_member_poisons_the_whole_item_on_that_axis() {
        let evidence = merge_native_axis_observations(
            &[
                NativeAxisObservation::KnownUnbounded,
                NativeAxisObservation::Known { min: 100, max: 900 },
                NativeAxisObservation::Unusable,
            ],
            0,
        );

        assert_eq!(
            evidence,
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown)
        );
    }

    #[test]
    fn all_known_unbounded_members_merge_to_known_unbounded() {
        assert_eq!(
            merge_native_axis_observations(
                &[
                    NativeAxisObservation::KnownUnbounded,
                    NativeAxisObservation::KnownUnbounded,
                ],
                0,
            ),
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::KnownUnbounded)
        );
    }

    #[test]
    fn already_merged_evidence_keeps_unknown_distinct_from_unbounded() {
        assert_eq!(
            merge_axis_evidence(&[
                NativeAxisEvidence::KnownUnbounded,
                NativeAxisEvidence::Unknown,
            ]),
            MergedAxisEvidence::Unknown
        );
        assert_eq!(
            merge_axis_evidence(&[
                NativeAxisEvidence::KnownUnbounded,
                NativeAxisEvidence::Known { min: 50, max: 100 },
            ]),
            known(50, 100)
        );
    }

    #[test]
    fn empty_member_sets_are_unknown_not_unbounded() {
        assert_eq!(
            merge_native_axis_observations(&[], 0),
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown)
        );
        assert_eq!(merge_axis_evidence(&[]), MergedAxisEvidence::Unknown);
    }

    #[test]
    fn native_padding_is_added_once_on_each_bound() {
        let converted = convert_native_axis_observation(
            NativeAxisObservation::Known { min: 100, max: 200 },
            10,
        );

        assert_eq!(
            converted,
            NativeAxisConversion::Evidence(NativeAxisEvidence::Known { min: 120, max: 220 })
        );
    }

    #[test]
    fn width_and_height_padding_differ_only_by_the_supplied_axis_value() {
        let padded = |padding| {
            convert_native_axis_observation(
                NativeAxisObservation::Known { min: 100, max: 200 },
                padding,
            )
        };

        assert_eq!(
            padded(10),
            NativeAxisConversion::Evidence(NativeAxisEvidence::Known { min: 120, max: 220 })
        );
        assert_eq!(
            padded(4),
            NativeAxisConversion::Evidence(NativeAxisEvidence::Known { min: 108, max: 208 })
        );
    }

    #[test]
    fn negative_native_bounds_are_unusable_observations_not_unbounded_constraints() {
        assert_eq!(
            convert_native_axis_observation(NativeAxisObservation::Known { min: -1, max: 100 }, 0,),
            NativeAxisConversion::Evidence(NativeAxisEvidence::Unknown)
        );
    }

    #[test]
    fn non_finite_native_points_are_unusable_and_merge_as_unknown() {
        let observation = NativeAxisObservation::bounded_from_points(f64::NAN, 100.0);

        assert_eq!(observation, NativeAxisObservation::Unusable);
        assert_eq!(
            merge_native_axis_observations(&[observation], 0),
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Unknown)
        );
    }

    #[test]
    fn rounding_uses_midpoints_away_from_zero() {
        assert_eq!(round_points_to_i64(0.5), Some(1));
        assert_eq!(round_points_to_i64(1.5), Some(2));
        assert_eq!(round_points_to_i64(-0.5), Some(-1));
        assert_eq!(round_points_to_i64(-1.5), Some(-2));
        assert_eq!(round_points_to_i64(1.49), Some(1));
    }

    #[test]
    fn non_finite_and_out_of_range_points_do_not_saturate() {
        assert_eq!(round_points_to_i64(f64::NAN), None);
        assert_eq!(round_points_to_i64(f64::INFINITY), None);
        assert_eq!(round_points_to_i64(f64::NEG_INFINITY), None);
        assert_eq!(round_points_to_i64(9_223_372_036_854_775_808.0), None);
        assert_eq!(
            round_points_to_i64(-9_223_372_036_854_775_808.0),
            Some(i64::MIN)
        );
    }

    #[test]
    fn padding_overflow_near_i64_max_is_unrepresentable() {
        assert_eq!(
            convert_native_axis_observation(
                NativeAxisObservation::Known {
                    min: 1,
                    max: i64::MAX,
                },
                1,
            ),
            NativeAxisConversion::Unrepresentable
        );
        assert_eq!(
            merge_native_axis_observations(
                &[NativeAxisObservation::Known {
                    min: 1,
                    max: i64::MAX,
                }],
                1,
            ),
            MergedAxisEvidenceOutcome::Unrepresentable
        );
    }

    #[test]
    fn negative_padding_is_unrepresentable_even_with_unknown_evidence() {
        assert_eq!(
            convert_native_axis_observation(NativeAxisObservation::Unknown, -1),
            NativeAxisConversion::Unrepresentable
        );
        assert_eq!(
            merge_native_axis_observations(&[NativeAxisObservation::Unknown], -1),
            MergedAxisEvidenceOutcome::Unrepresentable
        );
    }

    #[test]
    fn zero_and_negative_available_or_requested_are_unrepresentable() {
        for (available, requested) in [
            (0, 100),
            (-1, 100),
            (100, 0),
            (100, -1),
            (i64::MIN, 100),
            (100, i64::MIN),
        ] {
            assert_eq!(
                project_axis(available, requested, known(1, 100)),
                AxisProjectionOutcome::Unrepresentable,
                "available={available}, requested={requested}"
            );
        }
    }

    #[test]
    fn final_frame_conversion_rejects_i64_and_i32_overflow() {
        assert_eq!(
            frame_axis_extent(i64::MAX),
            FrameAxisOutcome::Unrepresentable
        );
        assert_eq!(
            frame_axis_extent(i64::from(i32::MAX) + 1),
            FrameAxisOutcome::Unrepresentable
        );
        assert_eq!(
            frame_axis_extent(i64::from(i32::MAX)),
            FrameAxisOutcome::Representable(i32::MAX)
        );
        assert_eq!(frame_axis_extent(0), FrameAxisOutcome::Unrepresentable);
        assert_eq!(frame_axis_extent(-1), FrameAxisOutcome::Unrepresentable);
    }

    #[test]
    fn projection_rejects_an_effective_extent_that_cannot_be_a_frame() {
        assert_eq!(
            project_axis(
                i64::from(i32::MAX) + 1,
                i64::from(i32::MAX) + 1,
                MergedAxisEvidence::KnownUnbounded,
            ),
            AxisProjectionOutcome::Unrepresentable
        );
        assert_eq!(
            project_axis(i64::MAX, i64::MAX, known(i64::MAX, i64::MAX),),
            AxisProjectionOutcome::Unrepresentable
        );
    }

    #[test]
    fn zero_native_extent_clamps_to_the_slot_floor() {
        assert_eq!(
            convert_native_axis_observation(NativeAxisObservation::Known { min: 0, max: 0 }, 0,),
            NativeAxisConversion::Evidence(NativeAxisEvidence::Known { min: 1, max: 1 })
        );
    }

    #[test]
    fn merged_inverted_ranges_remain_known_conflicts() {
        let merged = merge_native_axis_observations(
            &[
                NativeAxisObservation::Known { min: 700, max: 900 },
                NativeAxisObservation::Known { min: 100, max: 600 },
            ],
            0,
        );
        let MergedAxisEvidenceOutcome::Evidence(evidence) = merged else {
            panic!("expected merged evidence, got {merged:?}");
        };

        let classification = known_expect(project_axis(1_000, 750, evidence));
        assert_eq!(classification.fit, AxisFit::Conflict);
        assert_eq!(classification.effective, None);
    }

    #[test]
    fn finite_min_unbounded_max_preserves_the_floor_through_padding_and_merge() {
        let observation = NativeAxisObservation::KnownMinUnboundedMax { min: 700 };
        assert_eq!(
            convert_native_axis_observation(observation, 5),
            NativeAxisConversion::Evidence(NativeAxisEvidence::KnownMinUnboundedMax { min: 710 })
        );
        assert_eq!(
            merge_native_axis_observations(
                &[observation, NativeAxisObservation::KnownUnbounded,],
                5,
            ),
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::KnownMinUnboundedMax {
                min: 710
            })
        );
        assert_eq!(
            merge_native_axis_observations(
                &[
                    observation,
                    NativeAxisObservation::Known { min: 100, max: 900 },
                ],
                5,
            ),
            MergedAxisEvidenceOutcome::Evidence(MergedAxisEvidence::Known { min: 710, max: 910 })
        );
    }

    #[test]
    fn finite_min_unbounded_max_projects_its_lower_bound() {
        let fill = known_expect(project_axis(
            800,
            700,
            MergedAxisEvidence::KnownMinUnboundedMax { min: 600 },
        ));
        assert_eq!(fill.fit, AxisFit::Fill);
        assert_eq!(fill.effective, Some(700));

        let oversized = known_expect(project_axis(
            700,
            700,
            MergedAxisEvidence::KnownMinUnboundedMax { min: 800 },
        ));
        assert_eq!(oversized.fit, AxisFit::Oversized);
        assert_eq!(oversized.effective, Some(800));
    }

    #[test]
    fn projection_contains_no_saturating_arithmetic() {
        let source = include_str!("axis_fit.rs");
        let production = source
            .find("#[cfg(test)]")
            .map_or(source, |tests_start| &source[..tests_start]);
        let forbidden = concat!("saturating", "_");

        assert!(!production.contains(forbidden));
    }
}
