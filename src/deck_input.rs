//! Pure Deck input normalization and raise/focus pre-intent planning.
//!
//! This module converts raw vertical input into at most one discrete Deck step,
//! plans a column-local selection over eligible participants, and packages that
//! selection as an opaque, presentation-only [`DeckTargetRequest`]. It has no
//! ECS, native, render, or runtime effect dependency: callers own every
//! normalizer instance and apply the resulting request to the pure presentation
//! state machine.
//!
//! It intentionally produces no raise, focus, or frame-write effect. A focus
//! handoff is only an explicit bit on the produced request; the existing
//! [`crate::presentation::ColumnPresentation`] machine gates that request behind a stable frame
//! transaction.

#![allow(
    dead_code,
    reason = "the pure Deck input slice is tested before runtime integration"
)]

use std::collections::HashSet;
use std::error::Error;
use std::fmt;

use crate::presentation::{
    ColumnPresentation, ColumnSelection, PresentationCandidate, PresentationEffect,
    SelectionReason, StackItemId, TargetAuthority, TargetDerivation, TargetRequest,
    TransitionRejection,
};

/// A vertical edge that can originate a Deck step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalHotzone {
    /// The top edge selects the previous item.
    Top,
    /// The bottom edge selects the next item.
    Bottom,
    /// The left edge remains available to existing column navigation.
    Left,
    /// The right edge remains available to existing column navigation.
    Right,
}

/// The direction of one discrete item step within a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepDirection {
    /// Select the previous item in stable participant order.
    Previous,
    /// Select the next item in stable participant order.
    Next,
}

/// How the sign of a scroll delta maps to a Deck step.
///
/// A positive delta means downward motion toward the next item under
/// [`Self::Natural`]. [`Self::Reversed`] reverses only that mapping; it does not
/// change the sign convention of the normalizer's retained remainder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDirection {
    /// Positive scroll deltas map to [`StepDirection::Next`].
    Natural,
    /// Positive scroll deltas map to [`StepDirection::Previous`].
    Reversed,
}

/// Injected configuration for one column's vertical input normalizer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalInputConfig {
    threshold: f64,
    direction: ScrollDirection,
}

impl VerticalInputConfig {
    /// Builds a normalizer configuration with an explicit threshold and
    /// direction mapping.
    ///
    /// # Errors
    ///
    /// Returns [`VerticalInputConfigError::NonFiniteThreshold`] when the
    /// threshold is NaN or infinite, and
    /// [`VerticalInputConfigError::NonPositiveThreshold`] when it is zero or
    /// negative.
    pub fn new(
        threshold: f64,
        direction: ScrollDirection,
    ) -> Result<Self, VerticalInputConfigError> {
        if !threshold.is_finite() {
            return Err(VerticalInputConfigError::NonFiniteThreshold);
        }
        if threshold <= 0.0 {
            return Err(VerticalInputConfigError::NonPositiveThreshold);
        }
        Ok(Self {
            threshold,
            direction,
        })
    }

    /// Returns the validated positive scroll threshold.
    #[must_use]
    pub const fn threshold(self) -> f64 {
        self.threshold
    }

    /// Returns the configured direction mapping.
    #[must_use]
    pub const fn direction(self) -> ScrollDirection {
        self.direction
    }
}

/// A rejected vertical input configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalInputConfigError {
    /// The threshold was NaN or infinite.
    NonFiniteThreshold,
    /// The threshold was zero or negative.
    NonPositiveThreshold,
}

impl fmt::Display for VerticalInputConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteThreshold => formatter.write_str("scroll threshold must be finite"),
            Self::NonPositiveThreshold => {
                formatter.write_str("scroll threshold must be greater than zero")
            }
        }
    }
}

impl Error for VerticalInputConfigError {}

/// One raw vertical input sample for a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RawVerticalInput {
    /// A pointer entered or clicked one vertical hotzone.
    Hotzone(VerticalHotzone),
    /// A scroll wheel or touchpad reported a vertical delta.
    ScrollDelta(f64),
}

/// The normalized result of one raw vertical input sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalizedVerticalInput {
    /// One discrete Deck step.
    Step(StepDirection),
    /// A finite delta was retained below the configured threshold.
    Accumulating,
    /// The input belongs to horizontal navigation and was not consumed.
    Unhandled,
    /// A non-finite delta was discarded and the retained remainder was reset.
    DiscardedNonFinite,
}

/// A caller-owned per-column normalizer for wheel and touchpad input.
///
/// The retained signed remainder uses the configured scroll direction after
/// mapping. A mapped delta whose sign opposes the retained remainder first
/// clears the old remainder, so a direction reversal never combines unrelated
/// motion. Each call can emit at most one step. A finite delta larger than the
/// threshold retains only a remainder that is strictly below the threshold;
/// an unrepresentable or still-large remainder is discarded rather than
/// leaking an implicit subsequent step. A vertical hotzone step clears the
/// remainder. Horizontal hotzones are unhandled and leave it untouched.
#[derive(Clone, Copy, Debug)]
pub struct VerticalInputNormalizer {
    config: VerticalInputConfig,
    accumulator: f64,
}

impl VerticalInputNormalizer {
    /// Creates a normalizer from validated injected configuration.
    #[must_use]
    pub const fn new(config: VerticalInputConfig) -> Self {
        Self {
            config,
            accumulator: 0.0,
        }
    }

    /// Returns the signed remainder retained for subsequent scroll samples.
    #[must_use]
    pub const fn accumulator(self) -> f64 {
        self.accumulator
    }

    /// Normalizes one raw sample.
    ///
    /// A mapped delta in the opposite direction first clears the old remainder.
    /// Non-finite deltas and finite additions that overflow the accumulator are
    /// discarded, reset the remainder to zero, and return
    /// [`NormalizedVerticalInput::DiscardedNonFinite`]. A zero delta can never
    /// emit a step by itself, and every retained remainder is strictly below the
    /// configured threshold.
    pub fn normalize(&mut self, input: RawVerticalInput) -> NormalizedVerticalInput {
        match input {
            RawVerticalInput::Hotzone(VerticalHotzone::Top) => {
                self.accumulator = 0.0;
                NormalizedVerticalInput::Step(StepDirection::Previous)
            }
            RawVerticalInput::Hotzone(VerticalHotzone::Bottom) => {
                self.accumulator = 0.0;
                NormalizedVerticalInput::Step(StepDirection::Next)
            }
            RawVerticalInput::Hotzone(VerticalHotzone::Left | VerticalHotzone::Right) => {
                NormalizedVerticalInput::Unhandled
            }
            RawVerticalInput::ScrollDelta(delta) if !delta.is_finite() => {
                self.accumulator = 0.0;
                NormalizedVerticalInput::DiscardedNonFinite
            }
            RawVerticalInput::ScrollDelta(delta) => {
                let signed_delta = match self.config.direction {
                    ScrollDirection::Natural => delta,
                    ScrollDirection::Reversed => -delta,
                };
                if signed_delta == 0.0 {
                    return NormalizedVerticalInput::Accumulating;
                }
                let direction_changed = (self.accumulator > 0.0 && signed_delta < 0.0)
                    || (self.accumulator < 0.0 && signed_delta > 0.0);
                if direction_changed {
                    self.accumulator = 0.0;
                }
                let next = self.accumulator + signed_delta;
                if !next.is_finite() {
                    self.accumulator = 0.0;
                    return NormalizedVerticalInput::DiscardedNonFinite;
                }
                if next >= self.config.threshold {
                    let remainder = next - self.config.threshold;
                    self.accumulator = bounded_remainder(remainder, self.config.threshold);
                    NormalizedVerticalInput::Step(StepDirection::Next)
                } else if next <= -self.config.threshold {
                    let remainder = next + self.config.threshold;
                    self.accumulator = bounded_remainder(remainder, self.config.threshold);
                    NormalizedVerticalInput::Step(StepDirection::Previous)
                } else {
                    self.accumulator = next;
                    NormalizedVerticalInput::Accumulating
                }
            }
        }
    }
}

fn bounded_remainder(remainder: f64, threshold: f64) -> f64 {
    if remainder.is_finite() && remainder.abs() < threshold {
        remainder
    } else {
        0.0
    }
}

/// One item presented to Deck selection planning in stable column order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckParticipant {
    /// Stable item identity.
    pub item: StackItemId,
    /// Whether the item currently participates in Deck presentation.
    pub eligible: bool,
}

impl DeckParticipant {
    /// Builds one participant entry.
    #[must_use]
    pub const fn new(item: StackItemId, eligible: bool) -> Self {
        Self { item, eligible }
    }
}

/// Explicit edge behavior for repeated steps at the end of a column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionBoundary {
    /// Preserve the current selection at either edge.
    #[default]
    Clamp,
    /// Continue from the opposite eligible edge.
    Wrap,
}

/// All inputs needed for one pure Deck selection plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckSelectionInput<'a> {
    /// Participants in stable column order.
    pub participants: &'a [DeckParticipant],
    /// Current local selection and why it is remembered.
    pub current: ColumnSelection,
    /// Direction requested by normalized input.
    pub direction: StepDirection,
    /// Whether the produced target explicitly requests a focus handoff.
    pub request_focus: bool,
    /// Explicit edge behavior.
    pub boundary: SelectionBoundary,
}

/// A successfully planned column-local selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckSelectionPlan {
    /// Planned local selection.
    pub selection: ColumnSelection,
    /// Direction that produced it.
    pub direction: StepDirection,
    /// Whether the target explicitly requests a focus handoff.
    pub request_focus: bool,
    /// Position among eligible participants in stable order.
    pub eligible_index: usize,
    /// Number of eligible participants used by the plan.
    pub eligible_count: usize,
}

impl DeckSelectionPlan {
    /// Returns the presentation-only authority required for every plan.
    #[must_use]
    pub const fn authority() -> TargetAuthority {
        TargetAuthority::PresentationOnly
    }

    /// Returns the derivation required for every plan.
    #[must_use]
    pub const fn derivation() -> TargetDerivation {
        TargetDerivation::DeckProjection
    }

    /// Combines this planned selection with an already-derived candidate.
    ///
    /// The candidate's active item must match the plan. Its derivation is
    /// replaced with [`TargetDerivation::DeckProjection`], and the result is an
    /// opaque [`DeckTargetRequest`] whose authority is always
    /// [`TargetAuthority::PresentationOnly`]. When `request_focus` is true, the
    /// candidate must also expose a focus target.
    ///
    /// # Errors
    ///
    /// Returns [`DeckTargetRequestError::CandidateActiveMismatch`] when the
    /// candidate describes another active item, and
    /// [`DeckTargetRequestError::MissingFocusTarget`] when an explicit focus
    /// handoff was requested without a focusable member.
    pub fn into_target_request(
        self,
        mut candidate: PresentationCandidate,
    ) -> Result<DeckTargetRequest, DeckTargetRequestError> {
        if candidate.active.item != self.selection.item {
            return Err(DeckTargetRequestError::CandidateActiveMismatch {
                selected: self.selection.item,
                active: candidate.active.item,
            });
        }
        if self.request_focus && candidate.focus_target.is_none() {
            return Err(DeckTargetRequestError::MissingFocusTarget);
        }
        candidate.derivation = TargetDerivation::DeckProjection;
        Ok(DeckTargetRequest {
            selection: self.selection,
            candidate,
            request_focus: self.request_focus,
        })
    }
}

/// A validated, opaque request from Deck selection into presentation.
///
/// Construction is restricted to [`DeckSelectionPlan::into_target_request`].
/// Its fields are private so callers cannot replace the fixed
/// [`TargetAuthority::PresentationOnly`] authority or
/// [`TargetDerivation::DeckProjection`] derivation. Apply it with
/// [`Self::apply_to`]; the authored [`TargetRequest`] ingress remains available
/// only to genuinely authored callers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeckTargetRequest {
    selection: ColumnSelection,
    candidate: PresentationCandidate,
    request_focus: bool,
}

impl DeckTargetRequest {
    /// Applies this Deck request to one column presentation at `now`.
    ///
    /// The presentation state machine receives a fresh, internal target request
    /// with presentation-only authority and Deck projection derivation. No
    /// caller-owned authority or derivation crosses this ingress.
    ///
    /// # Errors
    ///
    /// Returns the state machine's typed rejection when the column is blocked,
    /// has an active target transaction, is in overview, or cannot accept the
    /// target.
    pub fn apply_to(
        self,
        presentation: &mut ColumnPresentation,
        now: std::time::Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        presentation.begin_target(self.into_target_request(), now)
    }

    fn into_target_request(self) -> TargetRequest {
        TargetRequest {
            selection: self.selection,
            candidate: self.candidate,
            request_focus: self.request_focus,
            authority: TargetAuthority::PresentationOnly,
        }
    }
}

/// Why a planned selection could not become a target request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckTargetRequestError {
    /// The candidate's active item differs from the selected item.
    CandidateActiveMismatch {
        /// Planned selection.
        selected: Option<StackItemId>,
        /// Candidate active item.
        active: Option<StackItemId>,
    },
    /// Focus was requested but the candidate has no focus target.
    MissingFocusTarget,
}

impl fmt::Display for DeckTargetRequestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CandidateActiveMismatch { selected, active } => write!(
                formatter,
                "candidate active item {active:?} does not match selected item {selected:?}"
            ),
            Self::MissingFocusTarget => {
                formatter.write_str("focus requested without a focus target")
            }
        }
    }
}

impl Error for DeckTargetRequestError {}

/// Why Deck selection produced no new local selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckSelectionNoOpReason {
    /// No participant is eligible.
    NoEligibleItems,
    /// The current eligible item is already at the requested clamp edge.
    ClampEdge,
}

/// An intentional no-op that preserves the caller's current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckSelectionNoOp {
    /// Current selection, preserved without pretending a new item was chosen.
    pub current: ColumnSelection,
    /// Requested direction.
    pub direction: StepDirection,
    /// Whether a target, if one is later planned, would request focus.
    pub request_focus: bool,
    /// Why no new selection was produced.
    pub reason: DeckSelectionNoOpReason,
}

/// Structural input failures that make Deck selection undefined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckSelectionInputError {
    /// A stack item identity appeared more than once.
    DuplicateItem(StackItemId),
}

impl fmt::Display for DeckSelectionInputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateItem(item) => {
                write!(formatter, "duplicate Deck participant item {}", item.0)
            }
        }
    }
}

impl Error for DeckSelectionInputError {}

/// The pure result of Deck selection planning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckSelectionOutcome {
    /// A new local selection was planned.
    Planned(DeckSelectionPlan),
    /// No new local selection is valid or needed; the current one is preserved.
    NoOp(DeckSelectionNoOp),
    /// The participant list is structurally invalid.
    InvalidInput(DeckSelectionInputError),
}

/// Plans one column-local Deck selection over eligible participants.
///
/// Ineligible participants are removed before indexing. A missing or
/// ineligible current item falls back to the first eligible item for
/// [`StepDirection::Next`] and the last eligible item for
/// [`StepDirection::Previous`], with [`SelectionReason::FirstEligibleFallback`].
/// An eligible current item advances one eligible position and uses
/// [`SelectionReason::DeckStep`]. Edges follow the explicitly supplied
/// [`SelectionBoundary`]. No eligible item or a clamp edge returns a diagnostic
/// no-op rather than inventing a selection.
#[must_use]
pub fn plan_deck_selection(input: DeckSelectionInput<'_>) -> DeckSelectionOutcome {
    let mut seen = HashSet::with_capacity(input.participants.len());
    for participant in input.participants {
        if !seen.insert(participant.item) {
            return DeckSelectionOutcome::InvalidInput(DeckSelectionInputError::DuplicateItem(
                participant.item,
            ));
        }
    }

    let eligible: Vec<StackItemId> = input
        .participants
        .iter()
        .filter_map(|participant| participant.eligible.then_some(participant.item))
        .collect();
    if eligible.is_empty() {
        return DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
            current: input.current,
            direction: input.direction,
            request_focus: input.request_focus,
            reason: DeckSelectionNoOpReason::NoEligibleItems,
        });
    }

    let current_index = input.current.item.and_then(|item| {
        eligible
            .iter()
            .position(|eligible_item| *eligible_item == item)
    });
    let (target_index, reason) = if let Some(current_index) = current_index {
        let target_index = match (input.direction, input.boundary) {
            (StepDirection::Next, SelectionBoundary::Clamp)
                if current_index + 1 == eligible.len() =>
            {
                return DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                    current: input.current,
                    direction: input.direction,
                    request_focus: input.request_focus,
                    reason: DeckSelectionNoOpReason::ClampEdge,
                });
            }
            (StepDirection::Previous, SelectionBoundary::Clamp) if current_index == 0 => {
                return DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                    current: input.current,
                    direction: input.direction,
                    request_focus: input.request_focus,
                    reason: DeckSelectionNoOpReason::ClampEdge,
                });
            }
            (StepDirection::Next, SelectionBoundary::Clamp | SelectionBoundary::Wrap) => {
                (current_index + 1) % eligible.len()
            }
            (StepDirection::Previous, SelectionBoundary::Clamp | SelectionBoundary::Wrap) => {
                (current_index + eligible.len() - 1) % eligible.len()
            }
        };
        (target_index, SelectionReason::DeckStep)
    } else {
        let target_index = match input.direction {
            StepDirection::Next => 0,
            StepDirection::Previous => eligible.len() - 1,
        };
        (target_index, SelectionReason::FirstEligibleFallback)
    };

    DeckSelectionOutcome::Planned(DeckSelectionPlan {
        selection: ColumnSelection {
            item: eligible.get(target_index).copied(),
            reason,
        },
        direction: input.direction,
        request_focus: input.request_focus,
        eligible_index: target_index,
        eligible_count: eligible.len(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::axis_fit::AxisFit;
    use crate::presentation::{
        ActivePresentation, BlockedCause, ColumnId, ColumnPresentation, ColumnPresentationSummary,
        ConfirmedFocusVisit, FocusResult, FocusSubmissionAck, FrameObservation,
        FrameReadbackResult, FrameWrite, FrameWriteResult, NativeSpace, PendingCause,
        PresentationBudget, PresentationEffect, PresentationEvent, PresentationSettlement,
        SlotPoint, SlotRect, StableNativePresentation, TransactionFailure, TransactionPhase,
        TransitionRejection, WindowIncarnation, WindowKey,
    };

    const COLUMN: ColumnId = ColumnId(1);
    const ITEM_1: StackItemId = StackItemId(10);
    const ITEM_2: StackItemId = StackItemId(11);
    const ITEM_3: StackItemId = StackItemId(12);
    const CONFIRMED_FOCUS: WindowKey = WindowKey(7_777);

    const fn at(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    fn participant(item: StackItemId, eligible: bool) -> DeckParticipant {
        DeckParticipant::new(item, eligible)
    }

    fn selection_input(
        participants: &[DeckParticipant],
        current: Option<StackItemId>,
        direction: StepDirection,
        request_focus: bool,
        boundary: SelectionBoundary,
    ) -> DeckSelectionInput<'_> {
        DeckSelectionInput {
            participants,
            current: ColumnSelection {
                item: current,
                reason: SelectionReason::Remembered,
            },
            direction,
            request_focus,
            boundary,
        }
    }

    fn planned(outcome: DeckSelectionOutcome) -> DeckSelectionPlan {
        match outcome {
            DeckSelectionOutcome::Planned(plan) => plan,
            other => panic!("expected planned selection, got {other:?}"),
        }
    }

    fn target_for_member(
        item: StackItemId,
        member: u32,
    ) -> crate::presentation::PresentationTarget {
        crate::presentation::PresentationTarget {
            window: WindowKey(1_000 + item.0 * 10 + u64::from(member)),
            incarnation: WindowIncarnation(2_000 + item.0 * 10 + u64::from(member)),
            native_space: NativeSpace(3),
            frame: SlotRect {
                origin: SlotPoint {
                    x: 10 + i64::from(member),
                    y: 20,
                },
                width: 800,
                height: 600,
            },
        }
    }

    fn target_for(item: StackItemId) -> crate::presentation::PresentationTarget {
        target_for_member(item, 0)
    }

    fn candidate_with_members(
        item: StackItemId,
        request_focus: bool,
        member_count: u32,
    ) -> PresentationCandidate {
        let members: Vec<_> = (0..member_count)
            .map(|member| target_for_member(item, member))
            .collect();
        PresentationCandidate {
            summary: ColumnPresentationSummary::default(),
            active: ActivePresentation::from_item_fits(item, AxisFit::Fill, AxisFit::Fill),
            focus_target: request_focus.then(|| {
                members
                    .first()
                    .copied()
                    .expect("a focused candidate has members")
            }),
            members,
            derivation: TargetDerivation::AuthoredProjection,
            projection_chain: Vec::new(),
        }
    }

    fn candidate_for(item: StackItemId, request_focus: bool) -> PresentationCandidate {
        candidate_with_members(item, request_focus, 1)
    }

    fn target_request_with_members(
        plan: DeckSelectionPlan,
        member_count: u32,
    ) -> DeckTargetRequest {
        plan.into_target_request(candidate_with_members(
            plan.selection.item.expect("planned selection has an item"),
            plan.request_focus,
            member_count,
        ))
        .expect("mock candidate matches the planned selection")
    }

    fn target_request(plan: DeckSelectionPlan) -> DeckTargetRequest {
        target_request_with_members(plan, 1)
    }

    fn authored_ingress(request: DeckTargetRequest) -> TargetRequest {
        request.into_target_request()
    }

    fn begin_and_reach_applying(
        machine: &mut ColumnPresentation,
        request: DeckTargetRequest,
        start: Duration,
    ) -> (crate::presentation::PresentationGeneration, Vec<FrameWrite>) {
        assert_eq!(
            request
                .apply_to(machine, start)
                .expect("valid deck target starts"),
            PresentationEffect::None
        );
        let generation = machine.generation();
        assert_eq!(
            machine
                .timeout(generation, start + at(250))
                .expect("quiet window advances"),
            PresentationEffect::ReadyToApply
        );
        let writes = machine
            .issue_frame_writes(start + at(250))
            .expect("applying target issues pure frame values");
        (generation, writes)
    }

    fn acknowledge_frames(
        machine: &mut ColumnPresentation,
        generation: crate::presentation::PresentationGeneration,
        writes: &[FrameWrite],
        now: Duration,
    ) {
        for write in writes {
            assert_eq!(
                machine
                    .handle(
                        PresentationEvent::FrameWrite {
                            generation,
                            member: write.target.member_key(),
                            write: write.write_generation,
                            result: FrameWriteResult::Applied,
                        },
                        now,
                    )
                    .expect("frame acknowledgement is accepted"),
                PresentationEffect::None
            );
        }
    }

    fn matching(write: &FrameWrite) -> FrameReadbackResult {
        FrameReadbackResult::Observed(FrameObservation::from_target(write.target))
    }

    fn readback(
        machine: &mut ColumnPresentation,
        generation: crate::presentation::PresentationGeneration,
        write: &FrameWrite,
        now: Duration,
    ) -> PresentationEffect {
        machine
            .handle(
                PresentationEvent::FrameReadback {
                    generation,
                    member: write.target.member_key(),
                    write: write.write_generation,
                    result: matching(write),
                },
                now,
            )
            .expect("matching frame readback is accepted")
    }

    fn settle_target(
        machine: &mut ColumnPresentation,
        request: DeckTargetRequest,
        start: Duration,
    ) -> (
        crate::presentation::PresentationGeneration,
        Vec<FrameWrite>,
        PresentationEffect,
    ) {
        let (generation, writes) = begin_and_reach_applying(machine, request, start);
        acknowledge_frames(machine, generation, &writes, start + at(250));
        let mut effect = PresentationEffect::None;
        for write in &writes {
            effect = readback(machine, generation, write, start + at(500));
        }
        (generation, writes, effect)
    }

    fn focus_result(write: &FrameWrite, item: StackItemId) -> FocusResult {
        FocusResult::Matching {
            column: COLUMN,
            item,
            surface: write.target.window,
            incarnation: write.target.incarnation,
            confirmed_focus: write.target.window,
        }
    }

    #[test]
    fn a_hotzone_top_bottom_map_to_previous_next_and_horizontal_is_unhandled() {
        let config = VerticalInputConfig::new(1.0, ScrollDirection::Natural)
            .expect("finite positive threshold");
        let mut normalizer = VerticalInputNormalizer::new(config);

        assert_eq!(
            normalizer.normalize(RawVerticalInput::Hotzone(VerticalHotzone::Top)),
            NormalizedVerticalInput::Step(StepDirection::Previous)
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::Hotzone(VerticalHotzone::Bottom)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::Hotzone(VerticalHotzone::Left)),
            NormalizedVerticalInput::Unhandled
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::Hotzone(VerticalHotzone::Right)),
            NormalizedVerticalInput::Unhandled
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(0.6)),
            NormalizedVerticalInput::Accumulating
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::Hotzone(VerticalHotzone::Bottom)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
    }

    #[test]
    fn b_wheel_threshold_retains_remainder_cancels_reversal_and_emits_one_step() {
        let config = VerticalInputConfig::new(1.0, ScrollDirection::Natural)
            .expect("finite positive threshold");
        let mut normalizer = VerticalInputNormalizer::new(config);

        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(0.6)),
            NormalizedVerticalInput::Accumulating
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(0.6)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert!((normalizer.accumulator() - 0.2).abs() < 1.0e-12);

        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(-0.3)),
            NormalizedVerticalInput::Accumulating
        );
        assert!(
            (normalizer.accumulator() + 0.3).abs() < 1.0e-12,
            "a direction reversal must clear the prior +0.2 remainder"
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(-0.8)),
            NormalizedVerticalInput::Step(StepDirection::Previous)
        );
        assert!((normalizer.accumulator() + 0.1).abs() < 1.0e-12);
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(100.0)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(0.0)),
            NormalizedVerticalInput::Accumulating
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
    }

    #[test]
    fn c_natural_and_reversed_scroll_map_to_unified_directions() {
        let natural_config = VerticalInputConfig::new(0.5, ScrollDirection::Natural)
            .expect("finite positive threshold");
        let mut natural = VerticalInputNormalizer::new(natural_config);
        assert_eq!(
            natural.normalize(RawVerticalInput::ScrollDelta(0.5)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert_eq!(
            natural.normalize(RawVerticalInput::ScrollDelta(-0.5)),
            NormalizedVerticalInput::Step(StepDirection::Previous)
        );

        let reversed_config = VerticalInputConfig::new(0.5, ScrollDirection::Reversed)
            .expect("finite positive threshold");
        let mut reversed = VerticalInputNormalizer::new(reversed_config);
        assert_eq!(
            reversed.normalize(RawVerticalInput::ScrollDelta(0.5)),
            NormalizedVerticalInput::Step(StepDirection::Previous)
        );
        assert_eq!(
            reversed.normalize(RawVerticalInput::ScrollDelta(-0.5)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
    }

    #[test]
    fn d_invalid_threshold_and_non_finite_delta_are_safe_and_diagnostic() {
        assert_eq!(
            VerticalInputConfig::new(f64::NAN, ScrollDirection::Natural),
            Err(VerticalInputConfigError::NonFiniteThreshold)
        );
        assert_eq!(
            VerticalInputConfig::new(f64::INFINITY, ScrollDirection::Natural),
            Err(VerticalInputConfigError::NonFiniteThreshold)
        );
        assert_eq!(
            VerticalInputConfig::new(0.0, ScrollDirection::Natural),
            Err(VerticalInputConfigError::NonPositiveThreshold)
        );
        assert_eq!(
            VerticalInputConfig::new(-1.0, ScrollDirection::Natural),
            Err(VerticalInputConfigError::NonPositiveThreshold)
        );

        let config = VerticalInputConfig::new(1.0, ScrollDirection::Natural)
            .expect("finite positive threshold");
        let mut normalizer = VerticalInputNormalizer::new(config);
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(0.6)),
            NormalizedVerticalInput::Accumulating
        );
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(f64::NAN)),
            NormalizedVerticalInput::DiscardedNonFinite
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(f64::INFINITY)),
            NormalizedVerticalInput::DiscardedNonFinite
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
        assert_eq!(
            normalizer.normalize(RawVerticalInput::ScrollDelta(f64::NEG_INFINITY)),
            NormalizedVerticalInput::DiscardedNonFinite
        );
        assert!(normalizer.accumulator().abs() < f64::EPSILON);
    }

    #[test]
    fn e_participant_filtering_skips_ineligible_and_explains_steps_and_fallback() {
        let participants = [
            participant(ITEM_1, false),
            participant(ITEM_2, true),
            participant(ITEM_3, false),
            participant(StackItemId(13), true),
        ];

        let fallback = planned(plan_deck_selection(selection_input(
            &participants,
            None,
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        assert_eq!(fallback.selection.item, Some(ITEM_2));
        assert_eq!(
            fallback.selection.reason,
            SelectionReason::FirstEligibleFallback
        );

        let ineligible_current = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_3),
            StepDirection::Previous,
            false,
            SelectionBoundary::Clamp,
        )));
        assert_eq!(ineligible_current.selection.item, Some(StackItemId(13)));
        assert_eq!(
            ineligible_current.selection.reason,
            SelectionReason::FirstEligibleFallback
        );

        let step = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_2),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        assert_eq!(step.selection.item, Some(StackItemId(13)));
        assert_eq!(step.selection.reason, SelectionReason::DeckStep);
        assert_eq!(step.eligible_index, 1);
        assert_eq!(step.eligible_count, 2);
    }

    #[test]
    fn f_clamp_preserves_edges_and_wrap_loops_between_first_and_last() {
        let participants = [
            participant(ITEM_1, true),
            participant(ITEM_2, true),
            participant(ITEM_3, true),
        ];

        let clamp_next = plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_3),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        ));
        assert!(matches!(
            clamp_next,
            DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                current,
                reason: DeckSelectionNoOpReason::ClampEdge,
                ..
            }) if current.item == Some(ITEM_3)
        ));

        let clamp_previous = plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Previous,
            false,
            SelectionBoundary::Clamp,
        ));
        assert!(matches!(
            clamp_previous,
            DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                current,
                reason: DeckSelectionNoOpReason::ClampEdge,
                ..
            }) if current.item == Some(ITEM_1)
        ));

        let wrap_next = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_3),
            StepDirection::Next,
            false,
            SelectionBoundary::Wrap,
        )));
        assert_eq!(wrap_next.selection.item, Some(ITEM_1));
        assert_eq!(wrap_next.selection.reason, SelectionReason::DeckStep);

        let wrap_previous = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Previous,
            false,
            SelectionBoundary::Wrap,
        )));
        assert_eq!(wrap_previous.selection.item, Some(ITEM_3));
        assert_eq!(wrap_previous.selection.reason, SelectionReason::DeckStep);
    }

    #[test]
    fn g_duplicate_ids_are_invalid_and_no_eligible_item_is_an_explicit_noop() {
        let duplicate = [
            participant(ITEM_1, true),
            participant(ITEM_1, false),
            participant(ITEM_2, true),
        ];
        assert_eq!(
            plan_deck_selection(selection_input(
                &duplicate,
                Some(ITEM_1),
                StepDirection::Next,
                false,
                SelectionBoundary::Clamp,
            )),
            DeckSelectionOutcome::InvalidInput(DeckSelectionInputError::DuplicateItem(ITEM_1))
        );

        let empty = [];
        assert!(matches!(
            plan_deck_selection(selection_input(
                &empty,
                Some(ITEM_1),
                StepDirection::Next,
                false,
                SelectionBoundary::Clamp,
            )),
            DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                current,
                reason: DeckSelectionNoOpReason::NoEligibleItems,
                ..
            }) if current.item == Some(ITEM_1)
        ));

        let all_ineligible = [participant(ITEM_1, false), participant(ITEM_2, false)];
        assert!(matches!(
            plan_deck_selection(selection_input(
                &all_ineligible,
                None,
                StepDirection::Next,
                false,
                SelectionBoundary::Clamp,
            )),
            DeckSelectionOutcome::NoOp(DeckSelectionNoOp {
                current,
                reason: DeckSelectionNoOpReason::NoEligibleItems,
                ..
            }) if current.item.is_none()
        ));
    }

    #[test]
    fn h_background_plan_settles_without_focus_submission_or_global_focus_change() {
        let participants = [participant(ITEM_1, true), participant(ITEM_2, true)];
        let plan = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, _, effect) =
            settle_target(&mut machine, target_request(plan), Duration::ZERO);

        assert_eq!(effect, PresentationEffect::Settled);
        assert_eq!(machine.focused_active(), None);
        assert_eq!(machine.selection.item, Some(ITEM_2));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Settled {
                generation: settled
            } if settled == generation
        ));
    }

    #[test]
    fn i_focus_is_submitted_once_only_after_all_frames_stabilize_and_has_no_preack_deadline() {
        let participants = [participant(ITEM_1, true), participant(ITEM_2, true)];
        let plan = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            true,
            SelectionBoundary::Clamp,
        )));
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let request = target_request_with_members(plan, 2);
        let (generation, writes) = begin_and_reach_applying(&mut machine, request, Duration::ZERO);
        assert_eq!(writes.len(), 2, "both native members need frame writes");
        assert_eq!(writes[0].target, target_for_member(ITEM_2, 0));
        assert_eq!(writes[1].target, target_for_member(ITEM_2, 1));

        acknowledge_frames(&mut machine, generation, &writes, at(250));
        assert_eq!(
            readback(&mut machine, generation, &writes[0], at(500)),
            PresentationEffect::None,
            "member 0 alone must not submit focus"
        );
        let PresentationEffect::FocusSubmission(focus_request) =
            readback(&mut machine, generation, &writes[1], at(500))
        else {
            panic!("member 1 stability must complete the frame set and submit focus exactly once");
        };
        assert_eq!(
            focus_request,
            crate::presentation::FocusRequest {
                generation,
                column: COLUMN,
                item: ITEM_2,
                surface: target_for(ITEM_2).window,
                incarnation: target_for(ITEM_2).incarnation,
                native_submissions: 1,
            }
        );
        assert_eq!(
            machine
                .timeout(generation, at(100_000))
                .expect("waiting for acknowledgement has no deadline"),
            PresentationEffect::None
        );
        machine
            .handle(
                PresentationEvent::FocusSubmitted {
                    ack: FocusSubmissionAck::for_request(focus_request),
                },
                at(100_000),
            )
            .expect("submission acknowledgement starts the focus deadline");
        assert_eq!(
            machine.handle(
                PresentationEvent::FocusReadback {
                    generation,
                    result: focus_result(&writes[0], ITEM_2),
                },
                at(100_249),
            ),
            Err(TransitionRejection::ReadbackTooEarly)
        );
    }

    fn assert_active_transaction_rejection(
        machine: &mut ColumnPresentation,
        generation: crate::presentation::PresentationGeneration,
        second: DeckSelectionPlan,
    ) {
        let before = (
            machine.generation(),
            machine.selection,
            machine.transaction.clone(),
            machine.settlement.clone(),
            machine.stable_native().clone(),
            machine.focused_active(),
        );
        assert_eq!(
            target_request(second).apply_to(machine, at(10_000)),
            Err(TransitionRejection::TransactionActive)
        );
        assert_eq!(
            (
                machine.generation(),
                machine.selection,
                machine.transaction.clone(),
                machine.settlement.clone(),
                machine.stable_native().clone(),
                machine.focused_active(),
            ),
            before
        );
        assert_eq!(machine.generation(), generation);
    }

    #[test]
    fn j_active_transaction_rejects_second_deck_step_without_queue_or_overwrite() {
        let participants = [
            participant(ITEM_1, true),
            participant(ITEM_2, true),
            participant(ITEM_3, true),
        ];
        let first = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let second = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_2),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let mut applying = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        assert_eq!(
            target_request(first)
                .apply_to(&mut applying, Duration::ZERO)
                .expect("valid deck target starts"),
            PresentationEffect::None
        );
        let applying_generation = applying.generation();
        assert_eq!(
            applying
                .timeout(applying_generation, at(250))
                .expect("quiet window advances"),
            PresentationEffect::ReadyToApply
        );
        assert!(matches!(
            applying.transaction,
            TransactionPhase::Applying { .. }
        ));
        assert_active_transaction_rejection(&mut applying, applying_generation, second);

        let mut awaiting_focus = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let focus_plan = plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            true,
            SelectionBoundary::Clamp,
        ));
        let DeckSelectionOutcome::Planned(focus_plan) = focus_plan else {
            panic!("the focus scenario has a planned next item");
        };
        let (focus_generation, _, focus_effect) = settle_target(
            &mut awaiting_focus,
            target_request(focus_plan),
            Duration::ZERO,
        );
        assert!(matches!(
            focus_effect,
            PresentationEffect::FocusSubmission(_)
        ));
        assert!(matches!(
            awaiting_focus.transaction,
            TransactionPhase::AwaitingFocus { .. }
        ));
        assert_active_transaction_rejection(&mut awaiting_focus, focus_generation, second);

        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_reach_applying(&mut machine, target_request(first), Duration::ZERO);
        let before = (
            machine.generation(),
            machine.selection,
            machine.transaction.clone(),
            machine.settlement.clone(),
            machine.stable_native().clone(),
            machine.focused_active(),
        );

        assert_eq!(
            target_request(second).apply_to(&mut machine, at(1_000)),
            Err(TransitionRejection::TransactionActive)
        );
        assert_eq!(
            (
                machine.generation(),
                machine.selection,
                machine.transaction.clone(),
                machine.settlement.clone(),
                machine.stable_native().clone(),
                machine.focused_active(),
            ),
            before
        );

        acknowledge_frames(&mut machine, generation, &writes, at(250));
        assert_eq!(
            readback(&mut machine, generation, &writes[0], at(500)),
            PresentationEffect::Settled
        );
        assert_eq!(machine.selection.item, Some(ITEM_2));
        assert_eq!(machine.generation(), generation);
    }

    #[test]
    fn k_new_step_waits_for_250ms_quiet_interval_before_ready_to_apply() {
        let participants = [
            participant(ITEM_1, true),
            participant(ITEM_2, true),
            participant(ITEM_3, true),
        ];
        let first = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let second = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_2),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (_, _, effect) = settle_target(&mut machine, target_request(first), Duration::ZERO);
        assert_eq!(effect, PresentationEffect::Settled);

        assert_eq!(
            target_request(second)
                .apply_to(&mut machine, at(1_000))
                .expect("settled transaction accepts the next step"),
            PresentationEffect::None
        );
        let generation = machine.generation();
        assert_eq!(
            machine.issue_frame_writes(at(1_249)),
            Err(TransitionRejection::NotApplying),
            "the quiet window must elapse before frame writes can issue"
        );
        assert_eq!(
            machine
                .timeout(generation, at(1_249))
                .expect("quiet-window timeout is accepted"),
            PresentationEffect::None
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::SettleWindow,
                ..
            }
        ));
        assert_eq!(
            machine
                .timeout(generation, at(1_250))
                .expect("quiet-window boundary is accepted"),
            PresentationEffect::ReadyToApply
        );
        let writes = machine
            .issue_frame_writes(at(1_250))
            .expect("the 250 ms boundary permits frame writes");
        assert!(!writes.is_empty());
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFrame { .. }
        ));
    }

    fn assert_focus_failure_retained_state(
        machine: &mut ColumnPresentation,
        generation: crate::presentation::PresentationGeneration,
        expected_stable_native: &StableNativePresentation,
        expected_focus: Option<crate::presentation::FocusedActive>,
        request: DeckTargetRequest,
    ) {
        assert_eq!(machine.generation(), generation);
        assert_eq!(machine.selection.item, Some(ITEM_2));
        assert_eq!(machine.selection.reason, SelectionReason::DeckStep);
        assert_eq!(machine.active.item, Some(ITEM_2));
        assert_eq!(machine.focused_active(), expected_focus);
        assert_eq!(machine.stable_native(), expected_stable_native);
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::PresentationUnconfirmed,
                ..
            }
        ));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationUnconfirmed,
                ..
            }
        ));
        assert_eq!(
            machine.timeout(generation, at(60_000)),
            Ok(PresentationEffect::None),
            "failure must not retry automatically"
        );
        assert_eq!(
            request.clone().apply_to(machine, at(60_000)),
            Err(TransitionRejection::Blocked(
                BlockedCause::PresentationUnconfirmed
            ))
        );
        assert_eq!(
            machine
                .retry_explicit(authored_ingress(request), at(60_000))
                .expect("only an explicit retry resumes the blocked transaction"),
            PresentationEffect::None
        );
    }

    fn prepare_focus_failure(
        conflict: bool,
    ) -> (
        ColumnPresentation,
        crate::presentation::PresentationGeneration,
        crate::presentation::FocusRequest,
        Vec<FrameWrite>,
        Option<crate::presentation::FocusedActive>,
        StableNativePresentation,
        DeckTargetRequest,
    ) {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let initial_plan = planned(plan_deck_selection(selection_input(
            &[participant(ITEM_1, true), participant(ITEM_2, true)],
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let (_, _, effect) =
            settle_target(&mut machine, target_request(initial_plan), Duration::ZERO);
        assert_eq!(effect, PresentationEffect::Settled);
        machine
            .confirm_focus_visit(ConfirmedFocusVisit {
                column: COLUMN,
                item: ITEM_1,
                confirmed_focus: CONFIRMED_FOCUS,
            })
            .expect("confirmed focus visit is accepted");
        let confirmed_focus = machine.focused_active();

        let focus_plan = planned(plan_deck_selection(selection_input(
            &[participant(ITEM_1, true), participant(ITEM_2, true)],
            Some(ITEM_1),
            StepDirection::Next,
            true,
            SelectionBoundary::Clamp,
        )));
        let request = target_request(focus_plan);
        let (generation, writes, effect) = settle_target(&mut machine, request.clone(), at(1_000));
        let PresentationEffect::FocusSubmission(focus_request) = effect else {
            panic!("stable frames must issue exactly one focus submission");
        };
        machine
            .handle(
                PresentationEvent::FocusSubmitted {
                    ack: FocusSubmissionAck::for_request(focus_request),
                },
                at(1_500),
            )
            .expect("focus submission acknowledgement is accepted");

        if conflict {
            let first = PresentationEvent::FocusReadback {
                generation,
                result: FocusResult::Conflicting {
                    confirmed_focus: WindowKey(9_999),
                },
            };
            assert_eq!(
                machine
                    .handle(first, at(1_750))
                    .expect("one fresh conflict is insufficient"),
                PresentationEffect::None
            );
            assert_eq!(
                machine
                    .handle(first, at(2_500))
                    .expect("stable conflict exhausts focus"),
                PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
            );
        } else {
            assert_eq!(
                machine
                    .timeout(generation, at(6_500))
                    .expect("focus timeout exhausts"),
                PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
            );
        }

        let stable_native = machine.stable_native().clone();
        (
            machine,
            generation,
            focus_request,
            writes,
            confirmed_focus,
            stable_native,
            request,
        )
    }

    #[test]
    fn l_focus_failure_and_exhaustion_preserve_selection_focus_and_native_frames_without_retry() {
        for conflict in [true, false] {
            let (
                mut machine,
                generation,
                _focus_request,
                _writes,
                confirmed_focus,
                stable_native,
                request,
            ) = prepare_focus_failure(conflict);
            assert_focus_failure_retained_state(
                &mut machine,
                generation,
                &stable_native,
                confirmed_focus,
                request,
            );
        }
    }

    #[test]
    fn m_confirmed_focus_in_settled_state_updates_planning_without_starting_a_target() {
        let participants = [
            participant(ITEM_1, true),
            participant(ITEM_2, true),
            participant(ITEM_3, true),
        ];
        let initial = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, _, effect) =
            settle_target(&mut machine, target_request(initial), Duration::ZERO);
        assert_eq!(effect, PresentationEffect::Settled);
        let transaction = machine.transaction.clone();
        let settlement = machine.settlement.clone();
        let stable_native = machine.stable_native().clone();
        let candidate = machine
            .retained_candidate()
            .cloned()
            .expect("settled target retains its candidate");
        assert!(matches!(
            transaction,
            TransactionPhase::Settled { generation: settled } if settled == generation
        ));
        assert_eq!(machine.frame_attempt_count(), 0);

        machine
            .confirm_focus_visit(ConfirmedFocusVisit {
                column: COLUMN,
                item: ITEM_1,
                confirmed_focus: CONFIRMED_FOCUS,
            })
            .expect("confirmed focus visit is accepted");
        assert_eq!(machine.generation(), generation);
        assert_eq!(machine.selection.item, Some(ITEM_1));
        assert_eq!(
            machine.selection.reason,
            SelectionReason::ConfirmedFocusVisit
        );
        assert_eq!(machine.transaction, transaction);
        assert_eq!(machine.settlement, settlement);
        assert_eq!(machine.stable_native(), &stable_native);
        assert_eq!(machine.retained_candidate(), Some(&candidate));
        assert_eq!(machine.frame_attempt_count(), 0);

        let next = planned(plan_deck_selection(selection_input(
            &participants,
            machine.selection.item,
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        assert_eq!(next.selection.item, Some(ITEM_2));
        assert_eq!(next.selection.reason, SelectionReason::DeckStep);
        assert_eq!(
            target_request(next).apply_to(&mut machine, at(1_000)),
            Ok(PresentationEffect::None),
            "the next target continues from the confirmed-focus selection"
        );
        assert_eq!(machine.selection.item, Some(ITEM_2));
        assert!(machine.generation() > generation);
    }

    #[test]
    fn n_plan_intent_is_presentation_only_deck_projection_without_authored_alignment() {
        let participants = [participant(ITEM_1, true), participant(ITEM_2, true)];
        let plan = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        assert_eq!(
            DeckSelectionPlan::authority(),
            TargetAuthority::PresentationOnly
        );
        assert_eq!(
            DeckSelectionPlan::derivation(),
            TargetDerivation::DeckProjection
        );

        let candidate = candidate_for(ITEM_2, false);
        assert_eq!(candidate.derivation, TargetDerivation::AuthoredProjection);
        let request = plan
            .into_target_request(candidate)
            .expect("the candidate matches the planned selection");
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        assert_eq!(
            request.apply_to(&mut machine, Duration::ZERO),
            Ok(PresentationEffect::None)
        );
        let generation = machine.generation();
        assert_eq!(
            machine
                .timeout(generation, at(250))
                .expect("the quiet window advances"),
            PresentationEffect::ReadyToApply
        );
        let writes = machine
            .issue_frame_writes(at(250))
            .expect("the opaque ingress issues only presentation work");
        let write = &writes[0];
        assert_eq!(write.derivation, TargetDerivation::DeckProjection);
        assert_eq!(
            write.intent_authority(),
            &crate::presentation::IntentAuthority::PresentationOnly {
                presentation_generation: machine.generation(),
            }
        );
        assert!(write.intent_authority().column_width_alignment().is_none());
        assert!(
            write
                .intent_authority()
                .stack_item_height_alignment()
                .is_none()
        );
        assert!(write.intent_authority().height_weight_alignment().is_none());
    }

    #[test]
    fn o_selecting_quiet_window_rejects_second_deck_step_atomically() {
        let participants = [
            participant(ITEM_1, true),
            participant(ITEM_2, true),
            participant(ITEM_3, true),
        ];
        let first = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_1),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let second = planned(plan_deck_selection(selection_input(
            &participants,
            Some(ITEM_2),
            StepDirection::Next,
            false,
            SelectionBoundary::Clamp,
        )));
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        assert_eq!(
            target_request(first).apply_to(&mut machine, Duration::ZERO),
            Ok(PresentationEffect::None)
        );
        let generation = machine.generation();
        let selection = machine.selection;
        let summary = machine.summary;
        let active = machine.active;
        let settlement = machine.settlement.clone();
        let transaction = machine.transaction.clone();
        let candidate = machine.retained_candidate().cloned();
        let frame_attempts = machine.frame_attempt_count();
        let stable_native = machine.stable_native().clone();
        assert!(matches!(
            transaction,
            TransactionPhase::Selecting { selection, .. }
                if selection.item == Some(ITEM_2)
        ));

        assert_eq!(
            target_request(second).apply_to(&mut machine, at(100)),
            Err(TransitionRejection::TransactionActive)
        );
        assert_eq!(machine.generation(), generation);
        assert_eq!(machine.selection, selection);
        assert_eq!(machine.summary, summary);
        assert_eq!(machine.active, active);
        assert_eq!(machine.settlement, settlement);
        assert_eq!(machine.transaction, transaction);
        assert_eq!(machine.retained_candidate().cloned(), candidate);
        assert_eq!(machine.frame_attempt_count(), frame_attempts);
        assert_eq!(machine.stable_native(), &stable_native);

        assert_eq!(
            machine
                .timeout(generation, at(249))
                .expect("the first target's quiet window is still active"),
            PresentationEffect::None
        );
        assert_eq!(
            machine
                .timeout(generation, at(250))
                .expect("the first target completes its quiet window"),
            PresentationEffect::ReadyToApply
        );
        let writes = machine
            .issue_frame_writes(at(250))
            .expect("the retained first target issues its frame write");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].target, target_for(ITEM_2));
    }

    #[test]
    fn p_extreme_finite_scroll_discards_unbounded_remainder_and_zero_never_steps() {
        let config = VerticalInputConfig::new(1.0, ScrollDirection::Natural)
            .expect("finite positive threshold");

        let mut normalizer = VerticalInputNormalizer::new(config);
        for extreme in [1.0e308, f64::MAX, f64::MAX] {
            assert_eq!(
                normalizer.normalize(RawVerticalInput::ScrollDelta(extreme)),
                NormalizedVerticalInput::Step(StepDirection::Next)
            );
            assert!(normalizer.accumulator().is_finite());
            assert!(normalizer.accumulator().abs() < config.threshold());
            assert_eq!(
                normalizer.normalize(RawVerticalInput::ScrollDelta(0.0)),
                NormalizedVerticalInput::Accumulating
            );
            assert!(normalizer.accumulator().is_finite());
            assert!(normalizer.accumulator().abs() < config.threshold());
        }

        let max_config = VerticalInputConfig::new(f64::MAX, ScrollDirection::Natural)
            .expect("the maximum finite threshold is valid");
        let mut overflow = VerticalInputNormalizer::new(max_config);
        assert_eq!(
            overflow.normalize(RawVerticalInput::ScrollDelta(f64::MAX / 2.0)),
            NormalizedVerticalInput::Accumulating
        );
        assert_eq!(
            overflow.normalize(RawVerticalInput::ScrollDelta(f64::MAX)),
            NormalizedVerticalInput::DiscardedNonFinite
        );
        assert!(overflow.accumulator().abs() < f64::EPSILON);
        assert_eq!(
            overflow.normalize(RawVerticalInput::ScrollDelta(0.0)),
            NormalizedVerticalInput::Accumulating
        );

        let mut at_max_threshold = VerticalInputNormalizer::new(max_config);
        assert_eq!(
            at_max_threshold.normalize(RawVerticalInput::ScrollDelta(f64::MAX)),
            NormalizedVerticalInput::Step(StepDirection::Next)
        );
        assert!(at_max_threshold.accumulator().is_finite());
        assert!(at_max_threshold.accumulator().abs() < max_config.threshold());
        assert_eq!(
            at_max_threshold.normalize(RawVerticalInput::ScrollDelta(0.0)),
            NormalizedVerticalInput::Accumulating
        );
    }
}
