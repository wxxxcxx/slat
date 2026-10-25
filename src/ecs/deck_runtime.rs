//! Read-only runtime diagnostics for deck tiling eligibility.
//!
//! This slice observes the active display and its active strip. It does not
//! admit, remove, float, move, resize, raise, or focus any window, and it never
//! builds a frame target. The diagnostic resource is the only state written.

#![allow(
    dead_code,
    reason = "the runtime snapshot is the seam for the next Bar and inspection slices"
)]

use std::collections::HashMap;

use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::With;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Query, Res, ResMut};
use bevy::prelude::Entity;

use crate::axis_fit::{
    MergedAxisEvidence, NativeAxisConversion, NativeAxisObservation,
    convert_native_axis_observation, merge_axis_evidence,
};
use crate::config::Config;
use crate::ecs::layout::{LayoutStrip, StackItemId, WidthProjectionBlocked};
use crate::ecs::{ActiveDisplayMarker, ActiveWorkspaceMarker, DockPosition, NativeWindowSizeRange};
use crate::manager::{Display, Window, WindowPadding};
use crate::tiling_core::{
    ColumnWidth, ColumnWidthOutcome, FloatingReason, NativeAxisMemberObservation,
    TilingEligibility, TilingState, TilingViewport, TooLargeAxes, classify_native_item_eligibility,
    observe_tiling_state, resolve_column_width,
};

/// Runtime deck behavior. This slice deliberately has no `Enabled` effect mode.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DeckRuntimeMode {
    #[default]
    Off,
    Diagnostic,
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
    pub(crate) padding: Option<WindowPadding>,
    pub(crate) native_range: Option<NativeWindowSizeRange>,
    pub(crate) horizontal: NativeAxisObservation,
    pub(crate) vertical: NativeAxisObservation,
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

/// Observes the active display and active workspace strip without changing
/// layout or native window state.
#[allow(
    clippy::too_many_lines,
    reason = "one pass makes the read-only selection and snapshot construction explicit"
)]
pub(crate) fn diagnose_active_deck_runtime(
    mode: Res<DeckRuntimeMode>,
    config: Option<Res<Config>>,
    displays: Query<(Entity, &Display, Option<&DockPosition>), With<ActiveDisplayMarker>>,
    strips: Query<(Entity, &LayoutStrip, &ChildOf), With<ActiveWorkspaceMarker>>,
    windows: Query<(&Window, Option<&NativeWindowSizeRange>)>,
    mut diagnostics: ResMut<DeckRuntimeDiagnostics>,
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
        );
        return;
    }
    let (display_entity, display, dock) = active_displays[0];

    let active_strips = strips.iter().collect::<Vec<_>>();
    if active_strips.is_empty() {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveWorkspaceMissing,
            Some(display_entity),
            None,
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
        );
        return;
    }
    let (strip_entity, strip, child_of) = active_strips[0];
    if child_of.parent() != display_entity {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ActiveWorkspaceParentMismatch {
                display: display_entity,
                strip: strip_entity,
                strip_parent: child_of.parent(),
            },
            Some(display_entity),
            Some(strip_entity),
        );
        return;
    }

    let Some(config) = config.as_deref() else {
        publish_failure(
            &mut diagnostics,
            DeckRuntimeStatus::ConfigMissing,
            Some(display_entity),
            Some(strip_entity),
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

    let mut columns = Vec::with_capacity(strip.columns().count());
    for (index, _column) in strip.columns().enumerate() {
        columns.push(diagnose_column(
            strip_entity,
            strip,
            index,
            tiling_viewport,
            &windows,
            &mut diagnostics,
        ));
    }

    diagnostics.snapshot = Some(DeckRuntimeSnapshot {
        mode: DeckRuntimeMode::Diagnostic,
        status: DeckRuntimeStatus::Ready,
        display: Some(display_entity),
        strip: Some(strip_entity),
        viewport: Some(runtime_viewport),
        columns,
    });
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
    windows: &Query<(&Window, Option<&NativeWindowSizeRange>)>,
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
            let Ok((window, range)) = windows.get(member_entity) else {
                let unknown = NativeAxisObservation::Unknown;
                members.push(DeckMemberDiagnostic {
                    entity: member_entity,
                    window_found: false,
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

fn publish_failure(
    diagnostics: &mut DeckRuntimeDiagnostics,
    status: DeckRuntimeStatus,
    display: Option<Entity>,
    strip: Option<Entity>,
) {
    diagnostics.snapshot = Some(DeckRuntimeSnapshot {
        mode: DeckRuntimeMode::Diagnostic,
        status,
        display,
        strip,
        viewport: None,
        columns: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use bevy::ecs::change_detection::DetectChanges as _;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::{IRect, IVec2};
    use bevy::prelude::World;

    use super::*;
    use crate::ecs::focus::FocusCoordinator;
    use crate::ecs::layout::{Column, StackItem, WidthIntent};
    use crate::ecs::{
        Bounds, DesiredWindowFrame, Floating, Position, PresentedWindowFrame, StripOffset,
    };
    use crate::manager::{MockWindowApi, Size, WindowSizeRange};

    const DISPLAY_ID: u32 = 1;
    const DISPLAY_WIDTH: i32 = 700;
    const DISPLAY_HEIGHT: i32 = 800;
    const MENUBAR_HEIGHT: i32 = 20;
    const VIEWPORT_HEIGHT: i32 = 780;

    fn display() -> Display {
        Display::new(
            DISPLAY_ID,
            IRect::new(0, 0, DISPLAY_WIDTH, DISPLAY_HEIGHT),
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
        if strict_no_effects {
            mock.expect_set_frame().times(0);
            mock.expect_reposition().times(0);
            mock.expect_resize_preserving_origin().times(0);
            mock.expect_raise_without_focus().times(0);
            mock.expect_focus_with_raise().times(0);
            mock.expect_focus_without_raise().times(0);
        }
        world.spawn((Window::new(Box::new(mock)), range)).id()
    }

    fn spawn_fixture(mode: DeckRuntimeMode, dock: Option<DockPosition>) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(DeckRuntimeDiagnostics::default());
        world.insert_resource(mode);
        world.insert_resource(Config::default());

        let mut display_entity = world.spawn((display(), ActiveDisplayMarker));
        if let Some(dock) = dock {
            display_entity.insert(dock);
        }
        let display_entity = display_entity.id();
        let strip = world
            .spawn((
                LayoutStrip::new(7),
                ActiveWorkspaceMarker,
                ChildOf(display_entity),
            ))
            .id();
        (world, display_entity, strip)
    }

    fn configure_strip(world: &mut World, strip: Entity) {
        let mut strip_component = world
            .get_mut::<LayoutStrip>(strip)
            .expect("fixture strip must exist");
        strip_component.set_width_context(Some(DISPLAY_WIDTH), WidthIntent::ViewportRatio(0.5));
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

    fn known(min: Size, max: Size) -> NativeWindowSizeRange {
        NativeWindowSizeRange::Known(WindowSizeRange { min, max })
    }

    fn size(width: i32, height: i32) -> Size {
        Size::new(width, height)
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
}
