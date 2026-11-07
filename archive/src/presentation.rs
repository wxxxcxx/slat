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

/// Full native member identity used to correlate frame work and readbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NativeMemberKey {
    /// Native window key.
    pub window: WindowKey,
    /// Native window incarnation.
    pub incarnation: WindowIncarnation,
    /// Native Space.
    pub native_space: NativeSpace,
}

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

impl PresentationTarget {
    /// Returns the stable native identity of this member.
    #[must_use]
    pub const fn member_key(self) -> NativeMemberKey {
        NativeMemberKey {
            window: self.window,
            incarnation: self.incarnation,
            native_space: self.native_space,
        }
    }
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
        self.member_key() == target.member_key()
    }

    /// Returns the stable native identity of this observation.
    #[must_use]
    pub const fn member_key(self) -> NativeMemberKey {
        NativeMemberKey {
            window: self.window,
            incarnation: self.incarnation,
            native_space: self.native_space,
        }
    }
}

/// Why a column remembered an item as its local selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionReason {
    /// Existing presentation memory.
    Remembered,
    /// Confirmed native focus visited the item.
    ConfirmedFocusVisit,
    /// Tabs navigation selected the item.
    TabsStep,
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

    /// Builds a `TabsStep` selection.
    #[must_use]
    pub const fn tabs_step(item: StackItemId) -> Self {
        Self {
            item: Some(item),
            reason: SelectionReason::TabsStep,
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

/// A fresh ownership-confirmed focus observation from the native ingress.
///
/// This is deliberately distinct from a focus-request readback. It updates the
/// global observation and the containing column's pure selection, but cannot
/// complete a focus transaction or invent a presentation target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmedFocusVisit {
    /// The containing column.
    pub column: ColumnId,
    /// The focused stack item.
    pub item: StackItemId,
    /// The observed native focus.
    pub confirmed_focus: WindowKey,
}

impl From<ConfirmedFocusVisit> for FocusedActive {
    fn from(visit: ConfirmedFocusVisit) -> Self {
        Self {
            column: visit.column,
            item: visit.item,
            confirmed_focus: visit.confirmed_focus,
        }
    }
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

/// A focus request that still needs one native submission.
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

/// Native acknowledgement that the emitted focus request was actually submitted.
///
/// The focus readback deadline is measured from the virtual time at which this
/// acknowledgement is consumed, never from when [`PresentationEffect::FocusSubmission`]
/// was emitted. A caller that is waiting for eligibility simply leaves the
/// request unacknowledged; that delay does not consume the focus budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusSubmissionAck {
    /// Transaction generation.
    pub generation: PresentationGeneration,
    /// Expected column.
    pub column: ColumnId,
    /// Expected item.
    pub item: StackItemId,
    /// Expected native surface.
    pub surface: WindowKey,
    /// Expected native surface incarnation.
    pub incarnation: WindowIncarnation,
}

impl FocusSubmissionAck {
    /// Builds an acknowledgement for a request returned by this state machine.
    #[must_use]
    pub const fn for_request(request: FocusRequest) -> Self {
        Self {
            generation: request.generation,
            column: request.column,
            item: request.item,
            surface: request.surface,
            incarnation: request.incarnation,
        }
    }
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
    /// The current generation owns a focus handoff, submitted or awaiting ack.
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
    /// A native write or focus submission was definitively refused.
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
    /// Native frames observed for every member of that stable presentation.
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
    /// A known native constraint interval was inverted.
    ConstraintConflict,
    /// A required constraint shape was unsupported or coupled.
    UnsupportedConstraint,
    /// Checked projection or frame conversion failed.
    Unrepresentable,
    /// No eligible target could be derived.
    TargetUnavailable,
    /// A native write or focus submission was refused.
    PresentationRefused,
    /// The bounded budget ended without confirmation.
    PresentationUnconfirmed,
    /// A newer generation replaced this transaction.
    Superseded(InvalidationCause),
    /// Overview or Space policy deferred this transaction.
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
    /// Native frame writes are in progress, with one latest attempt per member.
    AwaitingFrame {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Current write generation per native member window.
        writes: BTreeMap<NativeMemberKey, WriteGeneration>,
    },
    /// Every member frame is stable and focus is awaiting submission or readback.
    AwaitingFocus {
        /// Transaction generation.
        generation: PresentationGeneration,
        /// Expected item.
        expected_item: StackItemId,
        /// Expected native surface.
        expected_surface: WindowKey,
        /// Expected native surface incarnation.
        expected_incarnation: WindowIncarnation,
        /// Whether the actual native submission has been acknowledged.
        submitted: bool,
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

/// A native frame attempt outcome for one member window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameWriteResult {
    /// The target accepted the write.
    Applied,
    /// The target definitively refused the write.
    Refused,
}

/// One native frame readback result for one member window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameReadbackResult {
    /// An observed frame was returned.
    Observed(FrameObservation),
    /// No trustworthy sample was available.
    Missing,
    /// The target refused or could not perform the readback.
    Refused,
}

/// A target derivation failure reported by the pure projection ingress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetResolutionFailure {
    /// A known native constraint interval is inverted.
    ConstraintConflict,
    /// A required constraint shape is unsupported or coupled.
    UnsupportedConstraint,
    /// Checked projection or frame conversion failed.
    Unrepresentable,
    /// No eligible target exists for the current selection.
    TargetUnavailable,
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
    /// A native frame write for one member was acknowledged or refused.
    FrameWrite {
        /// Generation of the write.
        generation: PresentationGeneration,
        /// Native member identity.
        member: NativeMemberKey,
        /// Exact write generation.
        write: WriteGeneration,
        /// Native outcome.
        result: FrameWriteResult,
    },
    /// A frame readback probe for one member completed.
    FrameReadback {
        /// Generation of the write.
        generation: PresentationGeneration,
        /// Native member identity.
        member: NativeMemberKey,
        /// Exact write generation.
        write: WriteGeneration,
        /// Native readback outcome.
        result: FrameReadbackResult,
    },
    /// The native coordinator acknowledged the actual focus submission.
    FocusSubmitted {
        /// Identity of the submitted request.
        ack: FocusSubmissionAck,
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
    /// A current target, write, or focus transaction rejects a second target.
    TransactionActive,
    /// Overview suspends new targets and native effects.
    OverviewActive,
    /// The event names an older generation.
    StaleGeneration {
        /// Current generation.
        expected: PresentationGeneration,
        /// Event generation.
        received: PresentationGeneration,
    },
    /// The event names an old member write attempt.
    StaleWrite {
        /// Current member write attempt.
        expected: u32,
        /// Event attempt.
        received: u32,
    },
    /// No frame write can be issued in this phase.
    NotApplying,
    /// The event is not valid in the current transaction phase.
    WrongPhase,
    /// A focus readback arrived before the submission acknowledgement.
    FocusNotSubmitted,
    /// The frame attempt has not reached its next readback probe.
    ReadbackTooEarly,
    /// All allowed probes for this attempt were consumed.
    ProbeBudgetExhausted,
    /// A readback arrived before one member write was acknowledged.
    WriteNotApplied,
    /// The candidate has no members, duplicate windows, or an invalid focus member.
    InvalidTarget,
    /// The observation belongs to a different column.
    WrongColumn {
        /// This column.
        expected: ColumnId,
        /// Observation column.
        received: ColumnId,
    },
    /// The generation counter could not advance.
    GenerationExhausted,
}

/// A pure instruction for the runtime: emit this effect, but perform no work
/// inside this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentationEffect {
    /// No external effect. State may still have changed.
    None,
    /// The quiet window elapsed and all member writes may now be issued.
    ReadyToApply,
    /// One bounded frame retry for each still-unstable member.
    FrameRetry(Vec<FrameWrite>),
    /// Exactly one native focus submission is permitted for this generation.
    FocusSubmission(FocusRequest),
    /// Native confirmed focus now defines the global focused-active item.
    FocusedActive(FocusedActive),
    /// Presentation settled without native effects beyond bounded readbacks.
    Settled,
    /// Presentation is blocked and all new effects are frozen.
    Blocked(BlockedCause),
    /// A target could not be derived, but the column remains recoverable pending.
    Failed(TransactionFailure),
    /// A member remained at a stable wrong frame through its final checkpoint.
    FinalMismatch(FinalMismatch),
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

/// The authority-bearing result of a stable wrong frame at the final probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinalMismatch {
    /// Generation whose write produced the mismatch.
    pub generation: PresentationGeneration,
    /// Exact failed member write.
    pub write: WriteGeneration,
    /// Failed native member.
    pub target: PresentationTarget,
    /// Last observed frame.
    pub observation: FrameObservation,
    authority: IntentAuthority,
}

impl FinalMismatch {
    /// Returns the authority inherited from the write that produced this result.
    #[must_use]
    pub const fn intent_authority(&self) -> &IntentAuthority {
        &self.authority
    }
}

/// The five bounded timeout inputs from ADR 0023.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationBudget {
    /// Required quiet interval before applying a derived target.
    pub settle_quiet: Duration,
    /// Maximum native frame attempts for each member in one generation.
    pub frame_native_attempts: u32,
    /// Frame readback probes relative to each attempt's write.
    pub frame_readback_offsets: [Duration; 3],
    /// Maximum native focus submissions in one generation.
    pub focus_native_submissions: u32,
    /// Focus readback probes relative to the acknowledged submission.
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
    /// Authored membership.
    Membership,
}

impl FieldBinding {
    const fn bit(self) -> u8 {
        match self {
            Self::Width => 1 << 0,
            Self::HeightPolicy => 1 << 1,
            Self::HeightWeight => 1 << 2,
            Self::Membership => 1 << 3,
        }
    }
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
            bits |= field.bit();
        }
        (bits != 0).then_some(Self(bits))
    }

    const fn from_field(field: FieldBinding) -> Self {
        Self(field.bit())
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

/// A stable external field observation eligible for authored adoption.
///
/// This ingress cannot be produced by [`FrameReadbackResult`]: it requires the
/// external observation's edit/field/value identity and its quiet timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalFieldObservation {
    /// New authored revision established by the external observation.
    pub edit: EditId,
    /// Observed authored field.
    pub field: FieldBinding,
    /// Concrete observed value.
    pub value: i64,
    /// Presentation generation in which the observation was made.
    pub generation: PresentationGeneration,
    /// Start of the required stable observation interval.
    pub stable_since: Duration,
}

impl ExternalFieldObservation {
    /// Builds an external observation fact.
    #[must_use]
    pub const fn new(
        edit: EditId,
        field: FieldBinding,
        value: i64,
        generation: PresentationGeneration,
        stable_since: Duration,
    ) -> Self {
        Self {
            edit,
            field,
            value,
            generation,
            stable_since,
        }
    }
}

/// Why an external observation could not establish an authored revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptionRejection {
    /// The observation predates the current presentation generation.
    StaleGeneration {
        /// Current generation.
        expected: PresentationGeneration,
        /// Observation generation.
        received: PresentationGeneration,
    },
    /// The external observation has not remained quiet for the settle interval.
    NotStable {
        /// Required quiet interval.
        required: Duration,
        /// Observed quiet interval.
        observed: Duration,
    },
    /// Membership is layout-owned and has no external frame adoption path.
    UnsupportedField(FieldBinding),
}

/// A new authored revision created only through external observation adoption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthoredAdoption {
    revision: EditId,
    field: FieldBinding,
    value: i64,
}

impl AuthoredAdoption {
    /// Returns the new authored revision identity.
    #[must_use]
    pub const fn revision(self) -> EditId {
        self.revision
    }

    /// Returns the adopted field.
    #[must_use]
    pub const fn field(self) -> FieldBinding {
        self.field
    }

    /// Returns the concrete adopted value.
    #[must_use]
    pub const fn value(self) -> i64 {
        self.value
    }

    /// Builds the authored authority established by this adoption.
    #[must_use]
    pub const fn intent(self) -> AuthoredIntent {
        AuthoredIntent {
            edit: self.revision,
            fields: FieldBindings::from_field(self.field),
        }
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
    /// Tabs geometry or active selection.
    TabsProjection,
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
///
/// Fields are private and external construction is disabled. The only public
/// producer is [`IntentAuthority::Authored`]; a presentation-only authority
/// returns `None`.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ColumnWidthAlignment<'a> {
    edit: EditId,
    _authority: &'a IntentAuthority,
}

/// Typestate gate for stack-item height alignment.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct StackItemHeightAlignment<'a> {
    edit: EditId,
    _authority: &'a IntentAuthority,
}

/// Typestate gate for height-weight alignment.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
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

/// A generation-bound native frame write for one native member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameWrite {
    /// Presentation generation.
    pub presentation_generation: PresentationGeneration,
    /// Exact write and attempt identity for this member.
    pub write_generation: WriteGeneration,
    /// Authority inherited from the target.
    authority: IntentAuthority,
    /// How the target was derived.
    pub derivation: TargetDerivation,
    /// `AxisFit` decisions retained without changing authority.
    pub projection_chain: Vec<AxisFitStep>,
    /// Exact expected native member target.
    pub target: PresentationTarget,
}

impl FrameWrite {
    /// Returns the authority that readback and retry must preserve.
    #[must_use]
    pub const fn intent_authority(&self) -> &IntentAuthority {
        &self.authority
    }

    /// Retries this member with exactly the next attempt.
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

/// The derived values and native member set associated with one selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationCandidate {
    /// Column-wide facts.
    pub summary: ColumnPresentationSummary,
    /// Local active item and completeness.
    pub active: ActivePresentation,
    /// Every native member whose frame must settle for this stack item.
    pub members: Vec<PresentationTarget>,
    /// Eligible member that should receive the optional focus submission.
    ///
    /// When present this must exactly match one entry in `members`.
    pub focus_target: Option<PresentationTarget>,
    /// Target derivation.
    pub derivation: TargetDerivation,
    /// `AxisFit` decisions retained by the resulting writes.
    pub projection_chain: Vec<AxisFitStep>,
}

/// A request to replace the column's remembered presentation target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRequest {
    /// Independent local selection.
    pub selection: ColumnSelection,
    /// Derived summary, active, and native members.
    pub candidate: PresentationCandidate,
    /// Whether this transaction explicitly requests a focus handoff.
    pub request_focus: bool,
    /// Authority source for the resulting write.
    pub authority: TargetAuthority,
}

#[derive(Clone, Copy, Debug)]
struct FrameMemberAttempt {
    target: PresentationTarget,
    write: WriteGeneration,
    started_at: Duration,
    applied: bool,
    next_probe: usize,
    stable_observation: Option<FrameObservation>,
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
/// Settlement and transaction are independent values. In particular,
/// `Pending(FrameInFlight)` can coexist with `AwaitingFrame` so the transaction
/// may perform its own per-member retry/readback work, and never appears as a
/// phase.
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
    frame_attempts: BTreeMap<NativeMemberKey, FrameMemberAttempt>,
    focus_attempt: Option<FocusAttempt>,
    stable: Option<StablePresentation>,
    stable_native: StableNativePresentation,
    last_frame_observations: BTreeMap<NativeMemberKey, FrameObservation>,
    last_focused_active: Option<FocusedActive>,
    failed_focus_expectation: Option<FocusExpectation>,
    overview_active: bool,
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
            frame_attempts: BTreeMap::new(),
            focus_attempt: None,
            stable: None,
            stable_native: StableNativePresentation::default(),
            last_frame_observations: BTreeMap::new(),
            last_focused_active: None,
            failed_focus_expectation: None,
            overview_active: false,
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

    /// Returns the latest observation for every member window, including
    /// observations that arrived after a block or generation replacement.
    #[must_use]
    pub const fn last_frame_observations(&self) -> &BTreeMap<NativeMemberKey, FrameObservation> {
        &self.last_frame_observations
    }

    /// Returns the latest observation by ordered member window.
    #[must_use]
    pub fn last_frame_observation(&self) -> Option<FrameObservation> {
        self.last_frame_observations.values().next_back().copied()
    }

    /// Returns the last trusted stable native frames.
    #[must_use]
    pub const fn stable_native(&self) -> &StableNativePresentation {
        &self.stable_native
    }

    /// Returns the retained target candidate for same-crate state assertions.
    #[cfg(test)]
    pub(crate) fn retained_candidate(&self) -> Option<&PresentationCandidate> {
        self.candidate.as_ref()
    }

    /// Returns the number of retained frame attempts for same-crate tests.
    #[cfg(test)]
    pub(crate) fn frame_attempt_count(&self) -> usize {
        self.frame_attempts.len()
    }

    /// Returns the last confirmed focus projected for this column.
    #[must_use]
    pub const fn focused_active(&self) -> Option<FocusedActive> {
        self.last_focused_active
    }

    /// Returns whether the independent overview latch is active.
    #[must_use]
    pub const fn overview_active(&self) -> bool {
        self.overview_active
    }

    /// Begins a new target generation.
    ///
    /// Overview is an independent latch: while it is active no Pending reason,
    /// generation replacement, or native-evidence event can admit a target.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::OverviewActive`] while overview is active,
    /// [`TransitionRejection::Blocked`] while hard effects are frozen,
    /// [`TransitionRejection::TransactionActive`] while a settling target, write,
    /// or focus transaction owns the column, [`TransitionRejection::InvalidTarget`]
    /// for an invalid member set, a selection that disagrees with the candidate's
    /// active item, or a requested focus without a focusable active member, or
    /// [`TransitionRejection::GenerationExhausted`] if the monotonic generation
    /// cannot advance.
    pub fn begin_target(
        &mut self,
        request: TargetRequest,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let target_is_settling = matches!(self.transaction, TransactionPhase::Selecting { .. })
            && self.candidate.is_some();
        if target_is_settling
            || matches!(
                self.transaction,
                TransactionPhase::Applying { .. }
                    | TransactionPhase::AwaitingFrame { .. }
                    | TransactionPhase::AwaitingFocus { .. }
            )
        {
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
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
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

    /// Converts a known target-resolution outcome into a controlled public
    /// blocked or failed ingress.
    ///
    /// Constraint and representation failures hard-block the generation. A
    /// missing target ends the transaction as `Failed(TargetUnavailable)` while
    /// settlement remains recoverable Pending.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::OverviewActive`] while effects are gated;
    /// the overview latch is never cleared by a target failure.
    pub fn report_target_failure(
        &mut self,
        failure: TargetResolutionFailure,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        let (transaction_reason, blocked_reason) = match failure {
            TargetResolutionFailure::ConstraintConflict => (
                TransactionFailure::ConstraintConflict,
                BlockedCause::ConstraintConflict,
            ),
            TargetResolutionFailure::UnsupportedConstraint => (
                TransactionFailure::UnsupportedConstraint,
                BlockedCause::UnsupportedConstraint,
            ),
            TargetResolutionFailure::Unrepresentable => (
                TransactionFailure::Unrepresentable,
                BlockedCause::Unrepresentable,
            ),
            TargetResolutionFailure::TargetUnavailable => {
                let generation = self.generation;
                self.transaction = TransactionPhase::Failed {
                    generation,
                    reason: TransactionFailure::TargetUnavailable,
                };
                self.settlement = PresentationSettlement::Pending {
                    stable: self.stable.clone(),
                    reason: PendingCause::NativeEvidenceUnknown,
                };
                self.candidate = None;
                self.authority = None;
                self.quiet_since = None;
                self.frame_attempts.clear();
                self.focus_attempt = None;
                self.failed_focus_expectation = None;
                return Ok(PresentationEffect::Failed(
                    TransactionFailure::TargetUnavailable,
                ));
            }
        };
        Ok(self.fail(transaction_reason, blocked_reason))
    }

    /// Establishes a new authored revision only through the stable external
    /// observation ingress.
    ///
    /// Frame readback values cannot be passed here: adoption requires an
    /// explicit external edit/field/value and stable observation interval.
    ///
    /// # Errors
    ///
    /// Returns an adoption rejection for stale observations, insufficient quiet
    /// time, or a field that has no external adoption path.
    pub fn adopt_external_observation(
        &self,
        observation: ExternalFieldObservation,
        now: Duration,
    ) -> Result<AuthoredAdoption, AdoptionRejection> {
        if observation.generation != self.generation {
            return Err(AdoptionRejection::StaleGeneration {
                expected: self.generation,
                received: observation.generation,
            });
        }
        if observation.field == FieldBinding::Membership {
            return Err(AdoptionRejection::UnsupportedField(observation.field));
        }
        let observed = now.saturating_sub(observation.stable_since);
        if observed < self.budget.settle_quiet {
            return Err(AdoptionRejection::NotStable {
                required: self.budget.settle_quiet,
                observed,
            });
        }
        Ok(AuthoredAdoption {
            revision: observation.edit,
            field: observation.field,
            value: observation.value,
        })
    }

    /// Applies a fresh confirmed native focus visit as an ordinary observation.
    ///
    /// This method updates only [`FocusedActive`] and the pure
    /// [`ColumnSelection`]. It never creates/changes a target, transaction, or
    /// settlement; in particular `Pending(NativeEvidenceUnknown)` stays pending.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::WrongColumn`] when the visit belongs to a
    /// different column.
    pub fn confirm_focus_visit(
        &mut self,
        visit: ConfirmedFocusVisit,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if visit.column != self.column {
            return Err(TransitionRejection::WrongColumn {
                expected: self.column,
                received: visit.column,
            });
        }
        self.apply_confirmed_focus_visit(visit);
        Ok(PresentationEffect::FocusedActive(visit.into()))
    }

    fn start_target(
        &mut self,
        request: TargetRequest,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        if validated_target_request(&request).is_none() {
            return Err(TransitionRejection::InvalidTarget);
        }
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
        self.frame_attempts.clear();
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        Ok(PresentationEffect::None)
    }

    /// Marks native evidence unknown and starts a fresh generation with no
    /// executable target. Overview remains latched if it was active.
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
        self.frame_attempts.clear();
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        self.transaction = TransactionPhase::Selecting {
            generation: current,
            selection: self.selection,
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: self.pending_evidence_cause(),
        };
        Ok(PresentationEffect::GenerationInvalidated { previous, current })
    }

    /// Issues the first frame write for every native member of an `Applying`
    /// target. `now` starts each member's independent bounded readback clock.
    ///
    /// # Errors
    ///
    /// Returns [`TransitionRejection::NotApplying`] unless the quiet window has
    /// elapsed, [`TransitionRejection::InvalidTarget`] if no valid member set is
    /// retained, or [`TransitionRejection::Blocked`] if the frame budget cannot
    /// issue even one attempt.
    pub fn issue_frame_writes(
        &mut self,
        now: Duration,
    ) -> Result<Vec<FrameWrite>, TransitionRejection> {
        let TransactionPhase::Applying { generation, .. } = self.transaction else {
            return Err(TransitionRejection::NotApplying);
        };
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::NotApplying)?;
        let members = validated_members(candidate).ok_or(TransitionRejection::InvalidTarget)?;
        if self.budget.frame_native_attempts == 0 {
            let reason = BlockedCause::PresentationUnconfirmed;
            self.fail(TransactionFailure::PresentationUnconfirmed, reason);
            return Err(TransitionRejection::Blocked(reason));
        }

        let mut writes = Vec::with_capacity(members.len());
        for target in members.into_values() {
            let write_generation = WriteGeneration {
                presentation_generation: generation,
                attempt: 1,
            };
            let write = self.frame_write(target, write_generation)?;
            self.frame_attempts.insert(
                target.member_key(),
                FrameMemberAttempt {
                    target,
                    write: write_generation,
                    started_at: now,
                    applied: false,
                    next_probe: 0,
                    stable_observation: None,
                },
            );
            writes.push(write);
        }
        self.sync_frame_transaction(generation);
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: PendingCause::FrameInFlight,
        };
        Ok(writes)
    }

    /// Advances the virtual clock or delivers a bounded timeout.
    ///
    /// Timeout while an emitted focus request awaits its `FocusSubmitted` ack is
    /// an eligibility delay, not budget consumption. It returns `None` and
    /// leaves `Pending(FocusInFlight)` unchanged.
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
        if self.overview_active {
            return Ok(PresentationEffect::None);
        }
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
        let TransactionPhase::AwaitingFrame { generation, .. } = self.transaction else {
            return Err(TransitionRejection::WrongPhase);
        };
        let pending: Vec<NativeMemberKey> = self
            .frame_attempts
            .iter()
            .filter_map(|(member, attempt)| attempt.stable_observation.is_none().then_some(*member))
            .collect();
        if pending.is_empty() {
            return self.publish_stable_frames();
        }
        let final_offset = *self
            .budget
            .frame_readback_offsets
            .last()
            .ok_or(TransitionRejection::WrongPhase)?;
        if pending.iter().any(|member| {
            self.frame_attempts
                .get(member)
                .is_some_and(|attempt| now.saturating_sub(attempt.started_at) < final_offset)
        }) {
            return Ok(PresentationEffect::None);
        }
        if pending.iter().any(|member| {
            self.frame_attempts
                .get(member)
                .is_some_and(|attempt| attempt.write.attempt >= self.budget.frame_native_attempts)
        }) {
            return Ok(self.fail(
                TransactionFailure::PresentationUnconfirmed,
                BlockedCause::PresentationUnconfirmed,
            ));
        }

        let mut retries = Vec::with_capacity(pending.len());
        for member in pending {
            let current = self
                .frame_attempts
                .get(&member)
                .copied()
                .ok_or(TransitionRejection::WrongPhase)?;
            let next_attempt = current
                .write
                .attempt
                .checked_add(1)
                .ok_or(TransitionRejection::GenerationExhausted)?;
            let write_generation = WriteGeneration {
                presentation_generation: generation,
                attempt: next_attempt,
            };
            let retry = self.frame_write(current.target, write_generation)?;
            self.frame_attempts.insert(
                member,
                FrameMemberAttempt {
                    target: current.target,
                    write: write_generation,
                    started_at: now,
                    applied: false,
                    next_probe: 0,
                    stable_observation: None,
                },
            );
            retries.push(retry);
        }
        self.sync_frame_transaction(generation);
        Ok(PresentationEffect::FrameRetry(retries))
    }

    fn timeout_focus(&mut self, now: Duration) -> Result<PresentationEffect, TransitionRejection> {
        let TransactionPhase::AwaitingFocus { .. } = self.transaction else {
            return Err(TransitionRejection::WrongPhase);
        };
        let Some(attempt) = self.focus_attempt else {
            // Waiting for eligibility: no native submission has happened and no
            // focus budget or deadline has started.
            return Ok(PresentationEffect::None);
        };
        let final_offset = *self
            .budget
            .focus_readback_offsets
            .last()
            .ok_or(TransitionRejection::WrongPhase)?;
        if now.saturating_sub(attempt.submitted_at) < final_offset {
            return Ok(PresentationEffect::None);
        }
        self.failed_focus_expectation = Some(attempt.expectation);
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
                member,
                write,
                result,
            } => self.handle_frame_write(generation, member, write, result),
            PresentationEvent::FrameReadback {
                generation,
                member,
                write,
                result,
            } => self.handle_frame_readback(generation, member, write, result, now),
            PresentationEvent::FocusSubmitted { ack } => self.handle_focus_submitted(ack, now),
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
        member: NativeMemberKey,
        write: WriteGeneration,
        result: FrameWriteResult,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.ensure_generation(generation)?;
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        if !matches!(self.transaction, TransactionPhase::AwaitingFrame { .. }) {
            return Err(TransitionRejection::WrongPhase);
        }
        let attempt = self
            .frame_attempts
            .get_mut(&member)
            .ok_or(TransitionRejection::WrongPhase)?;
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
        member: NativeMemberKey,
        write: WriteGeneration,
        result: FrameReadbackResult,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        let observed = match result {
            FrameReadbackResult::Observed(observation) => Some(observation),
            FrameReadbackResult::Missing | FrameReadbackResult::Refused => None,
        };
        if let Some(observation) = observed {
            self.last_frame_observations
                .insert(observation.member_key(), observation);
        }
        self.ensure_generation(generation)?;
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        if !matches!(self.transaction, TransactionPhase::AwaitingFrame { .. }) {
            return Err(TransitionRejection::WrongPhase);
        }

        let (target, matched, final_frame_mismatch) = {
            let attempt = self
                .frame_attempts
                .get_mut(&member)
                .ok_or(TransitionRejection::WrongPhase)?;
            if attempt.write != write {
                return Err(TransitionRejection::StaleWrite {
                    expected: attempt.write.attempt,
                    received: write.attempt,
                });
            }
            if !attempt.applied {
                return Err(TransitionRejection::WriteNotApplied);
            }
            let probe = consume_probe(
                now.saturating_sub(attempt.started_at),
                &self.budget.frame_readback_offsets,
                &mut attempt.next_probe,
            )?;
            let final_probe = probe + 1 == self.budget.frame_readback_offsets.len();
            let identity_matches =
                observed.is_some_and(|observation| observation.has_target_identity(attempt.target));
            let frame_matches = observed.is_some_and(|observation| {
                observation
                    .frame
                    .matches_with_tolerance(attempt.target.frame)
            });
            let matched = identity_matches && frame_matches;
            if matched {
                attempt.stable_observation = observed;
            }
            (
                attempt.target,
                matched,
                final_probe && identity_matches && !frame_matches,
            )
        };
        match result {
            FrameReadbackResult::Observed(observation) if matched => {
                self.record_trusted_frame(observation);
                if self
                    .frame_attempts
                    .values()
                    .all(|attempt| attempt.stable_observation.is_some())
                {
                    self.publish_stable_frames()
                } else {
                    Ok(PresentationEffect::None)
                }
            }
            FrameReadbackResult::Observed(observation) if final_frame_mismatch => {
                let mismatch = self.final_mismatch(write, target, observation)?;
                Ok(self.fail_final_mismatch(mismatch))
            }
            FrameReadbackResult::Observed(_) | FrameReadbackResult::Missing => {
                Ok(PresentationEffect::None)
            }
            FrameReadbackResult::Refused => Ok(self.fail(
                TransactionFailure::PresentationRefused,
                BlockedCause::PresentationRefused,
            )),
        }
    }

    fn handle_focus_submitted(
        &mut self,
        ack: FocusSubmissionAck,
        now: Duration,
    ) -> Result<PresentationEffect, TransitionRejection> {
        self.ensure_generation(ack.generation)?;
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let TransactionPhase::AwaitingFocus {
            generation,
            expected_item,
            expected_surface,
            expected_incarnation,
            submitted,
        } = self.transaction
        else {
            return Err(TransitionRejection::WrongPhase);
        };
        if submitted {
            return Err(TransitionRejection::WrongPhase);
        }
        let expected = FocusExpectation {
            column: self.column,
            item: expected_item,
            surface: expected_surface,
            incarnation: expected_incarnation,
        };
        if ack.column != expected.column
            || ack.item != expected.item
            || ack.surface != expected.surface
            || ack.incarnation != expected.incarnation
        {
            return Err(TransitionRejection::WrongPhase);
        }
        if self.budget.focus_native_submissions == 0 {
            return Ok(self.fail(
                TransactionFailure::PresentationUnconfirmed,
                BlockedCause::PresentationUnconfirmed,
            ));
        }
        self.focus_attempt = Some(FocusAttempt {
            expectation: expected,
            submitted_at: now,
            next_probe: 0,
            first_conflict_at: None,
        });
        self.transaction = TransactionPhase::AwaitingFocus {
            generation,
            expected_item,
            expected_surface,
            expected_incarnation,
            submitted: true,
        };
        Ok(PresentationEffect::None)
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
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
        if let PresentationSettlement::Blocked { reason, .. } = self.settlement {
            return Err(TransitionRejection::Blocked(reason));
        }
        let TransactionPhase::AwaitingFocus { .. } = self.transaction else {
            return Err(TransitionRejection::WrongPhase);
        };
        let Some(attempt) = self.focus_attempt.as_mut() else {
            return Err(TransitionRejection::FocusNotSubmitted);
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
                self.focus_attempt = None;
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

    fn apply_confirmed_focus_visit(&mut self, visit: ConfirmedFocusVisit) {
        self.last_focused_active = Some(visit.into());
        self.selection = ColumnSelection {
            item: Some(visit.item),
            reason: SelectionReason::ConfirmedFocusVisit,
        };
        if let TransactionPhase::Selecting { generation, .. } = self.transaction {
            self.transaction = TransactionPhase::Selecting {
                generation,
                selection: self.selection,
            };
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
            self.apply_confirmed_focus_visit(ConfirmedFocusVisit {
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
        let stable = self.stable.clone().ok_or(TransitionRejection::WrongPhase)?;
        let stable = StablePresentation {
            generation: current,
            ..stable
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
        self.frame_attempts.clear();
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
        if self.overview_active {
            return Err(TransitionRejection::OverviewActive);
        }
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
            reason: PendingCause::NativeEvidenceUnknown,
        };
        self.frame_attempts.clear();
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
        match cause {
            InvalidationCause::OverviewStarted => self.overview_active = true,
            InvalidationCause::OverviewEnded => self.overview_active = false,
            InvalidationCause::Viewport
            | InvalidationCause::Constraint
            | InvalidationCause::Participant
            | InvalidationCause::Incarnation => {}
        }
        self.generation = current;
        self.candidate = None;
        self.authority = None;
        self.requested_focus = false;
        self.quiet_since = None;
        self.frame_attempts.clear();
        self.focus_attempt = None;
        self.failed_focus_expectation = None;
        self.transaction = if self.overview_active {
            TransactionPhase::Failed {
                generation: current,
                reason: if cause == InvalidationCause::OverviewStarted {
                    TransactionFailure::Deferred
                } else {
                    TransactionFailure::Superseded(cause)
                },
            }
        } else {
            TransactionPhase::Selecting {
                generation: current,
                selection: self.selection,
            }
        };
        self.settlement = PresentationSettlement::Pending {
            stable: self.stable.clone(),
            reason: self.pending_evidence_cause(),
        };
        Ok(PresentationEffect::GenerationInvalidated { previous, current })
    }

    fn publish_stable_frames(&mut self) -> Result<PresentationEffect, TransitionRejection> {
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::WrongPhase)?;
        let generation = self.generation;
        let frames: Vec<FrameObservation> = self
            .frame_attempts
            .values()
            .filter_map(|attempt| attempt.stable_observation)
            .collect();
        let expected_members = candidate.members.len();
        if frames.len() != expected_members {
            return Err(TransitionRejection::WrongPhase);
        }
        let stable = StablePresentation {
            generation,
            summary: candidate.summary,
            active: candidate.active,
            frames,
        };
        self.stable_native.frames.clone_from(&stable.frames);
        self.stable = Some(stable.clone());
        self.frame_attempts.clear();

        if self.requested_focus {
            let focus_target = candidate
                .focus_target
                .ok_or(TransitionRejection::InvalidTarget)?;
            if self.budget.focus_native_submissions == 0 {
                return Ok(self.fail(
                    TransactionFailure::PresentationUnconfirmed,
                    BlockedCause::PresentationUnconfirmed,
                ));
            }
            let expectation = FocusExpectation {
                column: self.column,
                item: candidate
                    .active
                    .item
                    .ok_or(TransitionRejection::WrongPhase)?,
                surface: focus_target.window,
                incarnation: focus_target.incarnation,
            };
            self.transaction = TransactionPhase::AwaitingFocus {
                generation,
                expected_item: expectation.item,
                expected_surface: expectation.surface,
                expected_incarnation: expectation.incarnation,
                submitted: false,
            };
            self.settlement = PresentationSettlement::Pending {
                stable: self.stable.clone(),
                reason: PendingCause::FocusInFlight,
            };
            self.focus_attempt = None;
            return Ok(PresentationEffect::FocusSubmission(FocusRequest {
                generation,
                column: expectation.column,
                item: expectation.item,
                surface: expectation.surface,
                incarnation: expectation.incarnation,
                native_submissions: 1,
            }));
        }

        self.transaction = TransactionPhase::Settled { generation };
        self.settlement = PresentationSettlement::Settled { generation, stable };
        Ok(PresentationEffect::Settled)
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
        self.frame_attempts.clear();
        self.focus_attempt = None;
        PresentationEffect::Blocked(blocked_reason)
    }

    fn fail_final_mismatch(&mut self, mismatch: FinalMismatch) -> PresentationEffect {
        self.fail(
            TransactionFailure::PresentationUnconfirmed,
            BlockedCause::PresentationUnconfirmed,
        );
        PresentationEffect::FinalMismatch(mismatch)
    }

    fn final_mismatch(
        &self,
        write: WriteGeneration,
        target: PresentationTarget,
        observation: FrameObservation,
    ) -> Result<FinalMismatch, TransitionRejection> {
        Ok(FinalMismatch {
            generation: self.generation,
            write,
            target,
            observation,
            authority: self.authority.ok_or(TransitionRejection::WrongPhase)?,
        })
    }

    fn frame_write(
        &self,
        target: PresentationTarget,
        write_generation: WriteGeneration,
    ) -> Result<FrameWrite, TransitionRejection> {
        let candidate = self
            .candidate
            .as_ref()
            .ok_or(TransitionRejection::WrongPhase)?;
        let authority = self.authority.ok_or(TransitionRejection::WrongPhase)?;
        Ok(FrameWrite {
            presentation_generation: self.generation,
            write_generation,
            authority,
            derivation: candidate.derivation,
            projection_chain: candidate.projection_chain.clone(),
            target,
        })
    }

    fn sync_frame_transaction(&mut self, generation: PresentationGeneration) {
        let writes = self
            .frame_attempts
            .iter()
            .map(|(member, attempt)| (*member, attempt.write))
            .collect();
        self.transaction = TransactionPhase::AwaitingFrame { generation, writes };
    }

    fn record_trusted_frame(&mut self, observation: FrameObservation) {
        if let Some(existing) = self
            .stable_native
            .frames
            .iter_mut()
            .find(|frame| frame.member_key() == observation.member_key())
        {
            *existing = observation;
        } else {
            self.stable_native.frames.push(observation);
            self.stable_native
                .frames
                .sort_by_key(|frame| frame.member_key());
        }
    }

    fn pending_evidence_cause(&self) -> PendingCause {
        if self.overview_active {
            PendingCause::OverviewActive
        } else {
            PendingCause::NativeEvidenceUnknown
        }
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

/// Validates every fixed input needed to start a target without mutating state.
fn validated_target_request(request: &TargetRequest) -> Option<()> {
    validated_members(&request.candidate)?;
    if request.selection.item != request.candidate.active.item {
        return None;
    }
    if request.request_focus
        && (request.candidate.focus_target.is_none() || request.candidate.active.item.is_none())
    {
        return None;
    }
    Some(())
}

fn validated_members(
    candidate: &PresentationCandidate,
) -> Option<BTreeMap<NativeMemberKey, PresentationTarget>> {
    if candidate.members.is_empty() {
        return None;
    }
    let mut members: BTreeMap<NativeMemberKey, PresentationTarget> = BTreeMap::new();
    for target in &candidate.members {
        if members
            .values()
            .any(|existing| existing.window == target.window)
        {
            return None;
        }
        members.insert(target.member_key(), *target);
    }
    if let Some(focus_target) = candidate.focus_target
        && members.get(&focus_target.member_key()) != Some(&focus_target)
    {
        return None;
    }
    Some(members)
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
) -> Result<usize, TransitionRejection> {
    let Some(offset) = offsets.get(*next_probe) else {
        return Err(TransitionRejection::ProbeBudgetExhausted);
    };
    if elapsed < *offset {
        return Err(TransitionRejection::ReadbackTooEarly);
    }
    let consumed = *next_probe;
    *next_probe += 1;
    Ok(consumed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axis_fit::{AxisProjectionOutcome, MergedAxisEvidence, project_axis};

    const COLUMN: ColumnId = ColumnId(1);
    const OTHER_COLUMN: ColumnId = ColumnId(2);
    const ITEM: StackItemId = StackItemId(10);
    const OTHER_ITEM: StackItemId = StackItemId(11);

    const fn at(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    fn target_for(item: StackItemId, member: u32) -> PresentationTarget {
        PresentationTarget {
            window: WindowKey(1_000 + item.0 * 10 + u64::from(member)),
            incarnation: WindowIncarnation(20 + item.0 * 10 + u64::from(member)),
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

    fn candidate_for(
        item: StackItemId,
        member_count: u32,
        request_focus: bool,
        derivation: TargetDerivation,
    ) -> PresentationCandidate {
        let members: Vec<_> = (0..member_count)
            .map(|member| target_for(item, member))
            .collect();
        PresentationCandidate {
            summary: ColumnPresentationSummary::default(),
            active: ActivePresentation::from_item_fits(item, AxisFit::Fill, AxisFit::Fill),
            focus_target: request_focus.then(|| members[0]),
            members,
            derivation,
            projection_chain: Vec::new(),
        }
    }

    fn request_for(
        item: StackItemId,
        member_count: u32,
        request_focus: bool,
        authority: TargetAuthority,
        derivation: TargetDerivation,
    ) -> TargetRequest {
        TargetRequest {
            selection: ColumnSelection::tabs_step(item),
            candidate: candidate_for(item, member_count, request_focus, derivation),
            request_focus,
            authority,
        }
    }

    fn presentation_request(
        item: StackItemId,
        member_count: u32,
        request_focus: bool,
    ) -> TargetRequest {
        request_for(
            item,
            member_count,
            request_focus,
            TargetAuthority::PresentationOnly,
            TargetDerivation::TabsProjection,
        )
    }

    fn begin_and_issue(
        machine: &mut ColumnPresentation,
        request: TargetRequest,
    ) -> (PresentationGeneration, Vec<FrameWrite>) {
        assert_eq!(
            machine
                .begin_target(request, Duration::ZERO)
                .expect("target starts"),
            PresentationEffect::None
        );
        let generation = machine.generation();
        assert_eq!(
            machine
                .timeout(generation, at(250))
                .expect("quiet window advances"),
            PresentationEffect::ReadyToApply
        );
        let writes = machine
            .issue_frame_writes(at(250))
            .expect("applying issues one write per member");
        (generation, writes)
    }

    fn acknowledge_frames(
        machine: &mut ColumnPresentation,
        generation: PresentationGeneration,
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
                    .expect("member write applies"),
                PresentationEffect::None
            );
        }
    }

    fn readback(
        machine: &mut ColumnPresentation,
        generation: PresentationGeneration,
        write: &FrameWrite,
        result: FrameReadbackResult,
        now: Duration,
    ) -> PresentationEffect {
        machine
            .handle(
                PresentationEvent::FrameReadback {
                    generation,
                    member: write.target.member_key(),
                    write: write.write_generation,
                    result,
                },
                now,
            )
            .expect("member readback is accepted")
    }

    fn matching(write: &FrameWrite) -> FrameReadbackResult {
        FrameReadbackResult::Observed(FrameObservation::from_target(write.target))
    }

    fn mismatching(write: &FrameWrite) -> FrameReadbackResult {
        FrameReadbackResult::Observed(FrameObservation {
            frame: SlotRect {
                origin: SlotPoint { x: 90, y: 80 },
                width: 900,
                height: 700,
            },
            ..FrameObservation::from_target(write.target)
        })
    }

    fn settle_frames(
        machine: &mut ColumnPresentation,
        item: StackItemId,
        member_count: u32,
        request_focus: bool,
    ) -> (PresentationGeneration, Vec<FrameWrite>, PresentationEffect) {
        let (generation, writes) = begin_and_issue(
            machine,
            presentation_request(item, member_count, request_focus),
        );
        acknowledge_frames(machine, generation, &writes, at(250));
        let mut final_effect = PresentationEffect::None;
        for write in &writes {
            final_effect = readback(machine, generation, write, matching(write), at(500));
        }
        (generation, writes, final_effect)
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

    fn assert_awaiting_frame(machine: &ColumnPresentation) {
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFrame { .. }
        ));
    }

    fn assert_confirmed_focus_visit_selected(
        machine: &ColumnPresentation,
        visit: ConfirmedFocusVisit,
    ) {
        assert_eq!(machine.focused_active(), Some(visit.into()));
        assert_eq!(machine.selection.item, Some(visit.item));
        assert_eq!(
            machine.selection.reason,
            SelectionReason::ConfirmedFocusVisit
        );
    }

    #[test]
    fn non_focus_column_settles_without_changing_global_focus() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, _, effect) = settle_frames(&mut machine, ITEM, 1, false);

        assert_eq!(effect, PresentationEffect::Settled);
        assert_eq!(machine.focused_active(), None);
        assert_eq!(machine.selection.reason, SelectionReason::TabsStep);
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Settled {
                generation: settled
            } if settled == generation
        ));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Settled {
                generation: settled,
                ..
            } if settled == generation
        ));
    }

    #[test]
    fn pending_settled_and_blocked_are_orthogonal() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 1, false));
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

        acknowledge_frames(&mut machine, generation, &writes, at(250));
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                matching(&writes[0]),
                at(500)
            ),
            PresentationEffect::Settled
        );

        let (blocked_generation, blocked_writes) =
            begin_and_issue(&mut machine, presentation_request(OTHER_ITEM, 1, false));
        assert_eq!(
            machine
                .handle(
                    PresentationEvent::FrameWrite {
                        generation: blocked_generation,
                        member: blocked_writes[0].target.member_key(),
                        write: blocked_writes[0].write_generation,
                        result: FrameWriteResult::Refused,
                    },
                    at(250),
                )
                .expect("refusal is accepted"),
            PresentationEffect::Blocked(BlockedCause::PresentationRefused)
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationRefused,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::PresentationRefused,
                ..
            }
        ));
    }

    #[test]
    fn focus_deadline_starts_only_after_submission_ack() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes, effect) = settle_frames(&mut machine, ITEM, 1, true);
        let PresentationEffect::FocusSubmission(request) = effect else {
            panic!("stable frames must request a focus submission");
        };
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFocus {
                submitted: false,
                ..
            }
        ));

        assert_eq!(
            machine
                .timeout(generation, at(100_000))
                .expect("eligibility delay is not a timeout"),
            PresentationEffect::None
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FocusInFlight,
                ..
            }
        ));
        assert_eq!(
            machine.handle(
                PresentationEvent::FocusReadback {
                    generation,
                    result: focus_result(&writes[0], ITEM),
                },
                at(100_000),
            ),
            Err(TransitionRejection::FocusNotSubmitted)
        );

        machine
            .handle(
                PresentationEvent::FocusSubmitted {
                    ack: FocusSubmissionAck::for_request(request),
                },
                at(100_000),
            )
            .expect("submission ack starts the deadline");
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFocus {
                submitted: true,
                ..
            }
        ));
        assert_eq!(
            machine
                .timeout(generation, at(104_999))
                .expect("deadline is relative to ack"),
            PresentationEffect::None
        );
        assert_eq!(
            machine
                .timeout(generation, at(105_000))
                .expect("ack-relative deadline exhausts"),
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
    }

    #[test]
    fn focus_budget_requires_fresh_stable_conflict_evidence() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, _writes, effect) = settle_frames(&mut machine, ITEM, 1, true);
        let PresentationEffect::FocusSubmission(request) = effect else {
            panic!("focus submission expected");
        };
        machine
            .handle(
                PresentationEvent::FocusSubmitted {
                    ack: FocusSubmissionAck::for_request(request),
                },
                at(500),
            )
            .expect("focus submission ack");

        let conflict = PresentationEvent::FocusReadback {
            generation,
            result: FocusResult::Conflicting {
                confirmed_focus: WindowKey(9_999),
            },
        };
        assert_eq!(
            machine
                .handle(conflict, at(750))
                .expect("first fresh conflict is not enough"),
            PresentationEffect::None
        );
        assert_eq!(
            machine
                .handle(conflict, at(1_500))
                .expect("second stable conflict exhausts the focus budget"),
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
    }

    #[test]
    fn zero_focus_submission_budget_blocks_before_starting_a_deadline() {
        let budget = PresentationBudget {
            focus_native_submissions: 0,
            ..PresentationBudget::default()
        };
        let mut machine = ColumnPresentation::new(COLUMN, budget);
        let (_, _, effect) = settle_frames(&mut machine, ITEM, 1, true);
        assert_eq!(
            effect,
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationUnconfirmed,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::PresentationUnconfirmed,
                ..
            }
        ));
    }

    #[test]
    fn frame_budget_exhausts_after_three_member_attempts_and_requires_explicit_retry() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, first) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 1, false));
        acknowledge_frames(&mut machine, generation, &first, at(250));

        let retry_two = machine
            .timeout(generation, at(5_250))
            .expect("second attempt");
        let PresentationEffect::FrameRetry(retry_two) = retry_two else {
            panic!("second attempt expected");
        };
        assert_eq!(retry_two[0].write_generation.attempt, 2);
        acknowledge_frames(&mut machine, generation, &retry_two, at(5_250));

        let retry_three = machine
            .timeout(generation, at(10_250))
            .expect("third attempt");
        let PresentationEffect::FrameRetry(retry_three) = retry_three else {
            panic!("third attempt expected");
        };
        assert_eq!(retry_three[0].write_generation.attempt, 3);
        acknowledge_frames(&mut machine, generation, &retry_three, at(10_250));

        assert_eq!(
            machine
                .timeout(generation, at(15_250))
                .expect("final attempt exhausts"),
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
            machine.retry_explicit(presentation_request(ITEM, 1, false), at(15_251)),
            Ok(PresentationEffect::None)
        );
    }

    #[test]
    fn target_failure_ingress_maps_each_known_reason() {
        let blocked_cases = [
            (
                TargetResolutionFailure::ConstraintConflict,
                BlockedCause::ConstraintConflict,
                TransactionFailure::ConstraintConflict,
            ),
            (
                TargetResolutionFailure::UnsupportedConstraint,
                BlockedCause::UnsupportedConstraint,
                TransactionFailure::UnsupportedConstraint,
            ),
            (
                TargetResolutionFailure::Unrepresentable,
                BlockedCause::Unrepresentable,
                TransactionFailure::Unrepresentable,
            ),
        ];
        for (failure, expected, expected_transaction) in blocked_cases {
            let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
            assert_eq!(
                machine
                    .report_target_failure(failure)
                    .expect("known failure ingress"),
                PresentationEffect::Blocked(expected)
            );
            assert!(matches!(
                machine.settlement,
                PresentationSettlement::Blocked { reason, .. } if reason == expected
            ));
            assert!(matches!(
                machine.transaction,
                TransactionPhase::Failed { reason, .. }
                    if reason == expected_transaction
            ));
        }

        let mut unavailable = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        assert_eq!(
            unavailable
                .report_target_failure(TargetResolutionFailure::TargetUnavailable)
                .expect("target unavailable ingress"),
            PresentationEffect::Failed(TransactionFailure::TargetUnavailable)
        );
        assert!(matches!(
            unavailable.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::NativeEvidenceUnknown,
                ..
            }
        ));
        assert!(matches!(
            unavailable.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::TargetUnavailable,
                ..
            }
        ));
    }

    #[test]
    fn overview_latch_survives_every_generation_invalidation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::OverviewStarted,
                },
                at(500),
            )
            .expect("overview starts");
        assert!(machine.overview_active());
        for cause in [
            InvalidationCause::Viewport,
            InvalidationCause::Constraint,
            InvalidationCause::Participant,
            InvalidationCause::Incarnation,
        ] {
            machine
                .handle(PresentationEvent::ReplaceGeneration { cause }, at(600))
                .expect("invalidation while overview is active");
            assert!(machine.overview_active());
            assert!(matches!(
                machine.settlement,
                PresentationSettlement::Pending {
                    reason: PendingCause::OverviewActive,
                    ..
                }
            ));
            assert_eq!(
                machine.begin_target(presentation_request(ITEM, 1, false), at(600)),
                Err(TransitionRejection::OverviewActive)
            );
        }
        machine
            .mark_native_evidence_unknown()
            .expect("evidence unknown while overview");
        assert!(machine.overview_active());
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::OverviewActive,
                ..
            }
        ));
        assert_eq!(
            machine.report_target_failure(TargetResolutionFailure::ConstraintConflict),
            Err(TransitionRejection::OverviewActive)
        );

        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::OverviewEnded,
                },
                at(1_000),
            )
            .expect("overview ends");
        assert!(!machine.overview_active());
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::NativeEvidenceUnknown,
                ..
            }
        ));
        machine
            .begin_target(presentation_request(ITEM, 1, false), at(1_000))
            .expect("overview end admits a new target");
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::SettleWindow,
                ..
            }
        ));
    }

    #[test]
    fn generation_invalidation_rejects_late_frame_completion() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 1, false));
        acknowledge_frames(&mut machine, generation, &writes, at(250));
        machine
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::Viewport,
                },
                at(500),
            )
            .expect("viewport invalidates");
        let current = machine.generation();
        let settlement = machine.settlement.clone();
        let transaction = machine.transaction.clone();
        let late = FrameObservation::from_target(writes[0].target);
        assert_eq!(
            machine.handle(
                PresentationEvent::FrameReadback {
                    generation,
                    member: writes[0].target.member_key(),
                    write: writes[0].write_generation,
                    result: FrameReadbackResult::Observed(late),
                },
                at(500),
            ),
            Err(TransitionRejection::StaleGeneration {
                expected: current,
                received: generation,
            })
        );
        assert_eq!(
            machine.last_frame_observations().get(&late.member_key()),
            Some(&late)
        );
        assert_eq!(machine.settlement, settlement);
        assert_eq!(machine.transaction, transaction);
        assert_ne!(generation, current);
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Selecting {
                generation: selecting,
                ..
            } if selecting == current
        ));
    }

    #[test]
    fn multi_member_partial_success_retries_only_unstable_members() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 2, false));
        assert_eq!(writes.len(), 2);
        acknowledge_frames(&mut machine, generation, &writes, at(250));
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                matching(&writes[0]),
                at(500)
            ),
            PresentationEffect::None
        );
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[1],
                mismatching(&writes[1]),
                at(500),
            ),
            PresentationEffect::None
        );

        let retries = machine
            .timeout(generation, at(5_250))
            .expect("unstable member retries");
        let PresentationEffect::FrameRetry(retries) = retries else {
            panic!("partial retry expected");
        };
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].target, writes[1].target);
        assert_eq!(retries[0].write_generation.attempt, 2);

        acknowledge_frames(&mut machine, generation, &retries, at(5_250));
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &retries[0],
                matching(&retries[0]),
                at(5_500)
            ),
            PresentationEffect::Settled
        );
        let PresentationSettlement::Settled { stable, .. } = &machine.settlement else {
            panic!("all member frames should settle");
        };
        assert_eq!(stable.frames.len(), 2);
        assert_eq!(machine.stable_native().frames.len(), 2);
    }

    #[test]
    fn multi_member_final_mismatch_blocks_deterministically() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 2, false));
        acknowledge_frames(&mut machine, generation, &writes, at(250));
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                matching(&writes[0]),
                at(500)
            ),
            PresentationEffect::None
        );
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[1],
                mismatching(&writes[1]),
                at(500),
            ),
            PresentationEffect::None
        );
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[1],
                mismatching(&writes[1]),
                at(1_250),
            ),
            PresentationEffect::None
        );
        let effect = readback(
            &mut machine,
            generation,
            &writes[1],
            mismatching(&writes[1]),
            at(5_250),
        );
        let PresentationEffect::FinalMismatch(mismatch) = effect else {
            panic!("final mismatch should be explicit");
        };
        assert_eq!(mismatch.target, writes[1].target);
        assert_eq!(mismatch.write, writes[1].write_generation);
        assert!(
            mismatch
                .intent_authority()
                .column_width_alignment()
                .is_none()
        );
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Blocked {
                reason: BlockedCause::PresentationUnconfirmed,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Failed {
                reason: TransactionFailure::PresentationUnconfirmed,
                ..
            }
        ));
        assert_eq!(machine.stable_native().frames.len(), 1);
    }

    #[test]
    fn confirmed_focus_visit_updates_selection_without_starting_a_target() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let generation = machine.generation();
        let settlement = machine.settlement.clone();
        let visit = ConfirmedFocusVisit {
            column: COLUMN,
            item: ITEM,
            confirmed_focus: WindowKey(7_777),
        };
        assert_eq!(
            machine
                .confirm_focus_visit(visit)
                .expect("confirmed focus ingress"),
            PresentationEffect::FocusedActive(FocusedActive {
                column: COLUMN,
                item: ITEM,
                confirmed_focus: WindowKey(7_777),
            })
        );
        assert_eq!(machine.generation(), generation);
        assert_eq!(machine.settlement, settlement);
        assert_eq!(machine.selection.item, Some(ITEM));
        assert_eq!(
            machine.selection.reason,
            SelectionReason::ConfirmedFocusVisit
        );
        assert_eq!(machine.active, ActivePresentation::empty());
        assert!(matches!(
            machine.transaction,
            TransactionPhase::Selecting { selection, .. }
                if selection.item == Some(ITEM)
        ));
        assert_eq!(
            machine.confirm_focus_visit(ConfirmedFocusVisit {
                column: OTHER_COLUMN,
                ..visit
            }),
            Err(TransitionRejection::WrongColumn {
                expected: COLUMN,
                received: OTHER_COLUMN,
            })
        );
    }

    #[test]
    fn late_matching_focus_closes_unconfirmed_generation_without_rewrite() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes, effect) = settle_frames(&mut machine, ITEM, 1, true);
        let PresentationEffect::FocusSubmission(request) = effect else {
            panic!("focus submission expected");
        };
        machine
            .handle(
                PresentationEvent::FocusSubmitted {
                    ack: FocusSubmissionAck::for_request(request),
                },
                at(500),
            )
            .expect("focus submission ack");
        assert_eq!(
            machine
                .timeout(generation, at(5_500))
                .expect("focus deadline exhausts"),
            PresentationEffect::Blocked(BlockedCause::PresentationUnconfirmed)
        );
        let old_generation = machine.generation();
        assert_eq!(
            machine
                .handle(
                    PresentationEvent::FocusReadback {
                        generation,
                        result: focus_result(&writes[0], ITEM),
                    },
                    at(6_000),
                )
                .expect("late matching focus is an observation"),
            PresentationEffect::FocusedActive(FocusedActive {
                column: COLUMN,
                item: ITEM,
                confirmed_focus: writes[0].target.window,
            })
        );
        assert_eq!(machine.generation().get(), old_generation.get() + 1);
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Settled {
                generation: settled,
                ..
            } if settled == machine.generation()
        ));
        assert_eq!(
            machine.selection.reason,
            SelectionReason::ConfirmedFocusVisit
        );
    }

    #[test]
    fn external_adoption_is_stable_and_generation_bound() {
        let machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let generation = machine.generation();
        let observation =
            ExternalFieldObservation::new(EditId(77), FieldBinding::Width, 720, generation, at(0));
        let adoption = machine
            .adopt_external_observation(observation, at(250))
            .expect("stable external observation adopts");
        assert_eq!(adoption.revision(), EditId(77));
        assert_eq!(adoption.field(), FieldBinding::Width);
        assert_eq!(adoption.value(), 720);
        assert_eq!(
            adoption.intent(),
            AuthoredIntent::new(EditId(77), &[FieldBinding::Width]).expect("non-empty intent")
        );

        assert_eq!(
            machine.adopt_external_observation(observation, at(249)),
            Err(AdoptionRejection::NotStable {
                required: at(250),
                observed: at(249),
            })
        );
        assert_eq!(
            machine.adopt_external_observation(
                ExternalFieldObservation::new(
                    EditId(78),
                    FieldBinding::Membership,
                    1,
                    generation,
                    at(0),
                ),
                at(500),
            ),
            Err(AdoptionRejection::UnsupportedField(
                FieldBinding::Membership
            ))
        );

        let mut changed = machine;
        changed
            .handle(
                PresentationEvent::ReplaceGeneration {
                    cause: InvalidationCause::Viewport,
                },
                at(500),
            )
            .expect("viewport invalidates");
        assert_eq!(
            changed.adopt_external_observation(observation, at(500)),
            Err(AdoptionRejection::StaleGeneration {
                expected: changed.generation(),
                received: generation,
            })
        );
    }

    #[test]
    fn readback_retry_and_final_mismatch_preserve_authored_authority() {
        let authored = AuthoredIntent::new(EditId(77), &[FieldBinding::Width])
            .expect("non-empty authored fields");
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) = begin_and_issue(
            &mut machine,
            request_for(
                ITEM,
                1,
                false,
                TargetAuthority::Authored(authored),
                TargetDerivation::AuthoredProjection,
            ),
        );
        assert_eq!(
            writes[0].intent_authority(),
            &IntentAuthority::Authored {
                edit: EditId(77),
                fields: authored.fields,
            }
        );
        let manual_retry = writes[0].retry(2).expect("same-generation retry");
        assert_eq!(
            manual_retry.intent_authority(),
            writes[0].intent_authority()
        );
        acknowledge_frames(&mut machine, generation, &writes, at(250));

        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                mismatching(&writes[0]),
                at(500),
            ),
            PresentationEffect::None
        );
        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                mismatching(&writes[0]),
                at(1_250),
            ),
            PresentationEffect::None
        );
        let effect = readback(
            &mut machine,
            generation,
            &writes[0],
            mismatching(&writes[0]),
            at(5_250),
        );
        let PresentationEffect::FinalMismatch(mismatch) = effect else {
            panic!("final mismatch expected");
        };
        assert_eq!(mismatch.intent_authority(), writes[0].intent_authority());
        let gate = mismatch
            .intent_authority()
            .column_width_alignment()
            .expect("authored failure retains the field gate");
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
    fn presentation_only_cannot_construct_an_alignment_gate() {
        let presentation_only = IntentAuthority::PresentationOnly {
            presentation_generation: PresentationGeneration::INITIAL,
        };
        assert!(presentation_only.column_width_alignment().is_none());
        assert!(presentation_only.stack_item_height_alignment().is_none());
        assert!(presentation_only.height_weight_alignment().is_none());

        let authors = [
            FieldBinding::HeightPolicy,
            FieldBinding::HeightWeight,
            FieldBinding::Membership,
        ];
        for field in authors {
            let intent = AuthoredIntent::new(EditId(1), &[field]).expect("field binding");
            let authority = IntentAuthority::Authored {
                edit: intent.edit,
                fields: intent.fields,
            };
            assert_eq!(
                authority.column_width_alignment().is_none(),
                field != FieldBinding::Width
            );
        }
    }

    #[test]
    fn final_identity_mismatch_never_offers_alignment_authority() {
        let authored = AuthoredIntent::new(EditId(77), &[FieldBinding::Width])
            .expect("non-empty authored fields");
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) = begin_and_issue(
            &mut machine,
            request_for(
                ITEM,
                1,
                false,
                TargetAuthority::Authored(authored),
                TargetDerivation::AuthoredProjection,
            ),
        );
        acknowledge_frames(&mut machine, generation, &writes, at(250));
        let wrong_surface = FrameObservation {
            incarnation: WindowIncarnation(writes[0].target.incarnation.0 + 1),
            ..FrameObservation::from_target(writes[0].target)
        };
        for now in [at(500), at(1_250), at(5_250)] {
            assert_eq!(
                readback(
                    &mut machine,
                    generation,
                    &writes[0],
                    FrameReadbackResult::Observed(wrong_surface),
                    now,
                ),
                PresentationEffect::None
            );
        }
        assert!(!matches!(
            machine.settlement,
            PresentationSettlement::Blocked { .. }
        ));
        let retry = machine
            .timeout(generation, at(5_250))
            .expect("identity mismatch remains retryable");
        let PresentationEffect::FrameRetry(retry) = retry else {
            panic!("a wrong incarnation must not become a final alignment mismatch");
        };
        assert_eq!(retry[0].write_generation.attempt, 2);
        assert_eq!(retry[0].target, writes[0].target);
    }

    #[test]
    fn missing_focus_target_is_rejected_before_state_mutation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (_, _, effect) = settle_frames(&mut machine, ITEM, 1, false);
        assert_eq!(effect, PresentationEffect::Settled);
        let before = (
            machine.generation(),
            machine.selection,
            machine.summary,
            machine.active,
            machine.settlement.clone(),
            machine.transaction.clone(),
            machine.candidate.clone(),
            machine.stable_native().clone(),
        );

        let mut request = presentation_request(ITEM, 1, true);
        request.candidate.focus_target = None;
        assert_eq!(
            machine.begin_target(request, at(1_000)),
            Err(TransitionRejection::InvalidTarget)
        );
        assert_eq!(
            (
                machine.generation(),
                machine.selection,
                machine.summary,
                machine.active,
                machine.settlement.clone(),
                machine.transaction.clone(),
                machine.candidate.clone(),
                machine.stable_native().clone(),
            ),
            before
        );
    }

    #[test]
    fn invalid_focus_target_identity_is_rejected_before_state_mutation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (_, _, effect) = settle_frames(&mut machine, ITEM, 2, false);
        assert_eq!(effect, PresentationEffect::Settled);
        let before = (
            machine.generation(),
            machine.selection,
            machine.summary,
            machine.active,
            machine.settlement.clone(),
            machine.transaction.clone(),
            machine.candidate.clone(),
            machine.stable_native().clone(),
            machine.stable.clone(),
            machine.last_frame_observations().clone(),
            machine.focused_active(),
        );

        let mut request = presentation_request(ITEM, 2, true);
        let mut wrong_focus_target = request.candidate.members[0];
        wrong_focus_target.incarnation = WindowIncarnation(wrong_focus_target.incarnation.0 + 1);
        assert_eq!(
            wrong_focus_target.window,
            request.candidate.members[0].window
        );
        request.candidate.focus_target = Some(wrong_focus_target);
        assert_eq!(
            machine.begin_target(request, at(1_000)),
            Err(TransitionRejection::InvalidTarget)
        );
        assert_eq!(
            (
                machine.generation(),
                machine.selection,
                machine.summary,
                machine.active,
                machine.settlement.clone(),
                machine.transaction.clone(),
                machine.candidate.clone(),
                machine.stable_native().clone(),
                machine.stable.clone(),
                machine.last_frame_observations().clone(),
                machine.focused_active(),
            ),
            before
        );
        assert_eq!(machine.stable_native().frames.len(), 2);
        assert!(machine.frame_attempts.is_empty());
        assert!(machine.focus_attempt.is_none());
    }

    #[test]
    fn selection_active_mismatch_is_rejected_before_state_mutation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (_, _, effect) = settle_frames(&mut machine, ITEM, 1, false);
        assert_eq!(effect, PresentationEffect::Settled);
        let before = (
            machine.generation(),
            machine.selection,
            machine.summary,
            machine.active,
            machine.settlement.clone(),
            machine.transaction.clone(),
            machine.candidate.clone(),
            machine.stable_native().clone(),
        );

        let mut request = presentation_request(ITEM, 1, false);
        request.selection = ColumnSelection::tabs_step(OTHER_ITEM);
        assert_eq!(
            machine.begin_target(request, at(1_000)),
            Err(TransitionRejection::InvalidTarget)
        );
        assert_eq!(
            (
                machine.generation(),
                machine.selection,
                machine.summary,
                machine.active,
                machine.settlement.clone(),
                machine.transaction.clone(),
                machine.candidate.clone(),
                machine.stable_native().clone(),
            ),
            before
        );
    }

    #[test]
    fn confirmed_focus_visit_does_not_rewrite_in_flight_focus_expectation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let (generation, writes) =
            begin_and_issue(&mut machine, presentation_request(ITEM, 1, true));
        acknowledge_frames(&mut machine, generation, &writes, at(250));

        let candidate_before = machine.candidate.clone();
        let transaction_before = machine.transaction.clone();
        let visit = ConfirmedFocusVisit {
            column: COLUMN,
            item: OTHER_ITEM,
            confirmed_focus: WindowKey(7_777),
        };
        assert_eq!(
            machine
                .confirm_focus_visit(visit)
                .expect("confirmed focus ingress"),
            PresentationEffect::FocusedActive(visit.into())
        );
        assert_eq!(machine.candidate, candidate_before);
        assert_eq!(machine.transaction, transaction_before);
        assert_eq!(machine.focused_active(), Some(visit.into()));
        assert_eq!(machine.selection.item, Some(OTHER_ITEM));
        assert_eq!(
            machine.selection.reason,
            SelectionReason::ConfirmedFocusVisit
        );

        let effect = readback(
            &mut machine,
            generation,
            &writes[0],
            matching(&writes[0]),
            at(500),
        );
        let PresentationEffect::FocusSubmission(request) = effect else {
            panic!("stable original frames must publish the original focus request");
        };
        assert_eq!(request.generation, generation);
        assert_eq!(request.item, ITEM);
        assert_eq!(request.surface, writes[0].target.window);
        assert_eq!(request.incarnation, writes[0].target.incarnation);
        assert_ne!(request.item, OTHER_ITEM);
        assert_eq!(machine.focused_active(), Some(visit.into()));
        assert_eq!(machine.selection.item, Some(OTHER_ITEM));
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FocusInFlight,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFocus {
                generation: awaiting_generation,
                expected_item: ITEM,
                expected_surface,
                expected_incarnation,
                submitted: false,
            } if awaiting_generation == generation
                && expected_surface == writes[0].target.window
                && expected_incarnation == writes[0].target.incarnation
        ));
    }

    #[test]
    fn multi_member_confirmed_focus_visit_does_not_rewrite_in_flight_focus_expectation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let request = presentation_request(ITEM, 2, true);
        let candidate_before = request.candidate.clone();
        let expected_item = candidate_before
            .active
            .item
            .expect("focus request has an active item");
        let expected_focus_target = candidate_before
            .focus_target
            .expect("focus request has a focus target");
        let (generation, writes) = begin_and_issue(&mut machine, request);
        assert_eq!(writes.len(), 2);
        acknowledge_frames(&mut machine, generation, &writes, at(250));

        assert_eq!(
            readback(
                &mut machine,
                generation,
                &writes[0],
                matching(&writes[0]),
                at(500),
            ),
            PresentationEffect::None
        );
        assert_awaiting_frame(&machine);
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FrameInFlight,
                ..
            }
        ));

        let transaction_before_visit = machine.transaction.clone();
        let settlement_before_visit = machine.settlement.clone();
        let stable_native_before_visit = machine.stable_native().clone();
        let visit = ConfirmedFocusVisit {
            column: COLUMN,
            item: OTHER_ITEM,
            confirmed_focus: WindowKey(7_777),
        };
        assert_eq!(
            machine
                .confirm_focus_visit(visit)
                .expect("confirmed focus ingress"),
            PresentationEffect::FocusedActive(visit.into())
        );
        assert_eq!(machine.candidate, Some(candidate_before.clone()));
        assert_eq!(machine.transaction, transaction_before_visit);
        assert_eq!(machine.settlement, settlement_before_visit);
        assert_eq!(machine.stable_native(), &stable_native_before_visit);
        assert_confirmed_focus_visit_selected(&machine, visit);
        assert_awaiting_frame(&machine);

        let effect = readback(
            &mut machine,
            generation,
            &writes[1],
            matching(&writes[1]),
            at(500),
        );
        let PresentationEffect::FocusSubmission(request) = effect else {
            panic!("stable original frames must publish one original focus request");
        };
        assert_eq!(request.generation, generation);
        assert_eq!(request.column, COLUMN);
        assert_eq!(request.item, expected_item);
        assert_eq!(request.surface, expected_focus_target.window);
        assert_eq!(request.incarnation, expected_focus_target.incarnation);
        assert_eq!(request.surface, writes[0].target.window);
        assert_eq!(request.incarnation, writes[0].target.incarnation);
        assert_ne!(request.item, visit.item);
        assert_eq!(request.native_submissions, 1);
        assert_confirmed_focus_visit_selected(&machine, visit);
        assert_eq!(machine.stable_native().frames.len(), 2);
        assert!(machine.frame_attempts.is_empty());
        assert!(machine.focus_attempt.is_none());
        assert!(matches!(
            machine.settlement,
            PresentationSettlement::Pending {
                reason: PendingCause::FocusInFlight,
                ..
            }
        ));
        assert!(matches!(
            machine.transaction,
            TransactionPhase::AwaitingFocus {
                generation: awaiting_generation,
                expected_item: original_item,
                expected_surface,
                expected_incarnation,
                submitted: false,
            } if awaiting_generation == generation
                && original_item == expected_item
                && expected_surface == expected_focus_target.window
                && expected_incarnation == expected_focus_target.incarnation
        ));
    }

    #[test]
    fn invalid_multi_member_candidate_does_not_advance_generation() {
        let mut machine = ColumnPresentation::new(COLUMN, PresentationBudget::default());
        let generation = machine.generation();
        let mut request = presentation_request(ITEM, 1, false);
        request.candidate.members.clear();
        assert_eq!(
            machine.begin_target(request, Duration::ZERO),
            Err(TransitionRejection::InvalidTarget)
        );
        assert_eq!(machine.generation(), generation);

        let mut duplicate = presentation_request(ITEM, 2, false);
        duplicate.candidate.members[1] = duplicate.candidate.members[0];
        assert_eq!(
            machine.begin_target(duplicate, Duration::ZERO),
            Err(TransitionRejection::InvalidTarget)
        );
        assert_eq!(machine.generation(), generation);
    }

    #[test]
    fn authored_axis_fit_projection_keeps_alignment_gate() {
        let AxisProjectionOutcome::Classified(classification) =
            project_axis(800, 700, MergedAxisEvidence::Known { min: 500, max: 900 })
        else {
            panic!("expected a classified authored projection");
        };
        let authored = AuthoredIntent::new(EditId(77), &[FieldBinding::Width])
            .expect("non-empty authored fields");
        let mut request = request_for(
            ITEM,
            1,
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
        let (_, writes) = begin_and_issue(&mut machine, request);
        assert_eq!(writes[0].projection_chain[0].fit, AxisFit::Fill);
        assert!(
            writes[0]
                .intent_authority()
                .column_width_alignment()
                .is_some()
        );
    }
}
