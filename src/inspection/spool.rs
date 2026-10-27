//! Projection of retained ECS state. This module must never fetch native data.

use crate::axis_fit::{MergedAxisEvidence, NativeAxisObservation};
use crate::config::Config;
use crate::ecs::column_tabs_presentation::{
    ColumnTabsDiagnostics, ColumnTabsSnapshot, ColumnTabsStatus, TabsColumnDiagnostic,
    TabsColumnWidthStatus, TabsItemDiagnostic, TabsMemberDiagnostic, TabsMemberVisibility,
};
use crate::ecs::display_attribution::{best_overlapping_display, shows_more_than_sliver};
use crate::ecs::layout::{Column, LayoutStrip, WidthProjectionBlocked};
use crate::ecs::native_space::{
    NativeMoveOwner, NativeSpace, SpaceControl, VisibleNativeSpaceMarker,
};
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::tiled_visibility::ParkedTile;
use crate::ecs::workspace::WindowSpaceReassignmentPending;
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, DesiredWindowFrame, DockPosition, Floating,
    FocusedMarker, NativeWindowSizeRange, ObservedWindowFrame, PresentedWindowFrame,
    PreviousTiledStrip, WindowFrameCommitSuspended, WindowFrameMotion, WindowVisibility,
};
use crate::manager::{Application, Display, Window, WindowPadding, WindowSizeRange};
use crate::tiling_core::{
    ColumnWidth, ColumnWidthOutcome, FloatingReason, TilingEligibility, TilingState, TooLargeAxis,
};
use bevy::{ecs::system::SystemParam, prelude::*};
use serde_json::{Value, json};
use spool_shared_types::inspection::{
    Collection, FieldEvidence, Issue, Match, ReadMode, ReadRequest, Report, Resource, Selection,
    Source, Status,
};

type WindowRows<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Window,
        &'static ChildOf,
        Has<Floating>,
        Has<FocusedMarker>,
        Option<&'static WindowVisibility>,
        Has<WindowUnavailable>,
        Has<ParkedTile>,
        Option<&'static PreviousTiledStrip>,
        Option<&'static crate::ecs::native_space::SpaceMoveAttempt>,
        Option<&'static crate::ecs::native_space::DeclaredSpace>,
    ),
>;
type GeometryRows<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static DesiredWindowFrame>,
        Option<&'static PresentedWindowFrame>,
        Option<&'static ObservedWindowFrame>,
        Has<WindowFrameMotion>,
        Has<NativeMoveOwner>,
        Has<WindowSpaceReassignmentPending>,
        Has<WindowFrameCommitSuspended>,
    ),
    With<Window>,
>;
type StripRows<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        &'static ChildOf,
        Option<&'static NativeSpace>,
        Has<VisibleNativeSpaceMarker>,
        Has<ActiveWorkspaceMarker>,
    ),
>;

#[derive(SystemParam)]
pub(crate) struct Projection<'w, 's> {
    windows: WindowRows<'w, 's>,
    geometry: GeometryRows<'w, 's>,
    apps: Query<'w, 's, (Entity, &'static Application)>,
    strips: StripRows<'w, 's>,
    displays: Query<
        'w,
        's,
        (
            Entity,
            &'static Display,
            Option<&'static DockPosition>,
            Has<ActiveDisplayMarker>,
        ),
    >,
    config: Res<'w, Config>,
    space_control: Res<'w, SpaceControl>,
    sync: Res<'w, crate::ecs::reconcile::WindowStateSync>,
    focus: Res<'w, crate::ecs::focus::FocusCoordinator>,
    alignments: Res<'w, crate::ecs::alignment::RealizationAlignments>,
    lifecycle: Res<'w, crate::lifecycle::Lifecycle>,
    tabs_diagnostics: Res<'w, ColumnTabsDiagnostics>,
}

fn unknown() -> Value {
    json!({"status": "not_recorded"})
}
fn recorded<T: serde::Serialize>(value: Option<T>) -> Value {
    value
        .and_then(|value| serde_json::to_value(value).ok())
        .unwrap_or_else(unknown)
}
fn frame(frame: IRect) -> Value {
    json!({"x":frame.min.x,"y":frame.min.y,"width":i64::from(frame.max.x)-i64::from(frame.min.x),"height":i64::from(frame.max.y)-i64::from(frame.min.y),"units":"points","coordinates":"global_y_down"})
}
fn column_kind(column: &Column) -> &'static str {
    // Derived from the item count, so a native tab group is never reported as a
    // third column mode.
    match column.kind() {
        spool_shared_types::windowset::ColumnKind::Single => "single",
        spool_shared_types::windowset::ColumnKind::Fullscreen => "fullscreen",
        spool_shared_types::windowset::ColumnKind::Stack => "stack",
    }
}

fn tabs_status(status: ColumnTabsStatus) -> (&'static str, Value) {
    match status {
        ColumnTabsStatus::Unobserved => ("unobserved", Value::Null),
        ColumnTabsStatus::Ready => ("ready", Value::Null),
        ColumnTabsStatus::ConfigMissing => ("config_missing", Value::Null),
        ColumnTabsStatus::ActiveDisplayMissing => ("active_display_missing", Value::Null),
        ColumnTabsStatus::ActiveDisplayNotUnique { count } => {
            ("active_display_not_unique", json!({"count":count}))
        }
        ColumnTabsStatus::ActiveWorkspaceMissing => ("active_workspace_missing", Value::Null),
        ColumnTabsStatus::ActiveWorkspaceNotUnique { count } => {
            ("active_workspace_not_unique", json!({"count":count}))
        }
        ColumnTabsStatus::ActiveWorkspaceParentMismatch {
            display,
            strip,
            strip_parent,
        } => (
            "active_workspace_parent_mismatch",
            json!({
                "display_entity":display.to_bits(),
                "strip_entity":strip.to_bits(),
                "strip_parent_entity":strip_parent.to_bits(),
            }),
        ),
        ColumnTabsStatus::ViewportUnrepresentable { display } => (
            "viewport_unrepresentable",
            json!({"display_entity":display.to_bits()}),
        ),
    }
}

fn tabs_viewport(
    viewport: Option<crate::ecs::column_tabs_presentation::ColumnTabsViewport>,
) -> Value {
    viewport.map_or(
        Value::Null,
        |viewport| json!({"width":viewport.width,"height":viewport.height}),
    )
}

fn tabs_axis(axis: TooLargeAxis) -> Value {
    match axis {
        TooLargeAxis::Height => json!("height"),
    }
}

fn tabs_tiling_state(state: TilingState) -> Value {
    match state {
        TilingState::NewWindow => json!({"kind":"new_window"}),
        TilingState::PendingSize => json!({"kind":"pending_size"}),
        TilingState::Tiled => json!({"kind":"tiled"}),
        TilingState::FloatingTooLarge(axis) => {
            json!({"kind":"floating_too_large","axis":tabs_axis(axis)})
        }
        TilingState::FloatingConstraintConflict => {
            json!({"kind":"floating_constraint_conflict"})
        }
        TilingState::FloatingFitRecovered(reason) => {
            let reason = match reason {
                FloatingReason::TooLarge(axis) => {
                    json!({"kind":"too_large","axis":tabs_axis(axis)})
                }
                FloatingReason::ConstraintConflict => {
                    json!({"kind":"constraint_conflict"})
                }
            };
            json!({"kind":"floating_fit_recovered","reason":reason})
        }
    }
}

fn tabs_eligibility(eligibility: TilingEligibility) -> Value {
    match eligibility {
        TilingEligibility::Eligible => json!({"kind":"eligible"}),
        TilingEligibility::TooLarge(axis) => {
            json!({"kind":"too_large","axis":tabs_axis(axis)})
        }
        TilingEligibility::PendingUnknown => json!({"kind":"pending_unknown"}),
        TilingEligibility::ConstraintConflict => json!({"kind":"constraint_conflict"}),
        TilingEligibility::Unrepresentable => json!({"kind":"unrepresentable"}),
    }
}

fn tabs_axis_observation(observation: NativeAxisObservation) -> Value {
    match observation {
        NativeAxisObservation::Unknown => json!({"kind":"unknown"}),
        NativeAxisObservation::Unusable => json!({"kind":"unusable"}),
        NativeAxisObservation::KnownUnbounded => json!({"kind":"known_unbounded"}),
        NativeAxisObservation::KnownMinUnboundedMax { min } => {
            json!({"kind":"known_min_unbounded_max","min":min})
        }
        NativeAxisObservation::Known { min, max } => {
            json!({"kind":"known","min":min,"max":max})
        }
    }
}

fn tabs_evidence(evidence: Option<MergedAxisEvidence>) -> Value {
    evidence.map_or(Value::Null, |evidence| match evidence {
        MergedAxisEvidence::Unknown => json!({"kind":"unknown"}),
        MergedAxisEvidence::KnownUnbounded => json!({"kind":"known_unbounded"}),
        MergedAxisEvidence::KnownMinUnboundedMax { min } => {
            json!({"kind":"known_min_unbounded_max","min":min})
        }
        MergedAxisEvidence::Known { min, max } => {
            json!({"kind":"known","min":min,"max":max})
        }
    })
}

fn tabs_native_range(range: Option<NativeWindowSizeRange>) -> Value {
    let Some(range) = range else {
        return Value::Null;
    };
    match range {
        NativeWindowSizeRange::Unknown => json!({"kind":"unknown"}),
        NativeWindowSizeRange::Undeclared => json!({"kind":"undeclared"}),
        NativeWindowSizeRange::KnownUnbounded => json!({"kind":"known_unbounded"}),
        NativeWindowSizeRange::Known(WindowSizeRange { min, max }) => json!({
            "kind":"known",
            "min":{"width":min.x,"height":min.y},
            "max":{"width":max.x,"height":max.y},
        }),
    }
}

fn tabs_padding(padding: Option<WindowPadding>) -> Value {
    padding.map_or(
        Value::Null,
        |padding| json!({"horizontal":padding.horizontal,"vertical":padding.vertical}),
    )
}

fn tabs_column_width(width: ColumnWidth) -> Value {
    json!({
        "actual":width.actual,
        "full_width":width.full_width,
        "lower":width.lower,
        "upper":width.upper,
    })
}

fn tabs_width_outcome(outcome: ColumnWidthOutcome) -> Value {
    match outcome {
        ColumnWidthOutcome::Resolved(width) => {
            json!({"kind":"resolved","width":tabs_column_width(width)})
        }
        ColumnWidthOutcome::PendingUnknown => json!({"kind":"pending_unknown"}),
        ColumnWidthOutcome::ConstraintConflict => json!({"kind":"constraint_conflict"}),
        ColumnWidthOutcome::Unrepresentable => json!({"kind":"unrepresentable"}),
    }
}

fn tabs_width_blocked(reason: WidthProjectionBlocked) -> Value {
    let kind = match reason {
        WidthProjectionBlocked::UnknownViewport => "unknown_viewport",
        WidthProjectionBlocked::UnknownConfiguration => "unknown_configuration",
        WidthProjectionBlocked::InvalidIntent => "invalid_intent",
        WidthProjectionBlocked::InvalidConstraint => "invalid_constraint",
        WidthProjectionBlocked::UnsupportedConstraint => "unsupported_constraint",
        WidthProjectionBlocked::ConflictingConstraints => "conflicting_constraints",
        WidthProjectionBlocked::Unrepresentable => "unrepresentable",
    };
    json!({"kind":kind})
}

fn tabs_width_status(status: &TabsColumnWidthStatus) -> Value {
    match status {
        TabsColumnWidthStatus::Resolved {
            current_width,
            width,
        } => json!({
            "kind":"resolved",
            "current_width":current_width,
            "width":tabs_column_width(*width),
        }),
        TabsColumnWidthStatus::MissingHeightState => json!({"kind":"missing_height_state"}),
        TabsColumnWidthStatus::NotDiagnosticTiled { item_ids } => json!({
            "kind":"not_diagnostic_tiled",
            "item_ids":item_ids.iter().map(|id|id.0).collect::<Vec<_>>(),
        }),
        TabsColumnWidthStatus::CurrentWidthUnavailable { reason } => json!({
            "kind":"current_width_unavailable",
            "reason":tabs_width_blocked(*reason),
        }),
        TabsColumnWidthStatus::PendingEvidence { item_ids } => json!({
            "kind":"pending_evidence",
            "item_ids":item_ids.iter().map(|id|id.0).collect::<Vec<_>>(),
        }),
        TabsColumnWidthStatus::EvidenceUnrepresentable { item_ids } => json!({
            "kind":"evidence_unrepresentable",
            "item_ids":item_ids.iter().map(|id|id.0).collect::<Vec<_>>(),
        }),
        TabsColumnWidthStatus::ResolutionFailed(outcome) => json!({
            "kind":"resolution_failed",
            "outcome":tabs_width_outcome(*outcome),
        }),
    }
}

fn tabs_member(member: &TabsMemberDiagnostic) -> Value {
    json!({
        "entity":member.entity.to_bits(),
        "window_found":member.window_found,
        "window_id":member.window_id,
        "visibility":match member.visibility {
            TabsMemberVisibility::Visible=>"none",
            TabsMemberVisibility::Minimized=>"minimized",
            TabsMemberVisibility::Hidden=>"hidden",
            TabsMemberVisibility::Unknown=>"unknown",
        },
        "focus_switch_eligible":member.focus_switch_eligible,
        "effective_tabs_participant":member.effective_tabs_participant,
        "padding":tabs_padding(member.padding),
        "native_range":tabs_native_range(member.native_range),
        "horizontal":tabs_axis_observation(member.horizontal),
        "vertical":tabs_axis_observation(member.vertical),
    })
}

fn tabs_item(item: &TabsItemDiagnostic) -> Value {
    json!({
        "view":"raw_layout_item",
        "id":item.item.0,
        "prior_state":tabs_tiling_state(item.prior_state),
        "sticky_state":tabs_tiling_state(item.sticky_state),
        "eligibility":tabs_eligibility(item.eligibility),
        "too_large_axis":item.too_large_axis.map(tabs_axis),
        "evidence_pending":item.evidence_pending,
        "horizontal_evidence":tabs_evidence(item.horizontal_evidence),
        "vertical_evidence":tabs_evidence(item.vertical_evidence),
        "members":item.members.iter().map(tabs_member).collect::<Vec<_>>(),
    })
}

fn tabs_column(column: &TabsColumnDiagnostic) -> Value {
    json!({
        "index":column.index,
        "eligibility_ok":column.eligibility_ok,
        "pending_items":column.pending_items.iter().map(|id|id.0).collect::<Vec<_>>(),
        "blocked_items":column.blocked_items.iter().map(|id|id.0).collect::<Vec<_>>(),
        "mode_override":column.mode_override.map(super::super::column_tabs::ColumnMode::as_str),
        "floating_items":column.floating_items.iter().map(|id|id.0).collect::<Vec<_>>(),
        "current_width":column.current_width,
        "width_status":tabs_width_status(&column.width_status),
        "items":column.items.iter().map(tabs_item).collect::<Vec<_>>(),
    })
}

/// The floating Column Tabs bar's configuration, reported next to the columns it
/// floats beside.
///
/// A bar is not layout: `occupies_layout` is always false and no column width in
/// this presentation includes it
/// ([ADR 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)).
fn tabs_bar_preferences(column_tabs: crate::config::column_tabs::ColumnTabsPreferences) -> Value {
    json!({
        "bar_position":column_tabs.bar_position.as_str(),
        "bar_thickness":column_tabs.bar_thickness,
        "bar_length_ratio":column_tabs.bar_length_ratio,
        "bar_alignment":column_tabs.bar_alignment.as_str(),
        "bar_offset":column_tabs.bar_offset,
        "icon_size":column_tabs.icon_size,
        "icon_padding":column_tabs.icon_padding,
        "icon_spacing":column_tabs.icon_spacing,
        "corner_radius":column_tabs.corner_radius,
        "background_color":column_tabs.background_color.to_hex(),
        "active_color":column_tabs.active_color.to_hex(),
        "hover_color":column_tabs.hover_color.to_hex(),
        "pressed_color":column_tabs.pressed_color.to_hex(),
        "tooltip":column_tabs.tooltip,
        "occupies_layout":false,
    })
}

fn tabs_snapshot_presentation(
    default_mode: crate::column_tabs::ColumnDefaultMode,
    column_tabs: crate::config::column_tabs::ColumnTabsPreferences,
    snapshot: &ColumnTabsSnapshot,
    display_id: Option<u32>,
    strip_id: Option<u64>,
) -> Value {
    let (status, status_detail) = tabs_status(snapshot.status);
    json!({
        "default_mode":default_mode.as_str(),
        "status":status,
        "status_detail":status_detail,
        "display_id":display_id,
        "strip_id":strip_id,
        "viewport":tabs_viewport(snapshot.viewport),
        "bar":tabs_bar_preferences(column_tabs),
        "columns":snapshot.columns.iter().map(tabs_column).collect::<Vec<_>>(),
    })
}

struct Budget {
    started: std::time::Instant,
    duration: std::time::Duration,
    remaining: std::cell::Cell<usize>,
    exhausted: std::cell::Cell<bool>,
}
impl Budget {
    fn admit(&self) -> bool {
        if self.remaining.get() == 0 || self.started.elapsed() >= self.duration {
            self.exhausted.set(true);
            return false;
        }
        self.remaining.set(self.remaining.get() - 1);
        true
    }
}

impl Projection<'_, '_> {
    fn window_rows(&self, budget: &Budget) -> Vec<Value> {
        // The attribution candidates once: one `screen_area` per display, the
        // rectangle kind the attribution contract requires.
        let screen_areas = self
            .displays
            .iter()
            .map(|(_, display, _, _)| (display.id(), display.screen_area()))
            .collect::<Vec<_>>();
        self.windows.iter().take_while(|_| budget.admit()).map(|(entity, window, parent, floating, focused, hidden, unavailable, parked, previous, attempt, declared)| {
            let app = self.apps.get(parent.parent()).ok().map(|(_, app)| app);
            let geometry = self.geometry.get(entity).ok();
            let observed = geometry.and_then(|row| row.2).map(|frame| frame.0);
            let owners = self.strips.iter().filter(|(_, strip, _, _, _, _)| strip.contains(entity)).collect::<Vec<_>>();
            let space_id = if owners.len() == 1 { Some(owners[0].1.id()) } else if owners.is_empty() { previous.map(|previous| previous.workspace_id) } else { None };
            let column = (owners.len() == 1).then(|| owners[0].1.index_of(entity).ok()).flatten().map(|index| index + 1);
            let display_id = space_id.and_then(|space| self.strips.iter().find(|(_, strip, _, _, _, _)| strip.id() == space))
                .and_then(|(_, _, parent, _, _, _)| self.displays.get(parent.parent()).ok()).map(|(_, display, _, _)| display.id());
            let space_visible = space_id.and_then(|id| self.strips.iter().find(|(_, strip, _, _, _, _)| strip.id() == id).map(|row| row.4));
            // Geometric attribution from the observed frame alone: the same
            // computation backs both the numeric leaf and the on-screen gate.
            let attribution = observed
                .and_then(|frame| best_overlapping_display(frame, screen_areas.iter().copied()));
            let state_display_id = match observed {
                None => unknown(),
                Some(_) => attribution.map_or(Value::Null, |(display_id, _)| json!(display_id)),
            };
            let on_screen = if hidden.is_some() || parked || unavailable { Some(false) } else {
                observed.and_then(|_| match (space_visible, attribution) {
                    (Some(false), _) | (_, None) => Some(false),
                    (Some(true), Some((_, overlap))) => {
                        Some(shows_more_than_sliver(overlap, self.config.sliver_width()))
                    }
                    (None, _) => None,
                })
            };
            // `state.present` is the row's presence — not minimized, hidden or
            // parked — and does not depend on geometry. The geometric on-screen
            // answer is `state.on_screen` above. This is distinct from the state
            // document's `WindowState.visible`, which is the geometric predicate
            // *plus* the Space-visible and sliver tests (so it implies this
            // presence test); the two surfaces no longer share a field name.
            json!({
                "identity":{"id":window.id(),"pid":recorded(app.map(|app| app.pid())),"title":recorded(window.retained_title()),"bundle_id":recorded(app.and_then(|app| app.bundle_id())),"app_name":recorded(app.map(|app| app.name()))},
                "geometry":{"realization": self.sync.frame_progress(entity).map(|progress| json!({"attempts":progress.attempts,"active":progress.active,"blocked":progress.blocked,"confirmed":progress.confirmed,"checks_pending":progress.checks_pending})),"desired":recorded(geometry.and_then(|row| row.0).map(|frame_| frame(frame_.0))),"presented":recorded(geometry.and_then(|row| row.1).map(|frame_| frame(frame_.0))),"observed":recorded(observed.map(frame))},
                "layout":{"space_id":recorded(space_id),"column":column,"display_id":recorded(display_id),"previous_column":previous.map(|previous| previous.index+1)},
                "alignment":{"records":self.alignments.records(entity).map(alignment_record).collect::<Vec<_>>()},
                "membership":{"declared":recorded(declared.map(|declared| declared.target)),"observed":recorded(declared.map(|declared| declared.observed)),"repairs":recorded(declared.map(|declared| declared.repairs.iter().map(|repair| json!({"from":repair.from,"to":repair.to,"reason":repair.reason})).collect::<Vec<_>>())),"attempt":recorded(attempt.map(|attempt| json!({"target_space_id":attempt.target_space_id,"result":attempt.result.name(),"code":attempt.result.code()})))},
                "state":{"available":!unavailable,"floating":floating,"focused":focused,"present":hidden.is_none()&&!parked,"minimized":matches!(hidden,Some(WindowVisibility::Minimized)),"display_id":state_display_id,"on_screen":recorded(on_screen),"motion":geometry.is_some_and(|row|row.3),"migration":geometry.is_some_and(|row|row.4||row.5),"blockers":{"unavailable":unavailable,"native_move":geometry.is_some_and(|row|row.4),"space_reassignment":geometry.is_some_and(|row|row.5),"parked":parked,"commit_suspended":geometry.is_some_and(|row|row.6)}}
            })
        }).collect()
    }

    fn display_rows(&self, budget: &Budget) -> Vec<Value> {
        self.displays.iter().take_while(|_| budget.admit()).map(|(entity, display, dock, active)| {
            let spaces = self.strips.iter().filter(|(_, _, parent, _, _, _)| parent.parent()==entity).collect::<Vec<_>>();
            json!({"identity":{"id":display.id(),"name":unknown(),"uuid":unknown(),"main":unknown()},
                "geometry":{"bounds":frame(display.screen_area()),"usable_frame":recorded(display.checked_viewport(dock,&self.config).map(frame)),"scale":unknown()},
                "spaces":{"ids":spaces.iter().map(|row|row.1.id()).collect::<Vec<_>>(),"visible_id":spaces.iter().find(|row|row.4).map(|row|row.1.id())},"state":{"active":active}})
        }).collect()
    }

    fn space_rows(&self, windows: &[Value], budget: &Budget) -> Vec<Value> {
        self.strips.iter().take_while(|_| budget.admit()).map(|(_,strip,parent,native,visible,active)| {
            let display = self.displays.get(parent.parent()).ok().map(|row|row.1.id());
            // For a Space row, `visible` is whether that native Space is observed
            // visible on its display — the same meaning as the state document's
            // `SpaceState.visible`, not the window-row presence predicate.
            json!({"identity":{"id":strip.id(),"display_id":recorded(display),"ordinal":recorded(native.map(|space|space.ordinal+1)),"kind":recorded(native.map(|space|space.kind))},
                "state":{"visible":visible,"active":active},"windows":windows.iter().filter(|row|row["layout"]["space_id"]==strip.id()).map(window_summary).collect::<Vec<_>>()})
        }).collect()
    }

    fn app_rows(&self, windows: &[Value], budget: &Budget) -> Vec<Value> {
        self.apps.iter().take_while(|_| budget.admit()).map(|(_,app)| {
            let members=windows.iter().filter(|row|row["identity"]["pid"]==app.pid()).collect::<Vec<_>>();
            json!({"identity":{"id":app.pid(),"pid":app.pid(),"name":app.name(),"bundle_id":recorded(app.bundle_id())},
                "state":{"hidden":unknown(),"frontmost":unknown(),"window_count":members.len()},"windows":members.into_iter().map(window_summary).collect::<Vec<_>>()})
        }).collect()
    }

    fn tabs_presentation(
        &self,
        strip_entity: Entity,
        strip_id: u64,
        display: Entity,
        active: bool,
    ) -> Value {
        let default_mode = self.config.column_default_mode();
        let column_tabs = self.config.column_tabs();
        let display_id = self.displays.get(display).ok().map(|row| row.1.id());

        let Some(snapshot) = self.tabs_diagnostics.snapshot.as_ref() else {
            if !active {
                return Value::Null;
            }
            return json!({
                "default_mode":default_mode.as_str(),
                "status":"unobserved",
                "status_detail":Value::Null,
                "display_id":display_id,
                "strip_id":strip_id,
                "viewport":Value::Null,
                "bar":tabs_bar_preferences(self.config.column_tabs()),
                "columns":[],
            });
        };

        let related = match (snapshot.strip, snapshot.display) {
            (Some(snapshot_strip), _) => snapshot_strip == strip_entity,
            (None, Some(snapshot_display)) => snapshot_display == display,
            (None, None) => active,
        };
        if !related {
            return Value::Null;
        }

        let snapshot_display_id = snapshot
            .display
            .and_then(|entity| self.displays.get(entity).ok())
            .map(|row| row.1.id());
        let snapshot_strip_id = snapshot
            .strip
            .and_then(|entity| self.strips.get(entity).ok())
            .map(|row| row.1.id());
        tabs_snapshot_presentation(
            default_mode,
            column_tabs,
            snapshot,
            snapshot_display_id,
            snapshot_strip_id,
        )
    }

    fn layout_rows(&self, budget: &Budget) -> Vec<Value> {
        self.strips.iter().take_while(|_| budget.admit()).map(|(strip_entity,strip,parent,_,visible,active)| {
            // `state.visible` repeats the Space row's meaning: whether this Space
            // is observed visible, not a window's presence or geometry.
            json!({"identity":{"id":strip.id(),"space_id":strip.id(),"display_id":recorded(self.displays.get(parent.parent()).ok().map(|row|row.1.id()))},
                "state":{"visible":visible,"active":active},
                "presentation":self.tabs_presentation(strip_entity, strip.id(), parent.parent(), active),
                "columns":strip.columns().enumerate().map(|(index,column)| {
                    let state = strip.column_state(index);
                    let viewport = self.displays.get(parent.parent()).ok().and_then(|row|row.1.checked_viewport(row.2,&self.config)).map(|bounds|bounds.height());
                    let projection = strip.effective_stack_heights_for(index,viewport,&|entity|self.windows.get(entity).is_ok_and(|row|!row.6));
                    let projection_row = match &projection { Ok(values)=>json!(values.iter().map(|(id,value)|json!({"id":id.0,"requested":value.requested,"effective":value.slot,"constrained":value.constrained})).collect::<Vec<_>>()),Err(reason)=>json!({"blocked":format!("{reason:?}")})};
                    let content_height = match &projection { Ok(values)=>json!(values.content_height),Err(reason)=>json!({"blocked":format!("{reason:?}")})};
                    let balance = match &projection { Ok(values)=>json!(format!("{:?}",values.quality)),Err(_)=>Value::Null};
                    json!({"ordinal":index+1,"id":state.map(|state| state.id.0),"width_intent":state.map(|state| state.width),"intent_revision":state.map(|state| state.intent_revision),"width_projection":match strip.effective_column_width(index) { Ok(value) => json!({"effective":value.slot,"requested":value.requested,"constrained":value.constrained}), Err(reason) => json!({"blocked":format!("{reason:?}")}) },"height_revision":state.map(|state| state.height_revision),"height_policy":state.map(|state| format!("{:?}", state.height_policy)),"scroll_offset_y":state.map(|state| state.scroll_offset_y),"height_content_height":content_height,"height_balance":balance,"height_items":strip.column_height_items(index).map(|items| items.iter().map(|item|json!({"id":item.id().0,"weight":item.weight(),"intent_revision":item.height_intent_revision(),"native_height_constraint":item.native_height_constraint().map(|constraint|format!("{constraint:?}")),"windows":item.members().iter().filter_map(|entity|self.windows.get(*entity).ok().map(|row|row.1.id())).collect::<Vec<_>>()})).collect::<Vec<_>>()),"height_projection":projection_row,"kind":column_kind(column),"windows":column.window_iter().map(|entity| {
                        // A column member's `present` is the same presence predicate
                        // as a window row: not hidden and not parked.
                        self.windows.get(entity).ok().map_or_else(unknown, |row|json!({"id":row.1.id(),"available":!row.6,"present":row.5.is_none()&&!row.7}))
                    }).collect::<Vec<_>>()})
                }).collect::<Vec<_>>()})
        }).collect()
    }
}

/// One alignment, as the diagnostic surface reports it.
fn alignment_record(record: &crate::ecs::alignment::AlignmentRecord) -> Value {
    use crate::ecs::alignment::{AlignedField, AlignmentReason};
    let field = match record.field {
        AlignedField::ColumnWidth {
            column,
            prior,
            adopted,
        } => json!({"kind":"column_width","column":column.0,"prior":prior,"adopted":adopted}),
        AlignedField::StackItemHeight {
            item,
            prior,
            adopted,
        } => json!({"kind":"stack_item_height","item":item.0,"prior":prior,"adopted":adopted}),
    };
    let (reason, code) = match record.reason {
        AlignmentReason::NotRealizedWithinGrace => ("not_realized_within_grace", None),
        AlignmentReason::WriteRefused { code } => ("write_refused", Some(code)),
    };
    json!({"field":field,"reason":reason,"code":code,"at_ms":record.at.as_millis()})
}

fn window_summary(row: &Value) -> Value {
    json!({"id":row["identity"]["id"],"pid":row["identity"]["pid"],"title":row["identity"]["title"],"bundle_id":row["identity"]["bundle_id"],"space_id":row["layout"]["space_id"],"display_id":row["layout"]["display_id"],"available":row["state"]["available"],"floating":row["state"]["floating"],"on_screen":row["state"]["on_screen"],"minimized":row["state"]["minimized"]})
}
fn summary(resource: Resource, row: &Value) -> Value {
    match resource {
        Resource::Window => window_summary(row),
        Resource::Space => {
            json!({"id":row["identity"]["id"],"display_id":row["identity"]["display_id"],"ordinal":row["identity"]["ordinal"],"kind":row["identity"]["kind"],"visible":row["state"]["visible"],"window_count":row["windows"].as_array().map(Vec::len)})
        }
        Resource::Display => {
            json!({"id":row["identity"]["id"],"name":row["identity"]["name"],"main":row["identity"]["main"],"bounds":row["geometry"]["bounds"],"visible_space_id":row["spaces"]["visible_id"]})
        }
        Resource::App => {
            json!({"pid":row["identity"]["pid"],"name":row["identity"]["name"],"bundle_id":row["identity"]["bundle_id"],"hidden":row["state"]["hidden"],"window_count":row["state"]["window_count"]})
        }
        _ => row.clone(),
    }
}
fn filter_value<'a>(resource: Resource, row: &'a Value, field: &str) -> &'a Value {
    match field {
        "space" => &row["layout"]["space_id"],
        "display" if resource == Resource::Window => &row["layout"]["display_id"],
        "display" => &row["identity"]["display_id"],
        "bundle-id" => &row["identity"]["bundle_id"],
        "on-screen" => &row["state"]["on_screen"],
        // The filter key doubles as the row field name by an implicit contract.
        // `visible` is a Space-only filter (window rows now carry `present`),
        // so this arm's `visible` case reaches Space rows alone.
        "visible" | "hidden" | "minimized" => &row["state"][field],
        _ => &row["identity"][field],
    }
}

fn project(row: &Value, selection: &Selection) -> Value {
    fn visit(value: &Value, path: &str, selection: &Selection) -> Option<Value> {
        if selection.wants(path) {
            return Some(value.clone());
        }
        let object = value.as_object()?;
        let selected = object
            .iter()
            .filter_map(|(key, value)| {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                visit(value, &path, selection).map(|value| (key.clone(), value))
            })
            .collect::<serde_json::Map<_, _>>();
        (!selected.is_empty()).then_some(Value::Object(selected))
    }
    let mut result = visit(row, "", selection).unwrap_or_else(|| json!({}));
    if result.get("identity").is_none() {
        result["identity"] = json!({"id":row["identity"]["id"]});
    }
    result
}

fn collect_unknowns(value: &Value, path: &str, issues: &mut Vec<Issue>) {
    if value.get("status").and_then(Value::as_str) == Some("not_recorded") {
        issues.push(issue("not_recorded", path));
    } else if let Some(object) = value.as_object() {
        for (key, value) in object {
            collect_unknowns(value, &format!("{path}.{key}"), issues);
        }
    } else if let Some(array) = value.as_array() {
        for (index, value) in array.iter().enumerate() {
            collect_unknowns(value, &format!("{path}[{index}]"), issues);
        }
    }
}
fn issue(code: &str, target: &str) -> Issue {
    Issue {
        source: "spool".into(),
        operation: "project".into(),
        target: Some(target.into()),
        code: code.into(),
        message: code.replace('_', " "),
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "exhaustive command/source branches share one admission or capture boundary"
)]
pub(crate) fn collect(In(request): In<ReadRequest>, state: Projection) -> Report {
    let started = std::time::Instant::now();
    let started_at = chrono::Utc::now().to_rfc3339();
    let failed = if let Err(error) = request.validate() {
        Some(("invalid_request", error))
    } else if request.source != Source::Spool {
        Some((
            "invalid_source",
            "daemon projections only support spool".into(),
        ))
    } else {
        state
            .lifecycle
            .rejection()
            .map(|reason| (reason, reason.into()))
    };
    if let Some((code, message)) = failed {
        return Report::failure(&request, code, &message);
    }
    let selection = match Selection::new(request.resource, request.source, &request.show) {
        Ok(selection) => selection,
        Err(error) => return Report::failure(&request, "invalid_request", &error),
    };
    let capture_budget = Budget {
        started,
        duration: std::time::Duration::from_millis(request.timeout_ms),
        remaining: std::cell::Cell::new(8192),
        exhausted: std::cell::Cell::new(false),
    };
    let windows = if request.resource == Resource::Display {
        Vec::new()
    } else {
        state.window_rows(&capture_budget)
    };
    let mut rows = match request.resource {
        Resource::Window => windows,
        Resource::Display => state.display_rows(&capture_budget),
        Resource::Space => state.space_rows(&windows, &capture_budget),
        Resource::App => state.app_rows(&windows, &capture_budget),
        Resource::SpaceLayout => state.layout_rows(&capture_budget),
        Resource::Session => vec![
            json!({"identity":{},"focus":state.focus.activation_diagnostics(),"active":{"display_id":state.displays.iter().find(|row|row.3).map(|row|row.1.id()),"space_id":state.strips.iter().find(|row|row.5).map(|row|row.1.id()),"window_id":state.windows.iter().find(|row|row.4).map(|row|row.1.id())},"displays":state.display_rows(&capture_budget).iter().map(|row|summary(Resource::Display,row)).collect::<Vec<_>>(),"spaces":state.space_rows(&windows, &capture_budget).iter().map(|row|summary(Resource::Space,row)).collect::<Vec<_>>(),"windows":windows.iter().map(window_summary).collect::<Vec<_>>(),"apps":state.app_rows(&windows, &capture_budget).iter().map(|row|summary(Resource::App,row)).collect::<Vec<_>>(),"capabilities":{"space_control":{"move_windows":state.space_control.capabilities().move_windows,"focus":state.space_control.capabilities().focus,"create":state.space_control.capabilities().create,"delete":state.space_control.capabilities().delete}}}),
        ],
    };
    rows.sort_by_key(|row| row["identity"]["id"].as_u64().unwrap_or_default());
    let mut issues = Vec::new();
    if capture_budget.exhausted.get() {
        issues.push(issue("truncated", "collection"));
    }
    let mut output = Vec::new();
    let mut bytes = 0usize;
    let budget = std::time::Duration::from_millis(request.timeout_ms);
    for row in rows {
        if started.elapsed() >= budget {
            issues.push(issue("timed_out", "collection"));
            break;
        }
        if let ReadMode::Inspect { id } = request.mode {
            if let Some(id) = id {
                if row["identity"]["id"] != id {
                    continue;
                }
            } else if request.resource == Resource::SpaceLayout && row["state"]["active"] != true {
                continue;
            }
        }
        let matched = request.filters.iter().fold(Match::True, |matched, filter| {
            let value = filter_value(request.resource, &row, &filter.field);
            let evidence = if value.is_null() || value.get("status").is_some() {
                FieldEvidence::Unavailable
            } else {
                FieldEvidence::Value(value.clone())
            };
            matched.and(filter.evaluate(&[evidence]))
        });
        if matched == Match::False {
            continue;
        }
        let mut projected = if matches!(request.mode, ReadMode::List) {
            summary(request.resource, &row)
        } else {
            project(&row, &selection)
        };
        if matches!(request.mode, ReadMode::List) {
            projected["match_status"] = json!(if matched == Match::Unknown {
                "unresolved"
            } else {
                "matched"
            });
        }
        if matched == Match::Unknown {
            issues.push(issue("filter_unknown", &row["identity"]["id"].to_string()));
        }
        collect_unknowns(&projected, &row["identity"]["id"].to_string(), &mut issues);
        let size = serde_json::to_vec(&projected).map_or(usize::MAX, |bytes| bytes.len());
        bytes = bytes.saturating_add(size);
        if bytes > 2 * 1024 * 1024 {
            issues.push(issue("truncated", "collection"));
            break;
        }
        output.push(projected);
    }
    let mut status = if issues.is_empty() {
        Status::Complete
    } else {
        Status::Partial
    };
    let data = if matches!(request.mode, ReadMode::List) {
        if output.is_empty() && !issues.is_empty() {
            status = Status::Failed;
        }
        json!(output)
    } else {
        match output.len() {
            0 => {
                status = if issues.is_empty() {
                    Status::NotFound
                } else {
                    Status::Failed
                };
                Value::Null
            }
            1 => output.remove(0),
            _ => {
                status = Status::Partial;
                issues.push(issue("ambiguous_identity", "target"));
                json!({"candidates":output})
            }
        }
    };
    Report {
        schema_version: 1,
        source: Source::Spool,
        resource: request.resource,
        status,
        collection: Collection {
            operations: Vec::new(),
            requested: request,
            started_at: Some(started_at),
            finished_at: Some(chrono::Utc::now().to_rfc3339()),
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        },
        data,
        issues,
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::query::Has;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::Entity;
    use spool_shared_types::inspection::{ReadRequest, Resource, Source};

    use crate::column_tabs::ColumnDefaultMode;
    use crate::config::{Config, MainOptions};
    use crate::ecs::column_tabs_presentation::{
        ColumnTabsDiagnostics, ColumnTabsSnapshot, ColumnTabsStatus, diagnose_active_column_tabs,
    };
    use crate::ecs::layout::LayoutStrip;
    use crate::ecs::native_space::VisibleNativeSpaceMarker;
    use crate::ecs::{ActiveDisplayMarker, ActiveWorkspaceMarker, DockPosition};
    use crate::manager::Display;
    use crate::tests::{
        EXT_DISPLAY_HEIGHT, EXT_DISPLAY_ID, EXT_DISPLAY_WIDTH, EXT_WORKSPACE_ID, TEST_DISPLAY_ID,
        TEST_WORKSPACE_ID, TestHarness,
    };

    fn tabs_config(mode: ColumnDefaultMode) -> Config {
        (
            MainOptions {
                column_default_mode: Some(mode),
                ..Default::default()
            },
            vec![],
        )
            .into()
    }

    fn presentation_request(space_id: u64) -> ReadRequest {
        let mut request = ReadRequest::detail(Resource::SpaceLayout, Source::Spool, Some(space_id));
        request.show = vec!["presentation".into()];
        request
    }

    fn projection_presentation(harness: &mut TestHarness, space_id: u64) -> serde_json::Value {
        let report = harness
            .world()
            .run_system_once_with(super::collect, presentation_request(space_id))
            .unwrap();
        report.data["presentation"].clone()
    }

    fn inspection_state(
        harness: &mut TestHarness,
    ) -> (Option<ColumnTabsSnapshot>, Vec<String>, Vec<String>) {
        let world = harness.world();
        let snapshot = world.resource::<ColumnTabsDiagnostics>().snapshot.clone();
        let strips = {
            let mut query = world.query::<(
                Entity,
                &LayoutStrip,
                &bevy::ecs::hierarchy::ChildOf,
                Option<&crate::ecs::native_space::NativeSpace>,
                Has<VisibleNativeSpaceMarker>,
                Has<ActiveWorkspaceMarker>,
            )>();
            query
                .iter(world)
                .map(|(entity, strip, parent, native, visible, active)| {
                    format!("{entity:?}|{strip:?}|{parent:?}|{native:?}|{visible}|{active}")
                })
                .collect::<Vec<_>>()
        };
        let displays = {
            let mut query = world.query::<(
                Entity,
                &Display,
                Option<&DockPosition>,
                Has<ActiveDisplayMarker>,
            )>();
            query
                .iter(world)
                .map(|(entity, display, dock, active)| {
                    format!("{entity:?}|{display:?}|{dock:?}|{active}")
                })
                .collect::<Vec<_>>()
        };
        (snapshot, strips, displays)
    }

    fn display_entity(harness: &mut TestHarness, display_id: u32) -> Entity {
        let world = harness.world();
        let mut query = world.query::<(Entity, &Display)>();
        query
            .iter(world)
            .find_map(|(entity, display)| (display.id() == display_id).then_some(entity))
            .expect("fixture display")
    }

    fn strips_on_display(harness: &mut TestHarness, display: Entity) -> Vec<(Entity, u64)> {
        let world = harness.world();
        let mut query = world.query::<(Entity, &LayoutStrip, &bevy::ecs::hierarchy::ChildOf)>();
        query
            .iter(world)
            .filter_map(|(entity, strip, parent)| {
                (parent.parent() == display).then_some((entity, strip.id()))
            })
            .collect()
    }

    fn remove_active_workspace_markers(harness: &mut TestHarness) {
        let strips = {
            let world = harness.world();
            let mut query = world.query::<(Entity, Has<ActiveWorkspaceMarker>)>();
            query
                .iter(world)
                .filter_map(|(entity, active)| active.then_some(entity))
                .collect::<Vec<_>>()
        };
        for strip in strips {
            harness
                .world()
                .entity_mut(strip)
                .remove::<ActiveWorkspaceMarker>();
        }
    }

    #[test]
    fn tabs_presentation_projects_a_diagnostic_snapshot_without_mutation() {
        let mut harness = TestHarness::new()
            .with_windows(1)
            .with_config(tabs_config(ColumnDefaultMode::Auto));
        harness.pump_frames(20);
        let before_snapshot = harness
            .world()
            .resource::<ColumnTabsDiagnostics>()
            .snapshot
            .clone()
            .expect("diagnostic snapshot");
        let before_strip = {
            let world = harness.world();
            let strip = world.query::<&LayoutStrip>().single(world).unwrap();
            format!("{strip:?}")
        };
        let native_reads = (
            harness.mock_state.display_observation_count(),
            harness.mock_state.workspace_membership_query_count(),
        );

        let presentation = projection_presentation(&mut harness, TEST_WORKSPACE_ID);

        assert_eq!(presentation["default_mode"], "auto");
        assert_eq!(presentation["status"], "ready");
        assert_eq!(presentation["display_id"], TEST_DISPLAY_ID);
        assert_eq!(presentation["strip_id"], TEST_WORKSPACE_ID);
        assert!(presentation["viewport"]["width"].as_i64().is_some());
        assert!(presentation["viewport"]["height"].as_i64().is_some());
        // The bar is reported as configuration, never as layout: these five
        // values place the overlay and change nothing below.
        let bar = &presentation["bar"];
        assert_eq!(bar["bar_position"], "left");
        assert_eq!(bar["bar_thickness"], 28.0);
        assert_eq!(bar["bar_length_ratio"], 1.0);
        assert_eq!(bar["bar_alignment"], "center");
        assert_eq!(bar["bar_offset"], 0.0);
        assert_eq!(bar["icon_padding"], 2.0);
        assert_eq!(bar["corner_radius"], 6.0);
        assert_eq!(bar["background_color"], "#0F0F0F8C");
        assert_eq!(bar["active_color"], "#FFFFFF38");
        assert_eq!(bar["hover_color"], "#FFFFFF24");
        assert_eq!(bar["pressed_color"], "#FFFFFF40");
        assert_eq!(bar["tooltip"], true);
        assert_eq!(bar["occupies_layout"], false);
        let column = &presentation["columns"][0];
        assert_eq!(column["index"], 0);
        assert!(column["eligibility_ok"].is_boolean());
        assert!(column["pending_items"].is_array());
        assert!(column["blocked_items"].is_array());
        assert!(column["floating_items"].is_array());
        assert!(column["current_width"].is_number());
        assert!(
            column.get("bar_width").is_none(),
            "a floating bar adds no column width"
        );
        assert!(
            column.get("column_extent").is_none(),
            "a column's extent is its content width"
        );
        assert!(column["width_status"]["kind"].is_string());
        let item = &column["items"][0];
        assert_eq!(item["view"], "raw_layout_item");
        assert!(item["id"].is_number());
        assert!(item["prior_state"]["kind"].is_string());
        assert!(item["sticky_state"]["kind"].is_string());
        assert!(item["eligibility"]["kind"].is_string());
        assert!(item["too_large_axis"].is_null() || item["too_large_axis"].is_string());
        assert!(item["evidence_pending"].is_boolean());
        assert!(item["horizontal_evidence"].is_null() || item["horizontal_evidence"].is_object());
        assert!(item["vertical_evidence"].is_null() || item["vertical_evidence"].is_object());
        let member = &item["members"][0];
        assert!(member["entity"].is_number());
        assert_eq!(member["window_found"], true);
        assert!(member["window_id"].is_number());
        assert_eq!(member["visibility"], "none");
        assert!(member["focus_switch_eligible"].is_boolean());
        assert!(member["effective_tabs_participant"].is_boolean());
        assert!(member["padding"].is_object());
        assert!(member["native_range"]["kind"].is_string());
        assert!(member["horizontal"]["kind"].is_string());
        assert!(member["vertical"]["kind"].is_string());

        assert_eq!(
            harness
                .world()
                .resource::<ColumnTabsDiagnostics>()
                .snapshot
                .clone(),
            Some(before_snapshot),
            "read-only projection must preserve the diagnostic snapshot"
        );
        let after_strip = {
            let world = harness.world();
            let strip = world.query::<&LayoutStrip>().single(world).unwrap();
            format!("{strip:?}")
        };
        assert_eq!(after_strip, before_strip, "layout state must be unchanged");
        assert_eq!(
            (
                harness.mock_state.display_observation_count(),
                harness.mock_state.workspace_membership_query_count()
            ),
            native_reads,
            "projection must not perform native observation"
        );
    }

    #[test]
    fn tabs_presentation_is_null_for_a_strip_other_than_the_snapshot_strip() {
        let mut harness = TestHarness::new()
            .with_windows(1)
            .with_display(
                EXT_DISPLAY_ID,
                bevy::math::IRect::new(
                    EXT_DISPLAY_WIDTH,
                    0,
                    EXT_DISPLAY_WIDTH * 2,
                    EXT_DISPLAY_HEIGHT,
                ),
                vec![EXT_WORKSPACE_ID],
            )
            .with_config(tabs_config(ColumnDefaultMode::Auto));
        harness.pump_frames(20);

        let active = projection_presentation(&mut harness, TEST_WORKSPACE_ID);
        assert!(active.is_object(), "the snapshot strip is related");
        let unrelated = projection_presentation(&mut harness, EXT_WORKSPACE_ID);
        assert!(
            unrelated.is_null(),
            "a layout row outside the active snapshot strip must not borrow its diagnostics"
        );
    }

    #[test]
    fn tabs_presentation_projects_display_level_failure_to_all_strips_on_display() {
        for mode in [ColumnDefaultMode::Auto, ColumnDefaultMode::Stack] {
            let mut harness = TestHarness::new()
                .with_windows(1)
                .with_display(
                    TEST_DISPLAY_ID,
                    bevy::math::IRect::new(
                        0,
                        0,
                        crate::tests::TEST_DISPLAY_WIDTH,
                        crate::tests::TEST_DISPLAY_HEIGHT,
                    ),
                    vec![TEST_WORKSPACE_ID, TEST_WORKSPACE_ID + 1],
                )
                .with_display(
                    EXT_DISPLAY_ID,
                    bevy::math::IRect::new(
                        EXT_DISPLAY_WIDTH,
                        0,
                        EXT_DISPLAY_WIDTH * 2,
                        EXT_DISPLAY_HEIGHT,
                    ),
                    vec![EXT_WORKSPACE_ID],
                )
                .with_config(tabs_config(mode));
            harness.pump_frames(20);

            let display = display_entity(&mut harness, TEST_DISPLAY_ID);
            let other_display = display_entity(&mut harness, EXT_DISPLAY_ID);
            let mut same_display_strips = strips_on_display(&mut harness, display);
            same_display_strips.sort_by_key(|(_, space_id)| *space_id);
            let other_display_strips = strips_on_display(&mut harness, other_display);
            assert_eq!(same_display_strips.len(), 2);
            assert_eq!(other_display_strips.len(), 1);

            remove_active_workspace_markers(&mut harness);
            harness
                .world()
                .run_system_once(diagnose_active_column_tabs)
                .expect("failure diagnostics must publish");
            let snapshot = harness
                .world()
                .resource::<ColumnTabsDiagnostics>()
                .snapshot
                .clone()
                .expect("failure snapshot");
            assert_eq!(snapshot.status, ColumnTabsStatus::ActiveWorkspaceMissing);
            assert_eq!(snapshot.display, Some(display));
            assert_eq!(snapshot.strip, None);

            let expected_mode = mode.as_str();
            let before = inspection_state(&mut harness);
            for (_, space_id) in &same_display_strips {
                let presentation = projection_presentation(&mut harness, *space_id);
                assert_eq!(presentation["default_mode"], expected_mode);
                assert_eq!(presentation["status"], "active_workspace_missing");
                assert_eq!(presentation["display_id"], TEST_DISPLAY_ID);
                assert!(presentation["strip_id"].is_null());
                assert_eq!(presentation["columns"], serde_json::json!([]));
            }
            let other_presentation =
                projection_presentation(&mut harness, other_display_strips[0].1);
            assert!(other_presentation.is_null());
            assert_eq!(
                inspection_state(&mut harness),
                before,
                "projection must preserve the failure snapshot, strips, and displays"
            );
        }
    }

    #[test]
    fn tabs_presentation_without_snapshot_is_unobserved_only_for_the_active_strip() {
        let mut harness = TestHarness::new()
            .with_windows(1)
            .with_display(
                TEST_DISPLAY_ID,
                bevy::math::IRect::new(
                    0,
                    0,
                    crate::tests::TEST_DISPLAY_WIDTH,
                    crate::tests::TEST_DISPLAY_HEIGHT,
                ),
                vec![TEST_WORKSPACE_ID, TEST_WORKSPACE_ID + 1],
            )
            .with_config(tabs_config(ColumnDefaultMode::Auto));
        harness.pump_frames(20);

        let display = display_entity(&mut harness, TEST_DISPLAY_ID);
        let mut spaces = strips_on_display(&mut harness, display);
        spaces.sort_by_key(|(_, space_id)| *space_id);
        assert_eq!(spaces.len(), 2);
        let active_space_id = {
            let world = harness.world();
            let mut query = world.query::<(Entity, &LayoutStrip, Has<ActiveWorkspaceMarker>)>();
            query
                .iter(world)
                .find_map(|(_, strip, active)| active.then_some(strip.id()))
                .expect("fixture active strip")
        };
        let inactive_space_id = spaces
            .iter()
            .find_map(|(_, space_id)| (*space_id != active_space_id).then_some(*space_id))
            .expect("fixture inactive strip");
        harness
            .world()
            .resource_mut::<ColumnTabsDiagnostics>()
            .snapshot = None;

        let before = inspection_state(&mut harness);
        let active = projection_presentation(&mut harness, active_space_id);
        assert_eq!(active["default_mode"], "auto");
        assert_eq!(active["status"], "unobserved");
        assert_eq!(active["display_id"], TEST_DISPLAY_ID);
        assert_eq!(active["strip_id"], active_space_id);
        assert_eq!(active["columns"], serde_json::json!([]));
        let inactive = projection_presentation(&mut harness, inactive_space_id);
        assert!(inactive.is_null());
        assert_eq!(
            inspection_state(&mut harness),
            before,
            "an unobserved projection must preserve the empty snapshot and retained entities"
        );
    }

    #[test]
    fn tabs_presentation_handles_empty_columns_items_and_members_without_panicking() {
        let mut harness = TestHarness::new()
            .with_windows(1)
            .with_config(tabs_config(ColumnDefaultMode::Auto));
        harness.pump_frames(20);
        let baseline = harness
            .world()
            .resource::<ColumnTabsDiagnostics>()
            .snapshot
            .clone()
            .expect("diagnostic snapshot");
        assert!(!baseline.columns.is_empty());
        let space_id = {
            let world = harness.world();
            let mut query = world.query::<(Entity, &LayoutStrip, Has<ActiveWorkspaceMarker>)>();
            query
                .iter(world)
                .find_map(|(_, strip, active)| active.then_some(strip.id()))
                .expect("fixture active strip")
        };

        let mut empty_columns = baseline.clone();
        empty_columns.columns.clear();
        harness
            .world()
            .resource_mut::<ColumnTabsDiagnostics>()
            .snapshot = Some(empty_columns);
        let before = inspection_state(&mut harness);
        let presentation = projection_presentation(&mut harness, space_id);
        assert_eq!(presentation["columns"], serde_json::json!([]));
        assert_eq!(inspection_state(&mut harness), before);

        let mut empty_items = baseline.clone();
        for column in &mut empty_items.columns {
            column.items.clear();
        }
        let column_count = empty_items.columns.len();
        harness
            .world()
            .resource_mut::<ColumnTabsDiagnostics>()
            .snapshot = Some(empty_items);
        let before = inspection_state(&mut harness);
        let presentation = projection_presentation(&mut harness, space_id);
        let columns = presentation["columns"].as_array().expect("columns array");
        assert_eq!(columns.len(), column_count);
        assert!(
            columns
                .iter()
                .all(|column| column["items"] == serde_json::json!([]))
        );
        assert_eq!(inspection_state(&mut harness), before);

        let mut empty_members = baseline;
        let (column_index, item_index) = empty_members
            .columns
            .iter()
            .enumerate()
            .find_map(|(column_index, column)| {
                column
                    .items
                    .iter()
                    .position(|item| !item.members.is_empty())
                    .map(|item_index| (column_index, item_index))
            })
            .expect("fixture diagnostic item members");
        empty_members.columns[column_index].items[item_index]
            .members
            .clear();
        harness
            .world()
            .resource_mut::<ColumnTabsDiagnostics>()
            .snapshot = Some(empty_members);
        let before = inspection_state(&mut harness);
        let presentation = projection_presentation(&mut harness, space_id);
        assert_eq!(
            presentation["columns"][column_index]["items"][item_index]["members"],
            serde_json::json!([])
        );
        assert_eq!(inspection_state(&mut harness), before);
    }

    #[test]
    fn window_detail_reports_the_last_membership_attempt() {
        let mut harness = crate::tests::TestHarness::new().with_windows(2);
        harness.pump_frames(10);
        let entity = crate::tests::find_window_entity(1, harness.world());
        harness.world().entity_mut(entity).insert((
            crate::ecs::native_space::SpaceMoveAttempt {
                target_space_id: crate::tests::TEST_WORKSPACE_ID + 1,
                result: crate::ecs::native_space::SpaceMoveResult::Refused(
                    "capability_unavailable".into(),
                ),
            },
            crate::ecs::native_space::DeclaredSpace {
                target: Some(crate::tests::TEST_WORKSPACE_ID),
                observed: Some(crate::tests::TEST_WORKSPACE_ID + 1),
                repairs: vec![crate::ecs::native_space::SpaceRepair {
                    from: Some(crate::tests::TEST_WORKSPACE_ID + 1),
                    to: Some(crate::tests::TEST_WORKSPACE_ID),
                    reason: "target_space_destroyed",
                }],
            },
        ));

        let mut request = ReadRequest::detail(Resource::Window, Source::Spool, Some(1));
        request.show = vec!["membership".into()];
        let report = harness
            .world()
            .run_system_once_with(super::collect, request)
            .unwrap();

        assert_eq!(report.data["membership"]["attempt"]["result"], "refused");
        assert_eq!(
            report.data["membership"]["attempt"]["code"],
            "capability_unavailable"
        );
        assert_eq!(
            report.data["membership"]["attempt"]["target_space_id"],
            crate::tests::TEST_WORKSPACE_ID + 1
        );
        assert_eq!(
            report.data["membership"]["declared"],
            crate::tests::TEST_WORKSPACE_ID
        );
        assert_eq!(
            report.data["membership"]["observed"],
            crate::tests::TEST_WORKSPACE_ID + 1
        );
        assert_eq!(
            report.data["membership"]["repairs"][0]["reason"],
            "target_space_destroyed"
        );
    }

    #[test]
    fn geometry_detail_reads_retained_state_and_preserves_focus() {
        let mut harness = crate::tests::TestHarness::new().with_windows(2);
        harness.pump_frames(10);
        harness.mock_state.take_focus_requests();
        let mut request = ReadRequest::detail(Resource::Window, Source::Spool, Some(1));
        request.show = vec!["geometry.desired".into()];
        let native_reads = (
            harness.mock_state.display_observation_count(),
            harness.mock_state.workspace_membership_query_count(),
        );
        let report = harness
            .world()
            .run_system_once_with(super::collect, request)
            .unwrap();
        assert_eq!(report.data["identity"]["id"], 1);
        assert!(report.data["geometry"]["desired"].is_object());
        assert!(report.data.get("state").is_none());
        assert!(report.data.get("layout").is_none());
        assert!(harness.mock_state.take_focus_requests().is_empty());
        assert_eq!(
            (
                harness.mock_state.display_observation_count(),
                harness.mock_state.workspace_membership_query_count()
            ),
            native_reads
        );
    }

    /// Raw diagnostics keep every retained item, but the effective projection
    /// must use the same participant policy as runtime projection. An
    /// ordered-out sibling reserves no height and cannot create a false block.
    #[test]
    fn height_diagnostics_keep_ordered_out_items_raw_without_reserving_effective_height() {
        use crate::ecs::layout::LayoutStrip;
        use crate::tests::{TEST_WORKSPACE_ID, TestHarness, find_window_entity};
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(20);
        let first = find_window_entity(0, harness.world());
        let second = find_window_entity(1, harness.world());
        {
            let world = harness.world();
            let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
            strip.stack(second).unwrap();
            assert_eq!(strip.column_height_items(0).unwrap().len(), 2);
            assert!(strip.height_viewport().is_some());
        }
        harness.mock_state.update_window(1, |window| {
            window.published = false;
            window.ordered_out = true;
            window.visible = false;
        });
        harness.pump_frames(40);
        assert!(
            harness
                .world()
                .get::<super::WindowUnavailable>(second)
                .is_some_and(super::WindowUnavailable::excludes_from_layout_projection),
            "the sibling must be ordered out before the diagnostic is captured"
        );
        let viewport = {
            let world = harness.world();
            let strip = world.query::<&LayoutStrip>().single(world).unwrap();
            strip
                .height_viewport()
                .expect("a resolved display viewport")
        };
        let mut request = ReadRequest::detail(
            Resource::SpaceLayout,
            Source::Spool,
            Some(TEST_WORKSPACE_ID),
        );
        request.show = vec!["state".into(), "columns".into()];
        let report = harness
            .world()
            .run_system_once_with(super::collect, request)
            .unwrap();
        let columns = report.data["columns"].as_array().unwrap();
        let column = columns
            .iter()
            .find(|column| {
                column["height_items"]
                    .as_array()
                    .is_some_and(|items| items.len() == 2)
            })
            .expect("the stacked column keeps both raw height items");
        assert_eq!(
            column["height_items"].as_array().unwrap().len(),
            2,
            "raw diagnostics must keep the ordered-out item"
        );
        let projection = column["height_projection"]
            .as_array()
            .expect("an ordered-out sibling cannot make the projection infeasible");
        assert_eq!(
            projection.len(),
            1,
            "only the participating item reserves effective height"
        );
        assert_eq!(
            projection[0]["id"], column["height_items"][0]["id"],
            "the effective projection must identify its item"
        );
        assert_eq!(projection[0]["effective"], viewport);
        assert_eq!(
            projection[0]["constrained"], false,
            "a single participant fills the viewport without a minimum"
        );
        let _ = (first, second);
    }

    fn enabled_space_control_config() -> crate::config::Config {
        (
            crate::config::MainOptions {
                experimental_space_control: Some(true),
                ..Default::default()
            },
            vec![],
        )
            .into()
    }

    /// The report publishes the effective capability, not the configuration
    /// alone: with Space control configured on but the platform capability
    /// unavailable, every leaf is false. A config-only report would say true.
    #[test]
    fn session_report_publishes_effective_space_control_capabilities() {
        let mut harness =
            crate::tests::TestHarness::new().with_config(enabled_space_control_config());
        harness.pump_frames(5);
        let report = harness
            .world()
            .run_system_once_with(
                super::collect,
                ReadRequest::detail(Resource::Session, Source::Spool, None),
            )
            .unwrap();
        let capabilities = &report.data["capabilities"];
        assert_eq!(capabilities["space_control"]["move_windows"], false);
        assert_eq!(capabilities["space_control"]["focus"], false);
        assert_eq!(capabilities["space_control"]["create"], false);
        assert_eq!(capabilities["space_control"]["delete"], false);
        assert!(
            capabilities.get("space_control_enabled").is_none(),
            "the config-only boolean must be gone"
        );
        assert!(
            capabilities.get("native").is_none(),
            "the placeholder native leaf must be gone"
        );
    }

    /// The report and the state snapshot are the same effective answer, field
    /// for field.
    #[test]
    fn session_report_space_control_matches_the_query_state_snapshot() {
        let mut harness =
            crate::tests::TestHarness::new().with_config(enabled_space_control_config());
        harness.mock_state.enable_native_space_control();
        harness.pump_frames(5);
        let report = harness
            .world()
            .run_system_once_with(
                super::collect,
                ReadRequest::detail(Resource::Session, Source::Spool, None),
            )
            .unwrap();
        let state = harness
            .world()
            .run_system_once(|state: crate::ecs::state::QueryStateParams| state.extract())
            .unwrap()
            .unwrap();
        let reported = &report.data["capabilities"]["space_control"];
        assert_eq!(reported["move_windows"], state.capabilities.move_windows);
        assert_eq!(reported["focus"], state.capabilities.focus);
        assert_eq!(reported["create"], state.capabilities.create);
        assert_eq!(reported["delete"], state.capabilities.delete);
    }

    /// The retained resource is exactly the predicate the gates compute.
    #[test]
    fn published_space_control_equals_the_effective_predicate() {
        use crate::ecs::native_space::{SpaceControl, SpaceOperation};

        let mut harness =
            crate::tests::TestHarness::new().with_config(enabled_space_control_config());
        harness.mock_state.enable_native_space_control();
        harness.pump_frames(5);
        let world = harness.world();
        let published = *world.resource::<SpaceControl>();
        let effective = SpaceControl::effective(
            world.resource::<crate::config::Config>(),
            world.resource::<crate::manager::WindowManager>(),
        );
        assert_eq!(published.capabilities(), effective.capabilities());
        assert!(published.allows(SpaceOperation::Focus));
    }
}
