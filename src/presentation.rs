//! Pure presentation models and the bounded reconciliation state machine.
//!
//! This module contains no ECS, `AppKit`, `SkyLight`, or native-effect dependency.
//! It models the facts described by ADR 0023 as values and accepts all time as
//! an explicit, caller-provided [`Duration`]. Tests therefore drive a virtual
//! clock rather than wall-clock timers.
//!
//! [`AxisFit`] remains a projection fact. Carrying one in a [`FrameWrite`]
//! never changes the write's [`IntentAuthority`]: a presentation-only write
//! remains presentation-only, while an authored write keeps its field-bound
//! alignment gate.

#![allow(
    dead_code,
    reason = "the pure presentation slice is tested before runtime integration"
)]

use std::collections::BTreeMap;
use std::time::Duration;

use crate::axis_fit::AxisFit;

/// Stable identity of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColumnId(pub u32);

/// Stable identity of a stack item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackItemId(pub u64);

/// Stable identity of one native window key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowKey(pub u64);

/// Identity of one native window incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowIncarnation(pub u64);

/// Identity of one native Space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NativeSpace(pub u64);

/// Identity of an accepted authored edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EditId(pub u64);

/// A monotonic identity for one column presentation candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PresentationGeneration(u64);

impl PresentationGeneration {
    /// The generation assigned to a newly created column presentation.
    pub const INITIAL: Self = Self(0);

    /// Returns the numeric generation for diagnostics.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    fn checked_next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

/// The generation and attempt of a frame write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WriteGeneration {
    /// The presentation generation that authorized this write.
    pub presentation_generation: PresentationGeneration,
    /// One-based native frame attempt within that generation.
    pub attempt: u32,
}

impl WriteGeneration {
    /// Returns a retry generation with the next attempt number.
    #[must_use]
    pub fn retry(self) -> Option<Self> {
        self.attempt.checked_add(1).map(|attempt| Self {
            presentation_generation: self.presentation_generation,
            attempt,
        })
    }
}

/// One axis of a pure frame rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotPoint {
    /// Horizontal slot coordinate.
    pub x: i64,
    /// Vertical slot coordinate.
    pub y: i64,
}

/// A pure frame rectangle in integer slot coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRect {
    /// Top-left origin.
    pub origin: SlotPoint,
    /// Non-negative width.
    pub width: i64,
    /// Non-negative height.
    pub height: i64,
}

impl SlotRect {
    /// Returns whether two observations differ by no more than one point on
    /// every edge, matching the existing frame readback tolerance.
    #[must_use]
    pub fn matches_with_tolerance(self, other: Self) -> bool {
        self.origin.x.abs_diff(other.origin.x) <= 1
            && self.origin.y.abs_diff(other.origin.y) <= 1
            && self.width.abs_diff(other.width) <= 1
            && self.height.abs_diff(other.height) <= 1
    }
}

/// The expected native identity and frame for one presentation write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationTarget {
    /// Native window key.
    pub window: WindowKey,
    /// Native window incarnation.
    pub incarnation: WindowIncarnation,
    /// Native Space.
    pub native_space: NativeSpace,
    /// Desired frame.
    pub frame: SlotRect,
}

/// A frame observation returned by a native readback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameObservation {
    /// Native window key.
    pub window: WindowKey,
    /// Native window incarnation.
    pub incarnation: WindowIncarnation,
    /// Native Space.
    pub native_space: NativeSpace,
    /// Observed frame.
    pub frame: SlotRect,
}

impl FrameObservation {
    /// Builds an observation for an expected target.
    #[must_use]
    pub const fn from_target(target: PresentationTarget) -> Self {
        Self {
            window: target.window,
            incarnation: target.incarnation,
            native_space: target.native_space,
            frame: target.frame,
        }
    }

    /// Returns whether this observation still names the expected surface and
    /// incarnation.
    #[must_use]
    pub fn has_target_identity(self, target: PresentationTarget) -> bool {
        self.window == target.window
            && self.incarnation == target.incarnation
            && self.native_space == target.native_space
    }
}

/// Why a column remembered an item as its local selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionReason {
    /// Existing presentation memory.
    Remembered,
    /// Confirmed native focus visited the item.
    ConfirmedFocusVisit,
    /// Deck navigation selected the item.
    DeckStep,
    /// The first eligible item replaced an ineligible selection.
    FirstEligibleFallback,
}

/// Each column's independent remembered selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSelection {
    /// The remembered item, if the column has one.
    pub item: Option<StackItemId>,
    /// Why the item is selected.
    pub reason: SelectionReason,
}

impl ColumnSelection {
    /// Builds a remembered selection.
    #[must_use]
    pub const fn remembered(item: StackItemId) -> Self {
        Self {
            item: Some(item),
            reason: SelectionReason::Remembered,
        }
    }

    /// Builds a `DeckStep` selection.
    #[must_use]
    pub const fn deck_step(item: StackItemId) -> Self {
        Self {
            item: Some(item),
            reason: SelectionReason::DeckStep,
        }
    }
}

/// Axes on which one item's effective frame exceeds its viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OversizedAxes {
    /// The horizontal effective frame exceeds the whole strip viewport.
    pub horizontal: bool,
    /// The vertical effective frame exceeds the column viewport.
    pub vertical: bool,
}

impl OversizedAxes {
    /// Returns whether either axis is oversized.
    #[must_use]
    pub const fn any(self) -> bool {
        self.horizontal || self.vertical
    }
}

/// Column-wide presentation facts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnPresentationSummary {
    /// One effective column width exceeds the whole strip viewport.
    pub has_oversized_horizontal: bool,
    /// At least one constraint participant is vertically oversized.
    pub has_oversized_vertical: bool,
}

/// The current local active item and its completeness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivePresentation {
    /// The active stack item, if any.
    pub item: Option<StackItemId>,
    /// Whether that item's own effective frame is complete.
    pub completeness: ActiveCompleteness,
}

impl ActivePresentation {
    /// Returns an active presentation with no item.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            item: None,
            completeness: ActiveCompleteness::Complete,
        }
    }

    /// Derives item completeness from that item's own two axis fits.
    ///
    /// Column-wide oversized facts are intentionally not inputs here. A
    /// different item being oversized cannot make this item incomplete.
    #[must_use]
    pub fn from_item_fits(item: StackItemId, horizontal: AxisFit, vertical: AxisFit) -> Self {
        let axes = OversizedAxes {
            horizontal: horizontal == AxisFit::Oversized,
            vertical: vertical == AxisFit::Oversized,
        };
        let completeness = if axes.any() {
            ActiveCompleteness::Incomplete { axes }
        } else {
            ActiveCompleteness::Complete
        };
        Self {
            item: Some(item),
            completeness,
        }
    }
}

/// The completeness of the locally active item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveCompleteness {
    /// The item's effective frame is fully inside its viewport.
    Complete,
    /// The item's effective frame exceeds the named axes.
    Incomplete {
        /// The item's own oversized axes.
        axes: OversizedAxes,
    },
}

/// Summarizes column-wide oversized facts.
///
/// `column_width_exceeds_strip_viewport` is already the result of comparing one
/// effective column width with the whole strip viewport. It is not the result
/// of comparing an item with its current column slot.
#[must_use]
pub fn summarize_column(
    column_width_exceeds_strip_viewport: bool,
    participant_vertical_fits: &[AxisFit],
) -> ColumnPresentationSummary {
    ColumnPresentationSummary {
        has_oversized_horizontal: column_width_exceeds_strip_viewport,
        has_oversized_vertical: participant_vertical_fits.contains(&AxisFit::Oversized),
    }
}

/// The globally confirmed active item, derived only from native focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusedActive {
    /// The containing column.
    pub column: ColumnId,
    /// The focused stack item.
    pub item: StackItemId,
    /// The observed native focus.
    pub confirmed_focus: WindowKey,
}

/// One confirmed native focus observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusResult {
    /// Native focus matches a tracked item and surface.
    Matching {
        /// Containing column.
        column: ColumnId,
        /// Focused item.
        item: StackItemId,
        /// Eligible native surface.
        surface: WindowKey,
        /// Native surface incarnation.
        incarnation: WindowIncarnation,
        /// The confirmed focus value.
        confirmed_focus: WindowKey,
    },
    /// Native focus belongs to some other or untracked target.
    Conflicting {
        /// The observed focus.
        confirmed_focus: WindowKey,
    },
    /// This readback observed no trustworthy focus.
    Missing,
}

/// A focus transaction that still needs one native submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusRequest {
    /// Current presentation generation.
    pub generation: PresentationGeneration,
    /// Expected column.
    pub column: ColumnId,
    /// Expected item.
    pub item: StackItemId,
    /// Expected native surface.
    pub surface: WindowKey,
    /// Expected native surface incarnation.
    pub incarnation: WindowIncarnation,
    /// Native submissions consumed by this request.
    pub native_submissions: u32,
}

/// Why a stable presentation is not complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingCause {
    /// Missing, malformed, or unusable native constraint evidence.
    NativeEvidenceUnknown,
    /// The 250 ms presentation quiet window has not elapsed.
    SettleWindow,
    /// The current generation owns bounded frame work.
    FrameInFlight,
    /// The current generation owns one submitted focus handoff.
    FocusInFlight,
    /// Overview is active and has suspended presentation effects.
    OverviewActive,
}

/// Why presentation is frozen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockedCause {
    /// A known native constraint interval is inverted.
    ConstraintConflict,
    /// A required constraint shape is unsupported or coupled.
    UnsupportedConstraint,
    /// Checked projection or frame conversion failed.
    Unrepresentable,
    /// A native target or focus submission was definitively refused.
    PresentationRefused,
    /// The bounded frame/focus budget ended without confirming presentation.
    PresentationUnconfirmed,
}

/// The last fully stable presentation for one candidate generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StablePresentation {
    /// The generation that produced this presentation.
    pub generation: PresentationGeneration,
    /// Stable column summary.
    pub summary: ColumnPresentationSummary,
    /// Stable local active presentation.
    pub active: ActivePresentation,
    /// Native frames observed for that stable presentation.
    pub frames: Vec<FrameObservation>,
}

/// The last trusted native frames, independent of the latest derived target.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StableNativePresentation {
    /// Last trusted native observations.
    pub frames: Vec<FrameObservation>,
}

/// A column's stable presentation settlement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentationSettlement {
    /// The current generation has fully settled.
    Settled {
        /// Settled generation.
        generation: PresentationGeneration,
        /// Published stable presentation.
        stable: StablePresentation,
    },
    /// The current generation is still in progress or cannot start a target.
    Pending {
        /// Last stable presentation, when one exists.
        stable: Option<StablePresentation>,
        /// Why presentation is not settled.
        reason: PendingCause,
    },
    /// Hard failure; new effects are frozen.
    Blocked {
        /// Last trusted native frames.
        stable_native: StableNativePresentation,
        /// Why effects are frozen.
        reason: BlockedCause,
    },
}

/// Why a transaction ended without settling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransactionFailure {
    /// No target could be derived.
    TargetUnavailable,
    /// A native target or focus submission was refused.
    PresentationRefused,
    /// The bounded budget ended without confirmation.
    PresentationUnconfirmed,
    /// A newer generation replaced this transaction.
    Superseded(InvalidationCause),
    /// Overview deferred effects.
    Deferred,
    /// The transaction was explicitly cancelled.
    Cancelled,
}

/// The independent write transaction stage for a column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransactionPhase {
    /// Selecting a target and waiting for the quiet window.
    Selecting {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Current local selection.
        selection: ColumnSelection,
    },
    /// Target is derivable; no native write has been issued yet.
    Applying {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Authority retained by every write and retry in this generation.
        authority: IntentAuthority,
    },
    /// Native frame writes are in progress.
    AwaitingFrame {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Current write generation per window.
        writes: BTreeMap<WindowKey, WriteGeneration>,
        /// Native frame attempts issued.
        attempts: u32,
    },
    /// Frames are stable and the one permitted focus submission is pending.
    AwaitingFocus {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Expected item.
        expected_item: StackItemId,
        /// Expected native surface.
        expected_surface: WindowKey,
    },
    /// Transaction completed.
    Settled {
        /// Settled generation.
        generation: PresentationGeneration,
    },
    /// Transaction failed.
    Failed {
        /// Failed generation.
        generation: PresentationGeneration,
        /// Failure reason.
        reason: TransactionFailure,
    },
}

/// An input whose change ends the old presentation generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidationCause {
    /// Viewport identity or extent changed.
    Viewport,
    /// Trusted constraint evidence changed.
    Constraint,
    /// Presentation or constraint participants changed.
    Participant,
    /// Native surface or incarnation changed.
    Incarnation,
    /// Overview started.
    OverviewStarted,
    /// Overview ended.
    OverviewEnded,
}

/// A native frame attempt outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameWriteResult {
    /// The target accepted the write.
    Applied,
    /// The target definitively refused the write.
    Refused,
}

/// One native frame readback result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameReadbackResult {
    /// An observed frame was returned.
    Observed(FrameObservation),
    /// No trustworthy sample was available.
    Missing,
    /// The target refused or could not perform the readback.
    Refused,
}

/// Why an explicit transaction was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelReason {
    /// A caller cancelled the transaction.
    User,
    /// A replacement transaction superseded it.
    Superseded,
    /// Overview or Space policy deferred it.
    Deferred,
}

/// Pure inputs accepted by the column transaction state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationEvent {
    /// A native frame write was acknowledged or refused.
    FrameWrite {
        /// Generation of the write.
        generation: PresentationGeneration,
        /// Exact write generation.
        write: WriteGeneration,
        /// Native outcome.
        result: FrameWriteResult,
    },
    /// A frame readback probe completed.
    FrameReadback {
        /// Generation of the write.
        generation: PresentationGeneration,
        /// Exact write generation.
        write: WriteGeneration,
        /// Native readback outcome.
        result: FrameReadbackResult,
    },
    /// A focus readback probe completed.
    FocusReadback {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Native focus result.
        result: FocusResult,
    },
    /// A virtual-clock timeout notification.
    Timeout {
        /// Transaction generation.
        generation: PresentationGeneration,
    },
    /// Cancellation of the active transaction.
    Cancel {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Cancellation reason.
        reason: CancelReason,
    },
    /// An input invalidation that creates a new generation.
    ReplaceGeneration {
        /// The changed input.
        cause: InvalidationCause,
    },
}

/// A rejection from the pure transaction state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionRejection {
    /// Blocked columns require a valid new generation or explicit retry.
    Blocked(BlockedCause),
    /// Only `Blocked(PresentationUnconfirmed)` accepts explicit retry.
    ExplicitRetryRequired,
    /// A current write/focus transaction rejects a second target.
    TransactionActive,
    /// Overview suspends new effects.
    OverviewActive,
    /// The event names an older generation.
    StaleGeneration {
        /// Current generation.
        expected: PresentationGeneration,
        /// Event generation.
        received: PresentationGeneration,
    },
    /// The event names an old write attempt.
    StaleWrite {
        /// Current write attempt.
        expected: u32,
        /// Event attempt.
        received: u32,
    },
    /// No frame write can be issued in this phase.
    NotApplying,
    /// The event is not valid in the current transaction phase.
    WrongPhase,
    /// The frame attempt has not reached its next readback probe.
    ReadbackTooEarly,
    /// All allowed probes for this attempt were consumed.
    ProbeBudgetExhausted,
    /// A readback arrived before the write was acknowledged.
    WriteNotApplied,
    /// The generation counter could not advance.
    GenerationExhausted,
}

/// A pure instruction for the runtime: emit this effect, but perform no work
/// inside this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentationEffect {
    /// No external effect. State may still have changed.
    None,
    /// The quiet window elapsed and a frame write may now be issued.
    ReadyToApply,
    /// One bounded frame retry may be issued for the same generation.
    FrameRetry(FrameWrite),
    /// Exactly one native focus submission is permitted for this generation.
    FocusSubmission(FocusRequest),
    /// Native confirmed focus now defines the global focused-active item.
    FocusedActive(FocusedActive),
    /// Presentation settled without native effects beyond bounded readbacks.
    Settled,
    /// Presentation is blocked and all new effects are frozen.
    Blocked(BlockedCause),
    /// The old generation was cancelled and its completions are now stale.
    GenerationInvalidated {
        /// Replaced generation.
        previous: PresentationGeneration,
        /// New generation.
        current: PresentationGeneration,
    },
    /// The current transaction was cancelled without being replaced.
    Cancelled,
}

/// The five bounded timeout inputs from ADR 0023.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationBudget {
    /// Required quiet interval before applying a derived target.
    pub settle_quiet: Duration,
    /// Maximum native frame attempts in one generation.
    pub frame_native_attempts: u32,
    /// Frame readback probes relative to each attempt's write.
    pub frame_readback_offsets: [Duration; 3],
    /// Maximum native focus submissions in one generation.
    pub focus_native_submissions: u32,
    /// Focus readback probes relative to the submitted focus request.
    pub focus_readback_offsets: [Duration; 3],
    /// Required stability interval between two conflicting focus samples.
    pub focus_conflict_stability: Duration,
}

impl Default for PresentationBudget {
    fn default() -> Self {
        Self {
            settle_quiet: Duration::from_millis(250),
            frame_native_attempts: 3,
            frame_readback_offsets: [
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(5),
            ],
            focus_native_submissions: 1,
            focus_readback_offsets: [
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(5),
            ],
            focus_conflict_stability: Duration::from_millis(250),
        }
    }
}

/// Fields that an authored edit may own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldBinding {
    /// Authored width intent.
    Width,
    /// Authored height policy.
    HeightPolicy,
    /// Authored stack-item height weight.
    HeightWeight,
    /// Authored stack membership.
    Membership,
}

/// A non-empty set of authored field bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldBindings(u8);

impl FieldBindings {
    /// Creates a non-empty binding set.
    #[must_use]
    pub fn new(fields: &[FieldBinding]) -> Option<Self> {
        let mut bits = 0_u8;
        for field in fields {
            bits |= match field {
                FieldBinding::Width => 1 << 0,
                FieldBinding::HeightPolicy => 1 << 1,
                FieldBinding::HeightWeight => 1 << 2,
                FieldBinding::Membership => 1 << 3,
            };
        }
        (bits != 0).then_some(Self(bits))
    }

    const fn contains_width(self) -> bool {
        self.0 & (1 << 0) != 0
    }

    const fn contains_height_weight(self) -> bool {
        self.0 & (1 << 2) != 0
    }

    const fn contains_height_policy(self) -> bool {
        self.0 & (1 << 1) != 0
    }
}

/// An adopted or authored intent with non-empty field ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthoredIntent {
    /// The authored edit.
    pub edit: EditId,
    /// Fields still owned by this edit.
    pub fields: FieldBindings,
}

impl AuthoredIntent {
    /// Builds an authored intent with at least one field binding.
    #[must_use]
    pub fn new(edit: EditId, fields: &[FieldBinding]) -> Option<Self> {
        FieldBindings::new(fields).map(|fields| Self { edit, fields })
    }
}

/// Authority to touch authored intent after a frame failure.
///
/// This is deliberately independent of [`TargetDerivation`] and the projection
/// chain. An [`AxisFit`] can explain a target but cannot manufacture authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentAuthority {
    /// An accepted edit that still owns the named fields.
    Authored {
        /// Authored edit identity.
        edit: EditId,
        /// Non-empty fields still owned by the edit.
        fields: FieldBindings,
    },
    /// Presentation-derived work with no authored field ownership.
    PresentationOnly {
        /// Generation authorized for bounded presentation work.
        presentation_generation: PresentationGeneration,
    },
}

/// The source requested for a new target. The column binds the current
/// generation only after it accepts and increments the generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetAuthority {
    /// Preserve an authored edit and its field ownership.
    Authored(AuthoredIntent),
    /// New presentation-only work for the new generation.
    PresentationOnly,
}

/// Why a target was derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetDerivation {
    /// Projection from an authored layout edit.
    AuthoredProjection,
    /// Deck geometry or active selection.
    DeckProjection,
    /// A non-authored constraint refresh.
    ConstraintRefresh,
    /// Native raise/focus work.
    FocusRaise,
}

/// One `AxisFit` decision retained for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisFitStep {
    /// Available slot extent.
    pub available: i64,
    /// Authored requested extent.
    pub requested: i64,
    /// Effective extent, if one was derivable.
    pub effective: Option<i64>,
    /// The resulting classification.
    pub fit: AxisFit,
}

/// A field-bound authored alignment write. This value requests no native
/// effect; it only proves that the authority and field gate were both present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignmentWrite {
    /// The still-owning authored edit.
    pub edit: EditId,
    /// The field selected by the call-site marker.
    pub field: FieldBinding,
    /// The value supplied to the alignment helper.
    pub value: i64,
}

/// Typestate gate for column-width alignment.
#[derive(Clone, Copy, Debug)]
pub struct ColumnWidthAlignment<'a> {
    edit: EditId,
    _authority: &'a IntentAuthority,
}

/// Typestate gate for stack-item height alignment.
#[derive(Clone, Copy, Debug)]
pub struct StackItemHeightAlignment<'a> {
    edit: EditId,
    _authority: &'a IntentAuthority,
}

/// Typestate gate for height-weight alignment.
#[derive(Clone, Copy, Debug)]
pub struct HeightWeightAlignment<'a> {
    edit: EditId,
    _authority: &'a IntentAuthority,
}

impl IntentAuthority {
    /// Returns a column-width alignment gate only for authored authority that
    /// still owns the width field.
    #[must_use]
    pub fn column_width_alignment(&self) -> Option<ColumnWidthAlignment<'_>> {
        match self {
            Self::Authored { edit, fields } if fields.contains_width() => {
                Some(ColumnWidthAlignment {
                    edit: *edit,
                    _authority: self,
                })
            }
            Self::Authored { .. } | Self::PresentationOnly { .. } => None,
        }
    }

    /// Returns a stack height alignment gate only for authored authority that
    /// still owns height policy or weight.
    #[must_use]
    pub fn stack_item_height_alignment(&self) -> Option<StackItemHeightAlignment<'_>> {
        match self {
            Self::Authored { edit, fields }
                if fields.contains_height_policy() || fields.contains_height_weight() =>
            {
                Some(StackItemHeightAlignment {
                    edit: *edit,
                    _authority: self,
                })
            }
            Self::Authored { .. } | Self::PresentationOnly { .. } => None,
        }
    }

    /// Returns a height-weight alignment gate only for authored authority that
    /// still owns the weight field.
    #[must_use]
    pub fn height_weight_alignment(&self) -> Option<HeightWeightAlignment<'_>> {
        match self {
            Self::Authored { edit, fields } if fields.contains_height_weight() => {
                Some(HeightWeightAlignment {
                    edit: *edit,
                    _authority: self,
                })
            }
            Self::Authored { .. } | Self::PresentationOnly { .. } => None,
        }
    }
}

/// Pure authored alignment helper. A presentation-only write cannot construct
/// the required gate, so this API is not callable for that authority.
#[must_use]
pub fn align_column_width(gate: ColumnWidthAlignment<'_>, width: i64) -> AlignmentWrite {
    AlignmentWrite {
        edit: gate.edit,
        field: FieldBinding::Width,
        value: width,
    }
}

/// Pure authored height-alignment helper.
#[must_use]
pub fn align_stack_item_height(gate: StackItemHeightAlignment<'_>, height: i64) -> AlignmentWrite {
    AlignmentWrite {
        edit: gate.edit,
        field: FieldBinding::HeightPolicy,
        value: height,
    }
}

/// Pure authored height-weight helper.
#[must_use]
pub fn set_height_weight_for_alignment(
    gate: HeightWeightAlignment<'_>,
    weight: i64,
) -> AlignmentWrite {
    AlignmentWrite {
        edit: gate.edit,
        field: FieldBinding::HeightWeight,
        value: weight,
    }
}

/// A generation-bound native frame write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameWrite {
    /// Presentation generation.
    pub presentation_generation: PresentationGeneration,
    /// Exact write and attempt identity.
    pub write_generation: WriteGeneration,
    /// Authority inherited from the target.
    authority: IntentAuthority,
    /// How the target was derived.
    pub derivation: TargetDerivation,
    /// `AxisFit` decisions retained without changing authority.
    pub projection_chain: Vec<AxisFitStep>,
    /// Exact expected native target.
    pub target: PresentationTarget,
}

impl FrameWrite {
    /// Returns the authority that readback and retry must preserve.
    #[must_use]
    pub const fn intent_authority(&self) -> &IntentAuthority {
        &self.authority
    }

    /// Retries the same generation and authority with exactly the next attempt.
    #[must_use]
    pub fn retry(&self, attempt: u32) -> Option<Self> {
        (attempt == self.write_generation.attempt.checked_add(1)?).then(|| Self {
            presentation_generation: self.presentation_generation,
            write_generation: WriteGeneration {
                presentation_generation: self.presentation_generation,
                attempt,
            },
            authority: self.authority,
            derivation: self.derivation,
            projection_chain: self.projection_chain.clone(),
            target: self.target,
        })
    }
}

/// The derived values and target associated with one selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationCandidate {
    /// Column-wide facts.
    pub summary: ColumnPresentationSummary,
    /// Local active item and completeness.
    pub active: ActivePresentation,
    /// Native target for the candidate.
    pub target: PresentationTarget,
    /// Target derivation.
    pub derivation: TargetDerivation,
    /// `AxisFit` decisions retained by the resulting write.
    pub projection_chain: Vec<AxisFitStep>,
}

/// A request to replace the column's remembered presentation target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRequest {
    /// Independent local selection.
    pub selection: ColumnSelection,
    /// Derived summary, active, and target.
    pub candidate: PresentationCandidate,
    /// Whether this transaction explicitly requests a focus handoff.
    pub request_focus: bool,
    /// Authority source for the resulting write.
    pub authority: TargetAuthority,
}

#[derive(Clone, Copy, Debug)]
struct FrameAttempt {
    write: WriteGeneration,
    started_at: Duration,
    applied: bool,
    next_probe: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FocusExpectation {
    column: ColumnId,
    item: StackItemId,
    surface: WindowKey,
    incarnation: WindowIncarnation,
}

#[derive(Clone, Copy, Debug)]
struct FocusAttempt {
    expectation: FocusExpectation,
    submitted_at: Duration,
    next_probe: usize,
    first_conflict_at: Option<Duration>,
}

/// One column's pure presentation state.
///
/// The settlement and transaction are independent values. In particular,
/// `Pending(FrameInFlight)` can coexist with `AwaitingFrame` so the transaction
/// may perform its own retry/readback work, and never appears as a phase.
#[derive(Clone, Debug)]
pub struct ColumnPresentation {
    /// Column identity.
    pub column: ColumnId,
    /// Independent local remembered selection.
    pub selection: ColumnSelection,
    /// Latest derived column-wide facts.
    pub summary: ColumnPresentationSummary,
    /// Latest local active presentation.
    pub active: ActivePresentation,
    /// Stable settlement, independent of the transaction phase.
    pub settlement: PresentationSettlement,
    /// Current transaction phase.
    pub transaction: TransactionPhase,

    generation: PresentationGeneration,
    budget: PresentationBudget,
    candidate: Option<PresentationCandidate>,
    requested_focus: bool,
    authority: Option<IntentAuthority>,
    quiet_since: Option<Duration>,
    frame_attempt: Option<FrameAttempt>,
    focus_attempt: Option<FocusAttempt>,
    stable: Option<StablePresentation>,
    stable_native: StableNativePresentation,
    last_frame_observation: Option<FrameObservation>,
    last_focused_active: Option<FocusedActive>,
    failed_focus_expectation: Option<FocusExpectation>,
}

impl ColumnPresentation {
    /// Creates a column with unknown native evidence and no remembered item.
    #[must_use]
    pub fn new(column: ColumnId, budget: PresentationBudget) -> Self {
        let generation = PresentationGeneration::INITIAL;
        let selection = ColumnSelection {
            item: None,
            reason: SelectionReason::FirstEligibleFallback,
        };
        Self {
            column,
            selection,
            summary: ColumnPresentationSummary::default(),
            active: ActivePresentation::empty(),
            settlement: PresentationSettlement::Pending {
                stable: None,
                reason: PendingCause::NativeEvidenceUnknown,
            },
            transaction: TransactionPhase::Selecting {
                generation,
                selection,
            },
            generation,
            budget,
            candidate: None,
            requested_focus: false,
            authority: None,
            quiet_since: None,
            frame_attempt: None,
            focus_attempt: None,
            stable: None,
            stable_native: StableNativePresentation::default(),
            last_frame_observation: None,
            last_focused_active: None,
            failed_focus_expectation: None,
        }
    }

    /// Returns the current presentation generation.
    #[must_use]
    pub const fn generation(&self) -> PresentationGeneration {
        self.generation
    }

    /// Returns the injected budget.
    #[must_use]
    pub const fn budget(&self) -> &PresentationBudget {
        &self.budget
    }

    /// Returns the latest observed frame, including observations that arrived
    /// after a block or a generation replacement.
    #[must_use]
    pub const fn last_frame_observation(&self) -> Option<FrameObservation> {
        self.last_frame_observation
    }

    /// Returns the last trusted stable native frames.
    #[must_use]
    pub const fn stable_native(&self) -> &StableNativePresentation {
        &self.stable_native
    }

    /// Returns the last confirmed focus projected for this column.
    #[must_use]
    pub const fn focused_active(&self) -> Option<FocusedActive> {
        self.last_focused_active
    }

    /// Begins a new target generation.
    ///
    /// A blocked column rejects this entry point. It must receive either an
    /// explicit retry after `PresentationUnconfirmed` or an invalidation that
    /// establishes a valid new generation first.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::Blocked`] while effects are frozen,
    /// [`TransitionRejection::TransactionActive`] while a write or focus
    /// transaction owns the column, or [`TransitionRejection::GenerationExhausted`]
    /// if the monotonic generation cannot advance.
    pub fn begin_target(
        &mut self,
        request: TargetRequest,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        if let PresentationSettlement::Pending {
            reason: PendingCause::OverviewActive,
            ..
        } = self.settlement
        {
            return Err(TransitionRejection::OverviewActive);
        }
        if matches!(
            self.transaction,
            TransactionPhase::Applying { .. }
                | TransactionPhase::AwaitingFrame { .. }
                | TransactionPhase::AwaitingFocus { .. }
        ) {
            return Err(TransitionRejection::TransactionActive);
        }
        self.start_target(request, now)
    }

    /// Explicitly retries an unconfirmed presentation after its budget ended.
    ///
    /// A timer or late completion cannot call this recovery path implicitly.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::ExplicitRetryRequired`] unless the column
    /// is blocked specifically for [`BlockedCause::PresentationUnconfirmed`].
    pub fn retry_explicit(
        &mut self,
        request: TargetRequest,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if !matches!(
            self.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationUnconfirmed,
                ..
            }
        ) {
            return Err(TransitionRejection::ExplicitRetryRequired);
        }
        self.start_target(request, now)
    }

    fn start_target(
        &mut self,
        request: TargetRequest,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let next = self
            .generation
            .checked_next()
            .ok_or(TransitionRejection::GenerationExhausted)?;
        let authority = match request.authority {
            TargetAuthority::Authored(intent) => IntentAuthority::Authored {
                edit: intent.edit,
                fields: intent.fields,
            },
            TargetAuthority::PresentationOnly => IntentAuthority::PresentationOnly {
                presentation_generation: next,
            },
        };

        self.generation = next;
        self.selection = request.selection;
        self.summary = request.candidate.summary;
        self.active = request.candidate.active;
        self.candidate = Some(request.candidate);
        self.requested_focus = request.request_focus;
        self.authority = Some(authority);
        self.transaction = TransactionPhase::Selecting {
            generation: next,
            selection: self.selection,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: PendingCause::SettleWindow,
        };
        self.quiet_since = Some(now);
        self.frame_attempt = None;
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        Ok(PresentationEffect::None)
    }

    /// Marks native evidence unknown and starts a fresh generation with no
    /// executable target. This models the hard Pending state: no write is
    /// possible until new evidence creates a valid target generation.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::GenerationExhausted`] if the generation
    /// cannot advance.
    pub fn mark_native_evidence_unknown(
        &mut self,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let previous = self.generation;
        let current = previous
            .checked_next()
            .ok_or(TransitionRejection::GenerationExhausted)?;
        self.generation = current;
        self.candidate = None;
        self.authority = None;
        self.quiet_since = None;
        self.frame_attempt = None;
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        self.transaction = TransactionPhase::Selecting {
            generation: current,
            selection: self.selection,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: PendingCause::NativeEvidenceUnknown,
        };
        Ok(PresentationEffect::GenerationInvalidated { previous, current })
    }

    /// Issues the first frame write for an `Applying` target.
    ///
    /// `now` starts the current attempt's bounded readback clock.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::NotApplying`] unless the quiet window has
    /// elapsed and the transaction is in `Applying`.
    pub fn issue_frame_write(&mut self, now: Duration) -> Result<FrameWrite, TransitionRejection> {
        let TransactionPhase::Applying {
            generation,
            authority,
        } = self.transaction
        else {
            return Err(TransitionRejection::NotApplying);
        };
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::NotApplying)?;
        let write_generation = WriteGeneration {
            presentation_generation: generation,
            attempt: 1,
        };
        let write = FrameWrite {
            presentation_generation: generation,
            write_generation,
            authority,
            derivation: candidate.derivation,
            projection_chain: candidate.projection_chain.clone(),
            target: candidate.target,
        };
        let mut writes = BTreeMap::new();
        writes.insert(candidate.target.window, write_generation);
        self.transaction = TransactionPhase::AwaitingFrame {
            generation,
            writes,
            attempts: 1,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: PendingCause::FrameInFlight,
        };
        self.frame_attempt = Some(FrameAttempt {
            write: write_generation,
            started_at: now,
            applied: false,
            next_probe: 0,
        });
        Ok(write)
    }

    /// Advances the virtual clock or delivers a bounded timeout.
    ///
    /// The same event advances the initial 250 ms quiet window, frame attempts,
    /// and the submitted focus timeout. It never uses wall-clock time.
    ///
    /// # Errors
    ///
    /// Returns a generation or phase rejection when the event cannot belong to
    /// the current transaction.
    pub fn timeout(
        &mut self,
        generation: PresentationGeneration,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.ensure_generation(generation)?;
        match self.transaction {
            TransactionPhase::Selecting { .. } => Ok(self.advance_quiet_window(now)),
            TransactionPhase::AwaitingFrame { .. } => self.timeout_frame(now),
            TransactionPhase::AwaitingFocus { .. } => self.timeout_focus(now),
            TransactionPhase::Applying { .. }
            | TransactionPhase::Settled { .. }
            | TransactionPhase::Failed { .. } => Ok(PresentationEffect::None),
        }
    }

    fn advance_quiet_window(&mut self, now: Duration) -> PresentationEffect {
        if !matches!(
            self.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::SettleWindow,
                ..
            }
        ) {
            return PresentationEffect::None;
        }
        let Some(since) = self.quiet_since else {
            return PresentationEffect::None;
        };
        if now.saturating_sub(since) < self.budget.settle_quiet {
            return PresentationEffect::None;
        }
        let Some(authority) = self.authority else {
            return PresentationEffect::None;
        };
        let generation = self.generation;
        self.transaction = TransactionPhase::Applying {
            generation,
            authority,
        };
        PresentationEffect::ReadyToApply
    }

    fn timeout_frame(&mut self, now: Duration) -> Result<PresentationEffect, TransitionRejection> {
        let Some(attempt) = self.frame_attempt else {
            return Err(TransitionRejection::WrongPhase);
        };
        let final_offset = *self
            .budget
            .frame_readback_offsets
            .last()
            .ok_or(TransitionRejection::WrongPhase)?;
        if now.saturating_sub(attempt.started_at) < final_offset {
            return Ok(PresentationEffect::None);
        }

        let TransactionPhase::AwaitingFrame {
            generation,
            attempts,
            ..
        } = self.transaction
        else {
            return Err(TransitionRejection::WrongPhase);
        };
        if attempts < self.budget.frame_native_attempts {
            let next_attempt = attempts
                .checked_add(1)
                .ok_or(TransitionRejection::GenerationExhausted)?;
            let mut retry = self
                .current_frame_write()?
                .retry(next_attempt)
                .ok_or(TransitionRejection::GenerationExhausted)?;
            retry.write_generation.presentation_generation = generation;
            let write_generation = retry.write_generation;
            let mut next_writes = BTreeMap::new();
            next_writes.insert(retry.target.window, write_generation);
            self.transaction = TransactionPhase::AwaitingFrame {
                generation,
                writes: next_writes,
                attempts: next_attempt,
            };
            self.frame_attempt = Some(FrameAttempt {
                write: write_generation,
                started_at: now,
                applied: false,
                next_probe: 0,
            });
            return Ok(PresentationEffect::FrameRetry(retry));
        }

        Ok(self.fail(
            TransactionFailure::PresentationUnconfirmed,
            BlockedCause::PresentationUnconfirmed,
        ))
    }

    fn timeout_focus(&mut self, now: Duration) -> Result<PresentationEffect, TransitionRejection> {
        let Some(attempt) = self.focus_attempt else {
            return Err(TransitionRejection::WrongPhase);
        };
        let final_offset = *self
            .budget
            .focus_readback_offsets
            .last()
            .ok_or(TransitionRejection::WrongPhase)?;
        if now.saturating_sub(attempt.submitted_at) < final_offset {
            return Ok(PresentationEffect::None);
        }
        let expectation = attempt.expectation;
        self.failed_focus_expectation = Some(expectation);
        Ok(self.fail(
            TransactionFailure::PresentationUnconfirmed,
            BlockedCause::PresentationUnconfirmed,
        ))
    }

    /// Consumes one pure event.
    ///
    /// Readbacks that are late, stale, or blocked are reduced to observation
    /// updates. They never complete a different generation or unlock retry.
    ///
    /// # Errors
    ///
    /// Returns a typed rejection when the event is not part of the current
    /// generation or phase.
    pub fn handle(
        &mut self,
        event: PresentationEvent,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        match event {
            PresentationEvent::FrameWrite {
                generation,
                write,
                result,
            } => self.handle_frame_write(generation, write, result),
            PresentationEvent::FrameReadback {
                generation,
                write,
                result,
            } => self.handle_frame_readback(generation, write, result, now),
            PresentationEvent::FocusReadback { generation, result } => {
                self.handle_focus_readback(generation, result, now)
            }
            PresentationEvent::Timeout { generation } => self.timeout(generation, now),
            PresentationEvent::Cancel { generation, reason } => self.cancel(generation, reason),
            PresentationEvent::ReplaceGeneration { cause } => self.replace_generation(cause),
        }
    }

    fn handle_frame_write(
        &mut self,
        generation: PresentationGeneration,
        write: WriteGeneration,
        result: FrameWriteResult,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.ensure_generation(generation)?;
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let Some(attempt) = self.frame_attempt.as_mut() else {
            return Err(TransitionRejection::WrongPhase);
        };
        if attempt.write != write {
            return Err(TransitionRejection::StaleWrite {
                expected: attempt.write.attempt,
                received: write.attempt,
            });
        }
        match result {
            FrameWriteResult::Applied => {
                attempt.applied = true;
                Ok(PresentationEffect::None)
            }
            FrameWriteResult::Refused => Ok(self.fail(
                TransactionFailure::PresentationRefused,
                BlockedCause::PresentationRefused,
            )),
        }
    }

    fn handle_frame_readback(
        &mut self,
        generation: PresentationGeneration,
        write: WriteGeneration,
        result: FrameReadbackResult,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if let FrameReadbackResult::Observed(observation) = result {
            self.last_frame_observation = Some(observation);
        }
        self.ensure_generation(generation)?;
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let Some(attempt) = self.frame_attempt.as_mut() else {
            return Err(TransitionRejection::WrongPhase);
        };
        if attempt.write != write {
            return Err(TransitionRejection::StaleWrite {
                expected: attempt.write.attempt,
                received: write.attempt,
            });
        }
        if !attempt.applied {
            return Err(TransitionRejection::WriteNotApplied);
        }
        consume_probe(
            now.saturating_sub(attempt.started_at),
            &self.budget.frame_readback_offsets,
            &mut attempt.next_probe,
        )?;

        match result {
            FrameReadbackResult::Observed(observation) => {
                let target = self
                    .candidate
                    .as_ref()
                    .ok_or(TransitionRejection::WrongPhase)?
                    .target;
                if !observation.has_target_identity(target)
                    || !observation.frame.matches_with_tolerance(target.frame)
                {
                    return Ok(PresentationEffect::None);
                }
                self.publish_stable_frame(observation, now)
            }
            FrameReadbackResult::Missing => Ok(PresentationEffect::None),
            FrameReadbackResult::Refused => Ok(self.fail(
                TransactionFailure::PresentationRefused,
                BlockedCause::PresentationRefused,
            )),
        }
    }

    fn publish_stable_frame(
        &mut self,
        observation: FrameObservation,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::WrongPhase)?;
        let generation = self.generation;
        let stable = StablePresentation {
            generation,
            summary: candidate.summary,
            active: candidate.active,
            frames: vec![observation],
        };
        self.stable_native.frames.clone_from(&stable.frames);

        if self.requested_focus {
            let target = candidate.target;
            let expectation = FocusExpectation {
                column: self.column,
                item: self.selection.item.ok_or(TransitionRejection::WrongPhase)?,
                surface: target.window,
                incarnation: target.incarnation,
            };
            self.transaction = TransactionPhase::AwaitingFocus {
                generation,
                expected_item: expectation.item,
                expected_surface: expectation.surface,
            };
            self.settlement = PresentationSettlement::Pending {
                stable: self.stable.clone(),
                reason: PendingCause::FocusInFlight,
            };
            self.focus_attempt = Some(FocusAttempt {
                expectation,
                submitted_at: now,
                next_probe: 0,
                first_conflict_at: None,
            });
            self.stable = Some(stable);
            return Ok(PresentationEffect::FocusSubmission(FocusRequest {
                generation,
                column: expectation.column,
                item: expectation.item,
                surface: expectation.surface,
                incarnation: expectation.incarnation,
                native_submissions: self.budget.focus_native_submissions.min(1),
            }));
        }

        self.stable = Some(stable.clone());
        self.transaction = TransactionPhase::Settled { generation };
        self.settlement = PresentationSettlement::Settled { generation, stable };
        Ok(PresentationEffect::Settled)
    }

    fn handle_focus_readback(
        &mut self,
        generation: PresentationGeneration,
        result: FocusResult,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.observe_focus_result(result);

        if let PresentationSettlement::Blocked {
            reason: BlockedCause::PresentationUnconfirmed,
            ..
        } = self.settlement
            && generation == self.generation
            && self
                .failed_focus_expectation
                .is_some_and(|expectation| focus_matches(expectation, result))
        {
            return self.close_late_focus(generation, result);
        }

        self.ensure_generation(generation)?;
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let TransactionPhase::AwaitingFocus { .. } = self.transaction else {
            return Err(TransitionRejection::WrongPhase);
        };
        let Some(attempt) = self.focus_attempt.as_mut() else {
            return Err(TransitionRejection::WrongPhase);
        };
        consume_probe(
            now.saturating_sub(attempt.submitted_at),
            &self.budget.focus_readback_offsets,
            &mut attempt.next_probe,
        )?;

        let expectation = attempt.expectation;
        match result {
            FocusResult::Matching { .. } if focus_matches(expectation, result) => {
                let generation = self.generation;
                let stable = self.stable.clone().ok_or(TransitionRejection::WrongPhase)?;
                self.transaction = TransactionPhase::Settled { generation };
                self.settlement = PresentationSettlement::Settled { generation, stable };
                Ok(PresentationEffect::FocusedActive(
                    self.last_focused_active
                        .ok_or(TransitionRejection::WrongPhase)?,
                ))
            }
            FocusResult::Matching { .. } | FocusResult::Conflicting { .. } => {
                let first_conflict = attempt.first_conflict_at.get_or_insert(now);
                if now.saturating_sub(*first_conflict) >= self.budget.focus_conflict_stability {
                    self.failed_focus_expectation = Some(expectation);
                    return Ok(self.fail(
                        TransactionFailure::PresentationUnconfirmed,
                        BlockedCause::PresentationUnconfirmed,
                    ));
                }
                Ok(PresentationEffect::None)
            }
            FocusResult::Missing => Ok(PresentationEffect::None),
        }
    }

    fn observe_focus_result(&mut self, result: FocusResult) {
        if let FocusResult::Matching {
            column,
            item,
            confirmed_focus,
            ..
        } = result
            && column == self.column
        {
            self.last_focused_active = Some(FocusedActive {
                column,
                item,
                confirmed_focus,
            });
        }
    }

    fn close_late_focus(
        &mut self,
        previous: PresentationGeneration,
        result: FocusResult,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let current = previous
            .checked_next()
            .ok_or(TransitionRejection::GenerationExhausted)?;
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::WrongPhase)?;
        let stable = StablePresentation {
            generation: current,
            summary: candidate.summary,
            active: candidate.active,
            frames: self.stable_native.frames.clone(),
        };
        self.generation = current;
        self.stable = Some(stable.clone());
        self.transaction = TransactionPhase::Settled {
            generation: current,
        };
        self.settlement = PresentationSettlement::Settled {
            generation: current,
            stable,
        };
        self.failed_focus_expectation = None;
        self.focus_attempt = None;
        self.observe_focus_result(result);
        Ok(PresentationEffect::FocusedActive(
            self.last_focused_active
                .ok_or(TransitionRejection::WrongPhase)?,
        ))
    }

    fn cancel(
        &mut self,
        generation: PresentationGeneration,
        reason: CancelReason,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.ensure_generation(generation)?;
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let failure = match reason {
            CancelReason::User | CancelReason::Superseded => TransactionFailure::Cancelled,
            CancelReason::Deferred => TransactionFailure::Deferred,
        };
        self.transaction = TransactionPhase::Failed {
            generation,
            reason: failure,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: if reason == CancelReason::Deferred {
                PendingCause::OverviewActive
            } else {
                PendingCause::NativeEvidenceUnknown
            },
        };
        self.frame_attempt = None;
        self.focus_attempt = None;
        self.quiet_since = None;
        Ok(PresentationEffect::Cancelled)
    }

    fn replace_generation(
        &mut self,
        cause: InvalidationCause,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let previous = self.generation;
        let current = previous
            .checked_next()
            .ok_or(TransitionRejection::GenerationExhausted)?;
        let pending_cause = match cause {
            InvalidationCause::OverviewStarted => PendingCause::OverviewActive,
            InvalidationCause::Viewport
            | InvalidationCause::Constraint
            | InvalidationCause::Participant
            | InvalidationCause::Incarnation
            | InvalidationCause::OverviewEnded => PendingCause::NativeEvidenceUnknown,
        };
        self.generation = current;
        self.candidate = None;
        self.authority = None;
        self.quiet_since = None;
        self.frame_attempt = None;
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        self.transaction = TransactionPhase::Selecting {
            generation: current,
            selection: self.selection,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: pending_cause,
        };
        Ok(PresentationEffect::GenerationInvalidated { previous, current })
    }

    fn fail(
        &mut self,
        transaction_reason: TransactionFailure,
        blocked_reason: BlockedCause,
    ) -> PresentationEffect {
        let generation = self.generation;
        self.transaction = TransactionPhase::Failed {
            generation,
            reason: transaction_reason,
        };
        self.settlement = PresentationSettlement::Blocked {
            stable_native: self.stable_native.clone(),
            reason: blocked_reason,
        };
        self.frame_attempt = None;
        self.focus_attempt = None;
        PresentationEffect::Blocked(blocked_reason)
    }

    fn current_frame_write(&self) -> Result<FrameWrite, TransitionRejection> {
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::WrongPhase)?;
        let authority = self.authority.ok_or(TransitionRejection::WrongPhase)?;
        let attempt = self.frame_attempt.ok_or(TransitionRejection::WrongPhase)?;
        Ok(FrameWrite {
            presentation_generation: self.generation,
            write_generation: attempt.write,
            authority,
            derivation: candidate.derivation,
            projection_chain: candidate.projection_chain.clone(),
            target: candidate.target,
        })
    }

    fn ensure_generation(
        &self,
        generation: PresentationGeneration,
    ) -> Result<(), TransitionRejection> {
        if generation == self.generation {
            Ok(())
        } else {
            Err(TransitionRejection::StaleGeneration {
                expected: self.generation,
                received: generation,
            })
        }
    }
}

fn focus_matches(expectation: FocusExpectation, result: FocusResult) -> bool {
    matches!(
        result,
        FocusResult::Matching {
            column,
            item,
            surface,
            incarnation,
            ..
        } if column == expectation.column
            && item == expectation.item
            && surface == expectation.surface
            && incarnation == expectation.incarnation
    )
}

fn consume_probe(
    elapsed: Duration,
    offsets: &[Duration; 3],
    next_probe: &mut usize,
) -> Result<(), TransitionRejection> {
    let Some(offset) = offsets.get(*next_probe) else {
        return Err(TransitionRejection::ProbeBudgetExhausted);
    };
    if elapsed < *offset {
        return Err(TransitionRejection::ReadbackTooEarly);
    }
    *next_probe += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axis_fit::{AxisProjectionOutcome, MergedAxisEvidence, project_axis};

    const COLUMN: ColumnId = ColumnId(1);
    const OTHER_COLUMN: ColumnId = ColumnId(2);
    const ITEM: StackItemId = StackItemId(10);
    const OTHER_ITEM: StackItemId = StackItemId(11);

    struct VirtualClock {
        now: Duration,
    }

    impl VirtualClock {
        const fn new() -> Self {
            Self {
                now: Duration::ZERO,
            }
        }

        const fn at(milliseconds: u64) -> Duration {
            Duration::from_millis(milliseconds)
        }

        fn advance(&mut self, milliseconds: u64) -> Duration {
            self.now += Duration::from_millis(milliseconds);
            self.now
        }
    }

    fn target_for(item: StackItemId) -> PresentationTarget {
        PresentationTarget {
            window: WindowKey(1_000 + item.0),
            incarnation: WindowIncarnation(20 + item.0),
            native_space: NativeSpace(3),
            frame: SlotRect {
                origin: SlotPoint { x: 10, y: 20 },
                width: 800,
                height: 600,
            },
        }
    }

    fn candidate_for(item: StackItemId, derivation: TargetDerivation) -> PresentationCandidate {
        PresentationCandidate {
            summary: ColumnPresentationSummary::default(),
            active: ActivePresentation::from_item_fits(item, AxisFit::Fill, AxisFit::Fill),
            target: target_for(item),
            derivation,
            projection_chain: Vec::new(),
        }
    }

    fn request_for(
        item: StackItemId,
        request_focus: bool,
        authority: TargetAuthority,
        derivation: TargetDerivation,
    ) -> TargetRequest {
        TargetRequest {
            selection: ColumnSelection::deck_step(item),
            candidate: candidate_for(item, derivation),
            request_focus,
            authority,
        }
    }

    fn presentation_request(item: StackItemId, request_focus: bool) -> TargetRequest {
        request_for(
            item,
            request_focus,
            TargetAuthority::PresentationOnly,
            TargetDerivation::DeckProjection,
        )
    }

    fn complete_frame_until_focus_or_settled(
        machine: &mut ColumnPresentation,
        item: StackItemId,
        request_focus: bool,
    ) -> FrameWrite {
        machine
            .begin_target(presentation_request(item, request_focus), Duration::ZERO)
            .expect("target starts");
        let generation = machine.generation();
        assert_eq!(
            machine
                .timeout(generation, VirtualClock::at(250))
                .expect("quiet window advances"),
            PresentationEffect::ReadyToApply
        );
        let write = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("applying permits one write");
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation,
                    write: write.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(250),
            )
            .expect("write applies");
        let effect = machine
            .handle(
                PresentationEvent::FrameReadback {
                    generation,
                    write: write.write_generation,
                    result: FrameReadbackResult::Observed(FrameObservation::from_target(
                        write.target,
                    )),
                },
                VirtualClock::at(500),
            )
            .expect("stable frame readback");
        if request_focus {
            let PresentationEffect::FocusSubmission(request) = effect else {
                panic!("stable frames must request the one permitted focus submission");
            };
            assert_eq!(request.native_submissions, 1);
        } else {
            assert_eq!(effect, PresentationEffect::Settled);
        }
        write
    }

    fn matching_focus(generation: PresentationGeneration, item: StackItemId) -> PresentationEvent {
        let target = target_for(item);
        PresentationEvent::FocusReadback {
            generation,
            result: FocusResult::Matching {
                column: COLUMN,
                item,
                surface: target.window,
                incarnation: target.incarnation,
                confirmed_focus: target.window,
            },
        }
    }

    #[test]
    fn non_focus_column_settles_without_changing_global_focus() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let global_focused = Some(FocusedActive {
            column: OTHER_COLUMN,
            item: OTHER_ITEM,
            confirmed_focus: WindowKey(9_999),
        });

        complete_frame_until_focus_or_settled(&mut machine, ITEM, false);

        assert_eq!(machine.selection, ColumnSelection::deck_step(ITEM));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Settled { .. }
        ));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Settled { .. }
        ));
        assert_eq!(
            global_focused,
            Some(FocusedActive {
                column: OTHER_COLUMN,
                item: OTHER_ITEM,
                confirmed_focus: WindowKey(9_999),
            })
        );
        assert_eq!(machine.focused_active(), None);
    }

    #[test]
    fn awaiting_focus_column_does_not_block_another_columns_settlement() {
        let mut foreground = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let mut background = ColumnPresentation::new(OTHER_COLUMN, PresentationBudget::default());

        complete_frame_until_focus_or_settled(&mut foreground, ITEM, true);
        complete_frame_until_focus_or_settled(&mut background, OTHER_ITEM, false);

        assert!(matches!(
            foreground.transaction,
            TransactionPhase::AwaitingFocus { .. }
        ));
        assert!(matches!(
            foreground.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FocusInFlight,
                ..
            }
        ));
        assert!(matches!(
            background.transaction,
            TransactionPhase::Settled { .. }
        ));
        assert!(matches!(
            background.settlement,
            PresentationSettlement::Settled { .. }
        ));
        assert_eq!(foreground.focused_active(), None);
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the matrix row deliberately proves both Pending variants and their bounded work"
    )]
    fn pending_frame_and_focus_allow_only_their_generations_bounded_work() {
        let mut frame_machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        frame_machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("target starts");
        let generation = frame_machine.generation();
        frame_machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window advances");
        let first = frame_machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("first attempt issues");
        frame_machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation,
                    write: first.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(250),
            )
            .expect("first attempt applies");

        assert!(matches!(
            frame_machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FrameInFlight,
                ..
            }
        ));
        assert!(matches!(
            frame_machine.transaction,
            TransactionPhase::AwaitingFrame { .. }
        ));
        assert!(!matches!(
            frame_machine.transaction,
            TransactionPhase::Failed { .. }
        ));
        assert_eq!(
            frame_machine.issue_frame_write(VirtualClock::at(250)),
            Err(TransitionRejection::NotApplying)
        );

        let retry = frame_machine
            .timeout(generation, VirtualClock::at(5_250))
            .expect("same-generation retry is bounded work");
        let PresentationEffect::FrameRetry(retry) = retry else {
            panic!("expected a frame retry");
        };
        assert_eq!(retry.presentation_generation, generation);
        assert_eq!(retry.write_generation.attempt, 2);
        assert_eq!(retry.intent_authority(), first.intent_authority());
        frame_machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation,
                    write: retry.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(5_250),
            )
            .expect("retry applies");
        frame_machine
            .handle(
                PresentationEvent::FrameReadback {
                    generation,
                    write: retry.write_generation,
                    result: FrameReadbackResult::Observed(FrameObservation::from_target(
                        retry.target,
                    )),
                },
                VirtualClock::at(5_500),
            )
            .expect("retry readback settles");
        assert!(matches!(
            frame_machine.transaction,
            TransactionPhase::Settled {
                generation: settled
            } if settled == generation
        ));

        let mut focus_machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        complete_frame_until_focus_or_settled(&mut focus_machine, ITEM, true);
        let focus_generation = focus_machine.generation();
        assert!(matches!(
            focus_machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FocusInFlight,
                ..
            }
        ));
        assert!(matches!(
            focus_machine.transaction,
            TransactionPhase::AwaitingFocus { .. }
        ));
        focus_machine
            .handle(
                matching_focus(focus_generation, ITEM),
                VirtualClock::at(750),
            )
            .expect("matching focus completes the same generation");
        assert!(matches!(
            focus_machine.transaction,
            TransactionPhase::Settled {
                generation: settled
            } if settled == focus_generation
        ));
    }

    #[test]
    fn blocked_refuses_writes_and_late_readback_only_updates_observation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("target starts");
        let generation = machine.generation();
        machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window advances");
        let write = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("write issues");
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation,
                    write: write.write_generation,
                    result: FrameWriteResult::Refused,
                },
                VirtualClock::at(250),
            )
            .expect("definitive refusal blocks");

        let blocked_settlement = machine.settlement.clone();
        let blocked_transaction = machine.transaction.clone();
        let stable_native = machine.stable_native().clone();
        assert!(matches!(
            blocked_settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationRefused,
                ..
            }
        ));
        assert_eq!(
            machine.issue_frame_write(VirtualClock::at(250)),
            Err(TransitionRejection::NotApplying)
        );
        assert_eq!(
            machine.begin_target(
                presentation_request(OTHER_ITEM, false),
                VirtualClock::at(250)
            ),
            Err(TransitionRejection::Blocked(
                BlockedCause::PresentationRefused
            ))
        );

        let late_observation = FrameObservation {
            frame: SlotRect {
                origin: SlotPoint { x: 40, y: 50 },
                width: 900,
                height: 700,
            },
            ..FrameObservation::from_target(write.target)
        };
        assert_eq!(
            machine.handle(
                PresentationEvent::FrameReadback {
                    generation,
                    write: write.write_generation,
                    result: FrameReadbackResult::Observed(late_observation),
                },
                VirtualClock::at(500),
            ),
            Err(TransitionRejection::Blocked(
                BlockedCause::PresentationRefused
            ))
        );
        assert_eq!(machine.last_frame_observation(), Some(late_observation));
        assert_eq!(machine.settlement, blocked_settlement);
        assert_eq!(machine.transaction, blocked_transaction);
        assert_eq!(machine.stable_native(), &stable_native);
    }

    #[test]
    fn every_presentation_input_invalidates_the_generation() {
        let causes = [
            InvalidationCause::Viewport,
            InvalidationCause::Constraint,
            InvalidationCause::Participant,
            InvalidationCause::Incarnation,
            InvalidationCause::OverviewStarted,
            InvalidationCause::OverviewEnded,
        ];
        for cause in causes {
            let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
            let previous = machine.generation();
            let effect = machine
                .handle(
                    PresentationEvent::ReplaceGeneration { cause },
                    VirtualClock::at(1_000),
                )
                .expect("input invalidation starts a new generation");
            assert_eq!(
                effect,
                PresentationEffect::GenerationInvalidated {
                    previous,
                    current: machine.generation()
                }
            );
            assert_eq!(machine.generation().get(), previous.get() + 1);
            assert!(matches!(
                machine.transaction,
                TransactionPhase::Selecting {
                    generation: current,
                    ..
                } if current == machine.generation()
            ));
            let expected_pending = if cause == InvalidationCause::OverviewStarted {
                PendingCause::OverviewActive
            } else {
                PendingCause::NativeEvidenceUnknown
            };
            assert!(matches!(
                machine.settlement,
                PresentationSettlement::Pending { reason, .. } if reason == expected_pending
            ));
        }
    }

    #[test]
    fn generation_invalidation_rejects_late_completion() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let old_write = complete_frame_until_focus_or_settled(&mut machine, ITEM, true);
        let old_generation = machine.generation();

        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::Viewport,
                },
                VirtualClock::at(600),
            )
            .expect("viewport invalidation");
        let pending_settlement = machine.settlement.clone();
        let selecting_transaction = machine.transaction.clone();

        assert_eq!(
            machine.handle(matching_focus(old_generation, ITEM), VirtualClock::at(750),),
            Err(TransitionRejection::StaleGeneration {
                expected: machine.generation(),
                received: old_generation,
            })
        );
        assert_eq!(machine.settlement, pending_settlement);
        assert_eq!(machine.transaction, selecting_transaction);
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::NativeEvidenceUnknown,
                ..
            }
        ));

        assert_eq!(
            machine.handle(
                PresentationEvent::FrameReadback {
                    generation: old_generation,
                    write: old_write.write_generation,
                    result: FrameReadbackResult::Observed(FrameObservation::from_target(
                        old_write.target,
                    )),
                },
                VirtualClock::at(750),
            ),
            Err(TransitionRejection::StaleGeneration {
                expected: machine.generation(),
                received: old_generation,
            })
        );
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Selecting { .. }
        ));
    }

    #[test]
    fn overview_rejects_new_targets_until_it_ends() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::OverviewStarted,
                },
                VirtualClock::at(500),
            )
            .expect("overview invalidates");
        assert_eq!(
            machine.begin_target(presentation_request(ITEM, false), VirtualClock::at(500)),
            Err(TransitionRejection::OverviewActive)
        );
        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::OverviewEnded,
                },
                VirtualClock::at(1_000),
            )
            .expect("overview end invalidates again");
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::NativeEvidenceUnknown,
                ..
            }
        ));
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the full three-attempt budget and explicit-retry gate are one behavioral contract"
    )]
    fn frame_budget_exhausts_after_three_attempts_and_requires_explicit_retry() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("target starts");
        let old_generation = machine.generation();
        machine
            .timeout(old_generation, VirtualClock::at(250))
            .expect("quiet window");
        let first = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("first attempt");
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation: old_generation,
                    write: first.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(250),
            )
            .expect("first write applies");

        let retry_two = machine
            .timeout(old_generation, VirtualClock::at(5_250))
            .expect("second attempt");
        let PresentationEffect::FrameRetry(retry_two) = retry_two else {
            panic!("expected attempt two");
        };
        assert_eq!(retry_two.write_generation.attempt, 2);
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation: old_generation,
                    write: retry_two.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(5_250),
            )
            .expect("attempt two applies");

        let retry_three = machine
            .timeout(old_generation, VirtualClock::at(10_250))
            .expect("third attempt");
        let PresentationEffect::FrameRetry(retry_three) = retry_three else {
            panic!("expected attempt three");
        };
        assert_eq!(retry_three.write_generation.attempt, 3);
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation: old_generation,
                    write: retry_three.write_generation,
                    result: FrameWriteResult::Applied,
                },
                VirtualClock::at(10_250),
            )
            .expect("attempt three applies");

        assert_eq!(
            machine
                .timeout(old_generation, VirtualClock::at(15_250))
                .expect("budget exhaustion blocks"),
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                generation: failed,
                reason: TransactionFailure::PresentationUnconfirmed,
            } if failed == old_generation
        ));
        assert_eq!(
            machine.timeout(old_generation, VirtualClock::at(20_000)),
            Ok(PresentationEffect::None)
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationUnconfirmed,
                ..
            }
        ));

        let new_request = presentation_request(ITEM, false);
        machine
            .retry_explicit(new_request, VirtualClock::at(20_000))
            .expect("explicit retry opens a new generation");
        let new_generation = machine.generation();
        assert!(new_generation > old_generation);
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::SettleWindow,
                ..
            }
        ));
        machine
            .timeout(new_generation, VirtualClock::at(20_250))
            .expect("new generation settles quietly");
        let new_write = machine
            .issue_frame_write(VirtualClock::at(20_250))
            .expect("new target writes");
        assert_eq!(
            new_write.intent_authority(),
            &IntentAuthority::PresentationOnly {
                presentation_generation: new_generation
            }
        );
    }

    #[test]
    fn focus_budget_exhaustion_blocks_and_matching_late_focus_closes_without_write() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let frame_write = complete_frame_until_focus_or_settled(&mut machine, ITEM, true);
        let old_generation = machine.generation();
        assert_eq!(
            machine
                .timeout(old_generation, VirtualClock::at(5_500))
                .expect("focus budget exhaustion"),
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::PresentationUnconfirmed,
                ..
            }
        ));
        assert_eq!(
            machine.settlement,
            PresentationSettlement::Blocked {
                stable_native: machine.stable_native().clone(),
                reason: BlockedCause::PresentationUnconfirmed,
            }
        );

        let effect = machine
            .handle(
                matching_focus(old_generation, ITEM),
                VirtualClock::at(5_501),
            )
            .expect("late matching focus is an observation-only generation");
        assert!(matches!(effect, PresentationEffect::FocusedActive(_)));
        assert_eq!(machine.generation().get(), old_generation.get() + 1);
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Settled { .. }
        ));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Settled { .. }
        ));
        assert_eq!(
            machine.focused_active(),
            Some(FocusedActive {
                column: COLUMN,
                item: ITEM,
                confirmed_focus: frame_write.target.window,
            })
        );
    }

    #[test]
    fn explicit_retry_is_rejected_for_other_block_reasons() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("target starts");
        let generation = machine.generation();
        machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window");
        let write = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("write issues");
        machine
            .handle(
                PresentationEvent::FrameWrite {
                    generation,
                    write: write.write_generation,
                    result: FrameWriteResult::Refused,
                },
                VirtualClock::at(250),
            )
            .expect("refusal blocks");

        assert_eq!(
            machine.retry_explicit(presentation_request(ITEM, false), VirtualClock::at(500)),
            Err(TransitionRejection::ExplicitRetryRequired)
        );
    }

    #[test]
    fn pending_is_a_settlement_not_a_transaction_phase() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("target starts");
        let generation = machine.generation();
        machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window");
        machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("write issues");

        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FrameInFlight,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFrame { .. }
        ));
    }

    #[test]
    fn summary_and_active_oversized_facts_are_separate() {
        let summary = summarize_column(true, &[AxisFit::Fill, AxisFit::Oversized, AxisFit::Slack]);
        assert_eq!(
            summary,
            ColumnPresentationSummary {
                has_oversized_horizontal: true,
                has_oversized_vertical: true,
            }
        );

        let complete_active =
            ActivePresentation::from_item_fits(ITEM, AxisFit::Fill, AxisFit::Fill);
        assert_eq!(complete_active.completeness, ActiveCompleteness::Complete);

        let own_incomplete =
            ActivePresentation::from_item_fits(ITEM, AxisFit::Fill, AxisFit::Oversized);
        assert_eq!(
            own_incomplete.completeness,
            ActiveCompleteness::Incomplete {
                axes: OversizedAxes {
                    horizontal: false,
                    vertical: true,
                }
            }
        );
    }

    #[test]
    fn default_budget_matches_the_adr_probes() {
        let budget = PresentationBudget::default();
        assert_eq!(budget.settle_quiet, Duration::from_millis(250));
        assert_eq!(budget.frame_native_attempts, 3);
        assert_eq!(
            budget.frame_readback_offsets,
            [
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(5),
            ]
        );
        assert_eq!(budget.focus_native_submissions, 1);
        assert_eq!(
            budget.focus_readback_offsets,
            [
                Duration::from_millis(250),
                Duration::from_secs(1),
                Duration::from_secs(5),
            ]
        );
        assert_eq!(budget.focus_conflict_stability, Duration::from_millis(250));
    }

    #[test]
    fn authored_authority_survives_axis_fit_and_keeps_alignment_gate() {
        let AxisProjectionOutcome::Classified(classification) =
            project_axis(800, 700, MergedAxisEvidence::Known { min: 500, max: 900 })
        else {
            panic!("expected a classified authored projection");
        };
        let authored = AuthoredIntent::new(EditId(77), &[FieldBinding::Width])
            .expect("non-empty authored fields");
        let mut request = request_for(
            ITEM,
            false,
            TargetAuthority::Authored(authored),
            TargetDerivation::AuthoredProjection,
        );
        request.candidate.projection_chain = vec![AxisFitStep {
            available: classification.available,
            requested: classification.requested,
            effective: classification.effective,
            fit: classification.fit,
        }];
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(request, Duration::ZERO)
            .expect("authored target starts");
        let generation = machine.generation();
        machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window");
        let write = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("authored write");

        assert_eq!(write.projection_chain[0].fit, AxisFit::Fill);
        assert_eq!(
            write.intent_authority(),
            &IntentAuthority::Authored {
                edit: EditId(77),
                fields: FieldBindings::new(&[FieldBinding::Width]).expect("width field"),
            }
        );
        let gate = write
            .intent_authority()
            .column_width_alignment()
            .expect("authored width authority remains alignable");
        assert_eq!(
            align_column_width(gate, 720),
            AlignmentWrite {
                edit: EditId(77),
                field: FieldBinding::Width,
                value: 720,
            }
        );
    }

    #[test]
    fn presentation_only_authority_has_no_authored_alignment_gate() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .begin_target(presentation_request(ITEM, false), Duration::ZERO)
            .expect("Deck target starts");
        let generation = machine.generation();
        machine
            .timeout(generation, VirtualClock::at(250))
            .expect("quiet window");
        let write = machine
            .issue_frame_write(VirtualClock::at(250))
            .expect("Deck write");

        assert_eq!(write.derivation, TargetDerivation::DeckProjection);
        assert_eq!(
            write.intent_authority(),
            &IntentAuthority::PresentationOnly {
                presentation_generation: generation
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
    fn cancel_ends_the_transaction_without_starting_a_target() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        complete_frame_until_focus_or_settled(&mut machine, ITEM, true);
        let generation = machine.generation();
        assert_eq!(
            machine
                .handle(
                    PresentationEvent::Cancel {
                        generation,
                        reason: CancelReason::User,
                    },
                    VirtualClock::at(600),
                )
                .expect("cancel is accepted"),
            PresentationEffect::Cancelled
        );
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::Cancelled,
                ..
            }
        ));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::NativeEvidenceUnknown,
                ..
            }
        ));
        assert_eq!(
            machine.issue_frame_write(VirtualClock::at(600)),
            Err(TransitionRejection::NotApplying)
        );
    }
}
