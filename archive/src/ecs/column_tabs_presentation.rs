//! Column Tabs presentation: diagnostics, ownership, selection, and focus.
//!
//! This is the integration layer that turns the pure geometry in
//! `crate::column_tabs` into native effects. It is not the geometry itself and
//! not a second configuration owner: `src/column_tabs.rs` decides what a
//! column's content looks like, and this module decides what Spool does about
//! it under the mode `Config::column_default_mode` and each column override select.
//!
//! Observation remains separate from native geometry. `Enabled` may remove a
//! confirmed-ineligible stack item from the active strip and mark all of its
//! members floating. A successful `TabsStep` is the one path that may request
//! native focus for the selected representative; ownership markers filter every
//! ordinary raise plan around that explicit grant.

#![allow(
    dead_code,
    reason = "the published snapshot is the seam for the next Bar and inspection slices"
)]

use std::collections::{HashMap, HashSet};

use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::component::Component;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, In, Query, Res, ResMut, SystemParam};
use bevy::math::IRect;
use bevy::prelude::Entity;
use spool_shared_types::commands::{FocusStep, TabsCommandTarget};
use tracing::debug;

use crate::axis_fit::{
    MergedAxisEvidence, NativeAxisConversion, NativeAxisObservation,
    convert_native_axis_observation, merge_axis_evidence,
};
use crate::column_tabs::ColumnMode;
use crate::column_tabs_input::{
    NormalizedVerticalInput, RawVerticalInput, ScrollDirection, SelectionBoundary, StepDirection,
    TabsParticipant, TabsSelectionInput, TabsSelectionOutcome, VerticalInputConfig,
    VerticalInputNormalizer, plan_tabs_selection,
};
use crate::config::Config;
use crate::ecs::focus::{FocusRequestSource, FocusWindow};
use crate::ecs::layout::{ColumnId, LayoutStrip, StackItemId, WidthProjectionBlocked, WindowItem};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::{ConfirmedFocus, Windows};
use crate::ecs::participation::{Participation, ParticipationFacts, SizeEvidence};
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::tiled_visibility::ParkedTile;
use crate::ecs::tiling_state::{
    Tiling, TilingDecision, is_sticky_floating, too_large_axis_of, write_decision,
};
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, DockPosition, Floating, Initializing,
    MissionControlActive, NativeFullscreen, NativeWindowSizeRange, StripOffset, WindowVisibility,
};
use crate::manager::{Display, Window, WindowManager, WindowPadding, origin_from};
use crate::platform::WindowIncarnation;
use crate::presentation::{ColumnSelection, SelectionReason, StackItemId as SelectionItemId};
use crate::tiling_core::{
    ColumnWidth, ColumnWidthOutcome, NativeAxisMemberObservation, TilingEligibility, TilingState,
    TilingViewport, TooLargeAxis, classify_native_item_eligibility, observe_tiling_state,
    resolve_column_width,
};

/// The `(strip, column, item)` identity one Tabs ownership names.
///
/// `TabsOwned` is this identity plus the presentation generation the ownership
/// projection held when the marker was written. The identity answers *which*
/// item is owned; the generation answers *whether the marker still belongs to
/// the projection the caller is judging against*. Both comparisons live on
/// these two types, so no call site compares the fields by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsOwnership {
    pub(crate) strip: Entity,
    pub(crate) column: ColumnId,
    pub(crate) item: StackItemId,
}

/// A window currently owned by an Enabled, visible `TabsFill` column.
///
/// The marker is the queryable ownership fact used by every raise path. It is
/// deliberately separate from layout membership: ordinary Stack windows remain
/// `LayoutStrip` members but never carry this marker.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsOwned {
    strip: Entity,
    column: ColumnId,
    item: StackItemId,
    presentation_generation: u64,
}

impl TabsOwned {
    /// The marker this frame's ownership projection writes for `ownership`.
    pub(crate) fn new(ownership: TabsOwnership, presentation_generation: u64) -> Self {
        Self {
            strip: ownership.strip,
            column: ownership.column,
            item: ownership.item,
            presentation_generation,
        }
    }

    /// The ownership identity this marker states, without its generation.
    pub(crate) fn ownership(&self) -> TabsOwnership {
        TabsOwnership {
            strip: self.strip,
            column: self.column,
            item: self.item,
        }
    }

    /// The presentation generation the projection held when this marker was
    /// written.
    pub(crate) fn presentation_generation(&self) -> u64 {
        self.presentation_generation
    }

    /// Whether this marker already states `ownership` at
    /// `presentation_generation`, so the ownership projection has nothing to
    /// write for it this frame.
    pub(crate) fn is_projection_of(
        &self,
        ownership: TabsOwnership,
        presentation_generation: u64,
    ) -> bool {
        self.ownership() == ownership && self.presentation_generation == presentation_generation
    }
}

#[derive(Resource, Debug, Default)]
pub(crate) struct TabsPresentationState {
    generation: u64,
    selection_revision: u64,
    effects_allowed: bool,
}

impl TabsPresentationState {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    fn bump(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1).max(1);
        self.generation
    }

    #[cfg(test)]
    pub(crate) fn invalidate_for_test(&mut self) -> u64 {
        self.bump()
    }

    fn observe_inputs(&mut self, selection_revision: u64, effects_allowed: bool) -> bool {
        let changed = self.selection_revision != selection_revision
            || self.effects_allowed != effects_allowed;
        self.selection_revision = selection_revision;
        self.effects_allowed = effects_allowed;
        changed
    }
}

/// The one explicit Tabs focus/raise grant currently in flight.
///
/// `generation` is the presentation/permit generation. The remaining identity
/// fields make the grant stale as soon as selection, ownership, or the native
/// window incarnation changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsRaisePermit {
    target: Entity,
    owned: TabsOwned,
    incarnation: WindowIncarnation,
    selection_revision: u64,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabsRaisePhase {
    Issued,
    Registered,
    Submitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TabsRaiseRecord {
    permit: TabsRaisePermit,
    phase: TabsRaisePhase,
    order_repair_attempted: bool,
}

/// A queued Tabs focus/raise request, before it becomes a permit.
///
/// The fields are private so the grant comparison can only be asked, never
/// re-listed, from another module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsFocusRequest {
    target: Entity,
    owned: TabsOwned,
    incarnation: WindowIncarnation,
    selection_revision: u64,
}

impl TabsFocusRequest {
    pub(crate) fn new(
        target: Entity,
        owned: TabsOwned,
        incarnation: WindowIncarnation,
        selection_revision: u64,
    ) -> Self {
        Self {
            target,
            owned,
            incarnation,
            selection_revision,
        }
    }
}

/// Which state a Tabs grant is judged against.
///
/// The two variants are the two strictness levels that genuinely exist; neither
/// is an escape hatch. The ownership projection pass runs before this frame's
/// markers and native reads are written, so it can only judge the projection it
/// just computed. Every other decision point re-reads the ownership markers and
/// the native window. A stricter level is added here, once, and gets its own
/// [`TabsStale`] name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabsAuthEvidence {
    /// The target's `TabsOwned` marker and its native incarnation.
    Markers {
        owned: Option<TabsOwned>,
        incarnation: Option<WindowIncarnation>,
    },
    /// The ownership this frame's ownership projection states for the target.
    Projection { owned: Option<TabsOwnership> },
}

/// Everything a Tabs grant is judged against, observed once per decision point.
///
/// The two counters are read from their owners here, so a caller cannot pair
/// the selection revision with the presentation generation in the wrong order,
/// and the comparison itself lives once, in [`TabsGrant::is_current`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsAuthFacts {
    evidence: TabsAuthEvidence,
    selection_revision: u64,
    presentation_generation: u64,
}

impl TabsAuthFacts {
    /// Facts read from the ownership markers. `None` for either observation
    /// means the state does not currently state it — the target is not
    /// Tabs-owned, or its native window is unknown — and a grant bound to it is
    /// stale.
    pub(crate) fn from_markers(
        owned: Option<TabsOwned>,
        incarnation: Option<WindowIncarnation>,
        selection: &TabsSelectionState,
        presentation: &TabsPresentationState,
    ) -> Self {
        Self::observed(
            TabsAuthEvidence::Markers { owned, incarnation },
            selection,
            presentation,
        )
    }

    /// Facts read from this frame's ownership projection, before markers and
    /// native state are re-written.
    pub(crate) fn from_projection(
        owned: Option<TabsOwnership>,
        selection: &TabsSelectionState,
        presentation: &TabsPresentationState,
    ) -> Self {
        Self::observed(
            TabsAuthEvidence::Projection { owned },
            selection,
            presentation,
        )
    }

    fn observed(
        evidence: TabsAuthEvidence,
        selection: &TabsSelectionState,
        presentation: &TabsPresentationState,
    ) -> Self {
        Self {
            evidence,
            selection_revision: selection.revision(),
            presentation_generation: presentation.generation(),
        }
    }
}

/// Why a Tabs grant no longer authorizes the effect it was issued for.
///
/// Every variant is one dimension of the same comparison. [`TabsGrant::is_current`]
/// returns the first dimension that fails, in this order:
///
/// 1. `OwnershipReleased`
/// 2. `OwnershipMoved`
/// 3. `OwnershipRewritten` (marker evidence only)
/// 4. `IncarnationChanged` (marker evidence only)
/// 5. `PresentationAdvanced`
/// 6. `SelectionAdvanced`
///
/// A call site chooses only the consequence of a stale grant — clear it, block
/// the focus request, or return silently — never the dimensions it checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabsStale {
    /// Nothing owns the target now, or its ownership is not observable.
    OwnershipReleased,
    /// A different `(strip, column, item)` owns the target now.
    OwnershipMoved {
        granted: TabsOwnership,
        current: TabsOwnership,
    },
    /// The ownership marker carries a different presentation generation than the
    /// grant, so the grant is no longer bound to what the marker states.
    OwnershipRewritten,
    /// The native window behind the target is a different incarnation, or is
    /// unknown.
    IncarnationChanged,
    /// The presentation projection moved past the generation the grant names.
    PresentationAdvanced,
    /// The remembered selection moved past the revision the grant names.
    SelectionAdvanced,
    /// The raise state no longer holds this grant at all.
    GrantReleased,
    /// The grant already advanced past the phase this decision consumes.
    GrantAdvanced,
}

/// A Tabs grant: the ownership, native window, and selection one focus/raise
/// request authorizes.
///
/// A queued [`TabsFocusRequest`] and an issued [`TabsRaisePermit`] name exactly
/// these facts, so both answer "is this still the current grant?" through this
/// one implementation. The grants' fields stay private to this module, so no
/// call site can re-list the comparison.
pub(crate) trait TabsGrant: Copy {
    fn owned(&self) -> TabsOwned;
    fn incarnation(&self) -> WindowIncarnation;
    fn selection_revision(&self) -> u64;

    /// The one staleness comparison, in the order documented on [`TabsStale`].
    fn is_current(&self, facts: &TabsAuthFacts) -> Result<(), TabsStale> {
        let granted = self.owned();
        match facts.evidence {
            TabsAuthEvidence::Markers { owned, incarnation } => {
                let marker = owned.ok_or(TabsStale::OwnershipReleased)?;
                if marker.ownership() != granted.ownership() {
                    return Err(ownership_moved(granted, marker.ownership()));
                }
                if marker.presentation_generation() != granted.presentation_generation() {
                    return Err(TabsStale::OwnershipRewritten);
                }
                if incarnation != Some(self.incarnation()) {
                    return Err(TabsStale::IncarnationChanged);
                }
            }
            TabsAuthEvidence::Projection { owned } => {
                let projected = owned.ok_or(TabsStale::OwnershipReleased)?;
                if projected != granted.ownership() {
                    return Err(ownership_moved(granted, projected));
                }
            }
        }
        if granted.presentation_generation() != facts.presentation_generation {
            return Err(TabsStale::PresentationAdvanced);
        }
        if self.selection_revision() != facts.selection_revision {
            return Err(TabsStale::SelectionAdvanced);
        }
        Ok(())
    }
}

fn ownership_moved(granted: TabsOwned, current: TabsOwnership) -> TabsStale {
    TabsStale::OwnershipMoved {
        granted: granted.ownership(),
        current,
    }
}

impl TabsGrant for TabsRaisePermit {
    fn owned(&self) -> TabsOwned {
        self.owned
    }

    fn incarnation(&self) -> WindowIncarnation {
        self.incarnation
    }

    fn selection_revision(&self) -> u64 {
        self.selection_revision
    }
}

impl TabsGrant for TabsFocusRequest {
    fn owned(&self) -> TabsOwned {
        self.owned
    }

    fn incarnation(&self) -> WindowIncarnation {
        self.incarnation
    }

    fn selection_revision(&self) -> u64 {
        self.selection_revision
    }
}

#[derive(Resource, Debug, Default)]
pub(crate) struct TabsRaiseState {
    permit: Option<TabsRaiseRecord>,
    pending: Option<TabsFocusRequest>,
    generation: u64,
}

impl TabsRaiseState {
    pub(crate) fn permit(&self) -> Option<TabsRaisePermit> {
        self.permit.map(|record| record.permit)
    }

    pub(crate) fn clear(&mut self) {
        self.permit = None;
        self.pending = None;
    }

    pub(crate) fn queue(&mut self, request: TabsFocusRequest) {
        self.permit = None;
        self.pending = Some(request);
    }

    fn take_pending(&mut self) -> Option<TabsFocusRequest> {
        self.pending.take()
    }

    fn issue(&mut self, request: TabsFocusRequest) -> TabsRaisePermit {
        self.generation = self.generation.wrapping_add(1).max(1);
        let permit = TabsRaisePermit {
            target: request.target,
            owned: request.owned,
            incarnation: request.incarnation,
            selection_revision: request.selection_revision,
            generation: self.generation,
        };
        self.permit = Some(TabsRaiseRecord {
            permit,
            phase: TabsRaisePhase::Issued,
            order_repair_attempted: false,
        });
        self.pending = None;
        permit
    }

    /// Admits the issued grant for its one effect.
    ///
    /// The grant must still be the live one, still describe the state it was
    /// issued for, and still be in the phase this decision consumes.
    pub(crate) fn register(
        &mut self,
        permit: TabsRaisePermit,
        facts: &TabsAuthFacts,
    ) -> Result<(), TabsStale> {
        permit.is_current(facts)?;
        self.advance(permit, TabsRaisePhase::Issued, TabsRaisePhase::Registered)
    }

    /// Spends the registered grant on the native focus submission.
    pub(crate) fn consume_for_submission(
        &mut self,
        permit: TabsRaisePermit,
        facts: &TabsAuthFacts,
    ) -> Result<(), TabsStale> {
        permit.is_current(facts)?;
        self.advance(
            permit,
            TabsRaisePhase::Registered,
            TabsRaisePhase::Submitted,
        )
    }

    fn advance(
        &mut self,
        permit: TabsRaisePermit,
        from: TabsRaisePhase,
        to: TabsRaisePhase,
    ) -> Result<(), TabsStale> {
        let Some(record) = &mut self.permit else {
            return Err(TabsStale::GrantReleased);
        };
        if record.permit != permit {
            return Err(TabsStale::GrantReleased);
        }
        if record.phase != from {
            return Err(TabsStale::GrantAdvanced);
        }
        record.phase = to;
        Ok(())
    }

    fn order_repair_attempted(&self, permit: TabsRaisePermit) -> bool {
        self.permit
            .is_some_and(|record| record.permit == permit && record.order_repair_attempted)
    }

    fn mark_order_repair_attempted(&mut self, permit: TabsRaisePermit) -> bool {
        let Some(record) = &mut self.permit else {
            return false;
        };
        if record.permit != permit || record.order_repair_attempted {
            return false;
        }
        record.order_repair_attempted = true;
        true
    }
}

/// Per-strip remembered Tabs selection. The map survives a column leaving Tabs
/// mode; Render only consumes an entry while that column is actually `TabsFill`.
#[derive(Resource, Debug, Default)]
pub(crate) struct TabsSelectionState {
    selections: HashMap<(Entity, ColumnId), StackItemId>,
    revision: u64,
}

impl TabsSelectionState {
    pub(crate) fn get(&self, strip: Entity, column: ColumnId) -> Option<StackItemId> {
        self.selections.get(&(strip, column)).copied()
    }

    /// Stores a selection, returning whether it changed and bumping the revision
    /// only on a real edit.
    pub(crate) fn set(&mut self, strip: Entity, column: ColumnId, item: StackItemId) -> bool {
        if self.get(strip, column) == Some(item) {
            return false;
        }
        self.selections.insert((strip, column), item);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Drops remembered selections whose exact item no longer exists in a
    /// strip. Other strips are untouched, and an unchanged map does not bump
    /// the revision.
    fn retain_items(
        &mut self,
        strip: Entity,
        mut valid: impl FnMut(ColumnId, StackItemId) -> bool,
    ) -> bool {
        let before = self.selections.len();
        self.selections.retain(|(candidate_strip, column), item| {
            *candidate_strip != strip || valid(*column, *item)
        });
        let changed = self.selections.len() != before;
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }
}

/// Establishes a fresh Tabs column's remembered item from confirmed focus.
///
/// This is the one implementation of the "first presented as Tabs" rule. The
/// `column-mode` command calls it while applying a transition so the rest of the
/// same action batch already sees the remembered item; the ownership
/// reconciliation calls it for every other path that starts presenting Tabs.
/// Existing valid memory is authoritative and is never replaced, and an absent
/// confirmed focus initializes nothing rather than falling into the first item.
pub(crate) fn initialize_selection_from_confirmed_focus(
    strip_entity: Entity,
    column: ColumnId,
    items: &[WindowItem],
    focused: Option<Entity>,
    selection: &mut TabsSelectionState,
) -> bool {
    let remembered_is_valid = selection
        .get(strip_entity, column)
        .is_some_and(|item| items.iter().any(|candidate| candidate.id() == item));
    if remembered_is_valid {
        return false;
    }
    let Some(focused) = focused else {
        return false;
    };
    let Some(item) = items.iter().find(|item| item.members().contains(&focused)) else {
        return false;
    };
    selection.set(strip_entity, column, item.id())
}

#[derive(Clone, Copy, Debug)]
struct TabsScrollContext {
    normalizer: VerticalInputNormalizer,
    threshold: f64,
    target: TabsCommandTarget,
}

/// Per-column vertical scroll accumulation for the user-bound `TabsScroll`
/// command. Entries only survive while their column remains an active, visible
/// Enabled `TabsFill`.
#[derive(Resource, Debug, Default)]
pub(crate) struct TabsScrollState {
    contexts: HashMap<(Entity, ColumnId), TabsScrollContext>,
}

impl TabsScrollState {
    pub(crate) fn accumulator(&self, strip: Entity, column: ColumnId) -> Option<f64> {
        self.contexts
            .get(&(strip, column))
            .map(|context| context.normalizer.accumulator())
    }

    fn clear(&mut self) {
        self.contexts.clear();
    }

    fn clear_column(&mut self, strip: Entity, column: ColumnId) {
        self.contexts.remove(&(strip, column));
    }

    fn retain_columns(&mut self, active: &HashSet<(Entity, ColumnId)>) {
        self.contexts.retain(|key, _| active.contains(key));
    }

    fn normalize(
        &mut self,
        strip: Entity,
        column: ColumnId,
        target: TabsCommandTarget,
        threshold: f64,
        delta: f64,
    ) -> NormalizedVerticalInput {
        let key = (strip, column);
        let config = VerticalInputConfig::new(threshold, ScrollDirection::Natural)
            .expect("Tabs scroll threshold is validated before normalization");
        let context = self.contexts.entry(key).or_insert(TabsScrollContext {
            normalizer: VerticalInputNormalizer::new(config),
            threshold,
            target,
        });
        if context.threshold.to_bits() != threshold.to_bits() || context.target != target {
            *context = TabsScrollContext {
                normalizer: VerticalInputNormalizer::new(config),
                threshold,
                target,
            };
        }
        context
            .normalizer
            .normalize(RawVerticalInput::ScrollDelta(delta))
    }
}

/// The latest read-only diagnostic snapshot and the sticky item states used to
/// produce it. `Off` leaves this resource untouched.
#[derive(Resource, Debug, Default)]
pub(crate) struct ColumnTabsDiagnostics {
    pub(crate) snapshot: Option<ColumnTabsSnapshot>,
    item_states: HashMap<(Entity, StackItemId), TilingState>,
}

impl ColumnTabsDiagnostics {
    pub(crate) fn item_state(&self, strip: Entity, item: StackItemId) -> Option<TilingState> {
        self.item_states.get(&(strip, item)).copied()
    }
}

/// Why the most recent diagnostic pass could not produce column diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnTabsStatus {
    Unobserved,
    Ready,
    ConfigMissing,
    ActiveDisplayMissing,
    ActiveDisplayNotUnique {
        count: usize,
    },
    ActiveWorkspaceMissing,
    ActiveWorkspaceNotUnique {
        count: usize,
    },
    ActiveWorkspaceParentMismatch {
        display: Entity,
        strip: Entity,
        strip_parent: Entity,
    },
    ViewportUnrepresentable {
        display: Entity,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnTabsViewport {
    pub(crate) width: i64,
    pub(crate) height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColumnTabsSnapshot {
    pub(crate) status: ColumnTabsStatus,
    pub(crate) display: Option<Entity>,
    pub(crate) strip: Option<Entity>,
    pub(crate) viewport: Option<ColumnTabsViewport>,
    pub(crate) columns: Vec<TabsColumnDiagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabsMemberDiagnostic {
    pub(crate) entity: Entity,
    pub(crate) window_found: bool,
    pub(crate) window_id: Option<crate::platform::WinID>,
    pub(crate) visibility: TabsMemberVisibility,
    pub(crate) focus_switch_eligible: bool,
    pub(crate) effective_tabs_participant: bool,
    pub(crate) padding: Option<WindowPadding>,
    pub(crate) native_range: Option<NativeWindowSizeRange>,
    pub(crate) horizontal: NativeAxisObservation,
    pub(crate) vertical: NativeAxisObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabsMemberVisibility {
    Visible,
    Minimized,
    Hidden,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabsItemDiagnostic {
    pub(crate) item: StackItemId,
    pub(crate) members: Vec<TabsMemberDiagnostic>,
    pub(crate) prior_state: TilingState,
    pub(crate) sticky_state: TilingState,
    pub(crate) eligibility: TilingEligibility,
    pub(crate) too_large_axis: Option<TooLargeAxis>,
    pub(crate) evidence_pending: bool,
    pub(crate) horizontal_evidence: Option<MergedAxisEvidence>,
    pub(crate) vertical_evidence: Option<MergedAxisEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabsColumnDiagnostic {
    pub(crate) index: usize,
    /// The mode this column was explicitly pinned to, if any. `None` means the
    /// column follows the configured default, so the effective mode is the
    /// default's — content-derived under `auto`.
    pub(crate) mode_override: Option<ColumnMode>,
    pub(crate) items: Vec<TabsItemDiagnostic>,
    pub(crate) eligibility_ok: bool,
    pub(crate) pending_items: Vec<StackItemId>,
    pub(crate) blocked_items: Vec<StackItemId>,
    pub(crate) floating_items: Vec<StackItemId>,
    /// The column's current content width. A floating Column Tabs bar adds nothing
    /// to it ([ADR
    /// 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)).
    pub(crate) current_width: Option<i64>,
    pub(crate) width_status: TabsColumnWidthStatus,
}

type TabsWindows<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Window,
        Option<&'static NativeWindowSizeRange>,
        Option<&'static WindowVisibility>,
        Has<Floating>,
        Has<NativeFullscreen>,
        Has<ParkedTile>,
        Option<&'static Tiling>,
    ),
>;

type TabsStrips<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut LayoutStrip,
        &'static ChildOf,
        Has<VisibleNativeSpaceMarker>,
    ),
    With<ActiveWorkspaceMarker>,
>;
pub(crate) type TabsCommandWindows<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Window,
        Option<&'static NativeWindowSizeRange>,
        Option<&'static WindowVisibility>,
        Has<Floating>,
        Has<NativeFullscreen>,
        Has<ParkedTile>,
        Option<&'static Tiling>,
    ),
    (
        With<Window>,
        Without<WindowUnavailable>,
        Without<LayoutStrip>,
    ),
>;

struct ResolvedTabsColumn {
    column_index: usize,
    column_id: ColumnId,
    participants: Vec<TabsParticipant>,
    focused_item: Option<StackItemId>,
}

/// Where a Tabs command means to act.
///
/// The commands differ only in how they *locate* the strip and column they name: a
/// step or scroll follows the focused window or the pointer inside the active
/// display's one visible strip, while a Bar click names its Space and column
/// outright. Everything after location is the same resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabsTargetLocation {
    /// The active display's single visible active strip.
    ActiveWindow(TabsCommandTarget),
    /// The Space a Column Tabs Bar click named.
    NamedBar { space_id: u64 },
}

/// Why a column is not one a Tabs command may act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabsColumnRefusal {
    /// The target names no column: there is no confirmed focused window, or that
    /// window is not a switchable member of this strip.
    NoTargetColumn,
    /// The pointer could not be located at all: no strip offset and no cursor.
    PointerUnlocatable,
    /// The pointer is outside the display viewport.
    PointerOutsideViewport,
    /// The pointer is inside the viewport but over no column.
    PointerOutsideColumn,
    /// The column has no stack item, so there is nothing to tab through.
    NoItems,
    /// At least one item is not an eligible Tabs participant.
    IneligibleItem,
    /// The column presents in Stack mode, so it holds no Tabs to step through.
    PresentsAsStack,
    /// The column's height projection cannot answer for this viewport.
    ProjectionUnavailable,
    /// The Bar named a column id this strip does not hold.
    UnknownColumn { column_id: u64 },
    /// The Bar's column id disagrees with the column's own first item.
    ColumnIdentityMismatch { named: u64, resolved: u64 },
}

/// Why the context topology itself could not be established.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabsTopologyBlocker {
    ActiveDisplayMissing,
    ActiveDisplayNotUnique {
        count: usize,
    },
    ActiveWorkspaceMissing {
        display: Entity,
    },
    ActiveWorkspaceNotUnique {
        display: Entity,
        count: usize,
    },
    ActiveWorkspaceParentMismatch {
        display: Entity,
        strip: Entity,
        strip_parent: Entity,
    },
    SpaceMissing {
        space_id: u64,
    },
    SpaceParentMissing {
        strip: Entity,
        parent: Entity,
    },
}

/// Why a Tabs command found no context it may act on.
///
/// This is the whole answer to "may this command act?"; a command decides only what
/// to *do* about the answer, never what the conditions are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabsCommandBlocker {
    MissionControl,
    Initializing,
    ConfigMissing,
    Topology(TabsTopologyBlocker),
    /// The located strip is not the visible Space on its display.
    InvisibleSpace {
        strip: Entity,
    },
    ViewportUnrepresentable {
        display: Entity,
    },
    /// A Bar click drawn from a column set that no longer exists.
    StaleStructureRevision {
        observed: u64,
        drawn: u64,
    },
    Column(TabsColumnRefusal),
}

impl TabsCommandBlocker {
    /// Whether refusing discards the whole scroll accumulator.
    ///
    /// Only `TabsScroll` keeps per-column state, and its historical cleanup is
    /// deliberately not uniform: admission failures (Mission Control,
    /// initializing, a missing config, an invisible Space, or a strip on another
    /// display) discard the accumulator, while a context that never named a column
    /// leaves it untouched.
    fn discards_scroll_accumulator(self) -> bool {
        matches!(
            self,
            Self::MissionControl
                | Self::Initializing
                | Self::ConfigMissing
                | Self::Topology(TabsTopologyBlocker::ActiveWorkspaceParentMismatch { .. })
                | Self::InvisibleSpace { .. }
        )
    }
}

/// One display the resolver may pick, with the marker the active-context path needs.
struct TabsDisplayCandidate<'a> {
    entity: Entity,
    display: &'a Display,
    dock: Option<&'a DockPosition>,
    active: bool,
}

/// One active-workspace strip the resolver may pick.
#[derive(Clone, Copy)]
struct TabsStripCandidate {
    entity: Entity,
    space_id: u64,
    parent: Entity,
    visible: bool,
}

/// The session inputs every Tabs command and the diagnostic pass must weigh the
/// same way, gathered once per run.
///
/// Gathering these is mechanical; every decision about them lives in the `impl`
/// below, so a new condition is added in one place instead of four.
struct TabsCommandSnapshot<'a> {
    mission_control: bool,
    initializing: bool,
    config: Option<&'a Config>,
    displays: Vec<TabsDisplayCandidate<'a>>,
    strips: Vec<TabsStripCandidate>,
}

impl<'a> TabsCommandSnapshot<'a> {
    /// The single owner of "may a Tabs command act in this session at all?".
    fn actionability(&self) -> Result<&'a Config, TabsCommandBlocker> {
        if self.mission_control {
            return Err(TabsCommandBlocker::MissionControl);
        }
        if self.initializing {
            return Err(TabsCommandBlocker::Initializing);
        }
        self.config.ok_or(TabsCommandBlocker::ConfigMissing)
    }

    /// The single owner of "which Space and strip does this target name?".
    fn observe(
        &self,
        target: TabsTargetLocation,
    ) -> Result<ObservedTabsContext<'a>, TabsCommandBlocker> {
        match target {
            TabsTargetLocation::ActiveWindow(_) => self
                .observe_active_context()
                .map_err(TabsCommandBlocker::Topology),
            TabsTargetLocation::NamedBar { space_id } => self
                .observe_named_context(space_id)
                .map_err(TabsCommandBlocker::Topology),
        }
    }

    /// The active display's single active-workspace strip.
    ///
    /// The diagnostic pass uses this directly, so it can report which candidate is
    /// missing or ambiguous instead of silently choosing one.
    fn observe_active_context(&self) -> Result<ObservedTabsContext<'a>, TabsTopologyBlocker> {
        let mut active = self.displays.iter().filter(|candidate| candidate.active);
        let Some(display) = active.next() else {
            return Err(TabsTopologyBlocker::ActiveDisplayMissing);
        };
        let count = 1 + active.count();
        if count != 1 {
            return Err(TabsTopologyBlocker::ActiveDisplayNotUnique { count });
        }
        let mut strips = self.strips.iter();
        let Some(strip) = strips.next() else {
            return Err(TabsTopologyBlocker::ActiveWorkspaceMissing {
                display: display.entity,
            });
        };
        let count = 1 + strips.count();
        if count != 1 {
            return Err(TabsTopologyBlocker::ActiveWorkspaceNotUnique {
                display: display.entity,
                count,
            });
        }
        if strip.parent != display.entity {
            return Err(TabsTopologyBlocker::ActiveWorkspaceParentMismatch {
                display: display.entity,
                strip: strip.entity,
                strip_parent: strip.parent,
            });
        }
        Ok(ObservedTabsContext {
            display_entity: display.entity,
            display: display.display,
            dock: display.dock,
            strip_entity: strip.entity,
            strip_visible: strip.visible,
        })
    }

    /// The Space a Column Tabs Bar click named, resolved through that strip's own
    /// parent display rather than through `ActiveDisplayMarker`.
    fn observe_named_context(
        &self,
        space_id: u64,
    ) -> Result<ObservedTabsContext<'a>, TabsTopologyBlocker> {
        let strip = self
            .strips
            .iter()
            .find(|candidate| candidate.space_id == space_id)
            .ok_or(TabsTopologyBlocker::SpaceMissing { space_id })?;
        let display = self
            .displays
            .iter()
            .find(|candidate| candidate.entity == strip.parent)
            .ok_or(TabsTopologyBlocker::SpaceParentMissing {
                strip: strip.entity,
                parent: strip.parent,
            })?;
        Ok(ObservedTabsContext {
            display_entity: display.entity,
            display: display.display,
            dock: display.dock,
            strip_entity: strip.entity,
            strip_visible: strip.visible,
        })
    }
}

/// A located context whose topology is known but whose actionability is not judged.
struct ObservedTabsContext<'a> {
    display_entity: Entity,
    display: &'a Display,
    dock: Option<&'a DockPosition>,
    strip_entity: Entity,
    strip_visible: bool,
}

impl ObservedTabsContext<'_> {
    /// The display viewport and the size column projection is measured against.
    /// One owner of that formula for every Tabs command.
    fn viewport(&self, config: &Config) -> Result<(IRect, TilingViewport), TabsCommandBlocker> {
        let viewport = self.display.checked_viewport(self.dock, config).ok_or(
            TabsCommandBlocker::ViewportUnrepresentable {
                display: self.display_entity,
            },
        )?;
        let size = TilingViewport {
            width: i64::from(viewport.width()),
            height: i64::from(viewport.height()),
        };
        Ok((viewport, size))
    }
}

/// One located Tabs command context: the strip, the column inside it, and the evidence
/// the command needs to act.
///
/// It deliberately carries no selection, presentation, raise, or scroll state; those
/// stay with the command that owns them.
struct ResolvedTabsContext<'a> {
    config: &'a Config,
    display: Entity,
    strip_entity: Entity,
    strip: &'a LayoutStrip,
    strip_offset: Option<&'a StripOffset>,
    viewport: IRect,
    viewport_size: TilingViewport,
    /// The confirmed focused window, which the step and click paths use to pick an
    /// item's representative.
    focused: Option<Entity>,
    column: ResolvedTabsColumn,
}

/// Every display, with the marker the active-context path needs. The resolver reads the
/// full set because a Bar click resolves its display from that strip's own parent
/// instead of from `ActiveDisplayMarker`.
type TabsContextDisplays<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Display,
        Option<&'static DockPosition>,
        Has<ActiveDisplayMarker>,
    ),
>;

/// Every active-workspace strip, with the visibility the command gate needs.
type TabsContextStrips<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        Option<&'static StripOffset>,
        &'static ChildOf,
        Has<VisibleNativeSpaceMarker>,
    ),
    With<ActiveWorkspaceMarker>,
>;

/// The single resolver every Tabs command asks: where is the context, and may the
/// command act there?
///
/// `TabsStep`, `TabsSelect`, `TabsScroll`, and the diagnostic pass must answer the
/// same question about the same session. This parameter owns that answer: it gathers
/// the session inputs once per run, and the only per-command difference is which
/// `TabsTargetLocation` locates the strip and column. A command chooses what to *do*
/// with the answer, never what the conditions are.
#[derive(SystemParam)]
pub(crate) struct TabsCommandContext<'w, 's> {
    config: Option<Res<'w, Config>>,
    displays: TabsContextDisplays<'w, 's>,
    strips: TabsContextStrips<'w, 's>,
    windows: Windows<'w, 's>,
    window_manager: Res<'w, WindowManager>,
    mission_control: Option<Res<'w, MissionControlActive>>,
    initializing: Option<Res<'w, Initializing>>,
}

impl TabsCommandContext<'_, '_> {
    /// Gathers the session inputs once. Every gate a command asks about is read from
    /// this snapshot, so no command evaluates the same condition twice.
    fn snapshot(&self) -> TabsCommandSnapshot<'_> {
        TabsCommandSnapshot {
            mission_control: self
                .mission_control
                .as_deref()
                .is_some_and(|active| active.0),
            initializing: self.initializing.is_some(),
            config: self.config.as_deref(),
            displays: self
                .displays
                .iter()
                .map(|(entity, display, dock, active)| TabsDisplayCandidate {
                    entity,
                    display,
                    dock,
                    active,
                })
                .collect(),
            strips: self
                .strips
                .iter()
                .map(|(entity, strip, _, child_of, visible)| TabsStripCandidate {
                    entity,
                    space_id: strip.id(),
                    parent: child_of.parent(),
                    visible,
                })
                .collect(),
        }
    }

    /// Resolves the context a step or scroll target names.
    fn resolve_active(
        &self,
        target: TabsCommandTarget,
        command_windows: &TabsCommandWindows,
    ) -> Result<ResolvedTabsContext<'_>, TabsCommandBlocker> {
        let snapshot = self.snapshot();
        let config = snapshot.actionability()?;
        let observed = snapshot.observe(TabsTargetLocation::ActiveWindow(target))?;
        if !observed.strip_visible {
            return Err(TabsCommandBlocker::InvisibleSpace {
                strip: observed.strip_entity,
            });
        }
        let (viewport, viewport_size) = observed.viewport(config)?;
        let Some((strip_entity, strip, strip_offset)) = self.strip_evidence(&observed) else {
            return Err(TabsCommandBlocker::Topology(
                TabsTopologyBlocker::ActiveWorkspaceMissing {
                    display: observed.display_entity,
                },
            ));
        };
        let focused = self.windows.focused().map(|(_, entity)| entity);
        let column = resolve_active_column(
            strip,
            strip_offset,
            &viewport,
            viewport_size,
            focused,
            &self.windows,
            command_windows,
            &self.window_manager,
            target,
        )
        .map_err(TabsCommandBlocker::Column)?;
        Ok(ResolvedTabsContext {
            config,
            display: observed.display_entity,
            strip_entity,
            strip,
            strip_offset,
            viewport,
            viewport_size,
            focused,
            column,
        })
    }

    /// Resolves the context a Column Tabs Bar click names.
    ///
    /// The click must act on the Space it names: the strip is found by its own id and
    /// its display by that strip's parent, so a Bar drawn for another Space cannot
    /// act on whatever happens to be active now.
    fn resolve_named_bar(
        &self,
        target: TabsSelectTarget,
        command_windows: &TabsCommandWindows,
    ) -> Result<ResolvedTabsContext<'_>, TabsCommandBlocker> {
        let snapshot = self.snapshot();
        let config = snapshot.actionability()?;
        let observed = snapshot.observe(TabsTargetLocation::NamedBar {
            space_id: target.space_id,
        })?;
        if !observed.strip_visible {
            return Err(TabsCommandBlocker::InvisibleSpace {
                strip: observed.strip_entity,
            });
        }
        let (viewport, viewport_size) = observed.viewport(config)?;
        let Some((strip_entity, strip, strip_offset)) = self.strip_evidence(&observed) else {
            return Err(TabsCommandBlocker::Topology(
                TabsTopologyBlocker::SpaceMissing {
                    space_id: target.space_id,
                },
            ));
        };
        let observed_revision = strip.structure_revision();
        if observed_revision != target.generation {
            // The Bar was drawn from a column set that no longer exists.
            return Err(TabsCommandBlocker::StaleStructureRevision {
                observed: observed_revision,
                drawn: target.generation,
            });
        }
        let Some(column_index) = strip
            .column_states()
            .position(|state| state.id.0 == target.column_id)
        else {
            return Err(TabsCommandBlocker::Column(
                TabsColumnRefusal::UnknownColumn {
                    column_id: target.column_id,
                },
            ));
        };
        let (column_id, participants) =
            tabs_participants(strip, column_index, viewport_size, command_windows)
                .map_err(TabsCommandBlocker::Column)?;
        if column_id.0 != target.column_id {
            return Err(TabsCommandBlocker::Column(
                TabsColumnRefusal::ColumnIdentityMismatch {
                    named: target.column_id,
                    resolved: column_id.0,
                },
            ));
        }
        let focused = self.windows.focused().map(|(_, entity)| entity);
        Ok(ResolvedTabsContext {
            config,
            display: observed.display_entity,
            strip_entity,
            strip,
            strip_offset,
            viewport,
            viewport_size,
            focused,
            column: ResolvedTabsColumn {
                column_index,
                column_id,
                participants,
                focused_item: focused_item_in_column(strip, column_index, focused),
            },
        })
    }

    /// The strip and offset the snapshot located, read from the same query that
    /// located it.
    fn strip_evidence<'a>(
        &'a self,
        observed: &ObservedTabsContext<'_>,
    ) -> Option<(Entity, &'a LayoutStrip, Option<&'a StripOffset>)> {
        let (entity, strip, offset, _, _) = self.strips.get(observed.strip_entity).ok()?;
        Some((entity, strip, offset))
    }
}

fn focused_item_in_column(
    strip: &LayoutStrip,
    column_index: usize,
    focused: Option<Entity>,
) -> Option<StackItemId> {
    let focused = focused?;
    strip
        .column_height_items(column_index)?
        .iter()
        .find(|item| item.members().contains(&focused))
        .map(WindowItem::id)
}

#[allow(
    clippy::too_many_arguments,
    reason = "target resolution joins the same command topology as TabsStep"
)]
fn resolve_active_column(
    strip: &LayoutStrip,
    strip_offset: Option<&StripOffset>,
    viewport: &IRect,
    viewport_size: TilingViewport,
    focused: Option<Entity>,
    windows: &Windows,
    command_windows: &TabsCommandWindows,
    window_manager: &WindowManager,
    target: TabsCommandTarget,
) -> Result<ResolvedTabsColumn, TabsColumnRefusal> {
    let column_index = match target {
        TabsCommandTarget::Focused => {
            let entity = focused.ok_or(TabsColumnRefusal::NoTargetColumn)?;
            if !command_window_is_switchable(entity, command_windows) || !strip.contains(entity) {
                return Err(TabsColumnRefusal::NoTargetColumn);
            }
            strip
                .index_of(entity)
                .map_err(|_| TabsColumnRefusal::NoTargetColumn)?
        }
        TabsCommandTarget::Pointer => {
            let offset = strip_offset.ok_or(TabsColumnRefusal::PointerUnlocatable)?;
            let point = window_manager
                .cursor_position()
                .map(origin_from)
                .ok_or(TabsColumnRefusal::PointerUnlocatable)?;
            if !viewport.contains(point) {
                return Err(TabsColumnRefusal::PointerOutsideViewport);
            }
            let frame = |entity: Entity| {
                command_window_is_switchable(entity, command_windows)
                    .then(|| windows.target_frame(entity))
                    .flatten()
            };
            let observed_frame = |entity: Entity| {
                command_window_is_switchable(entity, command_windows)
                    .then(|| windows.observed_frame(entity))
                    .flatten()
            };
            strip
                .column_positions_with_observed(&frame, &observed_frame, Some(viewport.height()))
                .find_map(|placement| {
                    // The pointer names a column anywhere inside its content
                    // rectangle. A floating Column Tabs bar is outside that
                    // rectangle and outside column positions entirely, so a pointer
                    // over the bar never resolves a column here.
                    let min_x = offset.0.x.checked_add(placement.content_left)?;
                    let max_x = min_x.checked_add(placement.extent)?;
                    (point.x >= min_x && point.x < max_x)
                        .then(|| {
                            strip
                                .columns()
                                .position(|candidate| std::ptr::eq(candidate, placement.column))
                        })
                        .flatten()
                })
                .ok_or(TabsColumnRefusal::PointerOutsideColumn)?
        }
    };
    let (column_id, participants) =
        tabs_participants(strip, column_index, viewport_size, command_windows)?;
    Ok(ResolvedTabsColumn {
        column_index,
        column_id,
        participants,
        focused_item: focused_item_in_column(strip, column_index, focused),
    })
}

/// Writes one item as the column's remembered selection, marking the resource only
/// when the remembered item actually changed. Returns that change.
fn write_selection(
    context: &ResolvedTabsContext<'_>,
    item: StackItemId,
    selection: &mut ResMut<TabsSelectionState>,
) -> bool {
    let changed = selection.bypass_change_detection().set(
        context.strip_entity,
        context.column.column_id,
        item,
    );
    if changed {
        selection.set_changed();
    }
    changed
}

/// Queues the one permit-guarded focus/raise request for an item's representative.
///
/// Ownership is refreshed at the start of the next Update. A command that raced that
/// projection is safer to drop than to mint a grant from layout membership alone, so
/// a missing or mismatched ownership projection clears the pending request instead.
fn queue_raise(
    context: &ResolvedTabsContext<'_>,
    command_windows: &TabsCommandWindows,
    item: StackItemId,
    tabs_owned: &Query<&TabsOwned>,
    selection_revision: u64,
    raise: &mut TabsRaiseState,
) {
    let Some((target, ownership)) = tabs_item_representative(
        context.strip_entity,
        context.strip,
        context.column.column_index,
        item,
        context.focused,
        context.column.column_id,
    ) else {
        raise.clear();
        return;
    };
    let Ok((_, window, _, _, _, _, _, _)) = command_windows.get(target) else {
        raise.clear();
        return;
    };
    if let Ok(owned) = tabs_owned.get(target)
        && owned.ownership() == ownership
    {
        raise.queue(TabsFocusRequest::new(
            target,
            *owned,
            window.incarnation(),
            selection_revision,
        ));
    } else {
        raise.clear();
    }
}

/// Plans one discrete selection step inside the resolved column and applies it.
/// Returns whether the remembered selection changed.
fn apply_tabs_step(
    context: &ResolvedTabsContext<'_>,
    command_windows: &TabsCommandWindows,
    direction: StepDirection,
    tabs_owned: &Query<&TabsOwned>,
    selection: &mut ResMut<TabsSelectionState>,
    raise: &mut TabsRaiseState,
) -> bool {
    let column = &context.column;
    let is_eligible = |item: StackItemId| {
        column
            .participants
            .iter()
            .any(|participant| participant.item.0 == item.0)
    };
    let current = selection
        .get(context.strip_entity, column.column_id)
        .filter(|item| is_eligible(*item))
        .map(|item| ColumnSelection::remembered(selection_item(item)))
        .or_else(|| {
            column
                .focused_item
                .filter(|item| is_eligible(*item))
                .map(|item| ColumnSelection {
                    item: Some(selection_item(item)),
                    reason: SelectionReason::ConfirmedFocusVisit,
                })
        })
        .unwrap_or_else(|| ColumnSelection {
            item: column
                .participants
                .first()
                .map(|participant| participant.item),
            reason: SelectionReason::FirstEligibleFallback,
        });
    match plan_tabs_selection(TabsSelectionInput {
        participants: &column.participants,
        current,
        direction,
        request_focus: false,
        boundary: SelectionBoundary::Clamp,
    }) {
        TabsSelectionOutcome::Planned(plan) => {
            let Some(item) = plan.selection.item else {
                return false;
            };
            let item = StackItemId(item.0);
            let changed = write_selection(context, item, selection);
            if changed {
                queue_raise(
                    context,
                    command_windows,
                    item,
                    tabs_owned,
                    selection.revision(),
                    raise,
                );
            }
            changed
        }
        TabsSelectionOutcome::NoOp(_) => false,
        TabsSelectionOutcome::InvalidInput(error) => {
            tracing::warn!(%error, ?context.strip_entity, ?column.column_id, "invalid Tabs selection participants");
            false
        }
    }
}

/// Executes one discrete Tabs selection step, then queues the single native
/// focus/raise request for the selected item's representative.
pub(crate) fn command_tabs_step(
    In((direction, target)): In<(FocusStep, TabsCommandTarget)>,
    resolver: TabsCommandContext,
    command_windows: TabsCommandWindows,
    tabs_owned: Query<&TabsOwned>,
    mut selection: ResMut<TabsSelectionState>,
    mut raise: ResMut<TabsRaiseState>,
) {
    let Ok(context) = resolver.resolve_active(target, &command_windows) else {
        return;
    };
    if context.column.participants.is_empty() {
        return;
    }
    let direction = match direction {
        FocusStep::Next => StepDirection::Next,
        FocusStep::Previous => StepDirection::Previous,
    };
    _ = apply_tabs_step(
        &context,
        &command_windows,
        direction,
        &tabs_owned,
        &mut selection,
        &mut raise,
    );
}

/// A Column Tabs click target: what the bar drew, not where the pointer was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsSelectTarget {
    /// The Space whose bar was clicked.
    pub space_id: u64,
    /// The column the bar belongs to.
    pub column_id: u64,
    /// The stack item whose icon was clicked.
    pub item_id: u64,
    /// The strip structure revision the bar was drawn from.
    pub generation: u64,
}

/// Selects one Column Tabs item outright and then focuses and raises it.
///
/// This is the click path. It resolves the target from current state — the Space
/// the click named must be the one that display is showing, the column must still
/// be a participating Column Tabs column, and the item must still be one of its
/// participants — so a click that arrives after the layout changed is a no-op
/// instead of naming a window that no longer belongs there. A plain click never
/// only changes the remembered selection: the same permit-guarded focus/raise
/// request `TabsStep` uses is queued for the item's representative.
pub(crate) fn command_tabs_select(
    In(target): In<TabsSelectTarget>,
    resolver: TabsCommandContext,
    command_windows: TabsCommandWindows,
    tabs_owned: Query<&TabsOwned>,
    mut selection: ResMut<TabsSelectionState>,
    mut raise: ResMut<TabsRaiseState>,
) {
    let Ok(context) = resolver.resolve_named_bar(target, &command_windows) else {
        return;
    };
    let item = StackItemId(target.item_id);
    if !context
        .column
        .participants
        .iter()
        .any(|participant| participant.item.0 == target.item_id && participant.eligible)
    {
        return;
    }
    // A plain click is never selection-only: it always queues the same
    // permit-guarded focus/raise request a step queues.
    _ = write_selection(&context, item, &mut selection);
    queue_raise(
        &context,
        &command_windows,
        item,
        &tabs_owned,
        selection.revision(),
        &mut raise,
    );
}

/// Accumulates one user-bound raw scroll sample and applies at most one item
/// step through the exact same selection and native-grant path as `TabsStep`.
pub(crate) fn command_tabs_scroll(
    In((delta, target, threshold)): In<(f64, TabsCommandTarget, Option<f64>)>,
    resolver: TabsCommandContext,
    command_windows: TabsCommandWindows,
    tabs_owned: Query<&TabsOwned>,
    mut selection: ResMut<TabsSelectionState>,
    mut raise: ResMut<TabsRaiseState>,
    mut scroll: ResMut<TabsScrollState>,
) {
    if !delta.is_finite() {
        return;
    }
    let context = match resolver.resolve_active(target, &command_windows) {
        Ok(context) => context,
        Err(blocker) => {
            // Only this command keeps an accumulator, so only this command has a
            // cleanup duty on refusal, and the duty is not uniform. That asymmetry
            // is `TabsCommandBlocker::discards_scroll_accumulator`'s whole job.
            if blocker.discards_scroll_accumulator() {
                scroll.clear();
            }
            return;
        }
    };
    let threshold = threshold.unwrap_or_else(|| context.config.tabs_scroll_threshold());
    if !threshold.is_finite() || threshold <= 0.0 {
        return;
    }
    if context.column.participants.is_empty() {
        scroll.clear_column(context.strip_entity, context.column.column_id);
        return;
    }
    let normalized = scroll.normalize(
        context.strip_entity,
        context.column.column_id,
        target,
        threshold,
        delta,
    );
    let NormalizedVerticalInput::Step(direction) = normalized else {
        return;
    };
    let changed = apply_tabs_step(
        &context,
        &command_windows,
        direction,
        &tabs_owned,
        &mut selection,
        &mut raise,
    );
    if !changed {
        scroll.clear_column(context.strip_entity, context.column.column_id);
    }
}

/// Refreshes the queryable ownership projection for the one active, visible
/// Enabled `TabsFill` strip. Off, Diagnostic, invisible, and invalid contexts
/// clear every marker.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the projection joins independent display, strip, native-window, runtime, and command state"
)]
pub(crate) fn maintain_tabs_owned(
    config: Option<Res<Config>>,
    displays: Query<(Entity, &Display, Option<&DockPosition>), With<ActiveDisplayMarker>>,
    strips: Query<
        (
            Entity,
            &LayoutStrip,
            &ChildOf,
            Has<VisibleNativeSpaceMarker>,
        ),
        With<ActiveWorkspaceMarker>,
    >,
    command_windows: TabsCommandWindows,
    focused: ConfirmedFocus,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    owned_windows: Query<(Entity, Option<&TabsOwned>), With<Window>>,
    mut presentation: ResMut<TabsPresentationState>,
    mut selection: ResMut<TabsSelectionState>,
    mut scroll: ResMut<TabsScrollState>,
    mut raise: ResMut<TabsRaiseState>,
    mut commands: Commands,
) {
    let mut desired: HashMap<Entity, TabsOwnership> = HashMap::new();
    let mut active_scroll_columns = HashSet::new();
    if let Ok((display_entity, _, _)) = displays.single()
        && let Ok((strip_entity, strip, parent, visible)) = strips.single()
        && parent.parent() == display_entity
        && visible
    {
        let mut valid_selections = HashSet::new();
        for index in 0..strip.columns().count() {
            let Some(items) = strip.column_height_items(index) else {
                continue;
            };
            let Some(first_member) = items.first().and_then(|item| item.members().first()) else {
                continue;
            };
            let Some(column) = strip.column_id(*first_member) else {
                continue;
            };
            valid_selections.extend(items.iter().map(|item| (column, item.id())));
        }
        if selection
            .bypass_change_detection()
            .retain_items(strip_entity, |column, item| {
                valid_selections.contains(&(column, item))
            })
        {
            selection.set_changed();
        }
    }
    let effects_allowed =
        !mission_control.as_deref().is_some_and(|active| active.0) && initializing.is_none();
    if effects_allowed
        && let Some(config) = config.as_deref()
        && let Ok((display_entity, display, dock)) = displays.single()
        && let Ok((strip_entity, strip, parent, visible)) = strips.single()
        && parent.parent() == display_entity
        && visible
        && let Some(viewport) = display.checked_viewport(dock, config)
    {
        let viewport = TilingViewport {
            width: i64::from(viewport.width()),
            height: i64::from(viewport.height()),
        };
        for index in 0..strip.columns().count() {
            if strip
                .columns()
                .nth(index)
                .is_none_or(|column| column.len() < 2)
            {
                continue;
            }
            let Ok((column, _)) = tabs_participants(strip, index, viewport, &command_windows)
            else {
                continue;
            };
            let Some(items) = strip.column_height_items(index) else {
                continue;
            };
            active_scroll_columns.insert((strip_entity, column));
            // The mode command initializes a fresh pin in PreUpdate, but a
            // default-mode or content-derived Tabs column first appears here.
            // Both entry points share one rule: commit confirmed focus only when
            // there is no valid remembered item. Explicit steps, clicks and
            // selection-only previews therefore keep the meaning they already
            // have.
            if initialize_selection_from_confirmed_focus(
                strip_entity,
                column,
                items,
                focused.focused(),
                selection.bypass_change_detection(),
            ) {
                selection.set_changed();
            }
            for item in items {
                let ownership = TabsOwnership {
                    strip: strip_entity,
                    column,
                    item: item.id(),
                };
                for &member in item.members() {
                    desired.insert(member, ownership);
                }
            }
        }
    }
    if effects_allowed {
        scroll.retain_columns(&active_scroll_columns);
    } else {
        scroll.clear();
    }

    let ownership_changed = owned_windows.iter().any(|(entity, current)| {
        current.map(TabsOwned::ownership) != desired.get(&entity).copied()
    }) || desired
        .keys()
        .any(|entity| owned_windows.get(*entity).is_err());
    let presentation_inputs_changed =
        presentation.observe_inputs(selection.revision(), effects_allowed);
    let generation = if ownership_changed || presentation_inputs_changed {
        presentation.bump()
    } else {
        presentation.generation()
    };
    for (entity, current) in &owned_windows {
        let next = desired.get(&entity).copied();
        if current.is_none() && next.is_none() {
            continue;
        }
        if current
            .is_some_and(|owned| next.is_some_and(|next| owned.is_projection_of(next, generation)))
        {
            continue;
        }
        let Ok(mut entity_commands) = commands.get_entity(entity) else {
            continue;
        };
        match next {
            Some(ownership) => {
                entity_commands.insert(TabsOwned::new(ownership, generation));
            }
            None => {
                entity_commands.remove::<TabsOwned>();
            }
        }
    }

    // The grant is bound to the projection this frame publishes: an ownership
    // move, a new generation, or a new selection makes it stale. The markers and
    // native incarnations are re-written later in this frame, so this pass judges
    // the projection alone and the strict comparison runs before submission.
    let stale_grant = raise.permit().is_some_and(|permit| {
        let facts = TabsAuthFacts::from_projection(
            desired.get(&permit.target).copied(),
            &selection,
            &presentation,
        );
        permit.is_current(&facts).is_err()
    });
    if !effects_allowed || stale_grant {
        raise.clear();
    }
}

/// Requests the native focus/raise only after selection has been committed and
/// Render has consumed it. The permit is installed before the observer runs so
/// the Tabs-aware raise filter admits exactly this target.
pub(crate) fn request_tabs_focus(
    selection: Res<TabsSelectionState>,
    presentation: Res<TabsPresentationState>,
    command_windows: TabsCommandWindows,
    owned_windows: Query<&TabsOwned>,
    mut raise: ResMut<TabsRaiseState>,
    mut commands: Commands,
) {
    let Some(mut request) = raise.take_pending() else {
        return;
    };
    let current_owned = owned_windows.get(request.target).ok().copied();
    if let Some(current) = current_owned
        && current.ownership() == request.owned.ownership()
    {
        // Selection advances before the ownership projection refreshes its
        // generation. Adopt the refreshed marker only after confirming the same
        // ownership identity, so the permit binds to the exact generation it is
        // authorized against.
        request.owned = current;
    }
    let facts = TabsAuthFacts::from_markers(
        current_owned,
        command_windows
            .get(request.target)
            .ok()
            .map(|(_, window, _, _, _, _, _, _)| window.incarnation()),
        &selection,
        &presentation,
    );
    if request.is_current(&facts).is_err() {
        raise.clear();
        return;
    }
    let permit = raise.issue(request);
    commands.trigger(FocusWindow {
        entity: request.target,
        raise: true,
        source: FocusRequestSource::Command,
        allow_native_activation: false,
        native_space: None,
        tabs_raise: Some(permit),
    });
}

/// Completes a Tabs grant only after focus confirmation and a matching native
/// order. A stale order gets one exact-target `WindowServer` repair; the grant is
/// then verified again and never repaired more than once.
#[allow(
    clippy::too_many_lines,
    reason = "permit validation, order evidence, one bounded repair, and terminal cleanup stay in one transaction"
)]
pub(crate) fn maintain_tabs_raise_permit(
    focus: Res<crate::ecs::focus::FocusCoordinator>,
    selection: Res<TabsSelectionState>,
    presentation: Res<TabsPresentationState>,
    owned_windows: Query<(Entity, &TabsOwned)>,
    windows: Windows,
    window_manager: Res<WindowManager>,
    mut raise: ResMut<TabsRaiseState>,
) {
    let Some(permit) = raise.permit() else {
        return;
    };
    let snapshot = focus.snapshot();
    let focus_confirmed = snapshot.confirmed_entity() == Some(permit.target)
        && snapshot.requested_outcome() == Some(crate::ecs::focus::ActivationOutcome::Confirmed);
    let terminal_failure = snapshot.requested_submission_failed()
        || snapshot.requested_outcome().is_some_and(|outcome| {
            matches!(
                outcome,
                crate::ecs::focus::ActivationOutcome::Exhausted
                    | crate::ecs::focus::ActivationOutcome::Yielded
                    | crate::ecs::focus::ActivationOutcome::Invalidated
            )
        })
        || (snapshot.requested_outcome() == Some(crate::ecs::focus::ActivationOutcome::Confirmed)
            && snapshot.confirmed_entity() != Some(permit.target));
    if !focus_confirmed {
        if terminal_failure {
            raise.clear();
        }
        return;
    }
    let facts = TabsAuthFacts::from_markers(
        owned_windows
            .get(permit.target)
            .ok()
            .map(|(_, owned)| *owned),
        windows
            .get(permit.target)
            .map(|window| window.incarnation()),
        &selection,
        &presentation,
    );
    if permit.is_current(&facts).is_err() {
        raise.clear();
        return;
    }

    let Some((target_window, _, _)) = windows.get_tracked(permit.target) else {
        raise.clear();
        return;
    };
    let Some(target_id) = windows.get(permit.target).map(|window| window.id()) else {
        raise.clear();
        return;
    };
    let target_frame = windows.observed_frame(permit.target);
    let order = window_manager.window_order_in_session();
    let overlapping_members = target_frame.map_or_else(Vec::new, |target_frame| {
        owned_windows
            .iter()
            .filter(|(entity, _)| *entity != permit.target)
            .filter_map(|(entity, _)| {
                let frame = windows.observed_frame(entity)?;
                let overlap = frame.intersect(target_frame);
                if overlap.width() <= 0 || overlap.height() <= 0 {
                    return None;
                }
                windows.get(entity).map(|window| window.id())
            })
            .collect::<Vec<_>>()
    });
    let order_verified = order
        .as_deref()
        .and_then(|order| tabs_order_verified(order, target_id, &overlapping_members));
    if order_verified == Some(true) {
        tracing::debug!(
            target: "spool::focus_diagnostics",
            window_id = target_id,
            overlapping_members = ?overlapping_members,
            "tabs_raise_order_verified"
        );
        raise.clear();
        return;
    }
    if raise.order_repair_attempted(permit) {
        tracing::warn!(
            target: "spool::focus_diagnostics",
            window_id = target_id,
            overlapping_members = ?overlapping_members,
            ?order_verified,
            "tabs_raise_order_unverified_after_one_repair"
        );
        raise.clear();
        return;
    }

    let before = order
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|(window_id, _)| *window_id)
        .collect::<Vec<_>>();
    if !raise.mark_order_repair_attempted(permit) {
        raise.clear();
        return;
    }
    let repair = target_window.raise_to_front();
    let after = window_manager
        .window_order_in_session()
        .unwrap_or_default()
        .into_iter()
        .map(|(window_id, _)| window_id)
        .collect::<Vec<_>>();
    tracing::debug!(
        target: "spool::focus_diagnostics",
        window_id = target_id,
        overlapping_members = ?overlapping_members,
        ?before,
        ?after,
        repair_ok = repair.is_ok(),
        "tabs_raise_order_repair"
    );
    if repair.is_err() {
        raise.clear();
    }
}

fn tabs_order_verified(
    order: &[(crate::platform::WinID, crate::platform::Pid)],
    target: crate::platform::WinID,
    overlapping_members: &[crate::platform::WinID],
) -> Option<bool> {
    let target_rank = order
        .iter()
        .position(|(window_id, _)| *window_id == target)?;
    Some(overlapping_members.iter().all(|member| {
        order
            .iter()
            .position(|(window_id, _)| window_id == member)
            .is_none_or(|member_rank| target_rank < member_rank)
    }))
}

fn tabs_item_representative(
    strip_entity: Entity,
    strip: &LayoutStrip,
    column_index: usize,
    item_id: StackItemId,
    focused: Option<Entity>,
    column: ColumnId,
) -> Option<(Entity, TabsOwnership)> {
    let item = strip
        .column_height_items(column_index)?
        .iter()
        .find(|item| item.id() == item_id)?;
    let item_focus = focused.filter(|entity| item.contains(*entity));
    let target = item.representative(item_focus)?;
    Some((
        target,
        TabsOwnership {
            strip: strip_entity,
            column,
            item: item_id,
        },
    ))
}

const fn selection_item(item: StackItemId) -> SelectionItemId {
    SelectionItemId(item.0)
}

/// One read of the Tabs command query as participation facts.
///
/// The query filters `WindowUnavailable` out, so a window it can see is
/// available; and the participant gate never consulted a retile request, so both
/// facts are stated here rather than guessed at a call site.
fn participation_of<'a>(
    range: Option<&'a NativeWindowSizeRange>,
    visibility: Option<&'a WindowVisibility>,
    floating: bool,
    native_fullscreen: bool,
    parked: bool,
    tiling: Option<&'a Tiling>,
) -> Participation<'a> {
    Participation::from_facts(ParticipationFacts {
        floating,
        tiling,
        visibility,
        parked,
        native_fullscreen,
        unavailable: false,
        size_evidence: SizeEvidence::read(range),
        retile_pending: false,
    })
}

fn command_window_is_switchable(entity: Entity, windows: &TabsCommandWindows) -> bool {
    windows.get(entity).is_ok_and(
        |(_, _, range, visibility, floating, fullscreen, parked, tiling)| {
            participation_of(range, visibility, floating, fullscreen, parked, tiling)
                .is_tabs_participant()
        },
    )
}

pub(crate) fn tabs_participants(
    strip: &LayoutStrip,
    index: usize,
    viewport: TilingViewport,
    windows: &TabsCommandWindows,
) -> Result<(ColumnId, Vec<TabsParticipant>), TabsColumnRefusal> {
    let height_items = strip
        .column_height_items(index)
        .ok_or(TabsColumnRefusal::NoItems)?;
    let first_member = height_items
        .first()
        .and_then(|item| item.members().first().copied())
        .ok_or(TabsColumnRefusal::NoItems)?;
    let column_id = strip
        .column_id(first_member)
        .ok_or(TabsColumnRefusal::NoItems)?;
    let item_eligible = height_items
        .iter()
        .map(|item| (item.id(), item_is_tabs_participant(item, viewport, windows)))
        .collect::<HashMap<_, _>>();
    if item_eligible.values().any(|eligible| !eligible) {
        return Err(TabsColumnRefusal::IneligibleItem);
    }
    let eligible = |entity: Entity| {
        height_items
            .iter()
            .find(|item| item.members().contains(&entity))
            .is_some_and(|item| item_eligible.get(&item.id()).copied().unwrap_or(false))
    };
    let viewport_height =
        i32::try_from(viewport.height).map_err(|_| TabsColumnRefusal::ProjectionUnavailable)?;
    // A stack this viewport cannot project is not a column a Tabs step may act
    // on, whatever mode the column presents in. The projection's content height
    // is *not* read here: the mode question has one owner below.
    strip
        .effective_stack_heights_for(index, Some(viewport_height), &eligible)
        .map_err(|_| TabsColumnRefusal::ProjectionUnavailable)?;
    // One mode answer for the whole product: [`LayoutStrip::resolved_mode`] is the
    // same resolution the column extent and Render read, so the permit cannot
    // disagree with the width this column reserved or with the frames Render
    // wrote for it. A column pinned to Stack refuses Tabs steps even when it
    // overflows, and a column pinned to Tabs permits them even when its content
    // fits.
    if strip.resolved_mode(index, Some(viewport_height)) == ColumnMode::Stack {
        return Err(TabsColumnRefusal::PresentsAsStack);
    }
    let participants = height_items
        .iter()
        .map(|item| TabsParticipant::new(selection_item(item.id()), true))
        .collect::<Vec<_>>();
    Ok((column_id, participants))
}

fn item_is_tabs_participant(
    item: &WindowItem,
    viewport: TilingViewport,
    windows: &TabsCommandWindows,
) -> bool {
    if item.members().is_empty() {
        return false;
    }
    let mut horizontal = Vec::with_capacity(item.members().len());
    let mut vertical = Vec::with_capacity(item.members().len());
    for entity in item.members() {
        let Ok((_, window, range, visibility, floating, fullscreen, parked, tiling)) =
            windows.get(*entity)
        else {
            return false;
        };
        if !participation_of(range, visibility, floating, fullscreen, parked, tiling)
            .is_tabs_participant()
        {
            return false;
        }
        let padding = window.padding();
        horizontal.push(NativeAxisMemberObservation {
            observation: native_axis_observation(range.copied(), true),
            padding: i64::from(padding.horizontal),
        });
        vertical.push(NativeAxisMemberObservation {
            observation: native_axis_observation(range.copied(), false),
            padding: i64::from(padding.vertical),
        });
    }
    classify_native_item_eligibility(viewport, &horizontal, &vertical)
        == TilingEligibility::Eligible
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TabsColumnWidthStatus {
    Resolved {
        current_width: i64,
        width: ColumnWidth,
    },
    MissingHeightState,
    NotDiagnosticTiled {
        item_ids: Vec<StackItemId>,
    },
    CurrentWidthUnavailable {
        reason: WidthProjectionBlocked,
    },
    PendingEvidence {
        item_ids: Vec<StackItemId>,
    },
    EvidenceUnrepresentable {
        item_ids: Vec<StackItemId>,
    },
    ResolutionFailed(ColumnWidthOutcome),
}

/// The diagnostic status and the context it reports for a topology answer the
/// resolver could not give. This is the observation-side consequence of the same
/// blocker the commands treat as a silent no-op.
fn topology_failure(
    blocker: TabsTopologyBlocker,
) -> (ColumnTabsStatus, Option<Entity>, Option<Entity>) {
    match blocker {
        TabsTopologyBlocker::ActiveDisplayMissing => {
            (ColumnTabsStatus::ActiveDisplayMissing, None, None)
        }
        TabsTopologyBlocker::ActiveDisplayNotUnique { count } => (
            ColumnTabsStatus::ActiveDisplayNotUnique { count },
            None,
            None,
        ),
        TabsTopologyBlocker::ActiveWorkspaceMissing { display } => (
            ColumnTabsStatus::ActiveWorkspaceMissing,
            Some(display),
            None,
        ),
        TabsTopologyBlocker::ActiveWorkspaceNotUnique { display, count } => (
            ColumnTabsStatus::ActiveWorkspaceNotUnique { count },
            Some(display),
            None,
        ),
        TabsTopologyBlocker::ActiveWorkspaceParentMismatch {
            display,
            strip,
            strip_parent,
        } => (
            ColumnTabsStatus::ActiveWorkspaceParentMismatch {
                display,
                strip,
                strip_parent,
            },
            Some(display),
            Some(strip),
        ),
        // The diagnostic pass names neither a Space nor a column, so these cannot be
        // the reason its own active-context resolution failed.
        TabsTopologyBlocker::SpaceMissing { .. }
        | TabsTopologyBlocker::SpaceParentMissing { .. } => {
            (ColumnTabsStatus::Unobserved, None, None)
        }
    }
}
/// Observes the active display and active workspace strip, and applies the one
/// confirmed membership demotion this pass may write.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one pass keeps selection, diagnosis, and the narrow demotion transaction explicit"
)]
pub(crate) fn diagnose_active_column_tabs(
    config: Option<Res<Config>>,
    displays: Query<(
        Entity,
        &Display,
        Option<&DockPosition>,
        Has<ActiveDisplayMarker>,
    )>,
    strips: TabsStrips,
    windows: TabsWindows,
    tabs_owned: Query<&TabsOwned>,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    mut diagnostics: ResMut<ColumnTabsDiagnostics>,
    mut commands: Commands,
) {
    // One snapshot, then the same resolver decisions the three commands use.
    // Observation stays read-only: nothing on this path edits session state.
    let snapshot = TabsCommandSnapshot {
        mission_control: mission_control.as_deref().is_some_and(|active| active.0),
        initializing: initializing.is_some(),
        config: config.as_deref(),
        displays: displays
            .iter()
            .map(|(entity, display, dock, active)| TabsDisplayCandidate {
                entity,
                display,
                dock,
                active,
            })
            .collect(),
        strips: strips
            .iter()
            .map(|(entity, strip, child_of, visible)| TabsStripCandidate {
                entity,
                space_id: strip.id(),
                parent: child_of.parent(),
                visible,
            })
            .collect(),
    };
    let observed = match snapshot.observe_active_context() {
        Ok(observed) => observed,
        Err(blocker) => {
            let (status, display, strip) = topology_failure(blocker);
            publish_failure(&mut diagnostics, status, display, strip);
            return;
        }
    };
    let display_entity = observed.display_entity;
    let strip_entity = observed.strip_entity;

    let Some(config) = snapshot.config else {
        publish_failure(
            &mut diagnostics,
            ColumnTabsStatus::ConfigMissing,
            Some(display_entity),
            Some(strip_entity),
        );
        return;
    };

    let Ok((_, tiling_viewport)) = observed.viewport(config) else {
        publish_failure(
            &mut diagnostics,
            ColumnTabsStatus::ViewportUnrepresentable {
                display: display_entity,
            },
            Some(display_entity),
            Some(strip_entity),
        );
        return;
    };
    let runtime_viewport = ColumnTabsViewport {
        width: tiling_viewport.width,
        height: tiling_viewport.height,
    };

    let strip = strips
        .get(strip_entity)
        .expect("selected active strip must still exist")
        .1;
    let mut columns = Vec::with_capacity(strip.columns().count());
    for index in 0..strip.columns().count() {
        columns.push(diagnose_column(
            strip_entity,
            strip,
            index,
            tiling_viewport,
            &windows,
            &tabs_owned,
            &mut diagnostics,
        ));
    }

    diagnostics.snapshot = Some(ColumnTabsSnapshot {
        status: ColumnTabsStatus::Ready,
        display: Some(display_entity),
        strip: Some(strip_entity),
        viewport: Some(runtime_viewport),
        columns,
    });

    // The same single actionability answer the commands ask, plus the one context fact
    // only observation needs: an invisible Space is diagnosed, never acted on.
    let effects_allowed = observed.strip_visible && snapshot.actionability().is_ok();
    if !effects_allowed {
        return;
    }

    let Some(snapshot) = diagnostics.snapshot.as_ref() else {
        return;
    };
    demote_ineligible_items(&mut commands, Some(snapshot));
    update_marked_item_diagnostics(
        strip_entity,
        tiling_viewport,
        &windows,
        &mut diagnostics,
        &mut commands,
    );
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the helper keeps one item and column diagnostic transaction explicit"
)]
fn diagnose_column(
    strip_entity: Entity,
    strip: &LayoutStrip,
    index: usize,
    viewport: TilingViewport,
    windows: &TabsWindows,
    tabs_owned: &Query<&TabsOwned>,
    diagnostics: &mut ColumnTabsDiagnostics,
) -> TabsColumnDiagnostic {
    let Some(height_items) = strip.column_height_items(index) else {
        return TabsColumnDiagnostic {
            index,
            mode_override: strip.mode_override(index),
            items: Vec::new(),
            eligibility_ok: false,
            pending_items: Vec::new(),
            blocked_items: Vec::new(),
            floating_items: Vec::new(),
            current_width: strip
                .effective_column_width(index)
                .ok()
                .map(|width| i64::from(width.slot)),
            width_status: TabsColumnWidthStatus::MissingHeightState,
        };
    };

    let mut items = Vec::with_capacity(height_items.len());
    for item in height_items {
        let key = (strip_entity, item.id());
        let prior_state = diagnostics
            .item_states
            .get(&key)
            .copied()
            .unwrap_or(TilingState::NewWindow);

        let mut members = Vec::with_capacity(item.members().len());
        let mut horizontal_members = Vec::with_capacity(item.members().len());
        let mut vertical_members = Vec::with_capacity(item.members().len());
        for &member_entity in item.members() {
            let effective_tabs_participant = tabs_owned
                .get(member_entity)
                .is_ok_and(|owned| owned.strip == strip_entity && owned.item == item.id());
            let Ok((_, window, range, visibility, floating, fullscreen, parked, ineligible)) =
                windows.get(member_entity)
            else {
                let unknown = NativeAxisObservation::Unknown;
                members.push(TabsMemberDiagnostic {
                    entity: member_entity,
                    window_found: false,
                    window_id: None,
                    visibility: TabsMemberVisibility::Unknown,
                    focus_switch_eligible: false,
                    effective_tabs_participant,
                    padding: None,
                    native_range: None,
                    horizontal: unknown,
                    vertical: unknown,
                });
                horizontal_members.push(NativeAxisMemberObservation {
                    observation: unknown,
                    padding: 0,
                });
                vertical_members.push(NativeAxisMemberObservation {
                    observation: unknown,
                    padding: 0,
                });
                continue;
            };

            let padding = window.padding();
            let native_range = range.copied();
            let horizontal = native_axis_observation(native_range, true);
            let vertical = native_axis_observation(native_range, false);
            members.push(TabsMemberDiagnostic {
                entity: member_entity,
                window_found: true,
                window_id: Some(window.id()),
                visibility: match visibility {
                    None => TabsMemberVisibility::Visible,
                    Some(WindowVisibility::Minimized) => TabsMemberVisibility::Minimized,
                    Some(WindowVisibility::Hidden) => TabsMemberVisibility::Hidden,
                },
                focus_switch_eligible: visibility.is_none()
                    && !floating
                    && !fullscreen
                    && !parked
                    && ineligible.is_none(),
                effective_tabs_participant,
                padding: Some(padding),
                native_range,
                horizontal,
                vertical,
            });
            horizontal_members.push(NativeAxisMemberObservation {
                observation: horizontal,
                padding: i64::from(padding.horizontal),
            });
            vertical_members.push(NativeAxisMemberObservation {
                observation: vertical,
                padding: i64::from(padding.vertical),
            });
        }

        let eligibility =
            classify_native_item_eligibility(viewport, &horizontal_members, &vertical_members);
        let sticky_state = observe_tiling_state(prior_state, eligibility);
        diagnostics.item_states.insert(key, sticky_state);

        let horizontal_evidence = merge_member_evidence(&horizontal_members);
        let vertical_evidence = merge_member_evidence(&vertical_members);
        let evidence_pending = matches!(
            eligibility,
            TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable
        );
        let too_large_axis = match eligibility {
            TilingEligibility::TooLarge(axis) => Some(axis),
            TilingEligibility::Eligible
            | TilingEligibility::PendingUnknown
            | TilingEligibility::ConstraintConflict
            | TilingEligibility::Unrepresentable => too_large_axis_of(sticky_state),
        };

        items.push(TabsItemDiagnostic {
            item: item.id(),
            members,
            prior_state,
            sticky_state,
            eligibility,
            too_large_axis,
            evidence_pending,
            horizontal_evidence,
            vertical_evidence,
        });
    }

    let eligibility_ok = items
        .iter()
        .all(|item| item.eligibility == TilingEligibility::Eligible);
    let pending_items = items
        .iter()
        .filter(|item| {
            matches!(
                item.eligibility,
                TilingEligibility::PendingUnknown | TilingEligibility::Unrepresentable
            )
        })
        .map(|item| item.item)
        .collect::<Vec<_>>();
    let blocked_items = items
        .iter()
        .filter(|item| {
            matches!(
                item.eligibility,
                TilingEligibility::TooLarge(_) | TilingEligibility::ConstraintConflict
            )
        })
        .map(|item| item.item)
        .collect::<Vec<_>>();
    let floating_items = items
        .iter()
        .filter(|item| is_sticky_floating(item.sticky_state))
        .map(|item| item.item)
        .collect::<Vec<_>>();

    let current_width = strip
        .effective_column_width(index)
        .ok()
        .map(|width| i64::from(width.slot));
    let not_tiled_items = items
        .iter()
        .filter(|item| item.sticky_state != TilingState::Tiled)
        .map(|item| item.item)
        .collect::<Vec<_>>();
    let pending_evidence_items = items
        .iter()
        .filter(|item| item.horizontal_evidence == Some(MergedAxisEvidence::Unknown))
        .map(|item| item.item)
        .collect::<Vec<_>>();
    let unrepresentable_evidence_items = items
        .iter()
        .filter(|item| item.horizontal_evidence.is_none())
        .map(|item| item.item)
        .collect::<Vec<_>>();

    let width_status = if !not_tiled_items.is_empty() {
        TabsColumnWidthStatus::NotDiagnosticTiled {
            item_ids: not_tiled_items,
        }
    } else if !pending_evidence_items.is_empty() {
        TabsColumnWidthStatus::PendingEvidence {
            item_ids: pending_evidence_items,
        }
    } else if !unrepresentable_evidence_items.is_empty() {
        TabsColumnWidthStatus::EvidenceUnrepresentable {
            item_ids: unrepresentable_evidence_items,
        }
    } else {
        match current_width {
            None => TabsColumnWidthStatus::CurrentWidthUnavailable {
                reason: strip
                    .effective_column_width(index)
                    .err()
                    .unwrap_or(WidthProjectionBlocked::Unrepresentable),
            },
            Some(current_width) => {
                let evidence = items
                    .iter()
                    .filter_map(|item| item.horizontal_evidence)
                    .collect::<Vec<_>>();
                match resolve_column_width(current_width, viewport.width, &evidence) {
                    ColumnWidthOutcome::Resolved(width) => TabsColumnWidthStatus::Resolved {
                        current_width,
                        width,
                    },
                    outcome => TabsColumnWidthStatus::ResolutionFailed(outcome),
                }
            }
        }
    };

    TabsColumnDiagnostic {
        index,
        mode_override: strip.mode_override(index),
        items,
        eligibility_ok,
        pending_items,
        blocked_items,
        floating_items,
        current_width,
        width_status,
    }
}

fn merge_member_evidence(members: &[NativeAxisMemberObservation]) -> Option<MergedAxisEvidence> {
    let mut evidence = Vec::with_capacity(members.len());
    for member in members {
        match convert_native_axis_observation(member.observation, member.padding) {
            NativeAxisConversion::Evidence(converted) => evidence.push(converted),
            NativeAxisConversion::Unrepresentable => return None,
        }
    }
    Some(merge_axis_evidence(&evidence))
}

fn native_axis_observation(
    range: Option<NativeWindowSizeRange>,
    horizontal: bool,
) -> NativeAxisObservation {
    let Some(range) = range else {
        return NativeAxisObservation::Unknown;
    };
    match range {
        // A record that declares no constraints answers nothing about bounds, so
        // it contributes no bound evidence here (ADR 0032).
        NativeWindowSizeRange::Unknown | NativeWindowSizeRange::Undeclared => {
            NativeAxisObservation::Unknown
        }
        NativeWindowSizeRange::KnownUnbounded => NativeAxisObservation::KnownUnbounded,
        NativeWindowSizeRange::Known(range) => {
            let (min, max) = if horizontal {
                (range.min.x, range.max.x)
            } else {
                (range.min.y, range.max.y)
            };
            if min < 0 || max < 0 {
                return NativeAxisObservation::Unknown;
            }
            if max == i32::MAX {
                NativeAxisObservation::KnownMinUnboundedMax {
                    min: i64::from(min),
                }
            } else {
                NativeAxisObservation::Known {
                    min: i64::from(min),
                    max: i64::from(max),
                }
            }
        }
    }
}

fn demote_ineligible_items(commands: &mut Commands, snapshot: Option<&ColumnTabsSnapshot>) {
    let Some(snapshot) = snapshot else {
        return;
    };
    // The sticky decision itself is one record per item, taken from the state
    // the diagnostic pass observed; the writer owns the component writes.
    let demotions = snapshot
        .columns
        .iter()
        .flat_map(|column| column.items.iter())
        .filter_map(|item| {
            let tiling = Tiling::sticky(
                snapshot.strip.expect("ready snapshot has a strip"),
                item.item,
                item.sticky_state,
            )?;
            let members = item
                .members
                .iter()
                .map(|member| member.entity)
                .collect::<Vec<_>>();
            Some((tiling, members))
        })
        .collect::<Vec<_>>();

    for (tiling, members) in demotions {
        debug!(
            strip = ?tiling.strip(),
            item = ?tiling.item(),
            reason = ?tiling.reason(),
            diagnostic = ?tiling.diagnostic(),
            "demoting a logical item out of the tiling strip"
        );
        // The placement writer drops the members from every strip together with
        // stating the placement, so the demotion is one transaction instead of a
        // structural edit here and a marker write there.
        write_decision(commands, &members, TilingDecision::Demote(tiling));
    }
}

fn update_marked_item_diagnostics(
    strip_entity: Entity,
    viewport: TilingViewport,
    windows: &TabsWindows,
    diagnostics: &mut ColumnTabsDiagnostics,
    commands: &mut Commands,
) {
    let mut groups: HashMap<(Entity, StackItemId), Vec<(Entity, Tiling)>> = HashMap::new();
    for (entity, _, _, _, _, _, _, tiling) in windows.iter() {
        let Some(tiling) = tiling.filter(|tiling| tiling.strip() == strip_entity) else {
            continue;
        };
        groups
            .entry((tiling.strip(), tiling.item()))
            .or_default()
            .push((entity, *tiling));
    }

    for ((strip, item), marked) in groups {
        let members = marked.iter().map(|(entity, _)| *entity).collect::<Vec<_>>();
        let mut horizontal_members = Vec::with_capacity(members.len());
        let mut vertical_members = Vec::with_capacity(members.len());
        for entity in &members {
            let (horizontal, vertical) = windows.get(*entity).map_or_else(
                |_| {
                    (
                        NativeAxisMemberObservation {
                            observation: NativeAxisObservation::Unknown,
                            padding: 0,
                        },
                        NativeAxisMemberObservation {
                            observation: NativeAxisObservation::Unknown,
                            padding: 0,
                        },
                    )
                },
                |(_, window, range, _, _, _, _, _)| {
                    let padding = window.padding();
                    (
                        NativeAxisMemberObservation {
                            observation: native_axis_observation(range.copied(), true),
                            padding: i64::from(padding.horizontal),
                        },
                        NativeAxisMemberObservation {
                            observation: native_axis_observation(range.copied(), false),
                            padding: i64::from(padding.vertical),
                        },
                    )
                },
            );
            horizontal_members.push(horizontal);
            vertical_members.push(vertical);
        }

        let eligibility =
            classify_native_item_eligibility(viewport, &horizontal_members, &vertical_members);
        // The record itself is the previous state: no reconstruction from a
        // diagnostic phase, because the phase is part of the state.
        let previous = diagnostics
            .item_states
            .get(&(strip, item))
            .copied()
            .unwrap_or_else(|| marked[0].1.state());
        let sticky_state = observe_tiling_state(previous, eligibility);
        diagnostics.item_states.insert((strip, item), sticky_state);
        let Some(tiling) = Tiling::sticky(strip, item, sticky_state) else {
            continue;
        };
        if marked.iter().all(|(_, current)| *current == tiling) {
            continue;
        }
        write_decision(commands, &members, TilingDecision::Diagnose(tiling));
    }
}

fn publish_failure(
    diagnostics: &mut ColumnTabsDiagnostics,
    status: ColumnTabsStatus,
    display: Option<Entity>,
    strip: Option<Entity>,
) {
    diagnostics.snapshot = Some(ColumnTabsSnapshot {
        status,
        display,
        strip,
        viewport: None,
        columns: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use bevy::ecs::change_detection::DetectChanges;
    use bevy::ecs::entity::EntityHashMap;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::{IRect, IVec2};
    use bevy::prelude::World;

    use super::*;
    use crate::column_tabs::ColumnDefaultMode;
    use crate::ecs::focus::FocusCoordinator;
    use crate::ecs::layout::{Column, HeightConstraint, WidthConstraint, WidthIntent, WindowItem};
    use crate::ecs::native_space::VisibleNativeSpaceMarker;
    use crate::ecs::render::{HorizontalCap, RenderWindow, VerticalCap, render_desktop_layout};
    use crate::ecs::tiling_state::TilingDiagnostic;
    use crate::position::PositionMode;
    use crate::tiling_core::FloatingReason;

    // ---- Tabs grant authorization (audit A2) --------------------------------

    /// An entity a test can name without spawning a World.
    fn grant_entity(id: u32) -> Entity {
        Entity::from_raw_u32(id).expect("a test entity id")
    }

    fn ownership(strip: u32, column: u64, item: u64) -> TabsOwnership {
        TabsOwnership {
            strip: grant_entity(strip),
            column: ColumnId(column),
            item: StackItemId(item),
        }
    }

    /// The two counters a decision point observes, without a World to own them.
    fn counters(
        selection_revision: u64,
        presentation_generation: u64,
    ) -> (TabsSelectionState, TabsPresentationState) {
        (
            TabsSelectionState {
                selections: HashMap::new(),
                revision: selection_revision,
            },
            TabsPresentationState {
                generation: presentation_generation,
                selection_revision,
                effects_allowed: true,
            },
        )
    }

    fn marker_facts(
        owned: Option<TabsOwned>,
        incarnation: Option<WindowIncarnation>,
        selection_revision: u64,
        presentation_generation: u64,
    ) -> TabsAuthFacts {
        let (selection, presentation) = counters(selection_revision, presentation_generation);
        TabsAuthFacts::from_markers(owned, incarnation, &selection, &presentation)
    }

    fn projection_facts(
        owned: Option<TabsOwnership>,
        selection_revision: u64,
        presentation_generation: u64,
    ) -> TabsAuthFacts {
        let (selection, presentation) = counters(selection_revision, presentation_generation);
        TabsAuthFacts::from_projection(owned, &selection, &presentation)
    }

    fn permit_for(
        owned: TabsOwned,
        incarnation: WindowIncarnation,
        selection_revision: u64,
    ) -> TabsRaisePermit {
        TabsRaisePermit {
            target: grant_entity(90),
            owned,
            incarnation,
            selection_revision,
            generation: 7,
        }
    }

    #[test]
    fn a_grant_is_current_only_while_every_observed_dimension_holds() {
        let granted = ownership(1, 2, 3);
        let marker = TabsOwned::new(granted, 5);
        let incarnation = 4;
        let grant = permit_for(marker, incarnation, 6);

        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(incarnation), 6, 5)),
            Ok(()),
            "the state the grant was issued against is current"
        );
        assert_eq!(
            grant.is_current(&marker_facts(None, Some(incarnation), 6, 5)),
            Err(TabsStale::OwnershipReleased)
        );
        let moved = ownership(1, 2, 9);
        assert_eq!(
            grant.is_current(&marker_facts(
                Some(TabsOwned::new(moved, 5)),
                Some(incarnation),
                6,
                5
            )),
            Err(TabsStale::OwnershipMoved {
                granted,
                current: moved
            })
        );
        assert_eq!(
            grant.is_current(&marker_facts(
                Some(TabsOwned::new(granted, 8)),
                Some(incarnation),
                6,
                5
            )),
            Err(TabsStale::OwnershipRewritten),
            "the marker no longer carries the grant's generation"
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(incarnation + 1), 6, 5)),
            Err(TabsStale::IncarnationChanged)
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), None, 6, 5)),
            Err(TabsStale::IncarnationChanged),
            "an unknown native window is not the granted one"
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(incarnation), 6, 7)),
            Err(TabsStale::PresentationAdvanced)
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(incarnation), 8, 5)),
            Err(TabsStale::SelectionAdvanced)
        );
    }

    #[test]
    fn the_projection_judges_only_the_dimensions_it_can_observe() {
        let granted = ownership(1, 2, 3);
        let grant = permit_for(TabsOwned::new(granted, 5), 4, 6);

        assert_eq!(
            grant.is_current(&projection_facts(Some(granted), 6, 5)),
            Ok(()),
            "the projection pass has no marker generation or incarnation to judge"
        );
        assert_eq!(
            grant.is_current(&projection_facts(None, 6, 5)),
            Err(TabsStale::OwnershipReleased)
        );
        let moved = ownership(1, 2, 9);
        assert_eq!(
            grant.is_current(&projection_facts(Some(moved), 6, 5)),
            Err(TabsStale::OwnershipMoved {
                granted,
                current: moved
            })
        );
        assert_eq!(
            grant.is_current(&projection_facts(Some(granted), 6, 7)),
            Err(TabsStale::PresentationAdvanced)
        );
        assert_eq!(
            grant.is_current(&projection_facts(Some(granted), 8, 5)),
            Err(TabsStale::SelectionAdvanced)
        );
    }

    #[test]
    fn the_first_failing_dimension_decides_the_reported_reason() {
        let granted = ownership(1, 2, 3);
        let marker = TabsOwned::new(granted, 5);
        let grant = permit_for(marker, 4, 6);
        let moved = ownership(7, 8, 9);

        assert_eq!(
            grant.is_current(&marker_facts(Some(TabsOwned::new(moved, 9)), Some(5), 9, 9)),
            Err(TabsStale::OwnershipMoved {
                granted,
                current: moved
            }),
            "ownership identity outranks every other dimension"
        );
        assert_eq!(
            grant.is_current(&marker_facts(
                Some(TabsOwned::new(granted, 9)),
                Some(5),
                9,
                9
            )),
            Err(TabsStale::OwnershipRewritten),
            "the marker generation outranks incarnation, presentation and selection"
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(5), 9, 9)),
            Err(TabsStale::IncarnationChanged),
            "the incarnation outranks the counters"
        );
        assert_eq!(
            grant.is_current(&marker_facts(Some(marker), Some(4), 9, 9)),
            Err(TabsStale::PresentationAdvanced),
            "the presentation generation outranks the selection revision"
        );
    }

    #[test]
    fn a_queued_request_and_an_issued_permit_are_judged_the_same() {
        let granted = ownership(1, 2, 3);
        let marker = TabsOwned::new(granted, 5);
        let permit = permit_for(marker, 4, 6);
        let request = TabsFocusRequest::new(grant_entity(90), marker, 4, 6);

        for facts in [
            marker_facts(Some(marker), Some(4), 6, 5),
            marker_facts(None, Some(4), 6, 5),
            marker_facts(Some(TabsOwned::new(ownership(1, 2, 9), 5)), Some(4), 6, 5),
            marker_facts(Some(TabsOwned::new(granted, 9)), Some(4), 6, 5),
            marker_facts(Some(marker), Some(5), 6, 5),
            marker_facts(Some(marker), None, 6, 5),
            marker_facts(Some(marker), Some(4), 7, 5),
            marker_facts(Some(marker), Some(4), 6, 7),
            projection_facts(Some(granted), 6, 5),
            projection_facts(None, 6, 5),
        ] {
            assert_eq!(
                permit.is_current(&facts),
                request.is_current(&facts),
                "both grant shapes answer the same question: {facts:?}"
            );
        }
    }

    #[test]
    fn the_raise_state_advances_only_the_grant_it_still_holds() {
        let granted = ownership(1, 2, 3);
        let marker = TabsOwned::new(granted, 5);
        let current = marker_facts(Some(marker), Some(4), 6, 5);
        let superseded = marker_facts(Some(marker), Some(4), 6, 7);
        let mut state = TabsRaiseState::default();
        state.queue(TabsFocusRequest::new(grant_entity(90), marker, 4, 6));
        let request = state.take_pending().expect("a queued request");
        let permit = state.issue(request);

        assert_eq!(
            state.register(permit, &superseded),
            Err(TabsStale::PresentationAdvanced)
        );
        assert_eq!(
            state.register(permit, &current),
            Ok(()),
            "a refused look-up must leave the grant in its issued phase"
        );
        assert_eq!(
            state.register(permit, &current),
            Err(TabsStale::GrantAdvanced),
            "one grant admits exactly one effect"
        );
        assert_eq!(state.consume_for_submission(permit, &current), Ok(()));
        assert_eq!(
            state.consume_for_submission(permit, &current),
            Err(TabsStale::GrantAdvanced)
        );
        state.clear();
        assert_eq!(
            state.register(permit, &current),
            Err(TabsStale::GrantReleased)
        );
    }

    #[test]
    fn a_marker_states_a_projection_only_at_the_same_identity_and_generation() {
        let granted = ownership(1, 2, 3);
        let marker = TabsOwned::new(granted, 5);

        assert!(marker.is_projection_of(granted, 5));
        assert!(
            !marker.is_projection_of(granted, 6),
            "a new generation must be written"
        );
        assert!(
            !marker.is_projection_of(ownership(1, 2, 9), 5),
            "a new item must be written"
        );
        assert!(!marker.is_projection_of(ownership(1, 3, 3), 5));
        assert!(!marker.is_projection_of(ownership(9, 2, 3), 5));
    }
    use crate::ecs::{
        Bounds, DesiredWindowFrame, FocusedMarker, Position, PresentedWindowFrame, StripOffset,
    };
    use crate::manager::{MockWindowApi, MockWindowManagerApi, Origin, Size, WindowSizeRange};

    const DISPLAY_ID: u32 = 1;
    const DISPLAY_WIDTH: i32 = 700;
    const DISPLAY_HEIGHT: i32 = 800;
    const MENUBAR_HEIGHT: i32 = 20;
    const VIEWPORT_HEIGHT: i32 = 780;

    fn display() -> Display {
        display_with_width(DISPLAY_WIDTH)
    }

    fn display_with_width(width: i32) -> Display {
        Display::new(
            DISPLAY_ID,
            IRect::new(0, 0, width, DISPLAY_HEIGHT),
            MENUBAR_HEIGHT,
        )
    }

    fn spawn_window(
        world: &mut World,
        padding: WindowPadding,
        range: NativeWindowSizeRange,
        strict_no_effects: bool,
    ) -> Entity {
        let mut mock = MockWindowApi::new();
        mock.expect_padding().return_const(padding);
        mock.expect_id().return_const(0);
        // A click binds its focus/raise grant to the window incarnation, which
        // every Tabs command path reads.
        mock.expect_incarnation().return_const(0_u64);
        if strict_no_effects {
            mock.expect_set_frame().times(0);
            mock.expect_reposition().times(0);
            mock.expect_resize_preserving_origin().times(0);
            mock.expect_raise_without_focus().times(0);
            mock.expect_raise_to_front().times(0);
            mock.expect_focus_with_raise().times(0);
            mock.expect_focus_without_raise().times(0);
        }
        world.spawn((Window::new(Box::new(mock)), range)).id()
    }

    fn spawn_fixture(dock: Option<DockPosition>) -> (World, Entity, Entity) {
        spawn_fixture_with_width(dock, DISPLAY_WIDTH)
    }

    fn spawn_fixture_with_width(
        dock: Option<DockPosition>,
        display_width: i32,
    ) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(ColumnTabsDiagnostics::default());
        world.insert_resource(TabsSelectionState::default());
        world.insert_resource(TabsScrollState::default());
        world.insert_resource(TabsPresentationState::default());
        world.insert_resource(TabsRaiseState::default());
        world.insert_resource(Config::default());

        let mut display_entity =
            world.spawn((display_with_width(display_width), ActiveDisplayMarker));
        if let Some(dock) = dock {
            display_entity.insert(dock);
        }
        let display_entity = display_entity.id();
        let strip = world
            .spawn((
                LayoutStrip::new(7),
                ActiveWorkspaceMarker,
                VisibleNativeSpaceMarker,
                ChildOf(display_entity),
            ))
            .id();
        (world, display_entity, strip)
    }

    /// A fixture whose Space macOS is not showing, so the diagnostic pass
    /// observes it without applying the demotions a visible Space would.
    fn spawn_observation_fixture() -> (World, Entity, Entity) {
        let (mut world, display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        world.entity_mut(strip).remove::<VisibleNativeSpaceMarker>();
        (world, display, strip)
    }

    fn configure_strip(world: &mut World, strip: Entity) {
        configure_strip_at_width(world, strip, DISPLAY_WIDTH);
    }

    fn configure_strip_at_width(world: &mut World, strip: Entity, viewport_width: i32) {
        let mut strip_component = world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist");
        strip_component.set_width_context(Some(viewport_width), WidthIntent::ViewportRatio(0.5));
    }

    fn set_absolute_width(world: &mut World, strip: Entity, index: usize, width: i32) {
        let column_id = world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .column_state(index)
            .expect("fixture column state")
            .id;
        world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .set_width_intent(column_id, WidthIntent::Absolute(f64::from(width)))
            .expect("set fixture width");
    }

    fn column_width_intent(world: &World, strip: Entity, index: usize) -> WidthIntent {
        world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .column_state(index)
            .expect("fixture column state")
            .width
    }

    fn column_intent_revision(world: &World, strip: Entity, index: usize) -> u64 {
        world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .column_state(index)
            .expect("fixture column state")
            .intent_revision
    }

    fn effective_column_width(world: &World, strip: Entity, index: usize) -> i32 {
        world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .effective_column_width(index)
            .expect("effective fixture width")
            .slot
    }

    fn append_single(world: &mut World, strip: Entity, window: Entity) {
        world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .append(window);
        configure_strip(world, strip);
    }

    fn append_stack(world: &mut World, strip: Entity, windows: &[Entity]) {
        world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .append_column(Column::of_items(vec![WindowItem::group(windows).unwrap()]));
        configure_strip(world, strip);
    }

    fn append_stack_items(world: &mut World, strip: Entity, windows: &[Entity]) {
        world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .append_column(Column::of_items(
                windows.iter().copied().map(WindowItem::single).collect(),
            ));
        configure_strip(world, strip);
    }

    fn run_diagnostic(world: &mut World) {
        world
            .run_system_once(diagnose_active_column_tabs)
            .expect("diagnostic system must run");
    }

    fn snapshot(world: &World) -> ColumnTabsSnapshot {
        world
            .resource::<ColumnTabsDiagnostics>()
            .snapshot
            .clone()
            .expect("diagnostic snapshot")
    }

    /// The compatibility bit and the sticky record must never disagree.
    ///
    /// `Tiling` is written only by `tiling_state::write_decision`, which states
    /// `Floating` in the same call, so a record without the placement bit would
    /// mean a second writer appeared.
    fn assert_record_implies_placement(world: &World, windows: &[Entity]) {
        for &window in windows {
            if let Some(tiling) = world.get::<Tiling>(window) {
                assert!(
                    world.get::<Floating>(window).is_some(),
                    "{tiling:?} was recorded without the Floating compatibility bit"
                );
            }
        }
    }

    fn item_id(world: &World, strip: Entity, column: usize, item: usize) -> StackItemId {
        world
            .get::<LayoutStrip>(strip)
            .and_then(|strip| strip.column_height_items(column))
            .and_then(|items| items.get(item))
            .expect("stack item")
            .id()
    }

    fn configure_tabs_column(world: &mut World, strip: Entity, column: usize, item_count: usize) {
        let mut strip = world.get_mut::<LayoutStrip>(strip).unwrap();
        strip.initialize_height_policy(column, false).unwrap();
        let ids = strip
            .column_height_items(column)
            .unwrap()
            .iter()
            .take(item_count)
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        for (index, item) in ids.into_iter().enumerate() {
            strip
                .set_native_height_constraint(
                    item,
                    Some(crate::ecs::layout::HeightConstraint {
                        min: 400 - i32::try_from(index * 50).unwrap(),
                        max: i32::MAX,
                    }),
                )
                .unwrap();
        }
    }

    /// Pins one column's mode, the way the `column-mode` command does.
    fn pin_column_mode(world: &mut World, strip: Entity, column: usize, mode: Option<ColumnMode>) {
        let mut strip = world.get_mut::<LayoutStrip>(strip).unwrap();
        let id = strip.column_state(column).unwrap().id;
        assert!(
            strip.set_mode_override(id, mode).unwrap(),
            "the fixture must actually change the pin"
        );
    }

    fn command_windows(world: &mut World, count: usize) -> Vec<Entity> {
        (0..count)
            .map(|_| {
                let entity = spawn_window(
                    world,
                    WindowPadding::NONE,
                    NativeWindowSizeRange::KnownUnbounded,
                    true,
                );
                world.entity_mut(entity).insert((
                    Position(Origin::new(0, 0)),
                    Bounds(Size::new(DISPLAY_WIDTH / 2, VIEWPORT_HEIGHT)),
                    crate::ecs::LayoutPosition(Origin::new(0, 0)),
                ));
                entity
            })
            .collect()
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one regression keeps the authored minima, stack projection, scroll offset, and Tabs target together"
    )]
    fn default_column_tabs_mode_fills_three_fitting_items_before_stack_scroll() {
        const VIEWPORT_HEIGHT: i32 = 1_041;
        const COLUMN_WIDTH: i32 = 900;
        const SCROLL_OFFSET: i32 = 303;

        let config = Config::default();
        assert_eq!(
            config.column_default_mode(),
            ColumnDefaultMode::Auto,
            "the built-in configuration derives each column's mode from its content"
        );

        let mut world = World::new();
        let windows = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = LayoutStrip::default();
        strip.append(windows[0]);
        for window in &windows[1..] {
            strip.append(*window);
            strip.stack(*window).unwrap();
        }
        let column = strip.column_id(windows[0]).unwrap();
        strip
            .set_width_intent(column, WidthIntent::Absolute(f64::from(COLUMN_WIDTH)))
            .unwrap();
        strip.initialize_height_policy(0, true).unwrap();
        let item_ids = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        for (item, min) in item_ids.into_iter().zip([158, 448, 392]) {
            strip
                .set_native_height_constraint(item, Some(HeightConstraint { min, max: i32::MAX }))
                .unwrap();
        }

        let projection = strip
            .effective_stack_heights_for(0, Some(VIEWPORT_HEIGHT), &|_| true)
            .unwrap();
        assert_eq!(
            projection
                .iter()
                .map(|(_, height)| height.slot)
                .collect::<Vec<_>>(),
            [448, 448, 448],
            "Balanced must raise all three items to the largest minimum"
        );
        assert_eq!(projection.content_height, 1_344);
        assert!(projection.content_height > VIEWPORT_HEIGHT);
        assert!(
            projection
                .iter()
                .all(|(_, height)| height.slot <= VIEWPORT_HEIGHT),
            "each item must fit the viewport on its own"
        );
        strip
            .set_scroll_offset_y(0, SCROLL_OFFSET)
            .expect("the fixture offset is inside the stack scroll range");

        let windows_snapshot = windows
            .iter()
            .map(|entity| {
                let frame = IRect::new(0, 0, COLUMN_WIDTH, 448);
                (
                    *entity,
                    RenderWindow {
                        frame,
                        observed_frame: Some(frame),
                        horizontal_padding: 0,
                        horizontal_cap: HorizontalCap::Unbounded,
                        vertical_cap: VerticalCap::Unbounded,
                        tiling_eligible: true,
                        parking: None,
                    },
                )
            })
            .collect::<EntityHashMap<_>>();
        // Publish the mode default and viewport the live schedule publishes, so
        // this fixture lays the column out exactly as a running app does.
        strip.set_height_context(Some(VIEWPORT_HEIGHT));
        strip.set_column_mode_config(crate::ecs::layout::ColumnModeConfig::new(
            config.column_default_mode(),
        ));
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            Some(windows[0]),
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1_200, VIEWPORT_HEIGHT),
            false,
            true,
            &windows_snapshot,
            &config,
            0,
        );

        assert_eq!(layout.tabs_columns().len(), 1);
        let selection = layout.tabs_columns()[0];
        assert_eq!(
            selection.active_item,
            strip.column_height_items(0).unwrap()[0].id()
        );
        // A Tabs item gets the column's whole viewport: a floating Column Tabs bar
        // takes no width and no height from it.
        let content_height = VIEWPORT_HEIGHT;
        let active_frame = layout
            .get(windows[0])
            .expect("the active Tabs item must have a desired frame");
        assert_eq!(
            active_frame,
            IRect::new(0, 0, COLUMN_WIDTH, content_height),
            "the active item must keep the whole column width"
        );
        assert!(
            layout.entries().all(|(_, frame)| frame.min.y >= 0),
            "default Tabs mode must not publish the old negative-y Stack scroll target"
        );
        for window in windows {
            assert_eq!(
                layout.get(window),
                Some(IRect::new(0, 0, COLUMN_WIDTH, content_height))
            );
        }
        let bars = layout.tabs_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(
            bars[0].content,
            IRect::new(0, 0, COLUMN_WIDTH, content_height),
            "the recorded content rectangle is the whole column the frames were projected against"
        );
    }

    fn command_manager(world: &mut World, cursor: Option<IVec2>) {
        let mut manager = MockWindowManagerApi::new();
        if let Some(cursor) = cursor {
            manager.expect_cursor_position().times(1).return_const(Some(
                crate::manager::origin_to(Origin::new(cursor.x, cursor.y)),
            ));
        } else {
            manager.expect_cursor_position().times(0);
        }
        world.insert_resource(WindowManager(Box::new(manager)));
    }

    fn step(direction: FocusStep, target: TabsCommandTarget) -> (FocusStep, TabsCommandTarget) {
        (direction, target)
    }

    fn scroll(
        delta: f64,
        target: TabsCommandTarget,
        threshold: Option<f64>,
    ) -> (f64, TabsCommandTarget, Option<f64>) {
        (delta, target, threshold)
    }

    fn known(min: Size, max: Size) -> NativeWindowSizeRange {
        NativeWindowSizeRange::Known(WindowSizeRange { min, max })
    }

    fn size(width: i32, height: i32) -> Size {
        Size::new(width, height)
    }

    #[test]
    fn tabs_step_uses_focused_item_then_clamps_and_is_idempotent() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[1]));
        assert_eq!(state.revision(), 1);

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[2]));
        assert_eq!(state.revision(), 2);

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[2]));
        assert_eq!(state.revision(), 2, "a clamped edge must not edit or bump");

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Previous, TabsCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[1]));
        assert_eq!(state.revision(), 3);

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Previous, TabsCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[0]));
        assert_eq!(state.revision(), 4);

        assert!(
            world
                .resource_mut::<TabsSelectionState>()
                .set(strip, column, items[2])
        );
        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Previous, TabsCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[1]),
            "remembered storage outranks the still-focused first item"
        );
    }

    #[test]
    fn tabs_scroll_accumulates_retains_remainder_and_emits_one_step_per_command() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        assert!(
            (world
                .resource::<TabsScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.6)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[1])
        );
        assert!(
            (world
                .resource::<TabsScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.2)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(100.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[2]),
            "one huge delta must not jump more than one item"
        );
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 2);
        assert_eq!(
            world
                .resource::<TabsScrollState>()
                .accumulator(strip, column),
            Some(0.0)
        );
    }

    #[test]
    fn tabs_scroll_reverses_and_threshold_changes_clear_prior_remainder() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(-0.3, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert!(
            (world
                .resource::<TabsScrollState>()
                .accumulator(strip, column)
                .unwrap()
                + 0.3)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.4, TabsCommandTarget::Focused, Some(2.0)),
            )
            .unwrap();
        assert!(
            (world
                .resource::<TabsScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.4)
                .abs()
                < 1.0e-12,
            "a threshold change must discard the old accumulator"
        );

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.5, TabsCommandTarget::Focused, Some(0.5)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            1,
            "the per-command override must be used"
        );
    }

    #[test]
    fn tabs_scroll_keeps_distinct_accumulators_for_distinct_columns() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let focused_windows = command_windows(&mut world, 3);
        let pointer_windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &focused_windows);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip_component.append_column(Column::of_items(
                pointer_windows
                    .iter()
                    .copied()
                    .map(WindowItem::single)
                    .collect(),
            ));
            configure_strip(&mut world, strip);
        }
        configure_tabs_column(&mut world, strip, 0, 3);
        configure_tabs_column(&mut world, strip, 1, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        set_absolute_width(&mut world, strip, 1, DISPLAY_WIDTH / 2);
        world.entity_mut(focused_windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH - 20, 100)));
        let focused_column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(focused_windows[0])
            .unwrap();
        let pointer_column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(pointer_windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.7, TabsCommandTarget::Pointer, Some(1.0)),
            )
            .unwrap();

        let scroll = world.resource::<TabsScrollState>();
        assert!((scroll.accumulator(strip, focused_column).unwrap() - 0.6).abs() < 1.0e-12);
        assert!((scroll.accumulator(strip, pointer_column).unwrap() - 0.7).abs() < 1.0e-12);
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
    }

    #[test]
    fn tabs_scroll_noops_and_clears_target_state_outside_an_eligible_tabs_column() {
        {
            let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
            let windows = command_windows(&mut world, 3);
            append_stack_items(&mut world, strip, &windows);
            configure_tabs_column(&mut world, strip, 0, 3);
            pin_column_mode(&mut world, strip, 0, Some(ColumnMode::Stack));
            world.entity_mut(windows[0]).insert(FocusedMarker);
            command_manager(&mut world, None);
            world
                .run_system_once_with(
                    command_tabs_scroll,
                    scroll(1.0, TabsCommandTarget::Focused, Some(1.0)),
                )
                .unwrap();
            assert_eq!(
                world.resource::<TabsSelectionState>().revision(),
                0,
                "a column that presents as Stack must not move its Tabs selection"
            );
        }

        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        // A column-level refusal keeps per-column state: the column itself did not
        // change, so only a context-level refusal discards the accumulator.
        pin_column_mode(&mut world, strip, 0, Some(ColumnMode::Stack));
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(1.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert!(
            world
                .resource::<TabsScrollState>()
                .accumulator(strip, column)
                .is_some_and(|value| (value - 0.6).abs() < 1.0e-12),
            "a Stack column keeps its accumulator and consumes nothing"
        );

        pin_column_mode(&mut world, strip, 0, None);
        // A Stack column keeps its accumulator, so the fixture clears it before
        // the next phase starts from zero.
        world
            .resource_mut::<TabsScrollState>()
            .clear_column(strip, column);
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.6, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world.entity_mut(windows[0]).insert(Floating);
        world
            .run_system_once(maintain_tabs_owned)
            .expect("maintain Tabs ownership");
        assert_eq!(
            world
                .resource::<TabsScrollState>()
                .accumulator(strip, column),
            None
        );

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(1.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        assert_eq!(world.resource::<TabsRaiseState>().permit(), None);
    }

    #[test]
    fn pin_reconciliation_initializes_once_and_never_overwrites_a_remembered_item() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 2);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 2);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip_component.set_width_context(Some(DISPLAY_WIDTH), WidthIntent::Absolute(600.0));
            strip_component.set_height_context(Some(VIEWPORT_HEIGHT));
            let column = strip_component.column_state(0).unwrap().id;
            strip_component
                .set_mode_override(column, Some(ColumnMode::Tabs))
                .unwrap();
        }
        world.entity_mut(windows[1]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();

        world
            .run_system_once(maintain_tabs_owned)
            .expect("reconcile a fresh Tabs column");

        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[1]),
            "the confirmed focused item initializes empty Tabs memory"
        );
        let initialized_revision = world.resource::<TabsSelectionState>().revision();
        world
            .run_system_once(maintain_tabs_owned)
            .expect("repeat reconciliation");
        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            initialized_revision,
            "an existing selection makes repeat reconciliation a no-op"
        );

        world
            .resource_mut::<TabsSelectionState>()
            .set(strip, column, items[0]);
        world.entity_mut(windows[1]).remove::<FocusedMarker>();
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .run_system_once(maintain_tabs_owned)
            .expect("reconcile after focus moved");
        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[0]),
            "focus and selection may agree here, but the test starts from explicit memory"
        );
        world
            .resource_mut::<TabsSelectionState>()
            .set(strip, column, items[1]);
        world
            .run_system_once(maintain_tabs_owned)
            .expect("reconcile with valid memory");
        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[1]),
            "a valid remembered item is authoritative even when focus is elsewhere"
        );
    }

    #[test]
    fn tabs_scroll_at_a_boundary_does_not_raise_or_retain_the_consumed_delta() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(-0.75, TabsCommandTarget::Focused, Some(0.5)),
            )
            .unwrap();

        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        assert_eq!(world.resource::<TabsRaiseState>().permit(), None);
        assert_eq!(
            world
                .resource::<TabsScrollState>()
                .accumulator(strip, column),
            None
        );
    }

    #[test]
    fn tabs_scroll_noops_in_ordinary_stack_hidden_and_quiet_states() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(2.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        assert_eq!(world.resource::<TabsRaiseState>().permit(), None);

        configure_tabs_column(&mut world, strip, 0, 3);
        world
            .entity_mut(windows[0])
            .insert(WindowVisibility::Hidden);
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(2.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);

        world.entity_mut(windows[0]).remove::<WindowVisibility>();
        world.insert_resource(MissionControlActive(true));
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(2.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);

        world.remove_resource::<MissionControlActive>();
        world.insert_resource(Initializing);
        world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(2.0, TabsCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        assert_eq!(world.resource::<TabsRaiseState>().permit(), None);
    }

    #[test]
    fn tabs_step_ignores_a_stale_remembered_item_and_falls_back_to_focus() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[1]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        world
            .resource_mut::<TabsSelectionState>()
            .set(strip, column, StackItemId(u64::MAX));

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[2]),
            "a stale remembered item must not hide the focused fallback"
        );
    }

    /// A click target naming one item of one column at one generation.
    fn select_target(
        space: u64,
        column: ColumnId,
        item: StackItemId,
        generation: u64,
    ) -> TabsSelectTarget {
        TabsSelectTarget {
            space_id: space,
            column_id: column.0,
            item_id: item.0,
            generation,
        }
    }

    /// Marks one window as the current owner of an item, which is what a click
    /// needs before it may mint a focus/raise grant.
    fn own_item(
        world: &mut World,
        window: Entity,
        strip: Entity,
        column: ColumnId,
        item: StackItemId,
    ) {
        let generation = world.resource::<TabsPresentationState>().generation();
        world.entity_mut(window).insert(TabsOwned {
            strip,
            column,
            item,
            presentation_generation: generation,
        });
    }

    #[test]
    fn a_bar_click_selects_and_queues_the_raise_for_the_item_it_named() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        own_item(&mut world, windows[2], strip, column, items[2]);
        let generation = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        world
            .run_system_once_with(
                command_tabs_select,
                select_target(7, column, items[2], generation),
            )
            .unwrap();

        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[2]),
            "a click selects exactly the item whose icon it hit"
        );
        let pending = world
            .resource_mut::<TabsRaiseState>()
            .take_pending()
            .expect("a click must queue the focus/raise for the item it selected");
        assert_eq!(
            pending.target, windows[2],
            "the raise targets the clicked item's representative"
        );

        // Clicking the item that is already selected still focuses and raises it:
        // a plain click is never selection-only.
        world
            .run_system_once_with(
                command_tabs_select,
                select_target(7, column, items[2], generation),
            )
            .unwrap();
        assert!(
            world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_some(),
            "an unchanged selection still queues the raise"
        );
    }

    #[test]
    fn a_bar_click_from_an_older_generation_is_a_no_op() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        own_item(&mut world, windows[2], strip, column, items[2]);
        let generation = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        world
            .run_system_once_with(
                command_tabs_select,
                select_target(7, column, items[2], generation.wrapping_sub(1)),
            )
            .unwrap();

        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            None,
            "an expired click must not change the remembered selection"
        );
        assert!(
            world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_none(),
            "an expired click must not queue a focus or raise"
        );
    }

    #[test]
    fn a_bar_click_for_an_item_outside_the_named_column_is_a_no_op() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 4);
        append_stack_items(&mut world, strip, &windows[..2]);
        // A second column, so a click can name the wrong one.
        world
            .get_mut::<LayoutStrip>(strip)
            .unwrap()
            .append_column(Column::of_items(vec![WindowItem::single(windows[2])]));
        configure_strip(&mut world, strip);
        configure_tabs_column(&mut world, strip, 0, 2);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let first_column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();
        let other_column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[2])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        own_item(&mut world, windows[1], strip, first_column, items[1]);
        let generation = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        // The bar says "the other column", and that column does not hold this
        // item, so nothing is selected and no other column is touched.
        world
            .run_system_once_with(
                command_tabs_select,
                select_target(7, other_column, items[1], generation),
            )
            .unwrap();

        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, first_column),
            None,
            "a click naming another column must not select this column's item"
        );
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, other_column),
            None
        );
        assert!(
            world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_none()
        );
    }

    /// One invalid precondition a Tabs command context can be in.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ContextDefect {
        MissionControl,
        Initializing,
        ConfigMissing,
        NoActiveDisplay,
        InvisibleSpace,
        NoActiveWorkspaceStrip,
        OrdinaryStackColumn,
        IneligibleParticipant,
    }

    /// What one command must do about one defect.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ContextAnswer {
        Acts,
        /// Refuses and leaves its own state exactly as it was.
        RefusesAndKeeps,
        /// Refuses and discards the whole scroll accumulator. `TabsScroll` only.
        RefusesAndClears,
    }

    impl ContextAnswer {
        fn acts(self) -> bool {
            self == Self::Acts
        }
    }

    /// What each command must do about one defect.
    ///
    /// Every row is the same answer for `TabsStep` and `TabsScroll`. `TabsSelect`
    /// differs in one place only: it reaches its context through the Space and column id
    /// a Bar drew, so it never asks for `ActiveDisplayMarker`. Only `TabsScroll` keeps
    /// an accumulator, and only the admission-shaped refusals discard it.
    #[derive(Clone, Copy, Debug)]
    struct ContextExpectation {
        step: ContextAnswer,
        select: ContextAnswer,
        scroll: ContextAnswer,
    }

    const REFUSE_AND_KEEP_SCROLL: ContextExpectation = ContextExpectation {
        step: ContextAnswer::RefusesAndKeeps,
        select: ContextAnswer::RefusesAndKeeps,
        scroll: ContextAnswer::RefusesAndKeeps,
    };

    const REFUSE_AND_CLEAR_SCROLL: ContextExpectation = ContextExpectation {
        step: ContextAnswer::RefusesAndKeeps,
        select: ContextAnswer::RefusesAndKeeps,
        scroll: ContextAnswer::RefusesAndClears,
    };

    impl ContextDefect {
        fn expectation(self) -> ContextExpectation {
            match self {
                Self::MissionControl
                | Self::Initializing
                | Self::ConfigMissing
                | Self::InvisibleSpace => REFUSE_AND_CLEAR_SCROLL,
                Self::NoActiveDisplay => ContextExpectation {
                    step: ContextAnswer::RefusesAndKeeps,
                    select: ContextAnswer::Acts,
                    scroll: ContextAnswer::RefusesAndKeeps,
                },
                Self::NoActiveWorkspaceStrip
                | Self::OrdinaryStackColumn
                | Self::IneligibleParticipant => REFUSE_AND_KEEP_SCROLL,
            }
        }
    }

    /// An otherwise eligible Tabs command context: one active display, one visible
    /// active-workspace strip, and one overflowing column of three participants.
    struct ContextCase {
        world: World,
        display: Entity,
        strip: Entity,
        windows: Vec<Entity>,
        column: ColumnId,
        items: Vec<StackItemId>,
        generation: u64,
    }

    impl ContextCase {
        fn eligible(tabs_column: bool) -> Self {
            let (mut world, display, strip) = spawn_fixture(Some(DockPosition::Hidden));
            let windows = command_windows(&mut world, 3);
            append_stack_items(&mut world, strip, &windows);
            if tabs_column {
                configure_tabs_column(&mut world, strip, 0, 3);
            }
            world.entity_mut(windows[0]).insert(FocusedMarker);
            command_manager(&mut world, None);
            let strip_component = world.get::<LayoutStrip>(strip).expect("fixture strip");
            let column = strip_component
                .column_id(windows[0])
                .expect("focused window's column");
            let items = strip_component
                .column_height_items(0)
                .expect("column height items")
                .iter()
                .map(WindowItem::id)
                .collect::<Vec<_>>();
            let generation = strip_component.structure_revision();
            // A click needs the ownership projection before it may mint a grant.
            own_item(&mut world, windows[1], strip, column, items[1]);
            Self {
                world,
                display,
                strip,
                windows,
                column,
                items,
                generation,
            }
        }

        fn break_with(&mut self, defect: ContextDefect) {
            match defect {
                ContextDefect::MissionControl => {
                    self.world.insert_resource(MissionControlActive(true));
                }
                ContextDefect::Initializing => {
                    self.world.insert_resource(Initializing);
                }
                ContextDefect::ConfigMissing => {
                    self.world.remove_resource::<Config>();
                }
                ContextDefect::NoActiveDisplay => {
                    self.world
                        .entity_mut(self.display)
                        .remove::<ActiveDisplayMarker>();
                }
                ContextDefect::InvisibleSpace => {
                    self.world
                        .entity_mut(self.strip)
                        .remove::<VisibleNativeSpaceMarker>();
                }
                ContextDefect::NoActiveWorkspaceStrip => {
                    self.world
                        .entity_mut(self.strip)
                        .remove::<ActiveWorkspaceMarker>();
                }
                ContextDefect::OrdinaryStackColumn => {
                    // `eligible(false)` left the column an ordinary Stack.
                }
                ContextDefect::IneligibleParticipant => {
                    self.world
                        .entity_mut(self.windows[1])
                        .insert(WindowVisibility::Hidden);
                }
            }
        }

        /// Seeds the column's accumulator with a sample that cannot step.
        ///
        /// The seed goes through the same normalizer the command uses, and it must run
        /// before the defect is applied so that "kept" and "cleared" are both
        /// observable for every row, including rows where no command could seed it.
        fn seed_scroll(&mut self) {
            let normalized = self.world.resource_mut::<TabsScrollState>().normalize(
                self.strip,
                self.column,
                TabsCommandTarget::Focused,
                1.0,
                0.25,
            );
            assert!(matches!(normalized, NormalizedVerticalInput::Accumulating));
            assert!(
                self.scroll_accumulator()
                    .is_some_and(|value| (value - 0.25).abs() < 1.0e-12),
                "fixture must seed the accumulator"
            );
        }

        fn scroll_accumulator(&self) -> Option<f64> {
            self.world
                .resource::<TabsScrollState>()
                .accumulator(self.strip, self.column)
        }

        fn selection_revision(&self) -> u64 {
            self.world.resource::<TabsSelectionState>().revision()
        }

        fn selected(&self) -> Option<StackItemId> {
            self.world
                .resource::<TabsSelectionState>()
                .get(self.strip, self.column)
        }

        fn take_pending(&mut self) -> bool {
            self.world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_some()
        }

        fn structure_revision(&self) -> u64 {
            self.world
                .get::<LayoutStrip>(self.strip)
                .expect("fixture strip")
                .structure_revision()
        }
    }

    /// Runs one `TabsStep` against one defect and asserts the whole outcome.
    fn assert_step_answer(mut case: ContextCase, defect: ContextDefect, expected: ContextAnswer) {
        case.seed_scroll();
        case.break_with(defect);
        case.world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .expect("run TabsStep");
        assert_eq!(
            case.selection_revision(),
            u64::from(expected.acts()),
            "{defect:?}: TabsStep answer"
        );
        assert_eq!(
            case.take_pending(),
            expected.acts(),
            "{defect:?}: TabsStep focus/raise"
        );
        assert!(
            case.scroll_accumulator().is_some(),
            "{defect:?}: TabsStep never owns the scroll accumulator"
        );
        assert_eq!(
            case.structure_revision(),
            case.generation,
            "{defect:?}: resolving a context must not edit the layout"
        );
    }

    /// Runs one `TabsSelect` against one defect and asserts the whole outcome.
    fn assert_select_answer(mut case: ContextCase, defect: ContextDefect, expected: ContextAnswer) {
        let clicked = case.items[1];
        let target = select_target(7, case.column, clicked, case.generation);
        case.seed_scroll();
        case.break_with(defect);
        case.world
            .run_system_once_with(command_tabs_select, target)
            .expect("run TabsSelect");
        assert_eq!(
            case.selection_revision(),
            u64::from(expected.acts()),
            "{defect:?}: TabsSelect answer"
        );
        assert_eq!(
            case.take_pending(),
            expected.acts(),
            "{defect:?}: TabsSelect focus/raise"
        );
        assert_eq!(
            case.selected(),
            expected.acts().then_some(clicked),
            "{defect:?}: TabsSelect names the clicked item"
        );
        assert!(
            case.scroll_accumulator().is_some(),
            "{defect:?}: TabsSelect never owns the scroll accumulator"
        );
    }

    /// Runs one `TabsScroll` against one defect and asserts the whole outcome. The
    /// sample crosses the threshold, so acting and refusing are distinguishable.
    fn assert_scroll_answer(mut case: ContextCase, defect: ContextDefect, expected: ContextAnswer) {
        case.seed_scroll();
        case.break_with(defect);
        case.world
            .run_system_once_with(
                command_tabs_scroll,
                scroll(0.9, TabsCommandTarget::Focused, Some(1.0)),
            )
            .expect("run TabsScroll");
        assert_eq!(
            case.selection_revision(),
            u64::from(expected.acts()),
            "{defect:?}: TabsScroll answer"
        );
        if expected.acts() {
            assert!(
                case.take_pending(),
                "{defect:?}: a scroll step queues the same focus/raise as a step"
            );
        } else {
            assert!(
                !case.take_pending(),
                "{defect:?}: a refused scroll must not queue a focus/raise"
            );
            assert_eq!(
                case.scroll_accumulator().is_none(),
                expected == ContextAnswer::RefusesAndClears,
                "{defect:?}: TabsScroll cleanup duty"
            );
        }
    }

    #[test]
    fn every_tabs_command_weighs_the_same_context_preconditions() {
        for defect in [
            ContextDefect::MissionControl,
            ContextDefect::Initializing,
            ContextDefect::ConfigMissing,
            ContextDefect::NoActiveDisplay,
            ContextDefect::InvisibleSpace,
            ContextDefect::NoActiveWorkspaceStrip,
            ContextDefect::OrdinaryStackColumn,
            ContextDefect::IneligibleParticipant,
        ] {
            let expectation = defect.expectation();
            let tabs_column = defect != ContextDefect::OrdinaryStackColumn;
            assert_step_answer(ContextCase::eligible(tabs_column), defect, expectation.step);
            assert_select_answer(
                ContextCase::eligible(tabs_column),
                defect,
                expectation.select,
            );
            assert_scroll_answer(
                ContextCase::eligible(tabs_column),
                defect,
                expectation.scroll,
            );
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one world keeps the focused, pointer, and Bar targets comparable"
    )]
    fn each_tabs_target_locates_its_own_column() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let focused_windows = command_windows(&mut world, 3);
        let pointer_windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &focused_windows);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).expect("fixture strip");
            strip_component.append_column(Column::of_items(
                pointer_windows
                    .iter()
                    .copied()
                    .map(WindowItem::single)
                    .collect(),
            ));
        }
        configure_strip(&mut world, strip);
        configure_tabs_column(&mut world, strip, 0, 3);
        configure_tabs_column(&mut world, strip, 1, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        set_absolute_width(&mut world, strip, 1, DISPLAY_WIDTH / 2);
        world.entity_mut(focused_windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH - 20, 100)));
        let strip_component = world.get::<LayoutStrip>(strip).expect("fixture strip");
        let focused_column = strip_component
            .column_id(focused_windows[0])
            .expect("focused column");
        let pointer_column = strip_component
            .column_id(pointer_windows[0])
            .expect("pointer column");
        let focused_items = strip_component
            .column_height_items(0)
            .expect("focused column items")
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        let pointer_items = strip_component
            .column_height_items(1)
            .expect("pointer column items")
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        let generation = strip_component.structure_revision();
        own_item(
            &mut world,
            pointer_windows[2],
            strip,
            pointer_column,
            pointer_items[2],
        );

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .expect("run focused TabsStep");
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, focused_column),
            Some(focused_items[1]),
            "a focused step acts on the focused window's column"
        );
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, pointer_column),
            None,
            "a focused step must not touch the column under the pointer"
        );

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Pointer),
            )
            .expect("run pointer TabsStep");
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, pointer_column),
            Some(pointer_items[1]),
            "a pointer step acts on the column under the pointer"
        );
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, focused_column),
            Some(focused_items[1]),
            "a pointer step leaves the focused column's selection alone"
        );

        world
            .run_system_once_with(
                command_tabs_select,
                select_target(7, pointer_column, pointer_items[2], generation),
            )
            .expect("run TabsSelect");
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, pointer_column),
            Some(pointer_items[2]),
            "a Bar click selects the item its icon named"
        );
        assert!(
            world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_some(),
            "the click queues the focus/raise for the item it named"
        );

        // The same click, drawn from a column set that no longer exists, changes
        // nothing: the context resolver owns that fence, not the action.
        let stale_revision = world.resource::<TabsSelectionState>().revision();
        world
            .run_system_once_with(
                command_tabs_select,
                select_target(
                    7,
                    pointer_column,
                    pointer_items[0],
                    generation.wrapping_sub(1),
                ),
            )
            .expect("run stale TabsSelect");
        assert_eq!(
            world
                .resource::<TabsSelectionState>()
                .get(strip, pointer_column),
            Some(pointer_items[2]),
            "an expired click must not move the remembered selection"
        );
        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            stale_revision,
            "an expired click must not bump the selection revision"
        );
        assert!(
            world
                .resource_mut::<TabsRaiseState>()
                .take_pending()
                .is_none(),
            "an expired click must not queue a focus or raise"
        );
    }

    #[test]
    fn a_pointer_tabs_command_resolves_the_context_exactly_once() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        // `command_manager` arms `cursor_position` with `times(1)`, so a command that
        // resolved the same pointer context twice would fail this mock instead of
        // silently reading the pointer a second time.
        command_manager(&mut world, Some(IVec2::new(10, 100)));
        let column = world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip")
            .column_id(windows[0])
            .expect("focused column");
        let items = world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip")
            .column_height_items(0)
            .expect("column height items")
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Pointer),
            )
            .expect("run pointer TabsStep");

        assert_eq!(
            world.resource::<TabsSelectionState>().get(strip, column),
            Some(items[1]),
            "one command resolves one context and applies one selection"
        );
        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            1,
            "one command must not apply its selection twice"
        );
    }

    #[test]
    fn the_diagnostic_pass_shares_the_actionability_answer_without_cleanup() {
        let mut case = ContextCase::eligible(true);
        case.seed_scroll();
        case.world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .expect("run TabsStep");
        let revision = case.selection_revision();
        let selected = case.selected();
        assert_eq!(revision, 1);
        assert!(case.take_pending(), "the step queued its focus/raise grant");

        // Mission Control open: the shared actionability answer is "not now", so
        // diagnosis publishes and still applies nothing.
        case.world.insert_resource(MissionControlActive(true));
        run_diagnostic(&mut case.world);
        assert_eq!(snapshot(&case.world).status, ColumnTabsStatus::Ready);
        assert!(
            case.scroll_accumulator().is_some(),
            "a paused diagnosis must not discard the scroll accumulator"
        );
        assert_eq!(case.selection_revision(), revision);
        assert_eq!(case.selected(), selected);
        assert!(
            case.windows
                .iter()
                .all(|window| case.world.get::<Floating>(*window).is_none()),
            "a paused diagnosis must not demote an item"
        );
    }
    #[test]
    fn tabs_step_requires_every_item_to_remain_an_eligible_participant() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 4);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 4);
        world
            .entity_mut(windows[1])
            .insert(WindowVisibility::Hidden);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            0,
            "a column with an ineligible item is no longer an actual TabsFill"
        );
    }

    #[test]
    fn tabs_step_pointer_targets_the_pointer_column_not_focused_column() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let focused_windows = command_windows(&mut world, 3);
        let pointer_windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &focused_windows);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip_component.append_column(Column::of_items(
                pointer_windows
                    .iter()
                    .copied()
                    .map(WindowItem::single)
                    .collect(),
            ));
            configure_strip(&mut world, strip);
        }
        configure_tabs_column(&mut world, strip, 0, 3);
        configure_tabs_column(&mut world, strip, 1, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        set_absolute_width(&mut world, strip, 1, DISPLAY_WIDTH / 2);
        world.entity_mut(focused_windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH - 20, 100)));
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(pointer_windows[0])
            .unwrap();
        let items = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(1)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Pointer),
            )
            .unwrap();

        let state = world.resource::<TabsSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[1]));
        assert!(
            state
                .get(
                    strip,
                    world
                        .get::<LayoutStrip>(strip)
                        .unwrap()
                        .column_id(focused_windows[0])
                        .unwrap()
                )
                .is_none()
        );
    }

    #[test]
    fn tabs_step_noops_outside_a_tabs_column_off_pointer_and_while_initializing() {
        {
            let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
            let windows = command_windows(&mut world, 3);
            append_stack_items(&mut world, strip, &windows);
            configure_tabs_column(&mut world, strip, 0, 3);
            pin_column_mode(&mut world, strip, 0, Some(ColumnMode::Stack));
            world.entity_mut(windows[0]).insert(FocusedMarker);
            command_manager(&mut world, None);
            world
                .run_system_once_with(
                    command_tabs_step,
                    step(FocusStep::Next, TabsCommandTarget::Focused),
                )
                .unwrap();
            assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        }

        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(
            world.resource::<TabsSelectionState>().revision(),
            0,
            "ordinary Stack must be a no-op"
        );

        world.insert_resource(Initializing);
        configure_tabs_column(&mut world, strip, 0, 3);
        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
    }

    #[test]
    fn tabs_step_noops_in_mission_control_and_for_focus_on_a_non_active_strip() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world.insert_resource(MissionControlActive(true));
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
        world.remove_resource::<MissionControlActive>();

        let other_display = world.spawn(display()).id();
        let other_strip = world
            .spawn((
                LayoutStrip::new(8),
                VisibleNativeSpaceMarker,
                ChildOf(other_display),
            ))
            .id();
        let other_windows = command_windows(&mut world, 3);
        world.entity_mut(windows[0]).remove::<FocusedMarker>();
        append_stack_items(&mut world, other_strip, &other_windows);
        configure_tabs_column(&mut world, other_strip, 0, 3);
        world.entity_mut(other_windows[0]).insert(FocusedMarker);
        world.remove_resource::<WindowManager>();
        command_manager(&mut world, None);

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
    }

    #[test]
    fn tabs_step_pointer_outside_every_column_is_a_noop() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH - 10, 100)));

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Pointer),
            )
            .unwrap();

        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
    }

    #[test]
    fn tabs_step_pointer_outside_active_display_is_a_noop() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_tabs_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH + 100, 100)));

        world
            .run_system_once_with(
                command_tabs_step,
                step(FocusStep::Next, TabsCommandTarget::Pointer),
            )
            .unwrap();

        assert_eq!(world.resource::<TabsSelectionState>().revision(), 0);
    }

    fn too_large_height() -> NativeWindowSizeRange {
        known(size(100, DISPLAY_HEIGHT), size(500, DISPLAY_HEIGHT + 100))
    }

    fn assert_window_unchanged(
        world: &World,
        window: Entity,
        desired: &DesiredWindowFrame,
        presented: &PresentedWindowFrame,
        position: &Position,
        bounds: &Bounds,
    ) {
        assert_eq!(world.get::<DesiredWindowFrame>(window), Some(desired));
        assert_eq!(world.get::<PresentedWindowFrame>(window), Some(presented));
        assert_eq!(
            world.get::<Position>(window).map(|value| value.0),
            Some(position.0)
        );
        assert_eq!(
            world.get::<Bounds>(window).map(|value| value.0),
            Some(bounds.0)
        );
    }

    #[test]
    fn enabled_demotes_confirmed_too_large_without_geometry_focus_or_repeat_effects() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        world.insert_resource(FocusCoordinator::default());
        let desired = DesiredWindowFrame(IRect::new(10, 20, 410, 320));
        let presented = PresentedWindowFrame(IRect::new(11, 21, 411, 321));
        let position = Position(IVec2::new(12, 22));
        let bounds = Bounds(IVec2::new(400, 300));
        let focus = world.spawn(FocusedMarker).id();
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        world
            .entity_mut(window)
            .insert((desired, presented, position.clone(), bounds.clone()));
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).columns[0].items[0].sticky_state,
            TilingState::Tiled
        );
        let revision = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        world.entity_mut(window).insert(too_large_height());
        world.clear_trackers();
        run_diagnostic(&mut world);

        let revision_after = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();
        assert_eq!(
            world.get::<LayoutStrip>(strip).unwrap().columns().count(),
            0
        );
        assert!(revision_after > revision);
        assert!(world.get::<Floating>(window).is_some());
        let tiling = *world.get::<Tiling>(window).expect("demoted sticky record");
        assert_eq!(tiling.strip(), strip);
        assert_eq!(
            tiling.state(),
            TilingState::FloatingTooLarge(TooLargeAxis::Height)
        );
        assert_eq!(
            tiling.reason(),
            Some(FloatingReason::TooLarge(TooLargeAxis::Height))
        );
        assert_eq!(
            too_large_axis_of(tiling.state()),
            Some(TooLargeAxis::Height)
        );
        assert_eq!(tiling.diagnostic(), Some(TilingDiagnostic::Unfit));
        assert_record_implies_placement(&world, &[window]);
        assert_window_unchanged(&world, window, &desired, &presented, &position, &bounds);
        assert_eq!(
            world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .iter(&world)
                .collect::<Vec<_>>(),
            vec![focus]
        );
        assert!(!world.resource_ref::<FocusCoordinator>().is_changed());

        let revision = revision_after;
        run_diagnostic(&mut world);
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .structure_revision(),
            revision,
            "already-demoted items must not mutate structure again"
        );
        assert_eq!(world.get::<Tiling>(window), Some(&tiling));
        assert_record_implies_placement(&world, &[window]);
        assert_window_unchanged(&world, window, &desired, &presented, &position, &bounds);
        assert_eq!(
            world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .iter(&world)
                .collect::<Vec<_>>(),
            vec![focus]
        );
    }

    #[test]
    fn wide_native_minimum_remains_tiled_and_reports_its_resolved_width() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(
                size(DISPLAY_WIDTH + 100, 100),
                size(DISPLAY_WIDTH + 200, 500),
            ),
            true,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(item.eligibility, TilingEligibility::Eligible);
        assert_eq!(item.sticky_state, TilingState::Tiled);
        assert!(item.too_large_axis.is_none());
        assert!(
            world.get::<LayoutStrip>(strip).unwrap().contains(window),
            "width overflow must not remove strip membership"
        );
        assert!(world.get::<Floating>(window).is_none());
        assert!(world.get::<Tiling>(window).is_none());
        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.lower, i64::from(DISPLAY_WIDTH + 100));
                assert_eq!(width.actual, i64::from(DISPLAY_WIDTH + 100));
                assert_eq!(width.full_width, i64::from(DISPLAY_WIDTH + 100));
                assert!(width.full_width > i64::from(DISPLAY_WIDTH));
            }
            ref other => panic!("expected a wide resolved column, got {other:?}"),
        }
    }

    #[test]
    fn an_invisible_space_publishes_diagnostics_without_demoting_items() {
        let (mut world, _display, strip) = spawn_observation_fixture();
        let window = spawn_window(&mut world, WindowPadding::NONE, too_large_height(), true);
        append_single(&mut world, strip, window);
        let revision = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        run_diagnostic(&mut world);

        assert!(world.get::<LayoutStrip>(strip).unwrap().contains(window));
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .structure_revision(),
            revision
        );
        assert!(world.get::<Floating>(window).is_none());
        assert!(world.get::<Tiling>(window).is_none());
        assert!(
            world.resource::<ColumnTabsDiagnostics>().snapshot.is_some(),
            "an invisible Space is diagnosed, never acted on"
        );
    }

    #[test]
    fn tiled_unknown_stays_tiled_and_does_not_demote() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        run_diagnostic(&mut world);

        world
            .entity_mut(window)
            .insert(NativeWindowSizeRange::Unknown);
        run_diagnostic(&mut world);

        assert!(world.get::<LayoutStrip>(strip).unwrap().contains(window));
        assert!(world.get::<Floating>(window).is_none());
        assert!(world.get::<Tiling>(window).is_none());
        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(item.sticky_state, TilingState::Tiled);
    }

    #[test]
    fn enabled_demotes_constraint_conflict_without_inventing_too_large_axis() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(500, 100), size(400, 500)),
            true,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        assert_eq!(
            world.get::<LayoutStrip>(strip).unwrap().columns().count(),
            0
        );
        assert!(world.get::<Floating>(window).is_some());
        let tiling = world.get::<Tiling>(window).unwrap();
        assert_eq!(tiling.reason(), Some(FloatingReason::ConstraintConflict));
        assert_eq!(too_large_axis_of(tiling.state()), None);
        assert_eq!(tiling.diagnostic(), Some(TilingDiagnostic::Unfit));
        assert_record_implies_placement(&world, &[window]);
    }

    #[test]
    fn one_demoted_sibling_preserves_remaining_item_order_and_height_identity() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let too_large = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        let normal = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        append_stack_items(&mut world, strip, &[too_large, normal]);
        run_diagnostic(&mut world);
        let normal_item = item_id(&world, strip, 0, 1);
        let normal_weight = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()[1]
            .weight();

        world.entity_mut(too_large).insert(too_large_height());
        run_diagnostic(&mut world);

        let strip_after = world.get::<LayoutStrip>(strip).unwrap();
        assert_eq!(strip_after.all_windows(), vec![normal]);
        let remaining = strip_after.column_height_items(0).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id(), normal_item);
        assert!((remaining[0].weight() - normal_weight).abs() < f64::EPSILON);
        assert!(world.get::<Floating>(too_large).is_some());
        assert!(world.get::<Floating>(normal).is_none());
        assert_record_implies_placement(&world, &[too_large, normal]);
    }

    #[test]
    fn one_too_large_native_tab_demotes_every_member_of_the_item() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let first = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        let second = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        append_stack(&mut world, strip, &[first, second]);
        run_diagnostic(&mut world);
        world.entity_mut(first).insert(too_large_height());

        run_diagnostic(&mut world);

        assert_eq!(
            world.get::<LayoutStrip>(strip).unwrap().columns().count(),
            0
        );
        for member in [first, second] {
            assert!(world.get::<Floating>(member).is_some());
            assert!(world.get::<Tiling>(member).is_some());
        }
        assert_record_implies_placement(&world, &[first, second]);
    }

    #[test]
    fn fit_recovery_updates_marker_but_remains_sticky_floating() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        run_diagnostic(&mut world);
        world.entity_mut(window).insert(too_large_height());
        run_diagnostic(&mut world);
        let demoted_revision = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(500, 500)));
        run_diagnostic(&mut world);

        let tiling = *world.get::<Tiling>(window).unwrap();
        assert_eq!(tiling.diagnostic(), Some(TilingDiagnostic::FitRecovered));
        assert_eq!(
            tiling.state(),
            TilingState::FloatingFitRecovered(FloatingReason::TooLarge(TooLargeAxis::Height))
        );
        assert_eq!(
            tiling.reason(),
            Some(FloatingReason::TooLarge(TooLargeAxis::Height))
        );
        assert!(world.get::<Floating>(window).is_some());
        assert_eq!(
            world.get::<LayoutStrip>(strip).unwrap().columns().count(),
            0
        );
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .structure_revision(),
            demoted_revision
        );

        run_diagnostic(&mut world);
        assert_eq!(world.get::<Tiling>(window), Some(&tiling));
        assert!(world.get::<Floating>(window).is_some());
        assert_record_implies_placement(&world, &[window]);
    }

    #[test]
    fn enabled_effects_require_active_visible_strip_and_quiet_state() {
        let modes = ["invisible strip", "mission control", "initializing"];
        for scenario in modes {
            let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
            let window = spawn_window(
                &mut world,
                WindowPadding::NONE,
                known(size(100, 100), size(500, 500)),
                true,
            );
            append_single(&mut world, strip, window);
            run_diagnostic(&mut world);
            world.entity_mut(window).insert(too_large_height());
            match scenario {
                "invisible strip" => {
                    world.entity_mut(strip).remove::<VisibleNativeSpaceMarker>();
                }
                "mission control" => {
                    world.insert_resource(MissionControlActive(true));
                }
                "initializing" => {
                    world.insert_resource(Initializing);
                }
                _ => unreachable!(),
            }

            run_diagnostic(&mut world);

            assert!(
                world.get::<LayoutStrip>(strip).unwrap().contains(window),
                "{scenario} must not demote"
            );
            assert!(world.get::<Floating>(window).is_none(), "{scenario}");
            assert!(world.get::<Tiling>(window).is_none(), "{scenario}");
        }
    }

    #[test]
    fn mismatched_active_strip_parent_does_not_demote() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let other_display = world.spawn(display()).id();
        world.entity_mut(strip).insert(ChildOf(other_display));
        let window = spawn_window(&mut world, WindowPadding::NONE, too_large_height(), true);
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        assert!(world.get::<LayoutStrip>(strip).unwrap().contains(window));
        assert!(world.get::<Floating>(window).is_none());
        assert!(matches!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveWorkspaceParentMismatch { .. }
        ));
    }

    #[test]
    fn diagnostic_builds_ready_viewport_and_per_item_snapshot() {
        let (mut world, display_entity, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::new(7, 9),
            known(size(100, 120), size(500, 600)),
            false,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        let snapshot = snapshot(&world);
        assert_eq!(snapshot.status, ColumnTabsStatus::Ready);
        assert_eq!(snapshot.display, Some(display_entity));
        assert_eq!(snapshot.strip, Some(strip));
        assert_eq!(
            snapshot.viewport,
            Some(ColumnTabsViewport {
                width: i64::from(DISPLAY_WIDTH),
                height: i64::from(VIEWPORT_HEIGHT),
            })
        );
        let column = &snapshot.columns[0];
        assert_eq!(column.index, 0);
        assert!(column.eligibility_ok);
        assert!(column.pending_items.is_empty());
        assert!(column.blocked_items.is_empty());
        assert!(column.floating_items.is_empty());
        let item = &column.items[0];
        assert_eq!(item.members[0].entity, window);
        assert_eq!(item.members[0].padding, Some(WindowPadding::new(7, 9)));
        assert_eq!(item.eligibility, TilingEligibility::Eligible);
        assert_eq!(item.prior_state, TilingState::NewWindow);
        assert_eq!(item.sticky_state, TilingState::Tiled);
        assert!(item.too_large_axis.is_none());
        assert!(!item.evidence_pending);
        match column.width_status {
            TabsColumnWidthStatus::Resolved {
                current_width,
                width,
            } => {
                assert_eq!(current_width, i64::from(DISPLAY_WIDTH / 2));
                assert!(width.lower <= width.full_width);
                assert_eq!(width.full_width, 514);
            }
            ref other => panic!("expected resolved column width, got {other:?}"),
        }
    }

    #[test]
    fn padded_native_height_above_viewport_reports_only_height() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(800, 790), size(900, 900)),
            false,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(
            item.eligibility,
            TilingEligibility::TooLarge(TooLargeAxis::Height)
        );
        assert_eq!(item.too_large_axis, Some(TooLargeAxis::Height));
        assert_eq!(
            item.sticky_state,
            TilingState::FloatingTooLarge(TooLargeAxis::Height)
        );
    }

    #[test]
    fn multi_member_height_overflow_survives_unknown_sibling_and_keeps_each_padding() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let too_large = spawn_window(
            &mut world,
            WindowPadding::new(5, 0),
            known(size(100, 790), size(200, 900)),
            false,
        );
        let unknown = spawn_window(
            &mut world,
            WindowPadding::new(40, 0),
            NativeWindowSizeRange::Unknown,
            false,
        );
        append_stack(&mut world, strip, &[too_large, unknown]);

        run_diagnostic(&mut world);

        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(
            item.eligibility,
            TilingEligibility::TooLarge(TooLargeAxis::Height)
        );
        assert_eq!(item.members.len(), 2);
        assert_eq!(
            item.members[0].padding,
            Some(WindowPadding::new(5, 0)),
            "the first member's own vertical padding contributes to its overflow"
        );
        assert_eq!(item.members[1].padding, Some(WindowPadding::new(40, 0)));
        assert_eq!(item.members[1].horizontal, NativeAxisObservation::Unknown);
    }

    #[test]
    fn finite_min_unbounded_width_remains_eligible_with_its_floor() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::new(5, 0),
            known(size(691, 100), size(i32::MAX, 200)),
            false,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(
            item.members[0].horizontal,
            NativeAxisObservation::KnownMinUnboundedMax { min: 691 }
        );
        assert_eq!(
            item.eligibility,
            TilingEligibility::Eligible,
            "a width floor above the viewport is carried by the strip"
        );
    }

    #[test]
    fn sticky_state_tiles_keeps_too_large_and_does_not_auto_retile_after_recovery() {
        let (mut world, _display, strip) = spawn_observation_fixture();
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            false,
        );
        append_single(&mut world, strip, window);
        let item = item_id(&world, strip, 0, 0);

        run_diagnostic(&mut world);
        let tiled = &snapshot(&world).columns[0].items[0];
        assert_eq!(tiled.prior_state, TilingState::NewWindow);
        assert_eq!(tiled.sticky_state, TilingState::Tiled);

        world
            .entity_mut(window)
            .insert(NativeWindowSizeRange::Unknown);
        run_diagnostic(&mut world);
        let tiled_unknown = &snapshot(&world).columns[0].items[0];
        assert_eq!(tiled_unknown.eligibility, TilingEligibility::PendingUnknown);
        assert_eq!(tiled_unknown.prior_state, TilingState::Tiled);
        assert_eq!(tiled_unknown.sticky_state, TilingState::Tiled);
        assert!(tiled_unknown.evidence_pending);

        world
            .entity_mut(window)
            .insert(known(size(800, 790), size(900, 900)));
        run_diagnostic(&mut world);
        let floating = &snapshot(&world).columns[0].items[0];
        assert_eq!(floating.prior_state, TilingState::Tiled);
        assert_eq!(
            floating.sticky_state,
            TilingState::FloatingTooLarge(TooLargeAxis::Height)
        );

        world
            .entity_mut(window)
            .insert(NativeWindowSizeRange::Unknown);
        run_diagnostic(&mut world);
        let unknown = &snapshot(&world).columns[0].items[0];
        assert_eq!(unknown.eligibility, TilingEligibility::PendingUnknown);
        assert_eq!(unknown.sticky_state, floating.sticky_state);
        assert!(unknown.evidence_pending);

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(500, 500)));
        run_diagnostic(&mut world);
        let recovered = &snapshot(&world).columns[0].items[0];
        assert_eq!(recovered.eligibility, TilingEligibility::Eligible);
        assert_eq!(
            recovered.sticky_state,
            TilingState::FloatingFitRecovered(crate::tiling_core::FloatingReason::TooLarge(
                TooLargeAxis::Height
            ))
        );

        run_diagnostic(&mut world);
        let still_recovered = &snapshot(&world).columns[0].items[0];
        assert_eq!(still_recovered.sticky_state, recovered.sticky_state);
        assert_eq!(still_recovered.too_large_axis, Some(TooLargeAxis::Height));
        assert!(
            world
                .resource::<ColumnTabsDiagnostics>()
                .item_state(strip, item)
                .is_some_and(|state| matches!(state, TilingState::FloatingFitRecovered(_)))
        );
    }

    #[test]
    fn missing_and_mismatched_active_entities_publish_status_without_panicking() {
        let mut world = World::new();
        world.insert_resource(Config::default());
        world.insert_resource(ColumnTabsDiagnostics::default());

        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveDisplayMissing
        );

        let display_entity = world
            .spawn((display(), DockPosition::Hidden, ActiveDisplayMarker))
            .id();
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveWorkspaceMissing
        );

        let other_display = world.spawn(display()).id();
        let strip = world
            .spawn((
                LayoutStrip::new(8),
                ActiveWorkspaceMarker,
                ChildOf(other_display),
            ))
            .id();
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveWorkspaceParentMismatch {
                display: display_entity,
                strip,
                strip_parent: other_display,
            }
        );

        world.spawn((
            LayoutStrip::new(9),
            ActiveWorkspaceMarker,
            ChildOf(display_entity),
        ));
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveWorkspaceNotUnique { count: 2 }
        );

        world.entity_mut(other_display).insert(ActiveDisplayMarker);
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            ColumnTabsStatus::ActiveDisplayNotUnique { count: 2 }
        );
    }

    #[test]
    fn unrepresentable_viewport_has_no_columns_and_recovers_on_next_pass() {
        let (mut world, display_entity, strip) = spawn_fixture(Some(DockPosition::Bottom(-1)));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            false,
        );
        append_single(&mut world, strip, window);
        let before_columns = world
            .get::<LayoutStrip>(strip)
            .expect("strip")
            .columns()
            .cloned()
            .collect::<Vec<_>>();

        run_diagnostic(&mut world);
        let failed = snapshot(&world);
        assert_eq!(
            failed.status,
            ColumnTabsStatus::ViewportUnrepresentable {
                display: display_entity
            }
        );
        assert_eq!(failed.display, Some(display_entity));
        assert_eq!(failed.strip, Some(strip));
        assert!(failed.viewport.is_none());
        assert!(failed.columns.is_empty());
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .columns()
                .cloned()
                .collect::<Vec<_>>(),
            before_columns
        );

        world
            .entity_mut(display_entity)
            .insert(DockPosition::Hidden);
        run_diagnostic(&mut world);
        let recovered = snapshot(&world);
        assert_eq!(recovered.status, ColumnTabsStatus::Ready);
        assert!(recovered.viewport.is_some());
        assert_eq!(recovered.columns.len(), 1);
    }

    #[test]
    fn diagnostic_writes_only_its_resource_and_preserves_all_layout_and_native_state() {
        let (mut world, display_entity, strip) = spawn_fixture(Some(DockPosition::Hidden));
        world.insert_resource(FocusCoordinator::default());

        let desired = DesiredWindowFrame(IRect::new(10, 20, 410, 320));
        let presented = PresentedWindowFrame(IRect::new(11, 21, 411, 321));
        let position = Position(IVec2::new(12, 22));
        let bounds = Bounds(IVec2::new(400, 300));
        let window = spawn_window(
            &mut world,
            WindowPadding::new(2, 3),
            known(size(100, 100), size(500, 500)),
            true,
        );
        world
            .entity_mut(window)
            .insert((desired, presented, position.clone(), bounds.clone()));
        world
            .entity_mut(strip)
            .insert(StripOffset(IVec2::new(5, 6)));
        append_single(&mut world, strip, window);

        let before_columns = world
            .get::<LayoutStrip>(strip)
            .expect("strip")
            .columns()
            .cloned()
            .collect::<Vec<_>>();
        let before_revision = world
            .get::<LayoutStrip>(strip)
            .expect("strip")
            .structure_revision();
        let before_active_display = world
            .get::<Display>(display_entity)
            .expect("display")
            .clone();
        world.clear_trackers();

        run_diagnostic(&mut world);

        let strip_after = world.get::<LayoutStrip>(strip).expect("strip");
        assert_eq!(
            strip_after.columns().cloned().collect::<Vec<_>>(),
            before_columns
        );
        assert_eq!(strip_after.structure_revision(), before_revision);
        assert_eq!(world.get::<DesiredWindowFrame>(window), Some(&desired));
        assert_eq!(world.get::<PresentedWindowFrame>(window), Some(&presented));
        assert_eq!(
            world.get::<Position>(window).map(|value| value.0),
            Some(position.0)
        );
        assert_eq!(
            world.get::<Bounds>(window).map(|value| value.0),
            Some(bounds.0)
        );
        assert_eq!(
            world.get::<StripOffset>(strip),
            Some(&StripOffset(IVec2::new(5, 6)))
        );
        assert!(world.get::<Floating>(window).is_none());
        assert!(!world.resource_ref::<FocusCoordinator>().is_changed());
        assert_eq!(
            world.get::<Display>(display_entity),
            Some(&before_active_display)
        );
        assert!(world.get::<ActiveDisplayMarker>(display_entity).is_some());
        assert!(world.get::<ActiveWorkspaceMarker>(strip).is_some());
        assert_eq!(
            world.get::<ChildOf>(strip).map(ChildOf::parent),
            Some(display_entity)
        );
    }

    #[test]
    fn the_diagnostic_pass_preserves_width_intent_restore_and_effective_width() {
        {
            let (mut world, _display, strip) =
                spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
            let window = spawn_window(
                &mut world,
                WindowPadding::NONE,
                known(size(100, 100), size(600, 500)),
                true,
            );
            append_single(&mut world, strip, window);
            configure_strip_at_width(&mut world, strip, 900);
            set_absolute_width(&mut world, strip, 0, 900);
            let column_id = world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .column_state(0)
                .unwrap()
                .id;
            world
                .get_mut::<LayoutStrip>(strip)
                .unwrap()
                .toggle_full_width(column_id)
                .unwrap();
            let before_width = column_width_intent(&world, strip, 0);
            let before_restore = world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .column_state(0)
                .unwrap()
                .restore_width;
            let before_revision = column_intent_revision(&world, strip, 0);

            run_diagnostic(&mut world);

            assert_eq!(column_width_intent(&world, strip, 0), before_width);
            assert_eq!(
                world
                    .get::<LayoutStrip>(strip)
                    .unwrap()
                    .column_state(0)
                    .unwrap()
                    .restore_width,
                before_restore
            );
            assert_eq!(column_intent_revision(&world, strip, 0), before_revision);
            assert_eq!(effective_column_width(&world, strip, 0), 900);
        }
    }

    #[test]
    fn enabled_reports_constrained_width_without_rewriting_authored_intent_or_restore() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);
        let column_id = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_state(0)
            .unwrap()
            .id;
        world
            .get_mut::<LayoutStrip>(strip)
            .unwrap()
            .set_column_constraints(
                column_id,
                vec![WidthConstraint::Interval {
                    min: 100.0,
                    max: 600.0,
                }],
            )
            .unwrap();
        let intent_revision = column_intent_revision(&world, strip, 0);

        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(column_intent_revision(&world, strip, 0), intent_revision);
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .column_state(0)
                .unwrap()
                .restore_width,
            None
        );
        assert_eq!(effective_column_width(&world, strip, 0), 600);
        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved {
                current_width,
                width,
            } => {
                assert_eq!(current_width, 600);
                assert_eq!(width.actual, 600);
                assert_eq!(width.full_width, 600);
                assert_eq!(width.upper, 600);
            }
            ref other => panic!("expected resolved width, got {other:?}"),
        }

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(900, 500)));
        world
            .get_mut::<LayoutStrip>(strip)
            .unwrap()
            .set_column_constraints(
                column_id,
                vec![WidthConstraint::Interval {
                    min: 100.0,
                    max: 900.0,
                }],
            )
            .unwrap();
        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(column_intent_revision(&world, strip, 0), intent_revision);
        assert_eq!(effective_column_width(&world, strip, 0), 900);
    }

    #[test]
    fn enabled_reports_lower_bound_without_rewriting_authored_intent() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(700, 100), size(900, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 400);
        let column_id = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_state(0)
            .unwrap()
            .id;
        world
            .get_mut::<LayoutStrip>(strip)
            .unwrap()
            .set_column_constraints(
                column_id,
                vec![WidthConstraint::Interval {
                    min: 700.0,
                    max: 900.0,
                }],
            )
            .unwrap();

        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(400.0)
        );
        assert_eq!(effective_column_width(&world, strip, 0), 700);
    }

    #[test]
    fn enabled_does_not_rewrite_authored_stack_width_intent() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let first = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        let second = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_stack_items(&mut world, strip, &[first, second]);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);
        let column_id = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_state(0)
            .unwrap()
            .id;
        world
            .get_mut::<LayoutStrip>(strip)
            .unwrap()
            .set_column_constraints(
                column_id,
                vec![WidthConstraint::Interval {
                    min: 100.0,
                    max: 600.0,
                }],
            )
            .unwrap();
        let revision = column_intent_revision(&world, strip, 0);

        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(column_intent_revision(&world, strip, 0), revision);
        assert_eq!(effective_column_width(&world, strip, 0), 600);
        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 600);
            }
            ref other => panic!("expected resolved width, got {other:?}"),
        }
    }

    #[test]
    fn enabled_uses_max_of_bounded_item_maxima_and_caps_unbounded_at_viewport() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let narrow = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        let wide = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(1_200, 500)),
            true,
        );
        append_stack_items(&mut world, strip, &[narrow, wide]);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);

        run_diagnostic(&mut world);

        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 900);
                assert_eq!(width.upper, 900);
                assert_eq!(width.full_width, 900);
            }
            ref other => panic!("expected resolved width, got {other:?}"),
        }

        world
            .entity_mut(wide)
            .insert(NativeWindowSizeRange::KnownUnbounded);
        run_diagnostic(&mut world);

        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 900);
                assert_eq!(width.upper, 900);
                assert_eq!(width.full_width, 900);
            }
            ref other => panic!("expected unbounded width, got {other:?}"),
        }
    }

    #[test]
    fn enabled_exposes_content_aware_full_width_separately_from_actual() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 400);

        run_diagnostic(&mut world);

        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 400);
                assert_eq!(width.full_width, 600);
                assert_eq!(width.upper, 600);
            }
            ref other => panic!("expected resolved width, got {other:?}"),
        }
        assert_eq!(effective_column_width(&world, strip, 0), 400);

        world
            .entity_mut(window)
            .insert(NativeWindowSizeRange::KnownUnbounded);
        run_diagnostic(&mut world);

        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 400);
                assert_eq!(width.full_width, 900);
                assert_eq!(width.upper, 900);
            }
            ref other => panic!("expected unbounded width, got {other:?}"),
        }
    }

    #[test]
    fn unknown_evidence_preserves_authored_intent_until_usable_evidence_returns() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);
        let intent_revision = column_intent_revision(&world, strip, 0);
        run_diagnostic(&mut world);
        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );

        world
            .entity_mut(window)
            .insert(NativeWindowSizeRange::Unknown);
        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(column_intent_revision(&world, strip, 0), intent_revision);
        assert_eq!(effective_column_width(&world, strip, 0), 900);
        assert!(matches!(
            snapshot(&world).columns[0].width_status,
            TabsColumnWidthStatus::PendingEvidence { .. }
        ));

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(900, 500)));
        run_diagnostic(&mut world);
        match snapshot(&world).columns[0].width_status {
            TabsColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 900);
                assert_eq!(width.full_width, 900);
            }
            ref other => panic!("expected recovered width, got {other:?}"),
        }
    }

    #[test]
    fn conflict_pauses_derived_width_without_rewriting_authored_intent() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let survivor = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        let conflicted = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_stack_items(&mut world, strip, &[survivor, conflicted]);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);
        let intent_revision = column_intent_revision(&world, strip, 0);
        run_diagnostic(&mut world);
        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );

        world
            .entity_mut(conflicted)
            .insert(known(size(700, 100), size(600, 500)));
        run_diagnostic(&mut world);

        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(column_intent_revision(&world, strip, 0), intent_revision);
        assert_eq!(effective_column_width(&world, strip, 0), 900);
        assert!(matches!(
            snapshot(&world).columns[0].width_status,
            TabsColumnWidthStatus::NotDiagnosticTiled { .. }
        ));

        world
            .entity_mut(survivor)
            .insert(known(size(100, 100), size(900, 500)));
        run_diagnostic(&mut world);
        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );

        world
            .entity_mut(survivor)
            .insert(known(size(700, 100), size(900, 500)));
        run_diagnostic(&mut world);
        assert_eq!(
            column_width_intent(&world, strip, 0),
            WidthIntent::Absolute(900.0)
        );
        assert_eq!(effective_column_width(&world, strip, 0), 900);
    }

    #[test]
    fn enabled_presentation_preserves_intent_regardless_of_effect_eligibility() {
        let scenarios = [
            "missing active display",
            "missing active workspace",
            "invisible strip",
            "mission control",
            "initializing",
        ];
        for scenario in scenarios {
            let (mut world, display, strip) =
                spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
            let window = spawn_window(
                &mut world,
                WindowPadding::NONE,
                known(size(100, 100), size(600, 500)),
                true,
            );
            append_single(&mut world, strip, window);
            configure_strip_at_width(&mut world, strip, 900);
            set_absolute_width(&mut world, strip, 0, 900);
            let before_revision = column_intent_revision(&world, strip, 0);

            match scenario {
                "missing active display" => {
                    world.entity_mut(display).remove::<ActiveDisplayMarker>();
                }
                "missing active workspace" => {
                    world.entity_mut(strip).remove::<ActiveWorkspaceMarker>();
                }
                "invisible strip" => {
                    world.entity_mut(strip).remove::<VisibleNativeSpaceMarker>();
                }
                "mission control" => {
                    world.insert_resource(MissionControlActive(true));
                }
                "initializing" => {
                    world.insert_resource(Initializing);
                }
                _ => unreachable!(),
            }

            run_diagnostic(&mut world);

            assert_eq!(
                column_width_intent(&world, strip, 0),
                WidthIntent::Absolute(900.0),
                "{scenario}"
            );
            assert_eq!(column_intent_revision(&world, strip, 0), before_revision);
            assert_eq!(effective_column_width(&world, strip, 0), 900, "{scenario}");
        }
    }

    #[test]
    fn repeated_enabled_width_resolution_is_idempotent_without_revision_or_component_churn() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(Some(DockPosition::Hidden), 900);
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(600, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        configure_strip_at_width(&mut world, strip, 900);
        set_absolute_width(&mut world, strip, 0, 900);
        run_diagnostic(&mut world);

        let intent_revision = column_intent_revision(&world, strip, 0);
        let structure_revision = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();
        world.clear_trackers();
        run_diagnostic(&mut world);

        assert_eq!(column_intent_revision(&world, strip, 0), intent_revision);
        assert_eq!(
            world
                .get::<LayoutStrip>(strip)
                .unwrap()
                .structure_revision(),
            structure_revision
        );
        assert!(
            !world
                .entity(strip)
                .get_ref::<LayoutStrip>()
                .unwrap()
                .is_changed(),
            "an unchanged Enabled pass must not re-mark the width state"
        );
    }

    /// Publishes the mode default the live schedule publishes, so this fixture
    /// resolves a column's mode exactly as a running app does.
    fn publish_chrome(world: &mut World, strip: Entity) {
        let config = world.resource::<Config>().clone();
        let mut strip_component = world.get_mut::<LayoutStrip>(strip).expect("fixture strip");
        strip_component.set_height_context(Some(VIEWPORT_HEIGHT));
        strip_component.set_column_mode_config(crate::ecs::layout::ColumnModeConfig::new(
            config.column_default_mode(),
        ));
    }

    /// The mode the column presents in: the same answer the Tabs permit reads, and
    /// the only answer a Column Tabs bar asks before it publishes.
    fn resolved_mode(world: &World, strip: Entity, index: usize) -> ColumnMode {
        world
            .get::<LayoutStrip>(strip)
            .expect("fixture strip")
            .resolved_mode(index, Some(VIEWPORT_HEIGHT))
    }

    /// Asks the Tabs permit directly, through the system context it runs in.
    fn permit(
        world: &mut World,
        strip: Entity,
        index: usize,
        viewport: TilingViewport,
    ) -> Result<usize, TabsColumnRefusal> {
        world
            .run_system_once(
                move |strips: Query<&LayoutStrip>, windows: TabsCommandWindows| {
                    let strip = strips.get(strip).map_err(|_| TabsColumnRefusal::NoItems)?;
                    tabs_participants(strip, index, viewport, &windows)
                        .map(|(_, participants)| participants.len())
                },
            )
            .expect("the permit system runs")
    }

    /// The permit and the resolved mode are one answer to one question: a column
    /// that presents Tabs permits Tabs steps, and a column that presents Stack
    /// refuses them. The floating bar reads the same mode, so it never publishes
    /// for a Stack column.
    #[test]
    fn the_tabs_permit_agrees_with_the_mode_the_column_presents() {
        let (mut world, _display, strip) = spawn_fixture(Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_strip(&mut world, strip);
        configure_tabs_column(&mut world, strip, 0, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH);
        publish_chrome(&mut world, strip);
        let viewport = TilingViewport {
            width: i64::from(DISPLAY_WIDTH),
            height: i64::from(VIEWPORT_HEIGHT),
        };

        // Auto: three items whose minima overflow the viewport present Tabs, so the
        // permit must agree.
        assert_eq!(
            resolved_mode(&world, strip, 0),
            ColumnMode::Tabs,
            "an overflowing column presents Tabs"
        );
        assert_eq!(
            permit(&mut world, strip, 0, viewport),
            Ok(3),
            "the column that reserved the bar permits Tabs steps on all its items"
        );

        // Pinned Stack: the same overflowing column presents Stack, and the permit
        // refuses for exactly that reason.
        pin_column_mode(&mut world, strip, 0, Some(ColumnMode::Stack));
        assert_eq!(
            resolved_mode(&world, strip, 0),
            ColumnMode::Stack,
            "a column pinned to Stack presents Stack"
        );
        assert_eq!(
            permit(&mut world, strip, 0, viewport),
            Err(TabsColumnRefusal::PresentsAsStack),
            "a column pinned to Stack refuses Tabs steps"
        );

        // Pinned Tabs on content that fits: it presents Tabs and permits steps.
        pin_column_mode(&mut world, strip, 0, Some(ColumnMode::Tabs));
        assert_eq!(
            resolved_mode(&world, strip, 0),
            ColumnMode::Tabs,
            "a column pinned to Tabs presents Tabs even when its content fits"
        );
        assert_eq!(
            permit(&mut world, strip, 0, viewport),
            Ok(3),
            "a column pinned to Tabs permits Tabs steps even when its content fits"
        );
    }
}
