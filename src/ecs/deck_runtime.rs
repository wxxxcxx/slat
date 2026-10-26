//! Runtime diagnostics and the first deck membership policy slice.
//!
//! Observation remains separate from native geometry. `Enabled` may remove a
//! confirmed-ineligible stack item from the active strip and mark all of its
//! members floating. A successful `DeckStep` is the one path that may request
//! native focus for the selected representative; ownership markers filter every
//! ordinary raise plan around that explicit grant.

#![allow(
    dead_code,
    reason = "the runtime snapshot is the seam for the next Bar and inspection slices"
)]

use std::collections::{HashMap, HashSet};

use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::component::Component;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, In, Query, Res, ResMut};
use bevy::math::IRect;
use bevy::prelude::Entity;
use spool_shared_types::commands::{DeckCommandTarget, FocusStep};

use crate::axis_fit::{
    MergedAxisEvidence, NativeAxisConversion, NativeAxisObservation,
    convert_native_axis_observation, merge_axis_evidence,
};
use crate::config::{Config, DeckRuntimeModeOption};
use crate::deck::{ColumnPresentationMode, presentation_mode_for_stack_content};
use crate::deck_input::{
    DeckParticipant, DeckSelectionInput, DeckSelectionOutcome, NormalizedVerticalInput,
    RawVerticalInput, ScrollDirection, SelectionBoundary, StepDirection, VerticalInputConfig,
    VerticalInputNormalizer, plan_deck_selection,
};
use crate::ecs::focus::{FocusRequestKind, FocusWindow};
use crate::ecs::layout::{
    Column, ColumnId, LayoutStrip, StackItemId, StackItemState, WidthProjectionBlocked,
};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::Windows;
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::tiled_visibility::ParkedTile;
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, DockPosition, Floating, Initializing,
    MissionControlActive, NativeFullscreen, NativeWindowSizeRange, RetilePending, StripOffset,
    TilingIneligibleDiagnostic, TilingIneligibleFloat, WindowVisibility,
};
use crate::manager::{Display, Window, WindowManager, WindowPadding, origin_from};
use crate::platform::WindowIncarnation;
use crate::presentation::{ColumnSelection, SelectionReason, StackItemId as SelectionItemId};
use crate::tiling_core::{
    ColumnWidth, ColumnWidthOutcome, FloatingReason, NativeAxisMemberObservation,
    TilingEligibility, TilingState, TilingViewport, TooLargeAxes, classify_native_item_eligibility,
    observe_tiling_state, resolve_column_width,
};

/// Runtime deck behavior.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DeckRuntimeMode {
    #[default]
    Off,
    Diagnostic,
    Enabled,
}

impl From<DeckRuntimeModeOption> for DeckRuntimeMode {
    fn from(mode: DeckRuntimeModeOption) -> Self {
        match mode {
            DeckRuntimeModeOption::Off => Self::Off,
            DeckRuntimeModeOption::Diagnostic => Self::Diagnostic,
            DeckRuntimeModeOption::Enabled => Self::Enabled,
        }
    }
}

/// Mirrors a changed configuration into the runtime mode without marking the
/// resource when the effective mode is unchanged. Layout rendering watches this
/// resource's change tick, so an unchanged mode must stay a no-op.
pub(crate) fn sync_deck_runtime_mode(config: Res<Config>, mut mode: ResMut<DeckRuntimeMode>) {
    if !config.is_changed() {
        return;
    }

    let configured = DeckRuntimeMode::from(config.deck_runtime_mode());
    if *mode != configured {
        *mode = configured;
    }
}

/// A window currently owned by an Enabled, visible `DeckFill` column.
///
/// The marker is the queryable ownership fact used by every raise path. It is
/// deliberately separate from layout membership: ordinary Stack windows remain
/// `LayoutStrip` members but never carry this marker.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeckOwned {
    pub(crate) strip: Entity,
    pub(crate) column: ColumnId,
    pub(crate) item: StackItemId,
    pub(crate) presentation_generation: u64,
}

#[derive(Resource, Debug, Default)]
pub(crate) struct DeckPresentationState {
    generation: u64,
    selection_revision: u64,
    effects_allowed: bool,
}

impl DeckPresentationState {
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

/// The one explicit Deck focus/raise grant currently in flight.
///
/// `generation` is the presentation/permit generation. The remaining identity
/// fields make the grant stale as soon as selection, ownership, or the native
/// window incarnation changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeckRaisePermit {
    pub(crate) target: Entity,
    pub(crate) owned: DeckOwned,
    pub(crate) incarnation: WindowIncarnation,
    pub(crate) selection_revision: u64,
    pub(crate) generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeckRaisePhase {
    Issued,
    Registered,
    Submitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeckRaiseRecord {
    permit: DeckRaisePermit,
    phase: DeckRaisePhase,
    order_repair_attempted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeckFocusRequest {
    pub(crate) target: Entity,
    pub(crate) owned: DeckOwned,
    pub(crate) incarnation: WindowIncarnation,
    pub(crate) selection_revision: u64,
}

#[derive(Resource, Debug, Default)]
pub(crate) struct DeckRaiseState {
    permit: Option<DeckRaiseRecord>,
    pending: Option<DeckFocusRequest>,
    generation: u64,
}

impl DeckRaiseState {
    pub(crate) fn permit(&self) -> Option<DeckRaisePermit> {
        self.permit.map(|record| record.permit)
    }

    pub(crate) fn clear(&mut self) {
        self.permit = None;
        self.pending = None;
    }

    pub(crate) fn queue(&mut self, request: DeckFocusRequest) {
        self.permit = None;
        self.pending = Some(request);
    }

    fn take_pending(&mut self) -> Option<DeckFocusRequest> {
        self.pending.take()
    }

    fn issue(&mut self, request: DeckFocusRequest) -> DeckRaisePermit {
        self.generation = self.generation.wrapping_add(1).max(1);
        let permit = DeckRaisePermit {
            target: request.target,
            owned: request.owned,
            incarnation: request.incarnation,
            selection_revision: request.selection_revision,
            generation: self.generation,
        };
        self.permit = Some(DeckRaiseRecord {
            permit,
            phase: DeckRaisePhase::Issued,
            order_repair_attempted: false,
        });
        self.pending = None;
        permit
    }

    pub(crate) fn register(&mut self, permit: DeckRaisePermit) -> bool {
        let Some(record) = &mut self.permit else {
            return false;
        };
        if record.permit != permit || record.phase != DeckRaisePhase::Issued {
            return false;
        }
        record.phase = DeckRaisePhase::Registered;
        true
    }

    pub(crate) fn can_submit(&self, permit: DeckRaisePermit) -> bool {
        self.permit.is_some_and(|record| {
            record.permit == permit && record.phase == DeckRaisePhase::Registered
        })
    }

    pub(crate) fn consume_for_submission(&mut self, permit: DeckRaisePermit) -> bool {
        let Some(record) = &mut self.permit else {
            return false;
        };
        if record.permit != permit || record.phase != DeckRaisePhase::Registered {
            return false;
        }
        record.phase = DeckRaisePhase::Submitted;
        true
    }

    fn order_repair_attempted(&self, permit: DeckRaisePermit) -> bool {
        self.permit
            .is_some_and(|record| record.permit == permit && record.order_repair_attempted)
    }

    fn mark_order_repair_attempted(&mut self, permit: DeckRaisePermit) -> bool {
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

/// Per-strip remembered Deck selection. The map survives a column leaving Deck
/// mode; Render only consumes an entry while that column is actually `DeckFill`.
#[derive(Resource, Debug, Default)]
pub(crate) struct DeckSelectionState {
    selections: HashMap<(Entity, ColumnId), StackItemId>,
    revision: u64,
}

impl DeckSelectionState {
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

#[derive(Clone, Copy, Debug)]
struct DeckScrollContext {
    normalizer: VerticalInputNormalizer,
    threshold: f64,
    target: DeckCommandTarget,
}

/// Per-column vertical scroll accumulation for the user-bound `DeckScroll`
/// command. Entries only survive while their column remains an active, visible
/// Enabled `DeckFill`.
#[derive(Resource, Debug, Default)]
pub(crate) struct DeckScrollState {
    contexts: HashMap<(Entity, ColumnId), DeckScrollContext>,
}

impl DeckScrollState {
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
        target: DeckCommandTarget,
        threshold: f64,
        delta: f64,
    ) -> NormalizedVerticalInput {
        let key = (strip, column);
        let config = VerticalInputConfig::new(threshold, ScrollDirection::Natural)
            .expect("Deck scroll threshold is validated before normalization");
        let context = self.contexts.entry(key).or_insert(DeckScrollContext {
            normalizer: VerticalInputNormalizer::new(config),
            threshold,
            target,
        });
        if context.threshold.to_bits() != threshold.to_bits() || context.target != target {
            *context = DeckScrollContext {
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
pub(crate) struct DeckRuntimeDiagnostics {
    pub(crate) snapshot: Option<DeckRuntimeSnapshot>,
    item_states: HashMap<(Entity, StackItemId), TilingState>,
}

impl DeckRuntimeDiagnostics {
    pub(crate) fn item_state(&self, strip: Entity, item: StackItemId) -> Option<TilingState> {
        self.item_states.get(&(strip, item)).copied()
    }
}

/// Why the most recent diagnostic pass could not produce column diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeckRuntimeStatus {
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
pub(crate) struct DeckRuntimeViewport {
    pub(crate) width: i64,
    pub(crate) height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeckRuntimeSnapshot {
    pub(crate) mode: DeckRuntimeMode,
    pub(crate) status: DeckRuntimeStatus,
    pub(crate) display: Option<Entity>,
    pub(crate) strip: Option<Entity>,
    pub(crate) viewport: Option<DeckRuntimeViewport>,
    pub(crate) columns: Vec<DeckColumnDiagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeckMemberDiagnostic {
    pub(crate) entity: Entity,
    pub(crate) window_found: bool,
    pub(crate) window_id: Option<crate::platform::WinID>,
    pub(crate) visibility: DeckMemberVisibility,
    pub(crate) focus_switch_eligible: bool,
    pub(crate) effective_deck_participant: bool,
    pub(crate) padding: Option<WindowPadding>,
    pub(crate) native_range: Option<NativeWindowSizeRange>,
    pub(crate) horizontal: NativeAxisObservation,
    pub(crate) vertical: NativeAxisObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeckMemberVisibility {
    Visible,
    Minimized,
    Hidden,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeckItemDiagnostic {
    pub(crate) item: StackItemId,
    pub(crate) members: Vec<DeckMemberDiagnostic>,
    pub(crate) prior_state: TilingState,
    pub(crate) sticky_state: TilingState,
    pub(crate) eligibility: TilingEligibility,
    pub(crate) too_large_axes: Option<TooLargeAxes>,
    pub(crate) evidence_pending: bool,
    pub(crate) horizontal_evidence: Option<MergedAxisEvidence>,
    pub(crate) vertical_evidence: Option<MergedAxisEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeckColumnDiagnostic {
    pub(crate) index: usize,
    pub(crate) items: Vec<DeckItemDiagnostic>,
    pub(crate) eligibility_ok: bool,
    pub(crate) pending_items: Vec<StackItemId>,
    pub(crate) blocked_items: Vec<StackItemId>,
    pub(crate) floating_items: Vec<StackItemId>,
    pub(crate) current_width: Option<i64>,
    pub(crate) width_status: DeckColumnWidthStatus,
}

type DeckWindows<'w, 's> = Query<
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
        Option<&'static TilingIneligibleFloat>,
    ),
>;

type DeckStrips<'w, 's> = Query<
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
type DeckCommandWindows<'w, 's> = Query<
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
        Has<TilingIneligibleFloat>,
    ),
    (
        With<Window>,
        Without<WindowUnavailable>,
        Without<LayoutStrip>,
    ),
>;

struct ResolvedDeckColumn {
    column_index: usize,
    column_id: ColumnId,
    participants: Vec<DeckParticipant>,
    focused_item: Option<StackItemId>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "target resolution joins the same command topology as DeckStep"
)]
fn resolve_deck_column(
    strip: &LayoutStrip,
    strip_offset: Option<&StripOffset>,
    viewport: &IRect,
    viewport_size: TilingViewport,
    focused: Option<Entity>,
    windows: &Windows,
    command_windows: &DeckCommandWindows,
    window_manager: &WindowManager,
    target: DeckCommandTarget,
) -> Option<ResolvedDeckColumn> {
    let column_index = match target {
        DeckCommandTarget::Focused => focused.and_then(|entity| {
            (command_window_is_switchable(entity, command_windows) && strip.contains(entity))
                .then(|| strip.index_of(entity).ok())
                .flatten()
        }),
        DeckCommandTarget::Pointer => {
            let offset = strip_offset?;
            let point = window_manager.cursor_position().map(origin_from)?;
            if !viewport.contains(point) {
                return None;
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
                .column_positions_with_observed(&frame, &observed_frame)
                .find_map(|(column, left, width)| {
                    let min_x = offset.0.x.checked_add(left)?;
                    let max_x = min_x.checked_add(width)?;
                    (point.x >= min_x && point.x < max_x)
                        .then(|| {
                            strip
                                .columns()
                                .position(|candidate| std::ptr::eq(candidate, column))
                        })
                        .flatten()
                })
        }
    }?;
    let focused_item = focused.and_then(|entity| {
        strip
            .column_height_items(column_index)?
            .iter()
            .find(|item| item.members.contains(&entity))
            .map(|item| item.id)
    });
    let (column_id, participants) =
        deck_participants(strip, column_index, viewport_size, command_windows)?;
    Some(ResolvedDeckColumn {
        column_index,
        column_id,
        participants,
        focused_item,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared step path updates selection and the one safe focus/raise permit"
)]
fn apply_deck_step(
    strip_entity: Entity,
    strip: &LayoutStrip,
    column: &ResolvedDeckColumn,
    direction: StepDirection,
    focused: Option<Entity>,
    command_windows: &DeckCommandWindows,
    deck_owned: &Query<&DeckOwned>,
    selection: &mut ResMut<DeckSelectionState>,
    raise: &mut DeckRaiseState,
) -> bool {
    let is_eligible = |item: StackItemId| {
        column
            .participants
            .iter()
            .any(|participant| participant.item.0 == item.0)
    };
    let current = selection
        .get(strip_entity, column.column_id)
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
    match plan_deck_selection(DeckSelectionInput {
        participants: &column.participants,
        current,
        direction,
        request_focus: false,
        boundary: SelectionBoundary::Clamp,
    }) {
        DeckSelectionOutcome::Planned(plan) => {
            let Some(item) = plan.selection.item else {
                return false;
            };
            let item = StackItemId(item.0);
            let changed =
                selection
                    .bypass_change_detection()
                    .set(strip_entity, column.column_id, item);
            if changed {
                selection.set_changed();
                let Some((target, ownership)) = deck_item_representative(
                    strip_entity,
                    strip,
                    column.column_index,
                    item,
                    focused,
                    column.column_id,
                ) else {
                    raise.clear();
                    return true;
                };
                let Ok((_, window, _, _, _, _, _, _)) = command_windows.get(target) else {
                    raise.clear();
                    return true;
                };
                if let Ok(owned) = deck_owned.get(target)
                    && owned.strip == ownership.0
                    && owned.column == ownership.1
                    && owned.item == ownership.2
                {
                    raise.queue(DeckFocusRequest {
                        target,
                        owned: *owned,
                        incarnation: window.incarnation(),
                        selection_revision: selection.revision(),
                    });
                } else {
                    // Ownership is refreshed at the start of the next Update. A
                    // command that raced that projection is safer to drop than
                    // to mint a grant from layout membership alone.
                    raise.clear();
                }
            }
            changed
        }
        DeckSelectionOutcome::NoOp(_) => false,
        DeckSelectionOutcome::InvalidInput(error) => {
            tracing::warn!(%error, ?strip_entity, ?column.column_id, "invalid Deck selection participants");
            false
        }
    }
}

/// Executes one discrete Deck selection step, then queues the single native
/// focus/raise request for the selected item's representative.
#[allow(
    clippy::too_many_arguments,
    reason = "the command reads independent admission, topology, pointer, and selection inputs"
)]
pub(crate) fn command_deck_step(
    In((direction, target)): In<(FocusStep, DeckCommandTarget)>,
    mode: Res<DeckRuntimeMode>,
    config: Option<Res<Config>>,
    displays: Query<(Entity, &Display, Option<&DockPosition>), With<ActiveDisplayMarker>>,
    strips: Query<
        (Entity, &LayoutStrip, Option<&StripOffset>, &ChildOf),
        With<ActiveWorkspaceMarker>,
    >,
    visible_spaces: Query<(), (With<LayoutStrip>, With<VisibleNativeSpaceMarker>)>,
    windows: Windows,
    command_windows: DeckCommandWindows,
    window_manager: Res<WindowManager>,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    deck_owned: Query<&DeckOwned>,
    mut selection: ResMut<DeckSelectionState>,
    mut raise: ResMut<DeckRaiseState>,
) {
    if *mode != DeckRuntimeMode::Enabled
        || mission_control.as_deref().is_some_and(|active| active.0)
        || initializing.is_some()
    {
        return;
    }
    let Some(config) = config.as_deref() else {
        return;
    };
    let Ok((display_entity, display, dock)) = displays.single() else {
        return;
    };
    let Ok((strip_entity, strip, strip_offset, parent)) = strips.single() else {
        return;
    };
    if parent.parent() != display_entity || !visible_spaces.contains(strip_entity) {
        return;
    }
    let Some(viewport) = display.checked_viewport(dock, config) else {
        return;
    };
    let viewport_size = TilingViewport {
        width: i64::from(viewport.width()),
        height: i64::from(viewport.height()),
    };
    let focused = windows.focused().map(|(_, entity)| entity);
    let Some(column) = resolve_deck_column(
        strip,
        strip_offset,
        &viewport,
        viewport_size,
        focused,
        &windows,
        &command_windows,
        &window_manager,
        target,
    ) else {
        return;
    };
    if column.participants.is_empty() {
        return;
    }
    let direction = match direction {
        FocusStep::Next => StepDirection::Next,
        FocusStep::Previous => StepDirection::Previous,
    };
    _ = apply_deck_step(
        strip_entity,
        strip,
        &column,
        direction,
        focused,
        &command_windows,
        &deck_owned,
        &mut selection,
        &mut raise,
    );
}

/// Accumulates one user-bound raw scroll sample and applies at most one item
/// step through the exact same selection and native-grant path as `DeckStep`.
#[allow(
    clippy::too_many_arguments,
    reason = "the command reads independent admission, topology, pointer, selection, and scroll inputs"
)]
pub(crate) fn command_deck_scroll(
    In((delta, target, threshold)): In<(f64, DeckCommandTarget, Option<f64>)>,
    mode: Res<DeckRuntimeMode>,
    config: Option<Res<Config>>,
    displays: Query<(Entity, &Display, Option<&DockPosition>), With<ActiveDisplayMarker>>,
    strips: Query<
        (Entity, &LayoutStrip, Option<&StripOffset>, &ChildOf),
        With<ActiveWorkspaceMarker>,
    >,
    visible_spaces: Query<(), (With<LayoutStrip>, With<VisibleNativeSpaceMarker>)>,
    windows: Windows,
    command_windows: DeckCommandWindows,
    window_manager: Res<WindowManager>,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    deck_owned: Query<&DeckOwned>,
    mut selection: ResMut<DeckSelectionState>,
    mut raise: ResMut<DeckRaiseState>,
    mut scroll: ResMut<DeckScrollState>,
) {
    if !delta.is_finite() {
        return;
    }
    if *mode != DeckRuntimeMode::Enabled
        || mission_control.as_deref().is_some_and(|active| active.0)
        || initializing.is_some()
    {
        scroll.clear();
        return;
    }
    let Some(config) = config.as_deref() else {
        scroll.clear();
        return;
    };
    let threshold = threshold.unwrap_or_else(|| config.deck_scroll_threshold());
    if !threshold.is_finite() || threshold <= 0.0 {
        return;
    }
    let Ok((display_entity, display, dock)) = displays.single() else {
        return;
    };
    let Ok((strip_entity, strip, strip_offset, parent)) = strips.single() else {
        return;
    };
    if parent.parent() != display_entity || !visible_spaces.contains(strip_entity) {
        scroll.clear();
        return;
    }
    let Some(viewport) = display.checked_viewport(dock, config) else {
        return;
    };
    let viewport_size = TilingViewport {
        width: i64::from(viewport.width()),
        height: i64::from(viewport.height()),
    };
    let focused = windows.focused().map(|(_, entity)| entity);
    let Some(column) = resolve_deck_column(
        strip,
        strip_offset,
        &viewport,
        viewport_size,
        focused,
        &windows,
        &command_windows,
        &window_manager,
        target,
    ) else {
        return;
    };
    if column.participants.is_empty() {
        scroll.clear_column(strip_entity, column.column_id);
        return;
    }
    let normalized = scroll.normalize(strip_entity, column.column_id, target, threshold, delta);
    let NormalizedVerticalInput::Step(direction) = normalized else {
        return;
    };
    let changed = apply_deck_step(
        strip_entity,
        strip,
        &column,
        direction,
        focused,
        &command_windows,
        &deck_owned,
        &mut selection,
        &mut raise,
    );
    if !changed {
        scroll.clear_column(strip_entity, column.column_id);
    }
}

/// Refreshes the queryable ownership projection for the one active, visible
/// Enabled `DeckFill` strip. Off, Diagnostic, invisible, and invalid contexts
/// clear every marker.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the projection joins independent display, strip, native-window, runtime, and command state"
)]
pub(crate) fn maintain_deck_owned(
    mode: Res<DeckRuntimeMode>,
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
    command_windows: DeckCommandWindows,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    owned_windows: Query<(Entity, Option<&DeckOwned>), With<Window>>,
    mut presentation: ResMut<DeckPresentationState>,
    mut selection: ResMut<DeckSelectionState>,
    mut scroll: ResMut<DeckScrollState>,
    mut raise: ResMut<DeckRaiseState>,
    mut commands: Commands,
) {
    let mut desired = HashMap::new();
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
            let Some(first_member) = items.first().and_then(|item| item.members.first()) else {
                continue;
            };
            let Some(column) = strip.column_id(*first_member) else {
                continue;
            };
            valid_selections.extend(items.iter().map(|item| (column, item.id)));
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
    let effects_allowed = *mode == DeckRuntimeMode::Enabled
        && !mission_control.as_deref().is_some_and(|active| active.0)
        && initializing.is_none();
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
            let Some(Column::Stack(_)) = strip.columns().nth(index) else {
                continue;
            };
            let Some((column, _)) = deck_participants(strip, index, viewport, &command_windows)
            else {
                continue;
            };
            let Some(items) = strip.column_height_items(index) else {
                continue;
            };
            active_scroll_columns.insert((strip_entity, column));
            for item in items {
                let ownership = (strip_entity, column, item.id);
                for &member in &item.members {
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
        let current = current.map(|owned| (owned.strip, owned.column, owned.item));
        current != desired.get(&entity).copied()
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
        if current.is_some_and(|owned| {
            Some((owned.strip, owned.column, owned.item)) == next
                && owned.presentation_generation == generation
        }) {
            continue;
        }
        let Ok(mut entity_commands) = commands.get_entity(entity) else {
            continue;
        };
        match next {
            Some((strip, column, item)) => {
                entity_commands.insert(DeckOwned {
                    strip,
                    column,
                    item,
                    presentation_generation: generation,
                });
            }
            None => {
                entity_commands.remove::<DeckOwned>();
            }
        }
    }

    let permit_invalid = !effects_allowed
        || raise.permit().is_some_and(|permit| {
            desired.get(&permit.target)
                != Some(&(permit.owned.strip, permit.owned.column, permit.owned.item))
                || permit.owned.presentation_generation != presentation.generation()
                || permit.selection_revision != selection.revision()
        });
    if permit_invalid {
        raise.clear();
    }
}

/// Requests the native focus/raise only after selection has been committed and
/// Render has consumed it. The permit is installed before the observer runs so
/// the Deck-aware raise filter admits exactly this target.
pub(crate) fn request_deck_focus(
    mode: Res<DeckRuntimeMode>,
    selection: Res<DeckSelectionState>,
    presentation: Res<DeckPresentationState>,
    command_windows: DeckCommandWindows,
    owned_windows: Query<&DeckOwned>,
    mut raise: ResMut<DeckRaiseState>,
    mut commands: Commands,
) {
    let Some(mut request) = raise.take_pending() else {
        return;
    };
    let current_owned = owned_windows.get(request.target).ok().copied();
    if let Some(current) = current_owned
        && current.strip == request.owned.strip
        && current.column == request.owned.column
        && current.item == request.owned.item
    {
        // Selection advances before the ownership projection refreshes its
        // generation. Adopt the refreshed marker only after confirming the same
        // ownership identity, so the permit binds to the exact generation it is
        // authorized against.
        request.owned = current;
    }
    let valid = *mode == DeckRuntimeMode::Enabled
        && request.selection_revision == selection.revision()
        && request.owned.presentation_generation == presentation.generation()
        && current_owned == Some(request.owned)
        && command_windows
            .get(request.target)
            .is_ok_and(|(_, window, _, _, _, _, _, _)| window.incarnation() == request.incarnation);
    if !valid {
        raise.clear();
        return;
    }
    let permit = raise.issue(request);
    commands.trigger(FocusWindow {
        entity: request.target,
        raise: true,
        kind: FocusRequestKind::Explicit,
        allow_native_activation: false,
        native_space: None,
        deck_raise: Some(permit),
    });
}

/// Completes a Deck grant only after focus confirmation and a matching native
/// order. A stale order gets one exact-target `WindowServer` repair; the grant is
/// then verified again and never repaired more than once.
#[allow(
    clippy::too_many_lines,
    reason = "permit validation, order evidence, one bounded repair, and terminal cleanup stay in one transaction"
)]
pub(crate) fn maintain_deck_raise_permit(
    focus: Res<crate::ecs::focus::FocusCoordinator>,
    selection: Res<DeckSelectionState>,
    presentation: Res<DeckPresentationState>,
    owned_windows: Query<(Entity, &DeckOwned)>,
    windows: Windows,
    window_manager: Res<WindowManager>,
    mut raise: ResMut<DeckRaiseState>,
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
    let valid = selection.revision() == permit.selection_revision
        && permit.owned.presentation_generation == presentation.generation()
        && owned_windows
            .get(permit.target)
            .is_ok_and(|(_, owned)| *owned == permit.owned)
        && windows
            .get(permit.target)
            .is_some_and(|window| window.incarnation() == permit.incarnation);
    if !valid {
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
        .and_then(|order| deck_order_verified(order, target_id, &overlapping_members));
    if order_verified == Some(true) {
        tracing::debug!(
            target: "spool::focus_diagnostics",
            window_id = target_id,
            overlapping_members = ?overlapping_members,
            "deck_raise_order_verified"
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
            "deck_raise_order_unverified_after_one_repair"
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
        "deck_raise_order_repair"
    );
    if repair.is_err() {
        raise.clear();
    }
}

fn deck_order_verified(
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

fn deck_item_representative(
    strip_entity: Entity,
    strip: &LayoutStrip,
    column_index: usize,
    item_id: StackItemId,
    focused: Option<Entity>,
    column: ColumnId,
) -> Option<(Entity, (Entity, ColumnId, StackItemId))> {
    let item_index = strip
        .column_height_items(column_index)?
        .iter()
        .position(|item| item.id == item_id)?;
    let stack_item = match strip.columns().nth(column_index)? {
        Column::Stack(items) => items.get(item_index)?,
        Column::Single(_) | Column::Tabs(_) => return None,
    };
    let item_focus = focused.filter(|entity| stack_item.contains(*entity));
    let target = stack_item.representative(item_focus)?;
    Some((target, (strip_entity, column, item_id)))
}

const fn selection_item(item: StackItemId) -> SelectionItemId {
    SelectionItemId(item.0)
}

fn command_window_is_switchable(entity: Entity, windows: &DeckCommandWindows) -> bool {
    windows.get(entity).is_ok_and(
        |(_, _, _, visibility, floating, fullscreen, parked, ineligible)| {
            visibility.is_none() && !floating && !fullscreen && !parked && !ineligible
        },
    )
}

fn deck_participants(
    strip: &LayoutStrip,
    index: usize,
    viewport: TilingViewport,
    windows: &DeckCommandWindows,
) -> Option<(ColumnId, Vec<DeckParticipant>)> {
    let height_items = strip.column_height_items(index)?;
    let first_member = height_items.first()?.members.first().copied()?;
    let column_id = strip.column_id(first_member)?;
    let item_eligible = height_items
        .iter()
        .map(|item| (item.id, item_is_deck_participant(item, viewport, windows)))
        .collect::<HashMap<_, _>>();
    if item_eligible.values().any(|eligible| !eligible) {
        return None;
    }
    let eligible = |entity: Entity| {
        height_items
            .iter()
            .find(|item| item.members.contains(&entity))
            .is_some_and(|item| item_eligible.get(&item.id).copied().unwrap_or(false))
    };
    let viewport_height = i32::try_from(viewport.height).ok()?;
    let projection = strip
        .effective_stack_heights_for(index, Some(viewport_height), &eligible)
        .ok()?;
    if presentation_mode_for_stack_content(i64::from(projection.content_height), viewport.height)
        == ColumnPresentationMode::Stack
    {
        return None;
    }
    let participants = height_items
        .iter()
        .map(|item| DeckParticipant::new(selection_item(item.id), true))
        .collect::<Vec<_>>();
    Some((column_id, participants))
}

fn item_is_deck_participant(
    item: &StackItemState,
    viewport: TilingViewport,
    windows: &DeckCommandWindows,
) -> bool {
    if item.members.is_empty() {
        return false;
    }
    let mut horizontal = Vec::with_capacity(item.members.len());
    let mut vertical = Vec::with_capacity(item.members.len());
    for entity in &item.members {
        let Ok((_, window, range, visibility, floating, fullscreen, parked, ineligible)) =
            windows.get(*entity)
        else {
            return false;
        };
        if visibility.is_some() || floating || fullscreen || parked || ineligible {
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
pub(crate) enum DeckColumnWidthStatus {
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

/// Observes the active display and active workspace strip. In `Enabled` mode it
/// also applies confirmed membership demotions without writing native geometry.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one pass keeps selection, diagnosis, and the narrow Enabled effect transaction explicit"
)]
pub(crate) fn diagnose_active_deck_runtime(
    mode: Res<DeckRuntimeMode>,
    config: Option<Res<Config>>,
    displays: Query<(Entity, &Display, Option<&DockPosition>), With<ActiveDisplayMarker>>,
    mut strips: DeckStrips,
    windows: DeckWindows,
    deck_owned: Query<&DeckOwned>,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    mut diagnostics: ResMut<DeckRuntimeDiagnostics>,
    mut commands: Commands,
) {
    if *mode == DeckRuntimeMode::Off {
        return;
    }

    let active_displays = displays.iter().collect::<Vec<_>>();
    if active_displays.is_empty() {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveDisplayMissing,
            None,
            None,
            *mode,
        );
        return;
    }
    if active_displays.len() != 1 {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveDisplayNotUnique {
                count: active_displays.len(),
            },
            None,
            None,
            *mode,
        );
        return;
    }
    let (display_entity, display, dock) = active_displays[0];

    let active_strips = strips
        .iter()
        .map(|(entity, _, child_of, visible)| (entity, child_of.parent(), visible))
        .collect::<Vec<_>>();
    if active_strips.is_empty() {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveWorkspaceMissing,
            Some(display_entity),
            None,
            *mode,
        );
        return;
    }
    if active_strips.len() != 1 {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveWorkspaceNotUnique {
                count: active_strips.len(),
            },
            Some(display_entity),
            None,
            *mode,
        );
        return;
    }
    let (strip_entity, strip_parent, strip_visible) = active_strips[0];
    if strip_parent != display_entity {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveWorkspaceParentMismatch {
                display: display_entity,
                strip: strip_entity,
                strip_parent,
            },
            Some(display_entity),
            Some(strip_entity),
            *mode,
        );
        return;
    }

    let Some(config) = config.as_deref() else {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ConfigMissing,
            Some(display_entity),
            Some(strip_entity),
            *mode,
        );
        return;
    };

    let Some(viewport) = display.checked_viewport(dock, config) else {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ViewportUnrepresentable {
                display: display_entity,
            },
            Some(display_entity),
            Some(strip_entity),
            *mode,
        );
        return;
    };
    let tiling_viewport = TilingViewport {
        width: i64::from(viewport.width()),
        height: i64::from(viewport.height()),
    };
    let runtime_viewport = DeckRuntimeViewport {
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
            &deck_owned,
            &mut diagnostics,
        ));
    }

    diagnostics.snapshot = Some(DeckRuntimeSnapshot {
        mode: *mode,
        status: DeckRuntimeStatus::Ready,
        display: Some(display_entity),
        strip: Some(strip_entity),
        viewport: Some(runtime_viewport),
        columns,
    });

    let effects_allowed = *mode == DeckRuntimeMode::Enabled
        && strip_visible
        && !mission_control.as_deref().is_some_and(|active| active.0)
        && initializing.is_none();
    if !effects_allowed {
        return;
    }

    let Some(snapshot) = diagnostics.snapshot.as_ref() else {
        return;
    };
    demote_ineligible_items(&mut strips, &mut commands, Some(snapshot));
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
    windows: &DeckWindows,
    deck_owned: &Query<&DeckOwned>,
    diagnostics: &mut DeckRuntimeDiagnostics,
) -> DeckColumnDiagnostic {
    let Some(height_items) = strip.column_height_items(index) else {
        return DeckColumnDiagnostic {
            index,
            items: Vec::new(),
            eligibility_ok: false,
            pending_items: Vec::new(),
            blocked_items: Vec::new(),
            floating_items: Vec::new(),
            current_width: strip
                .effective_column_width(index)
                .ok()
                .map(|width| i64::from(width.slot)),
            width_status: DeckColumnWidthStatus::MissingHeightState,
        };
    };

    let mut items = Vec::with_capacity(height_items.len());
    for item in height_items {
        let key = (strip_entity, item.id);
        let prior_state = diagnostics
            .item_states
            .get(&key)
            .copied()
            .unwrap_or(TilingState::NewWindow);

        let mut members = Vec::with_capacity(item.members.len());
        let mut horizontal_members = Vec::with_capacity(item.members.len());
        let mut vertical_members = Vec::with_capacity(item.members.len());
        for &member_entity in &item.members {
            let effective_deck_participant = deck_owned
                .get(member_entity)
                .is_ok_and(|owned| owned.strip == strip_entity && owned.item == item.id);
            let Ok((_, window, range, visibility, floating, fullscreen, parked, ineligible)) =
                windows.get(member_entity)
            else {
                let unknown = NativeAxisObservation::Unknown;
                members.push(DeckMemberDiagnostic {
                    entity: member_entity,
                    window_found: false,
                    window_id: None,
                    visibility: DeckMemberVisibility::Unknown,
                    focus_switch_eligible: false,
                    effective_deck_participant,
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
            members.push(DeckMemberDiagnostic {
                entity: member_entity,
                window_found: true,
                window_id: Some(window.id()),
                visibility: match visibility {
                    None => DeckMemberVisibility::Visible,
                    Some(WindowVisibility::Minimized) => DeckMemberVisibility::Minimized,
                    Some(WindowVisibility::Hidden) => DeckMemberVisibility::Hidden,
                },
                focus_switch_eligible: visibility.is_none()
                    && !floating
                    && !fullscreen
                    && !parked
                    && ineligible.is_none(),
                effective_deck_participant,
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
        let too_large_axes = match eligibility {
            TilingEligibility::TooLarge(axes) => Some(axes),
            TilingEligibility::Eligible
            | TilingEligibility::PendingUnknown
            | TilingEligibility::ConstraintConflict
            | TilingEligibility::Unrepresentable => match sticky_state {
                TilingState::FloatingTooLarge(axes)
                | TilingState::FloatingFitRecovered(FloatingReason::TooLarge(axes)) => Some(axes),
                TilingState::NewWindow
                | TilingState::PendingSize
                | TilingState::Tiled
                | TilingState::FloatingConstraintConflict
                | TilingState::FloatingFitRecovered(FloatingReason::ConstraintConflict) => None,
            },
        };

        items.push(DeckItemDiagnostic {
            item: item.id,
            members,
            prior_state,
            sticky_state,
            eligibility,
            too_large_axes,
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
        .filter(|item| is_floating(item.sticky_state))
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
        DeckColumnWidthStatus::NotDiagnosticTiled {
            item_ids: not_tiled_items,
        }
    } else if !pending_evidence_items.is_empty() {
        DeckColumnWidthStatus::PendingEvidence {
            item_ids: pending_evidence_items,
        }
    } else if !unrepresentable_evidence_items.is_empty() {
        DeckColumnWidthStatus::EvidenceUnrepresentable {
            item_ids: unrepresentable_evidence_items,
        }
    } else {
        match current_width {
            None => DeckColumnWidthStatus::CurrentWidthUnavailable {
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
                    ColumnWidthOutcome::Resolved(width) => DeckColumnWidthStatus::Resolved {
                        current_width,
                        width,
                    },
                    outcome => DeckColumnWidthStatus::ResolutionFailed(outcome),
                }
            }
        }
    };

    DeckColumnDiagnostic {
        index,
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
        NativeWindowSizeRange::Unknown => NativeAxisObservation::Unknown,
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

fn is_floating(state: TilingState) -> bool {
    matches!(
        state,
        TilingState::FloatingTooLarge(_)
            | TilingState::FloatingConstraintConflict
            | TilingState::FloatingFitRecovered(_)
    )
}

fn marker_for_state(
    strip: Entity,
    item: StackItemId,
    state: TilingState,
) -> Option<TilingIneligibleFloat> {
    let (reason, diagnostic) = match state {
        TilingState::FloatingTooLarge(axes) => (
            FloatingReason::TooLarge(axes),
            TilingIneligibleDiagnostic::Unfit,
        ),
        TilingState::FloatingConstraintConflict => (
            FloatingReason::ConstraintConflict,
            TilingIneligibleDiagnostic::Unfit,
        ),
        TilingState::FloatingFitRecovered(reason) => {
            (reason, TilingIneligibleDiagnostic::FitRecovered)
        }
        TilingState::NewWindow | TilingState::PendingSize | TilingState::Tiled => return None,
    };
    Some(TilingIneligibleFloat {
        strip,
        item,
        reason,
        axes: match reason {
            FloatingReason::TooLarge(axes) => Some(axes),
            FloatingReason::ConstraintConflict => None,
        },
        diagnostic,
    })
}

fn state_for_marker(marker: TilingIneligibleFloat) -> TilingState {
    match marker.diagnostic {
        TilingIneligibleDiagnostic::Unfit => match marker.reason {
            FloatingReason::TooLarge(axes) => TilingState::FloatingTooLarge(axes),
            FloatingReason::ConstraintConflict => TilingState::FloatingConstraintConflict,
        },
        TilingIneligibleDiagnostic::FitRecovered => {
            TilingState::FloatingFitRecovered(marker.reason)
        }
    }
}

fn demote_ineligible_items(
    strips: &mut DeckStrips,
    commands: &mut Commands,
    snapshot: Option<&DeckRuntimeSnapshot>,
) {
    let Some(snapshot) = snapshot else {
        return;
    };
    let demotions = snapshot
        .columns
        .iter()
        .flat_map(|column| column.items.iter())
        .filter(|item| is_floating(item.sticky_state))
        .filter_map(|item| {
            let marker = marker_for_state(
                snapshot.strip.expect("ready snapshot has a strip"),
                item.item,
                item.sticky_state,
            )?;
            Some((
                marker,
                item.members
                    .iter()
                    .map(|member| member.entity)
                    .collect::<Vec<_>>(),
            ))
        })
        .collect::<Vec<_>>();

    for (marker, members) in demotions {
        if let Ok((_, mut strip, _, _)) = strips.get_mut(marker.strip) {
            for member in &members {
                strip.remove(*member);
            }
        }
        for member in members {
            let Ok(mut entity_commands) = commands.get_entity(member) else {
                continue;
            };
            entity_commands.remove::<RetilePending>();
            entity_commands.insert(marker);
            entity_commands.insert(Floating);
        }
    }
}

fn update_marked_item_diagnostics(
    strip_entity: Entity,
    viewport: TilingViewport,
    windows: &DeckWindows,
    diagnostics: &mut DeckRuntimeDiagnostics,
    commands: &mut Commands,
) {
    let mut groups: HashMap<(Entity, StackItemId), Vec<(Entity, TilingIneligibleFloat)>> =
        HashMap::new();
    for (entity, _, _, _, _, _, _, marker) in windows.iter() {
        let Some(marker) = marker.filter(|marker| marker.strip == strip_entity) else {
            continue;
        };
        groups
            .entry((marker.strip, marker.item))
            .or_default()
            .push((entity, *marker));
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
        let previous = diagnostics
            .item_states
            .get(&(strip, item))
            .copied()
            .unwrap_or_else(|| state_for_marker(marked[0].1));
        let sticky_state = observe_tiling_state(previous, eligibility);
        diagnostics.item_states.insert((strip, item), sticky_state);
        let Some(marker) = marker_for_state(strip, item, sticky_state) else {
            continue;
        };

        for (entity, current) in marked {
            if current == marker {
                continue;
            }
            if let Ok(mut entity_commands) = commands.get_entity(entity) {
                entity_commands.insert(marker);
            }
        }
    }
}

fn publish_failure(
    diagnostics: &mut DeckRuntimeDiagnostics,
    status: DeckRuntimeStatus,
    display: Option<Entity>,
    strip: Option<Entity>,
    mode: DeckRuntimeMode,
) {
    diagnostics.snapshot = Some(DeckRuntimeSnapshot {
        mode,
        status,
        display,
        strip,
        viewport: None,
        columns: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "lua")]
    use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
    use bevy::ecs::entity::EntityHashMap;
    #[cfg(feature = "lua")]
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::{IRect, IVec2};
    use bevy::prelude::World;
    #[cfg(feature = "lua")]
    use bevy::prelude::{App, Update as AppUpdate};

    use super::*;
    use crate::ecs::focus::FocusCoordinator;
    use crate::ecs::layout::{Column, HeightConstraint, StackItem, WidthConstraint, WidthIntent};
    use crate::ecs::native_space::VisibleNativeSpaceMarker;
    use crate::ecs::render::{HorizontalCap, RenderWindow, VerticalCap, render_desktop_layout};
    use crate::position::PositionMode;

    #[derive(Default, Resource)]
    struct DeckModeChanged(bool);

    fn observe_deck_mode_change(
        mode: Res<DeckRuntimeMode>,
        mut observation: ResMut<DeckModeChanged>,
    ) {
        observation.0 = mode.is_changed();
    }

    #[test]
    fn config_deck_modes_map_exactly_to_runtime_modes() {
        for (configured, expected) in [
            ("off", DeckRuntimeMode::Off),
            ("diagnostic", DeckRuntimeMode::Diagnostic),
            ("enabled", DeckRuntimeMode::Enabled),
        ] {
            let config = Config::try_from(
                format!(r#"{{"options": {{"deck_runtime": "{configured}"}}}}"#).as_str(),
            )
            .expect("Deck mode should parse");
            assert_eq!(DeckRuntimeMode::from(config.deck_runtime_mode()), expected);
        }
    }

    #[cfg(feature = "lua")]
    #[test]
    fn config_sync_initializes_mode_and_does_not_rewrite_an_unchanged_mode() {
        let enabled = Config::try_from(r#"{"options": {"deck_runtime": "enabled"}}"#)
            .expect("enabled config should parse");
        let mut app = App::new();
        app.insert_resource(enabled.clone())
            .init_resource::<DeckRuntimeMode>()
            .init_resource::<DeckModeChanged>()
            .add_systems(
                AppUpdate,
                (sync_deck_runtime_mode, observe_deck_mode_change).chain(),
            );

        app.update();
        assert_eq!(
            *app.world().resource::<DeckRuntimeMode>(),
            DeckRuntimeMode::Enabled
        );
        assert!(app.world().resource::<DeckModeChanged>().0);

        let mut config = app.world_mut().resource_mut::<Config>();
        config.replace_inner_from(
            &Config::try_from(r#"{"options": {"deck_runtime": "diagnostic"}}"#)
                .expect("diagnostic config should parse"),
        );
        config.set_changed();
        app.update();
        assert_eq!(
            *app.world().resource::<DeckRuntimeMode>(),
            DeckRuntimeMode::Diagnostic
        );
        assert!(app.world().resource::<DeckModeChanged>().0);

        let mut config = app.world_mut().resource_mut::<Config>();
        config.replace_inner_from(
            &Config::try_from(r#"{"options": {"deck_runtime": "diagnostic"}}"#)
                .expect("diagnostic config should parse"),
        );
        config.set_changed();
        app.update();
        assert!(
            !app.world().resource::<DeckModeChanged>().0,
            "an unchanged effective mode must not trigger layout change detection"
        );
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

    fn spawn_fixture(mode: DeckRuntimeMode, dock: Option<DockPosition>) -> (World, Entity, Entity) {
        spawn_fixture_with_width(mode, dock, DISPLAY_WIDTH)
    }

    fn spawn_fixture_with_width(
        mode: DeckRuntimeMode,
        dock: Option<DockPosition>,
        display_width: i32,
    ) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(DeckRuntimeDiagnostics::default());
        world.insert_resource(DeckSelectionState::default());
        world.insert_resource(DeckScrollState::default());
        world.insert_resource(DeckPresentationState::default());
        world.insert_resource(DeckRaiseState::default());
        world.insert_resource(mode);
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
            .append_column(Column::Stack(vec![StackItem::Tabs(windows.to_vec())]));
        configure_strip(world, strip);
    }

    fn append_stack_items(world: &mut World, strip: Entity, windows: &[Entity]) {
        world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist")
            .append_column(Column::Stack(
                windows.iter().copied().map(StackItem::Single).collect(),
            ));
        configure_strip(world, strip);
    }

    fn run_diagnostic(world: &mut World) {
        world
            .run_system_once(diagnose_active_deck_runtime)
            .expect("diagnostic system must run");
    }

    fn snapshot(world: &World) -> DeckRuntimeSnapshot {
        world
            .resource::<DeckRuntimeDiagnostics>()
            .snapshot
            .clone()
            .expect("diagnostic snapshot")
    }

    fn item_id(world: &World, strip: Entity, column: usize, item: usize) -> StackItemId {
        world
            .get::<LayoutStrip>(strip)
            .and_then(|strip| strip.column_height_items(column))
            .and_then(|items| items.get(item))
            .expect("stack item")
            .id
    }

    fn configure_deck_column(world: &mut World, strip: Entity, column: usize, item_count: usize) {
        let mut strip = world.get_mut::<LayoutStrip>(strip).unwrap();
        strip.initialize_height_policy(column, false).unwrap();
        let ids = strip
            .column_height_items(column)
            .unwrap()
            .iter()
            .take(item_count)
            .map(|item| item.id)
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
        reason = "one regression keeps the authored minima, stack projection, scroll offset, and Deck target together"
    )]
    fn default_runtime_deck_fills_three_fitting_items_before_stack_scroll() {
        const VIEWPORT_HEIGHT: i32 = 1_041;
        const COLUMN_WIDTH: i32 = 900;
        const SCROLL_OFFSET: i32 = 303;

        let config = Config::default();
        assert_eq!(
            config.deck_runtime_mode(),
            DeckRuntimeModeOption::Enabled,
            "the built-in configuration must select the complete Deck runtime"
        );
        let mode = DeckRuntimeMode::from(config.deck_runtime_mode());
        assert_eq!(mode, DeckRuntimeMode::Enabled);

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
            .map(|item| item.id)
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
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            Some(windows[0]),
            &DeckSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1_200, VIEWPORT_HEIGHT),
            false,
            mode == DeckRuntimeMode::Enabled,
            &windows_snapshot,
            &config,
            0,
        );

        assert_eq!(layout.deck_columns().len(), 1);
        let selection = layout.deck_columns()[0];
        assert_eq!(
            selection.active_item,
            strip.column_height_items(0).unwrap()[0].id
        );
        let active_frame = layout
            .get(windows[0])
            .expect("the active Deck item must have a desired frame");
        assert_eq!(
            active_frame,
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT),
            "the active item must request and receive the full Deck viewport"
        );
        assert!(
            layout.entries().all(|(_, frame)| frame.min.y >= 0),
            "default Deck mode must not publish the old negative-y Stack scroll target"
        );
        for window in windows {
            assert_eq!(
                layout.get(window),
                Some(IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT))
            );
        }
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

    fn step(direction: FocusStep, target: DeckCommandTarget) -> (FocusStep, DeckCommandTarget) {
        (direction, target)
    }

    fn scroll(
        delta: f64,
        target: DeckCommandTarget,
        threshold: Option<f64>,
    ) -> (f64, DeckCommandTarget, Option<f64>) {
        (delta, target, threshold)
    }

    fn known(min: Size, max: Size) -> NativeWindowSizeRange {
        NativeWindowSizeRange::Known(WindowSizeRange { min, max })
    }

    fn size(width: i32, height: i32) -> Size {
        Size::new(width, height)
    }

    #[test]
    fn deck_step_uses_focused_item_then_clamps_and_is_idempotent() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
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
            .map(|item| item.id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<DeckSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[1]));
        assert_eq!(state.revision(), 1);

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<DeckSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[2]));
        assert_eq!(state.revision(), 2);

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<DeckSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[2]));
        assert_eq!(state.revision(), 2, "a clamped edge must not edit or bump");

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Previous, DeckCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<DeckSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[1]));
        assert_eq!(state.revision(), 3);

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Previous, DeckCommandTarget::Focused),
            )
            .unwrap();
        let state = world.resource::<DeckSelectionState>();
        assert_eq!(state.get(strip, column), Some(items[0]));
        assert_eq!(state.revision(), 4);

        assert!(
            world
                .resource_mut::<DeckSelectionState>()
                .set(strip, column, items[2])
        );
        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Previous, DeckCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(
            world.resource::<DeckSelectionState>().get(strip, column),
            Some(items[1]),
            "remembered storage outranks the still-focused first item"
        );
    }

    #[test]
    fn deck_scroll_accumulates_retains_remainder_and_emits_one_step_per_command() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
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
            .map(|item| item.id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        assert!(
            (world
                .resource::<DeckScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.6)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<DeckSelectionState>().get(strip, column),
            Some(items[1])
        );
        assert!(
            (world
                .resource::<DeckScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.2)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(100.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<DeckSelectionState>().get(strip, column),
            Some(items[2]),
            "one huge delta must not jump more than one item"
        );
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 2);
        assert_eq!(
            world
                .resource::<DeckScrollState>()
                .accumulator(strip, column),
            Some(0.0)
        );
    }

    #[test]
    fn deck_scroll_reverses_and_threshold_changes_clear_prior_remainder() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(-0.3, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert!(
            (world
                .resource::<DeckScrollState>()
                .accumulator(strip, column)
                .unwrap()
                + 0.3)
                .abs()
                < 1.0e-12
        );

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.4, DeckCommandTarget::Focused, Some(2.0)),
            )
            .unwrap();
        assert!(
            (world
                .resource::<DeckScrollState>()
                .accumulator(strip, column)
                .unwrap()
                - 0.4)
                .abs()
                < 1.0e-12,
            "a threshold change must discard the old accumulator"
        );

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.5, DeckCommandTarget::Focused, Some(0.5)),
            )
            .unwrap();
        assert_eq!(
            world.resource::<DeckSelectionState>().revision(),
            1,
            "the per-command override must be used"
        );
    }

    #[test]
    fn deck_scroll_keeps_distinct_accumulators_for_distinct_columns() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let focused_windows = command_windows(&mut world, 3);
        let pointer_windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &focused_windows);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip_component.append_column(Column::Stack(
                pointer_windows
                    .iter()
                    .copied()
                    .map(StackItem::Single)
                    .collect(),
            ));
            configure_strip(&mut world, strip);
        }
        configure_deck_column(&mut world, strip, 0, 3);
        configure_deck_column(&mut world, strip, 1, 3);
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
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.7, DeckCommandTarget::Pointer, Some(1.0)),
            )
            .unwrap();

        let scroll = world.resource::<DeckScrollState>();
        assert!((scroll.accumulator(strip, focused_column).unwrap() - 0.6).abs() < 1.0e-12);
        assert!((scroll.accumulator(strip, pointer_column).unwrap() - 0.7).abs() < 1.0e-12);
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
    }

    #[test]
    fn deck_scroll_noops_and_clears_target_state_outside_an_eligible_deck_column() {
        for mode in [DeckRuntimeMode::Off, DeckRuntimeMode::Diagnostic] {
            let (mut world, _display, strip) = spawn_fixture(mode, Some(DockPosition::Hidden));
            let windows = command_windows(&mut world, 3);
            append_stack_items(&mut world, strip, &windows);
            configure_deck_column(&mut world, strip, 0, 3);
            world.entity_mut(windows[0]).insert(FocusedMarker);
            command_manager(&mut world, None);
            world
                .run_system_once_with(
                    command_deck_scroll,
                    scroll(1.0, DeckCommandTarget::Focused, Some(1.0)),
                )
                .unwrap();
            assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        }

        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        *world.resource_mut::<DeckRuntimeMode>() = DeckRuntimeMode::Off;
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(1.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(
            world
                .resource::<DeckScrollState>()
                .accumulator(strip, column),
            None
        );

        *world.resource_mut::<DeckRuntimeMode>() = DeckRuntimeMode::Enabled;
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(0.6, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        world.entity_mut(windows[0]).insert(Floating);
        world
            .run_system_once(maintain_deck_owned)
            .expect("maintain Deck ownership");
        assert_eq!(
            world
                .resource::<DeckScrollState>()
                .accumulator(strip, column),
            None
        );

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(1.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        assert_eq!(world.resource::<DeckRaiseState>().permit(), None);
    }

    #[test]
    fn deck_scroll_at_a_boundary_does_not_raise_or_retain_the_consumed_delta() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        let column = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_id(windows[0])
            .unwrap();

        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(-0.75, DeckCommandTarget::Focused, Some(0.5)),
            )
            .unwrap();

        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        assert_eq!(world.resource::<DeckRaiseState>().permit(), None);
        assert_eq!(
            world
                .resource::<DeckScrollState>()
                .accumulator(strip, column),
            None
        );
    }

    #[test]
    fn deck_scroll_noops_in_ordinary_stack_hidden_and_quiet_runtime_states() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(2.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        assert_eq!(world.resource::<DeckRaiseState>().permit(), None);

        configure_deck_column(&mut world, strip, 0, 3);
        world
            .entity_mut(windows[0])
            .insert(WindowVisibility::Hidden);
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(2.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);

        world.entity_mut(windows[0]).remove::<WindowVisibility>();
        world.insert_resource(MissionControlActive(true));
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(2.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);

        world.remove_resource::<MissionControlActive>();
        world.insert_resource(Initializing);
        world
            .run_system_once_with(
                command_deck_scroll,
                scroll(2.0, DeckCommandTarget::Focused, Some(1.0)),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        assert_eq!(world.resource::<DeckRaiseState>().permit(), None);
    }

    #[test]
    fn deck_step_ignores_a_stale_remembered_item_and_falls_back_to_focus() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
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
            .map(|item| item.id)
            .collect::<Vec<_>>();
        world
            .resource_mut::<DeckSelectionState>()
            .set(strip, column, StackItemId(u64::MAX));

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(
            world.resource::<DeckSelectionState>().get(strip, column),
            Some(items[2]),
            "a stale remembered item must not hide the focused fallback"
        );
    }

    #[test]
    fn deck_step_requires_every_item_to_remain_an_eligible_participant() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 4);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 4);
        world
            .entity_mut(windows[1])
            .insert(WindowVisibility::Hidden);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(
            world.resource::<DeckSelectionState>().revision(),
            0,
            "a column with an ineligible item is no longer an actual DeckFill"
        );
    }

    #[test]
    fn deck_step_pointer_targets_the_pointer_column_not_focused_column() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let focused_windows = command_windows(&mut world, 3);
        let pointer_windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &focused_windows);
        {
            let mut strip_component = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip_component.append_column(Column::Stack(
                pointer_windows
                    .iter()
                    .copied()
                    .map(StackItem::Single)
                    .collect(),
            ));
            configure_strip(&mut world, strip);
        }
        configure_deck_column(&mut world, strip, 0, 3);
        configure_deck_column(&mut world, strip, 1, 3);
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
            .map(|item| item.id)
            .collect::<Vec<_>>();

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Pointer),
            )
            .unwrap();

        let state = world.resource::<DeckSelectionState>();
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
    fn deck_step_noops_off_non_deck_pointer_outside_and_initializing() {
        for mode in [DeckRuntimeMode::Off, DeckRuntimeMode::Diagnostic] {
            let (mut world, _display, strip) = spawn_fixture(mode, Some(DockPosition::Hidden));
            let windows = command_windows(&mut world, 3);
            append_stack_items(&mut world, strip, &windows);
            configure_deck_column(&mut world, strip, 0, 3);
            world.entity_mut(windows[0]).insert(FocusedMarker);
            command_manager(&mut world, None);
            world
                .run_system_once_with(
                    command_deck_step,
                    step(FocusStep::Next, DeckCommandTarget::Focused),
                )
                .unwrap();
            assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
        }

        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(
            world.resource::<DeckSelectionState>().revision(),
            0,
            "ordinary Stack must be a no-op"
        );

        world.insert_resource(Initializing);
        configure_deck_column(&mut world, strip, 0, 3);
        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
    }

    #[test]
    fn deck_step_noops_in_mission_control_and_for_focus_on_a_non_active_strip() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world.insert_resource(MissionControlActive(true));
        command_manager(&mut world, None);
        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();
        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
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
        configure_deck_column(&mut world, other_strip, 0, 3);
        world.entity_mut(other_windows[0]).insert(FocusedMarker);
        world.remove_resource::<WindowManager>();
        command_manager(&mut world, None);

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Focused),
            )
            .unwrap();

        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
    }

    #[test]
    fn deck_step_pointer_outside_every_column_is_a_noop() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        set_absolute_width(&mut world, strip, 0, DISPLAY_WIDTH / 2);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH - 10, 100)));

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Pointer),
            )
            .unwrap();

        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
    }

    #[test]
    fn deck_step_pointer_outside_active_display_is_a_noop() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let windows = command_windows(&mut world, 3);
        append_stack_items(&mut world, strip, &windows);
        configure_deck_column(&mut world, strip, 0, 3);
        world.entity_mut(windows[0]).insert(FocusedMarker);
        world
            .entity_mut(strip)
            .insert(StripOffset(Origin::new(0, MENUBAR_HEIGHT)));
        command_manager(&mut world, Some(IVec2::new(DISPLAY_WIDTH + 100, 100)));

        world
            .run_system_once_with(
                command_deck_step,
                step(FocusStep::Next, DeckCommandTarget::Pointer),
            )
            .unwrap();

        assert_eq!(world.resource::<DeckSelectionState>().revision(), 0);
    }

    #[test]
    fn off_has_no_snapshot_and_does_not_read_or_change_window_state() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Off, Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::new(3, 4),
            known(size(100, 100), size(500, 500)),
            true,
        );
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

        run_diagnostic(&mut world);

        let diagnostics = world.resource::<DeckRuntimeDiagnostics>();
        assert!(diagnostics.snapshot.is_none());
        assert_eq!(diagnostics.item_states.len(), 0);
        let strip = world.get::<LayoutStrip>(strip).expect("strip");
        assert_eq!(strip.columns().cloned().collect::<Vec<_>>(), before_columns);
        assert_eq!(strip.structure_revision(), before_revision);
        assert!(world.get::<Floating>(window).is_none());
    }

    fn too_large_horizontal() -> NativeWindowSizeRange {
        known(size(800, 100), size(900, 500))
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
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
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

        world.entity_mut(window).insert(too_large_horizontal());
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
        let marker = *world
            .get::<TilingIneligibleFloat>(window)
            .expect("demotion marker");
        assert_eq!(marker.strip, strip);
        assert_eq!(
            marker.reason,
            FloatingReason::TooLarge(TooLargeAxes {
                horizontal: true,
                vertical: false,
            })
        );
        assert_eq!(
            marker.axes,
            Some(TooLargeAxes {
                horizontal: true,
                vertical: false
            })
        );
        assert_eq!(marker.diagnostic, TilingIneligibleDiagnostic::Unfit);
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
        assert_eq!(world.get::<TilingIneligibleFloat>(window), Some(&marker));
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
    fn off_and_diagnostic_never_demote_confirmed_too_large_items() {
        for mode in [DeckRuntimeMode::Off, DeckRuntimeMode::Diagnostic] {
            let (mut world, _display, strip) = spawn_fixture(mode, Some(DockPosition::Hidden));
            let window = spawn_window(
                &mut world,
                WindowPadding::NONE,
                too_large_horizontal(),
                true,
            );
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
            assert!(world.get::<TilingIneligibleFloat>(window).is_none());
            assert_eq!(
                world
                    .resource::<DeckRuntimeDiagnostics>()
                    .snapshot
                    .is_some(),
                mode == DeckRuntimeMode::Diagnostic
            );
        }
    }

    #[test]
    fn tiled_unknown_stays_tiled_and_does_not_demote() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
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
        assert!(world.get::<TilingIneligibleFloat>(window).is_none());
        let item = &snapshot(&world).columns[0].items[0];
        assert_eq!(item.sticky_state, TilingState::Tiled);
    }

    #[test]
    fn enabled_demotes_constraint_conflict_without_inventing_too_large_axes() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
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
        let marker = world.get::<TilingIneligibleFloat>(window).unwrap();
        assert_eq!(marker.reason, FloatingReason::ConstraintConflict);
        assert_eq!(marker.axes, None);
        assert_eq!(marker.diagnostic, TilingIneligibleDiagnostic::Unfit);
    }

    #[test]
    fn one_demoted_sibling_preserves_remaining_item_order_and_height_identity() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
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
            .weight;

        world.entity_mut(too_large).insert(too_large_horizontal());
        run_diagnostic(&mut world);

        let strip_after = world.get::<LayoutStrip>(strip).unwrap();
        assert_eq!(strip_after.all_windows(), vec![normal]);
        let remaining = strip_after.column_height_items(0).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, normal_item);
        assert!((remaining[0].weight - normal_weight).abs() < f64::EPSILON);
        assert!(world.get::<Floating>(too_large).is_some());
        assert!(world.get::<Floating>(normal).is_none());
    }

    #[test]
    fn one_too_large_native_tab_demotes_every_member_of_the_item() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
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
        world.entity_mut(first).insert(too_large_horizontal());

        run_diagnostic(&mut world);

        assert_eq!(
            world.get::<LayoutStrip>(strip).unwrap().columns().count(),
            0
        );
        for member in [first, second] {
            assert!(world.get::<Floating>(member).is_some());
            assert!(world.get::<TilingIneligibleFloat>(member).is_some());
        }
    }

    #[test]
    fn fit_recovery_updates_marker_but_remains_sticky_floating() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            known(size(100, 100), size(500, 500)),
            true,
        );
        append_single(&mut world, strip, window);
        run_diagnostic(&mut world);
        world.entity_mut(window).insert(too_large_horizontal());
        run_diagnostic(&mut world);
        let demoted_revision = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .structure_revision();

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(500, 500)));
        run_diagnostic(&mut world);

        let marker = *world.get::<TilingIneligibleFloat>(window).unwrap();
        assert_eq!(marker.diagnostic, TilingIneligibleDiagnostic::FitRecovered);
        assert_eq!(
            marker.reason,
            FloatingReason::TooLarge(TooLargeAxes {
                horizontal: true,
                vertical: false,
            })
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
        assert_eq!(world.get::<TilingIneligibleFloat>(window), Some(&marker));
        assert!(world.get::<Floating>(window).is_some());
    }

    #[test]
    fn enabled_effects_require_active_visible_strip_and_quiet_runtime() {
        let modes = ["invisible strip", "mission control", "initializing"];
        for scenario in modes {
            let (mut world, _display, strip) =
                spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
            let window = spawn_window(
                &mut world,
                WindowPadding::NONE,
                known(size(100, 100), size(500, 500)),
                true,
            );
            append_single(&mut world, strip, window);
            run_diagnostic(&mut world);
            world.entity_mut(window).insert(too_large_horizontal());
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
            assert!(
                world.get::<TilingIneligibleFloat>(window).is_none(),
                "{scenario}"
            );
        }
    }

    #[test]
    fn mismatched_active_strip_parent_does_not_demote() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden));
        let other_display = world.spawn(display()).id();
        world.entity_mut(strip).insert(ChildOf(other_display));
        let window = spawn_window(
            &mut world,
            WindowPadding::NONE,
            too_large_horizontal(),
            true,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        assert!(world.get::<LayoutStrip>(strip).unwrap().contains(window));
        assert!(world.get::<Floating>(window).is_none());
        assert!(matches!(
            snapshot(&world).status,
            DeckRuntimeStatus::ActiveWorkspaceParentMismatch { .. }
        ));
    }

    #[test]
    fn diagnostic_builds_ready_viewport_and_per_item_snapshot() {
        let (mut world, display_entity, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
        let window = spawn_window(
            &mut world,
            WindowPadding::new(7, 9),
            known(size(100, 120), size(500, 600)),
            false,
        );
        append_single(&mut world, strip, window);

        run_diagnostic(&mut world);

        let snapshot = snapshot(&world);
        assert_eq!(snapshot.mode, DeckRuntimeMode::Diagnostic);
        assert_eq!(snapshot.status, DeckRuntimeStatus::Ready);
        assert_eq!(snapshot.display, Some(display_entity));
        assert_eq!(snapshot.strip, Some(strip));
        assert_eq!(
            snapshot.viewport,
            Some(DeckRuntimeViewport {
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
        assert!(item.too_large_axes.is_none());
        assert!(!item.evidence_pending);
        match column.width_status {
            DeckColumnWidthStatus::Resolved {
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
    fn padded_native_minima_above_viewport_are_too_large_on_both_axes() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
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
            TilingEligibility::TooLarge(TooLargeAxes {
                horizontal: true,
                vertical: true,
            })
        );
        assert_eq!(
            item.too_large_axes,
            Some(TooLargeAxes {
                horizontal: true,
                vertical: true,
            })
        );
        assert_eq!(
            item.sticky_state,
            TilingState::FloatingTooLarge(TooLargeAxes {
                horizontal: true,
                vertical: true,
            })
        );
    }

    #[test]
    fn multi_member_overflow_survives_unknown_sibling_and_keeps_each_padding() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
        let too_large = spawn_window(
            &mut world,
            WindowPadding::new(5, 0),
            known(size(691, 100), size(900, 200)),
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
            TilingEligibility::TooLarge(TooLargeAxes {
                horizontal: true,
                vertical: false,
            })
        );
        assert_eq!(item.members.len(), 2);
        assert_eq!(
            item.members[0].padding,
            Some(WindowPadding::new(5, 0)),
            "the first member's own padding contributes to its 701-point minimum"
        );
        assert_eq!(item.members[1].padding, Some(WindowPadding::new(40, 0)));
        assert_eq!(item.members[1].horizontal, NativeAxisObservation::Unknown);
    }

    #[test]
    fn finite_min_unbounded_max_keeps_its_floor_for_eligibility() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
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
            TilingEligibility::TooLarge(TooLargeAxes {
                horizontal: true,
                vertical: false,
            }),
            "the unbounded upper sentinel must not erase the 701-point lower bound"
        );
    }

    #[test]
    fn sticky_state_tiles_keeps_too_large_and_does_not_auto_retile_after_recovery() {
        let (mut world, _display, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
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
            .insert(known(size(800, 100), size(900, 500)));
        run_diagnostic(&mut world);
        let floating = &snapshot(&world).columns[0].items[0];
        assert_eq!(floating.prior_state, TilingState::Tiled);
        assert_eq!(
            floating.sticky_state,
            TilingState::FloatingTooLarge(TooLargeAxes {
                horizontal: true,
                vertical: false,
            })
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
                TooLargeAxes {
                    horizontal: true,
                    vertical: false,
                }
            ))
        );

        run_diagnostic(&mut world);
        let still_recovered = &snapshot(&world).columns[0].items[0];
        assert_eq!(still_recovered.sticky_state, recovered.sticky_state);
        assert_eq!(
            still_recovered.too_large_axes,
            Some(TooLargeAxes {
                horizontal: true,
                vertical: false,
            })
        );
        assert!(
            world
                .resource::<DeckRuntimeDiagnostics>()
                .item_state(strip, item)
                .is_some_and(|state| matches!(state, TilingState::FloatingFitRecovered(_)))
        );
    }

    #[test]
    fn missing_and_mismatched_active_entities_publish_status_without_panicking() {
        let mut world = World::new();
        world.insert_resource(Config::default());
        world.insert_resource(DeckRuntimeMode::Diagnostic);
        world.insert_resource(DeckRuntimeDiagnostics::default());

        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            DeckRuntimeStatus::ActiveDisplayMissing
        );

        let display_entity = world
            .spawn((display(), DockPosition::Hidden, ActiveDisplayMarker))
            .id();
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            DeckRuntimeStatus::ActiveWorkspaceMissing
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
            DeckRuntimeStatus::ActiveWorkspaceParentMismatch {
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
            DeckRuntimeStatus::ActiveWorkspaceNotUnique { count: 2 }
        );

        world.entity_mut(other_display).insert(ActiveDisplayMarker);
        run_diagnostic(&mut world);
        assert_eq!(
            snapshot(&world).status,
            DeckRuntimeStatus::ActiveDisplayNotUnique { count: 2 }
        );
    }

    #[test]
    fn unrepresentable_viewport_has_no_columns_and_recovers_on_next_pass() {
        let (mut world, display_entity, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Bottom(-1)));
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
        assert_eq!(failed.mode, DeckRuntimeMode::Diagnostic);
        assert_eq!(
            failed.status,
            DeckRuntimeStatus::ViewportUnrepresentable {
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
        assert_eq!(recovered.status, DeckRuntimeStatus::Ready);
        assert!(recovered.viewport.is_some());
        assert_eq!(recovered.columns.len(), 1);
    }

    #[test]
    fn diagnostic_writes_only_its_resource_and_preserves_all_layout_and_native_state() {
        let (mut world, display_entity, strip) =
            spawn_fixture(DeckRuntimeMode::Diagnostic, Some(DockPosition::Hidden));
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
    fn off_and_diagnostic_preserve_width_intent_restore_and_effective_width() {
        for mode in [DeckRuntimeMode::Off, DeckRuntimeMode::Diagnostic] {
            let (mut world, _display, strip) =
                spawn_fixture_with_width(mode, Some(DockPosition::Hidden), 900);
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::Resolved {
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 600);
            }
            ref other => panic!("expected resolved width, got {other:?}"),
        }
    }

    #[test]
    fn enabled_uses_max_of_bounded_item_maxima_and_caps_unbounded_at_viewport() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::Resolved { width, .. } => {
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
            DeckColumnWidthStatus::Resolved { width, .. } => {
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::Resolved { width, .. } => {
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
            DeckColumnWidthStatus::Resolved { width, .. } => {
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::PendingEvidence { .. }
        ));

        world
            .entity_mut(window)
            .insert(known(size(100, 100), size(900, 500)));
        run_diagnostic(&mut world);
        match snapshot(&world).columns[0].width_status {
            DeckColumnWidthStatus::Resolved { width, .. } => {
                assert_eq!(width.actual, 900);
                assert_eq!(width.full_width, 900);
            }
            ref other => panic!("expected recovered width, got {other:?}"),
        }
    }

    #[test]
    fn conflict_pauses_derived_width_without_rewriting_authored_intent() {
        let (mut world, _display, strip) =
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            DeckColumnWidthStatus::NotDiagnosticTiled { .. }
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
                spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
            spawn_fixture_with_width(DeckRuntimeMode::Enabled, Some(DockPosition::Hidden), 900);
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
}
