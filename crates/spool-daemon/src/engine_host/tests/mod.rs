use super::{
    EchoDecision, EngineHost, EngineHostDependencies, EngineUiPorts, FOCUS_READ_RETRY_LIMIT,
    GracefulRestoreRunner, INVISIBLE_AX_FOCUS_MESSAGE, LAYOUT_GEOMETRY_ECHO_BURST,
    LayoutGeometryEcho, NativePress, WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use crate::standin_host::{EngineStandIns, ManagedStandIns, SnapshotRuntime};
use spool_domain::SystemEvent;
use spool_domain::{
    BackdropPresenting, BackdropState, BackdropSurface, BackdropSurfaceKey, ContainerSwapOutcome,
    ContainerSwapRejection, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayFocusOutcome, DisplayId, DisplayInfo, EngineCommand, EngineCommandResult, EngineState,
    FloatingMoveOutcome, FocusCommand, FocusDirection, FocusOwner, GeometryOutcome,
    InteractionPresenting, KnownSpaceView, LayoutConfig, LiveWindow, ManualReconcileOutcome,
    PauseReason, Point, PointerCursor, PointerEvent, PointerOrigin, PointerReading, PointerWriting,
    ProcessId, ReadError, ReconcileGate, Rect, Rect as DomainRect, RescueOutcome, RuleAction,
    RuleApplication, RuleDecision, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, SlotDragState,
    SnapshotTarget, SpaceId, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    SpaceSwitching, SpaceType, SplitOrientation, StageManagerObservation, StageManagerObserving,
    StandIn, StandInContent, StandInControl, StandInControlCapabilities,
    StandInControlMenuPresentation, StandInControlState, StandInControlsPresentation,
    StandInPresenter, TitlePattern, Window, WindowClass, WindowFactChange, WindowFilterOptions,
    WindowId, WindowLayer, WindowLimits, WindowObservationFailure, WindowObserving, WindowReading,
    WindowRule, WindowScreenshot, WindowSnapshot, WindowSpaceMoveOutcome, WindowSpaceMoving,
    WindowWriteError, WindowWriting, frame_is_visible, is_offscreen,
};
use spool_testkit::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, RecordingDiagnostics, ScriptedDesktop,
    ScriptedDesktopState, ScriptedScenario, ScriptedWindowWriter,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod support;
use support::*;

mod commands;
mod commands_2;
mod commands_3;
mod commands_4;
mod commands_5;
mod commands_6;
mod commands_7;
mod commands_8;
mod control;
mod control_2;
mod control_3;
mod control_4;
mod display;
mod display_2;
mod display_3;
mod display_4;
mod drag;
mod drag_2;
mod drag_3;
mod drag_4;
mod drag_5;
mod handle;
mod handle_2;
mod handle_3;
mod handle_4;
mod maximize;
mod maximize_2;
mod maximize_3;
mod maximize_4;
mod maximize_5;
mod maximize_6;
mod rules;
mod rules_2;
mod rules_3;
mod rules_4;
mod rules_5;
mod space;
mod space_2;
mod space_3;
mod space_4;
mod space_5;
mod space_6;
mod space_7;
mod transition;
mod transition_2;
mod transition_3;
mod transition_4;
mod transition_5;
mod transition_6;
mod transition_7;
mod transition_8;
mod writes;
mod writes_2;
mod writes_3;
mod writes_4;
pub(crate) use commands::*;
pub(crate) use commands_2::*;
pub(crate) use commands_3::*;
pub(crate) use commands_4::*;
pub(crate) use commands_5::*;
pub(crate) use commands_6::*;
pub(crate) use commands_7::*;
pub(crate) use commands_8::*;
pub(crate) use control::*;
pub(crate) use control_2::*;
pub(crate) use control_3::*;
pub(crate) use control_4::*;
pub(crate) use display::*;
pub(crate) use display_2::*;
pub(crate) use display_3::*;
pub(crate) use display_4::*;
pub(crate) use drag::*;
pub(crate) use drag_2::*;
pub(crate) use drag_3::*;
pub(crate) use drag_4::*;
pub(crate) use drag_5::*;
pub(crate) use handle::*;
pub(crate) use handle_2::*;
pub(crate) use handle_3::*;
pub(crate) use handle_4::*;
pub(crate) use maximize::*;
pub(crate) use maximize_2::*;
pub(crate) use maximize_3::*;
pub(crate) use maximize_4::*;
pub(crate) use maximize_5::*;
pub(crate) use maximize_6::*;
pub(crate) use rules::*;
pub(crate) use rules_2::*;
pub(crate) use rules_3::*;
pub(crate) use rules_4::*;
pub(crate) use rules_5::*;
pub(crate) use space::*;
pub(crate) use space_2::*;
pub(crate) use space_3::*;
pub(crate) use space_4::*;
pub(crate) use space_5::*;
pub(crate) use space_6::*;
pub(crate) use space_7::*;
pub(crate) use transition::*;
pub(crate) use transition_2::*;
pub(crate) use transition_3::*;
pub(crate) use transition_4::*;
pub(crate) use transition_5::*;
pub(crate) use transition_6::*;
pub(crate) use transition_7::*;
pub(crate) use transition_8::*;
pub(crate) use writes::*;
pub(crate) use writes_2::*;
pub(crate) use writes_3::*;
pub(crate) use writes_4::*;

/// Ticket 05's event-storm defense: a reconcile with no geometry change calls
/// no stand-in present at all. The effect-skip keeps every window out of the
/// changed set, so the animation layer is zero-cost on a converged desktop.
#[test]
fn a_converged_manual_reconcile_presents_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins.presentations.borrow().is_empty(),
        "no geometry change, no cover: the changed set is empty"
    );
    assert!(standins.presented_windows().is_empty());
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| {
            write.kind != spool_testkit::ScriptedWriteKind::Park
                && write.kind != spool_testkit::ScriptedWriteKind::Place
        }),
        "no window movement either: {writes:?}"
    );
}

/// Reconcile only lays out the visible Spaces: a window on an invisible Space
/// is never covered, parked or written, even when its live frame is drifted.
///
/// The scripted desktop's own display-Space filter would hide that window
/// before the engine ever decides, so this test disables it: the window really
/// enters the pass and the engine's Visible Space boundary is what keeps it
/// untouched. The visible-Space arm is the control: the same drift there does
/// animate, so the invisible arm's silence is the engine's decision rather
/// than a harness that never looks at the window.
#[test]
fn a_manual_reconcile_leaves_an_invisible_spaces_window_untouched() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    {
        let mut state = desktop_state.borrow_mut();
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();

    // Drift the background Space's window: if it were laid out it would animate.
    drift_scripted_window(&desktop_state, WindowId(2), 80.0);
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != WindowId(2)),
        "an invisible Space's window gets no stand-in action: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "and no write: {:?}",
        writer.writes().borrow()
    );

    // Control arm: the same drift on a visible Space's window is laid out.
    // Ticket 04: the fitting correction rides the direct-write route — one
    // system-tween Place, no cover, no park (ADR-0044 §1).
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    desktop_state.borrow_mut().ignore_display_space_filter = true;
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();

    drift_scripted_window(&desktop_state, WindowId(2), -80.0);
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| {
            write.window_id == WindowId(2) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .collect();
    assert_eq!(
        places.len(),
        1,
        "a visible Space's drifted window writes once (control arm): {:?} writes {:?}",
        standins.presentations.borrow(),
        writes
    );
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "the fitting correction never parks: {writes:?}"
    );
    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != WindowId(2)),
        "the fitting correction never covers: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        host.layout_geometry_echoes[&WindowId(2)].exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
}

/// Item #131 Fix C's scope: a floating member's removal reflows nothing —
/// the chain keeps its shape — so the pass neither defers the fill nor
/// leaves a mark. The Background origin's instant semantics stay intact.
#[test]
fn a_floating_removal_in_a_background_pass_defers_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.add_floating_window(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(999)));
    host.on_tick();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a floating departure reflows nothing and marks nothing"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no cover for a floating departure: {:?}",
        standins.presentations.borrow()
    );
}

/// Item #131 Fix C's chain-membership scope: a window that was never a
/// tiling member (unknown to the chain, e.g. adopted-and-demoted) leaves no
/// deferred mark either — the chain did not shrink, so no survivor reflows.
#[test]
fn a_removal_of_a_window_outside_the_chain_defers_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    // Window 3 is adopted into the engine's roster but demoted to the
    // Floating Layer by a rule override: it occupies no chain slot. The
    // override needs one reconcile pass to move it out of the chain.
    desktop_state.borrow_mut().windows.push(scripted_window(3));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_tick();
    host.engine
        .set_rule_class_override(WindowId(3), WindowClass::Floating);
    host.on_window_fact(WindowFactChange::Vanished(WindowId(3)));
    host.on_tick();
    assert!(
        !current_view(&host.engine)
            .window_chain()
            .contains(WindowId(3)),
        "precondition: the demoted window holds no chain slot"
    );
    // The demotion pass itself shrank the chain (3 was a chain member when
    // the override landed) and began a survivor timeline; let it land so the
    // observations below are the departure's, not the demotion's.
    host.drain_transition_completions();
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(3));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(999)));
    host.on_tick();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a non-chain departure reflows no survivor and marks nothing"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no cover for a non-chain departure: {:?}",
        standins.presentations.borrow()
    );
}

#[test]
fn corrupt_profile_store_uses_defaults_reports_diagnostics_and_still_starts() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-corrupt-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, br#"{"spaces":{"1":[2.0]}}"#).unwrap();
    let scenario = scripted_scenario(&[1, 2]);
    let diagnostics = scenario.diagnostics.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .slot_profile()
            .ratio(0),
        spool_domain::DEFAULT_SLOT_RATIO
    );
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "slot profile store invalid; using defaults"
    }));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn dump_snapshot_groups_tiling_and_floating_windows_without_live_reads() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    world.borrow_mut().writes = 0;
    world.borrow_mut().live_read_ids.clear();
    world.borrow_mut().reads = 0;
    world.borrow_mut().limits_reads = 0;

    let snapshot = host.dump_snapshot();

    assert_eq!(snapshot.schema, spool_ipc::RPC_SCHEMA);
    assert_eq!(snapshot.displays.len(), 1);
    let windows = &snapshot.displays[0].spaces[0].windows;
    assert_eq!(windows.len(), 3);
    assert!(windows[0].slot.is_some());
    assert!(windows[1].slot.is_some());
    assert_eq!(windows[2].layer, spool_ipc::DumpLayer::Floating);
    assert_eq!(windows[2].window_id, 3);
    assert!(windows[2].focused);
    assert!(windows[2].onscreen);
    assert_eq!(windows[2].visible, Some(true));
    assert!(
        windows[2].layout.is_none(),
        "a new float has no remembered layout yet"
    );
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
    assert_eq!(world.borrow().reads, 0);
    assert_eq!(world.borrow().limits_reads, 0);
    assert_eq!(world.borrow().writes, 0);
}

/// `kCGWindowIsOnscreen` is not Space-scoped: WindowServer can report a window
/// as on screen while the display shows a different Space. The dump must not
/// turn that into `visible`.
#[test]
fn dump_does_not_mark_a_window_on_another_space_as_visible() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(world.borrow().windows[0].window.is_on_screen);

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert!(
        window.onscreen,
        "the Space-independent WindowServer fact stays readable: {window:?}"
    );
    assert_eq!(
        window.visible,
        Some(false),
        "a window on another Space is not visible here: {window:?}"
    );
}

/// The dump groups every Space under the display that owns it, using the same
/// rule as presentation and restore (ADR-0035). `left` only lists Space 7 next
/// to the Space it shows; `right` shows Space 7 and is active. The deleted
/// "first display that lists it" scan put Space 7 under `left`.
#[test]
fn dump_groups_a_shared_space_under_the_display_that_owns_it() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(8), SpaceId(7));
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[0].is_active = false;
    displays[1].is_active = true;
    world.borrow_mut().displays = displays;
    host.start();

    let snapshot = host.dump_snapshot();
    let spaces_on = |display_id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == display_id)
            .map(|display| {
                display
                    .spaces
                    .iter()
                    .map(|space| space.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| panic!("no dump for {display_id}"))
    };
    assert_eq!(spaces_on("left"), vec![8]);
    assert_eq!(
        spaces_on("right"),
        vec![7],
        "the display showing Space 7 owns it"
    );
}

/// Two fake displays show one Space each, and `left` also lists a full-screen
/// Space it is not showing. The dump must name the owner, the per-display
/// current Space, the Space kind and the ownership tier, and every window must
/// repeat the same facts.
#[test]
fn dump_reports_two_display_ownership_current_kind_and_live_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].is_active = true;
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    world.borrow_mut().displays = displays;
    host.start();

    let snapshot = host.dump_snapshot();
    assert!(snapshot.displays_readable);
    assert!(snapshot.unowned_spaces.is_empty(), "{snapshot:?}");

    let display = |id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == id)
            .unwrap_or_else(|| panic!("no dump for {id}"))
    };
    fn find_space(display: &spool_ipc::DumpDisplay, id: u64) -> &spool_ipc::DumpSpace {
        display
            .spaces
            .iter()
            .find(|space| space.id == id)
            .unwrap_or_else(|| panic!("no Space #{id} under {}", display.display_id))
    }

    let left = display("left");
    assert_eq!(
        left.spaces.iter().map(|space| space.id).collect::<Vec<_>>(),
        vec![7, 9]
    );
    let seven = find_space(left, 7);
    assert!(seven.current, "left is showing Space 7: {seven:?}");
    assert!(seven.engine_current, "{seven:?}");
    assert_eq!(seven.display_id.as_deref(), Some("left"));
    assert_eq!(seven.kind, Some(spool_ipc::DumpSpaceKind::UserDesktop));
    assert_eq!(seven.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));

    let fullscreen = find_space(left, 9);
    assert!(!fullscreen.current, "{fullscreen:?}");
    assert!(!fullscreen.engine_current, "{fullscreen:?}");
    assert_eq!(
        fullscreen.kind,
        Some(spool_ipc::DumpSpaceKind::FullscreenApp),
        "the full-screen Space is marked even when it is not current"
    );
    assert_eq!(
        fullscreen.owner_rule,
        Some(spool_ipc::DumpOwnerRule::ListedOnly),
        "no display shows Space 9, so inventory order owns it"
    );

    let right = display("right");
    let eight = find_space(right, 8);
    assert!(eight.current, "right is showing Space 8: {eight:?}");
    assert!(
        !eight.engine_current,
        "the engine's current Space is still 7: {eight:?}"
    );
    assert_eq!(eight.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));

    let window = seven
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 is managed in Space 7");
    assert_eq!(window.space_id, 7);
    assert_eq!(window.display_id.as_deref(), Some("left"));
    assert_eq!(window.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));
    assert_eq!(
        window.live_spaces,
        Some(vec![7]),
        "a readable live attribution is reported"
    );
}

/// A Known Space the display inventory no longer lists is reported as unowned
/// with its windows, not silently attached to the active display.
#[test]
fn dump_reports_a_known_space_no_display_lists_as_unowned() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(77), SpaceId(8));
    displays.truncate(1);
    world.borrow_mut().displays = displays;

    let snapshot = host.dump_snapshot();
    let unowned = snapshot
        .unowned_spaces
        .iter()
        .find(|space| space.id == 7)
        .unwrap_or_else(|| panic!("Space 7 is reported as unowned: {snapshot:?}"));
    assert!(unowned.display_id.is_none(), "{unowned:?}");
    assert!(unowned.kind.is_none(), "the kind is unknown, not desktop");
    assert!(unowned.owner_rule.is_none());
    assert!(!unowned.current);
    assert!(
        unowned.windows.iter().any(|window| window.window_id == 1),
        "its windows stay visible under the unowned Space"
    );
    assert!(
        unowned
            .windows
            .iter()
            .all(|window| window.display_id.is_none()),
        "no window claims a guessed display"
    );
}

/// A failed display read is `displays_readable = false`, not an empty machine.
#[test]
fn dump_says_the_display_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_displays = true;

    let snapshot = host.dump_snapshot();
    assert!(!snapshot.displays_readable);
    assert!(snapshot.displays.is_empty());
    assert!(
        snapshot.unowned_spaces.iter().any(|space| space.id == 7),
        "known Spaces survive an unreadable inventory: {snapshot:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "dump display inventory unreadable"
        }),
        "the dump records why the display list is empty"
    );
}

/// One display's unreadable Space inventory is stated on that display, not
/// rendered as a display that lists no Space.
#[test]
fn dump_marks_a_display_with_an_unreadable_space_inventory() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].spaces = None;
    world.borrow_mut().displays = displays;

    let snapshot = host.dump_snapshot();
    let left = snapshot
        .displays
        .iter()
        .find(|display| display.display_id == "left")
        .unwrap();
    assert!(!left.spaces_readable, "{left:?}");
    let seven = left
        .spaces
        .iter()
        .find(|space| space.id == 7)
        .expect("the known current Space is still reported");
    assert!(
        seven.kind.is_none(),
        "an unreadable inventory cannot claim the Space kind: {seven:?}"
    );
    assert!(
        seven.current,
        "the display still shows Space 7 even when its inventory is unreadable"
    );
}

/// An unreadable Space membership is `unknown`, never a default `yes` or a
/// silent `no`; the dump records one diagnostic for the episode.
#[test]
fn dump_reports_unknown_visibility_when_space_membership_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert_eq!(window.visible, None, "{window:?}");
    assert_eq!(
        window.live_spaces, None,
        "an unreadable live Space attribution is null, not guessed: {window:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "dump window Space membership unreadable"
        }),
        "the dump records why visibility is unknown"
    );
}

#[test]
fn dump_snapshot_marks_parked_windows_with_offscreen_coordinates() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    world.borrow_mut().live_read_ids.clear();
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let parked = rows
        .iter()
        .find(|window| window.window_id == 2)
        .expect("window 2 is parked behind the maximized target");
    assert!(parked.parked, "{parked:?}");
    assert!(
        parked
            .real
            .is_some_and(|frame| frame.x >= display.origin.x + display.size.width - 1.0),
        "the real frame reports its offscreen parking coordinates: {parked:?}"
    );
    assert!(parked.parked_frame.is_some(), "{parked:?}");
    assert!(parked.layout.is_some(), "{parked:?}");
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
}

/// Maximize's enter write invalidates the AX snapshot, so a dump taken right
/// after `entered` would otherwise report the old frame. The dump reads the
/// real frame from WindowServer bounds, which reflect the write immediately.
#[test]
fn dump_reports_the_maximized_frame_from_windowserver_bounds_before_ax_refreshes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    let snapshot = host.dump_snapshot();
    let target = snapshot.displays[0].spaces[0]
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("the maximized target is dumped");
    let real = target.real.expect("the dump reports the real frame");
    assert!(
        (real.x - display.origin.x).abs() <= 1.0
            && (real.y - display.origin.y).abs() <= 1.0
            && (real.width - display.size.width).abs() <= 2.0
            && (real.height - display.size.height).abs() <= 2.0,
        "the dump reports the frame the enter write landed, not the stale AX one: {real:?}"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the dump reads WindowServer bounds instead of waiting for an AX generation"
    );
}

#[test]
fn dump_snapshot_identifies_standin_proxies_and_their_real_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let proxied = rows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 has a stand-in proxy");
    assert!(proxied.standin, "{proxied:?}");
    assert_eq!(proxied.standin_real_window_id, Some(1));
    assert!(proxied.parked, "{proxied:?}");
    assert!(proxied.layout.is_some(), "{proxied:?}");
}

#[test]
fn unplugging_the_display_that_holds_a_parked_window_reanchors_it_to_a_remaining_edge() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let before = diagnostics.0.borrow().len();
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(parked, &[world.borrow().displays[1].visible_frame]),
        "the fixture parks the window outside the secondary display: {parked:?}"
    );

    // The user unplugs the secondary display. Its Space survives in the engine
    // (Spec §5.4 / Q12) but no display lists it any more, so the owner rule has
    // no answer and the active display has to anchor the parked frame.
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let main = world.borrow().displays[0].visible_frame;
    let after = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(after, &[main]),
        "the re-anchored park frame sits outside the remaining display: {after:?}"
    );
    assert_ne!(
        after, parked,
        "the frame was rewritten, not left on the gone edge"
    );
    assert_eq!(
        after.size, parked.size,
        "re-anchoring keeps the parked size"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "rescuing a parked window never changes its Known Space"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(2)],
        vec![SpaceId(9)],
        "the live Space membership is untouched: macOS owns it, not Spool"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).all(|event| {
            event.fields.get("window") != Some(&"2".to_string())
                || event.level != spool_domain::DiagnosticLevel::Error
        }),
        "a successful rescue is not diagnosed as a failure: {:?}",
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_parked_rescue_leaves_a_user_window_on_the_vanished_display_where_macos_put_it() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(20),
            kind: SpaceType::UserDesktop,
        },
    ]);
    let user_frame = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        // Back to the primary display's own Space, and the user window lives on
        // a background Space of the secondary display: no display shows it, so
        // Spool never adopts it and no frame write of its own can happen.
        world.displays[0].current_space = Some(SpaceId(7));
        world.space = SpaceId(7);
        world.windows.push(live_window(WindowId(5)));
        world.spaces.insert(WindowId(5), vec![SpaceId(20)]);
        world.frames.insert(WindowId(5), user_frame);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(5))
            .unwrap()
            .frame = Some(user_frame);
    }
    assert!(!host.engine.parks_real_window(WindowId(5)));
    assert_eq!(host.engine.window_space(WindowId(5)), None);

    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(5)],
        user_frame,
        "the hot-plug rescue must not write a window it did not park (Spec §5.1)"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(5)],
        vec![SpaceId(20)],
        "the vanished display's window keeps the Space macOS gave it"
    );
    assert_eq!(host.engine.window_space(WindowId(5)), None);
}

#[test]
fn a_parked_window_still_outside_a_current_display_is_not_rewritten() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    let writes = world.borrow().writes;

    // The display list changes but the secondary display is still there: the
    // park edge belongs to a live display, so nothing is written.
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes,
        "a park frame that still sits outside a current display needs no write"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "the parked frame is untouched"
    );
}

#[test]
fn a_refused_parked_rescue_leaves_a_failure_diagnostic_and_keeps_the_old_frame() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "a refused write does not move the window"
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(before)
        .find(|event| event.message == "parked window rescue refused")
        .expect("a rescue that could not be written is not reported as success");
    assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
    assert_eq!(
        failure.fields.get("window"),
        Some(&"2".to_string()),
        "the diagnostic names the window that stayed offscreen"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the memory entry keeps the old parked frame so a later change retries it"
    );
}

#[test]
fn a_parked_rescue_that_cannot_read_the_display_inventory_retries_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().fail_displays = true;
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "an unreadable inventory is not 'nothing to rescue': no guess is written"
    );
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "the deferred retry leaves one diagnostic");

    // The next dirty tick retries without a new topology change. A repeated
    // failure inside the same episode does not repeat the line.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "one episode, one diagnostic");

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        is_offscreen(
            world.borrow().frames[&WindowId(2)],
            &[world.borrow().displays[0].visible_frame]
        ),
        "the retried rescue lands the window outside the remaining display"
    );
    assert_ne!(world.borrow().frames[&WindowId(2)], parked);
}

#[test]
fn scripted_desktop_uses_first_seen_order_not_snapshot_order_when_windows_return_together() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(1)]);

    desktop.state().borrow_mut().windows =
        vec![scripted_window(3), scripted_window(1), scripted_window(2)];
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "window 2's earlier firstSeenSeq outranks window 3 despite snapshot order [3, 2]"
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

fn assert_chain_geometry_matches_slots(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) {
    let display = host
        .target_display()
        .expect("fixture has a target display")
        .visible_frame;
    let view = current_view(&host.engine);
    let layouts = view.spine_tree().compute_layout(display);
    for (slot, window_id) in view.window_chain().window_ids().into_iter().enumerate() {
        let frame = host
            .desktop
            .live_window(window_id)
            .expect("scripted desktop reads succeed")
            .expect("window remains live")
            .frame
            .expect("fixture windows have frames");
        assert_eq!(
            frame,
            layouts[&spool_domain::spine_leaf_id(slot)],
            "{window_id:?} must accept its recomputed chain-slot geometry"
        );
    }
}

#[test]
fn toggling_a_tiled_window_to_floating_reflows_the_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(2)));
    let floating_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_eq!(view.window_chain().position(WindowId(4)), Some(2));
    assert!(view.floating_layer().contains(WindowId(2)));
    assert_eq!(
        host.desktop
            .live_window(WindowId(2))
            .unwrap()
            .unwrap()
            .frame,
        Some(floating_frame),
        "the floating window keeps its current frame"
    );
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn toggling_a_floating_window_back_to_tiling_restores_its_slot_or_appends() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(3)));

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(2));
    assert_chain_geometry_matches_slots(&host);

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    host.engine.remove_from_space(SpaceId(1), WindowId(1));
    host.engine.remove_from_space(SpaceId(1), WindowId(2));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(4), WindowId(3)],
        "a departure slot past the shortened chain appends at the tail"
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles() {
    let mut host = host();
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let status = host.engine_loop_status(spool_ipc::EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.0,
        completed_loops: 10,
        overrun_loops: 0,
        last_frame_milliseconds: 1.0,
        max_frame_milliseconds: 2.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    });

    assert_eq!(status.dirty_reason_counts.get("windowAppeared"), Some(&2));
    assert_eq!(status.dirty_reason_counts.get("windowVanished"), Some(&1));
    assert_eq!(status.completed_reconciles, 1);
}

#[test]
fn session_window_set_poll_ignores_auxiliary_layers_and_tiny_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    dock.window.cg_bounds = Some(Rect::new(0.0, 900.0, 1000.0, 180.0));
    let mut tiny = live_window(WindowId(10));
    tiny.window.cg_bounds = Some(Rect::new(10.0, 10.0, 40.0, 40.0));
    world.borrow_mut().windows.extend([dock, tiny]);

    host.poll_session_window_set();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "Dock/menu surfaces and sub-50pt helper windows are not tiling candidates"
    );
}

#[test]
fn session_window_set_poll_marks_only_real_collection_changes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the first real snapshot establishes a baseline mark")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
    host.poll_session_window_set();
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unchanged poll must stay idle"
    );

    world.borrow_mut().windows[0].window.is_on_screen = false;
    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("an on-screen membership change marks dirty")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
}

/// Adoption is decided by live Space membership: a window that belongs to the
/// inactive display's Visible Space joins that chain, and the engine's own
/// Space chain is untouched (§2.1, §2.3).
#[test]
fn a_new_window_joins_the_visible_space_its_live_membership_names() {
    let current = WindowId(41);
    let new_window = WindowId(42);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    world.borrow_mut().windows = vec![
        window_on_display(&displays[0], current),
        window_on_display(&displays[1], new_window),
    ];
    let first = world.borrow().windows[0].clone();
    let second = world.borrow().windows[1].clone();
    record_frames(&world, &first);
    record_frames(&world, &second);
    world.borrow_mut().spaces =
        HashMap::from([(current, vec![SpaceId(1)]), (new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    // Model the real platform: a display enumerates by CG bounds, not by Space
    // ownership, so both displays report both windows.
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(new_window),
        Some(SpaceId(2)),
        "the new window joins the Visible Space its live membership names"
    );
    assert_eq!(
        host.engine.window_space(current),
        Some(SpaceId(1)),
        "the pre-existing window keeps its own chain"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids()),
        Some(vec![current]),
        "the engine's Space chain is unchanged by the new window"
    );
    let restored = world.borrow().frames[&new_window];
    let right = world.borrow().displays[1].visible_frame;
    assert!(
        frame_contains_point(
            right,
            Point::new(restored.origin.x + 1.0, restored.origin.y + 1.0)
        ),
        "the new window is laid out on the display that owns its Space: {restored:?}"
    );
}

/// A window whose bounds straddle both displays is reported by both platform
/// enumerations. Live membership names one Space, so it must appear in exactly
/// one chain.
#[test]
fn a_cross_display_window_joins_only_one_visible_space_chain() {
    let straddling = WindowId(43);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let mut live = live_window(straddling);
    // 800..1400: overlaps the left frame and the right frame.
    live.window.cg_bounds = Some(Rect::new(800.0, 100.0, 600.0, 400.0));
    live.frame = live.window.cg_bounds;
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(straddling, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(straddling), Some(SpaceId(2)));
    assert!(
        !host.engine.contains_window_in_space(SpaceId(1), straddling),
        "both displays report the window, but only its live Space may hold it"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<WindowId>::new()
    );
}

/// A window on a Space no display shows is left to macOS: no chain, no
/// geometry, and a diagnostic that says why.
#[test]
fn a_window_on_an_invisible_space_is_not_adopted_and_is_diagnosed() {
    let hidden = WindowId(44);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = vec![single_display_with_spaces(1, 2)];
    let live = window_on_display(&displays[0], hidden);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(hidden, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let frame_before = world.borrow().frames[&hidden];

    host.start();

    assert_eq!(
        host.engine.window_space(hidden),
        None,
        "a background Space's window is not adopted by the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden],
        frame_before,
        "Spool does not move a window it did not adopt"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "adoption on an invisible Space writes no geometry"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&hidden.0.to_string())
        }),
        "the skipped window is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

/// An unreadable membership read is not evidence that the window has no Space
/// (ADR-0032). Geometry decides, and the diagnostic says it was a fallback.
#[test]
fn an_unreadable_membership_falls_back_to_geometry_and_says_so() {
    let fallback = WindowId(45);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], fallback);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(fallback, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world.borrow_mut().fail_spaces_for = Some(fallback);
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(fallback),
        Some(SpaceId(2)),
        "the window joins the Visible Space of the display whose bounds hold it"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window Space membership unreadable"
                && event.fields.get("window") == Some(&fallback.0.to_string())
                && event.fields.get("fallback") == Some(&"display geometry".into())
        }),
        "the fallback is labelled, not passed off as a membership fact: {:?}",
        diagnostics.0.borrow()
    );
}

/// Two passes over an unchanged owner must not move the window between chains
/// or write its geometry again.
#[test]
fn a_stable_owner_keeps_its_chain_and_geometry_across_passes() {
    let stable = WindowId(47);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], stable);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(stable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    host.start();
    let writes_after_start = world.borrow().writes;
    let frame_after_start = world.borrow().frames[&stable];

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        host.engine.window_space(stable),
        Some(SpaceId(2)),
        "a stable owner never flips between the two Visible Spaces"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<WindowId>::new()
    );
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "two more passes write nothing"
    );
    assert_eq!(world.borrow().frames[&stable], frame_after_start);
}

#[test]
fn empty_and_float_only_screens_publish_no_handles() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(45)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(45), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    placements.borrow_mut().clear();

    host.engine.add_floating_window(WindowId(45));
    host.sync_visible_spaces(false);

    assert_eq!(
        latest_placements(&placements, SpaceId(2)).len(),
        0,
        "a Space with only a floating window has no adjustable Split boundary"
    );
    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);
    assert_eq!(
        latest_placements(&placements, SpaceId(3)).len(),
        0,
        "an empty Visible Space has no adjustable Split boundary"
    );
    assert_eq!(
        latest_placements(&placements, SpaceId(1)).len(),
        1,
        "the screen with two tiled windows keeps its handle"
    );
}

#[test]
fn startup_builds_the_window_chain_in_snapshot_order_and_focuses_the_last_discovery() {
    let mut host = host();
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

/// A background application opening a window must not become the Focus Owner
/// just because it was inserted last. The same pass reads the system focus
/// after the layout, so the window the user is actually using keeps focus.
#[test]
fn membership_change_keeps_the_system_focus_owner_over_the_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    // Drain whatever the startup reconcile left behind so the assertion below
    // can only see a mark this pass produced.
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a newly appeared window must not steal focus from the system focus fact"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the adopted focus must be persistent state, not a correction left for another pass"
    );
}

/// The mirror case: when the system already focuses one of the new windows,
/// the pass must adopt that fact instead of the last-inserted derivation.
#[test]
fn membership_change_adopts_system_focus_that_already_moved_to_a_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(7)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(7)]);
        // Insertion order would focus the last discovery (4); the system
        // focus fact already names the first of the two new windows.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "the system focus fact wins over the last-inserted derivation"
    );
}

/// An unreadable focus fact during a membership change keeps the derived owner
/// and reuses the existing bounded retry and one-diagnostic contract.
#[test]
fn membership_change_with_unreadable_focus_keeps_the_owner_and_schedules_one_retry() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();
    let unreadable_reports = || {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count()
    };
    let reported_before = unreadable_reports();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().fail_focused_window = true;

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "an unreadable fact is not evidence that focus moved, so the owner is retained"
    );
    assert_eq!(
        unreadable_reports(),
        reported_before + 1,
        "one failure episode reports one diagnostic"
    );
    assert_eq!(
        host.focus_read_retries, 1,
        "the unreadable fact schedules exactly one bounded retry"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(1),
        "the retry is scheduled through the existing unreadable-focus reason"
    );
}

/// A vanished window's derived replacement must not beat the system focus fact
/// either: closing a window is a membership change like an appearance.
#[test]
fn membership_change_after_a_window_vanishes_adopts_the_system_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.retain(|live| live.id() != WindowId(1));
        world.spaces.remove(&WindowId(1));
        // The chain replacement would pick window 2; the system focus landed
        // on window 3.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "a vanished window's derived replacement must not beat the system focus fact"
    );
}

#[test]
fn stage_manager_pause_hides_ui_keeps_dirty_facts_and_resumes_with_one_reconcile() {
    let standins = RecordingEngineStandIns::default();
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins.clone()), Box::new(interaction.clone()));
    host.start();
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    let chain = current_view(&host.engine).spine_tree().all_window_ids();
    let profile = current_view(&host.engine).slot_profile().clone();
    let focus = host.engine.focus_owner();
    let floating = host.floating_order();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow_mut().reads = 0;
    world.borrow_mut().backdrop.clear();
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert!(host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));
    assert_eq!(*standins.dismiss_all_calls.borrow(), 1);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    assert!(
        !last_backdrop_has_drag_state(&world),
        "stage-manager pause must clear Slot Drag feedback"
    );
    assert!(
        !interaction.slot_handle_windows.borrow().is_empty(),
        "stage-manager pause keeps the resident Slot Drag Handles"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "clear-presentation"),
        "stage-manager pause clears layers and shape without destroying windows"
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "retain:0"),
        "stage-manager pause is not a retirement"
    );

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().writes, 0, "pause must not write windows");
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        chain
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);
    assert_eq!(host.engine.focus_owner(), focus);
    assert_eq!(host.floating_order(), floating);
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("pause retains dirty facts")
            .contains(spool_domain::DirtyReason::WindowVanished)
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Paused);
    assert_eq!(host.completed_reconciles, completed_before);

    let displaced = world
        .borrow()
        .frames
        .get(&WindowId(1))
        .copied()
        .expect("startup wrote the first window");
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            displaced.origin.x + 25.0,
            displaced.origin.y,
            displaced.size.width,
            displaced.size.height,
        ),
    );
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();
    assert!(host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before + 1);
    assert!(world.borrow().reads > 0);
    assert!(world.borrow().writes > 0);
}

#[test]
fn stage_manager_resume_does_not_override_a_user_disabled_tiling_intent() {
    let mut host = host();
    host.start();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();

    assert!(!host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before);
}

#[test]
fn stage_manager_read_failure_keeps_the_last_stable_pause_state_and_reports_it() {
    let (observation_tx, observation_rx) = mpsc::channel();
    let mut fake = FakeStageManager::default();
    fake.set_on_change(Some(Box::new(move |observation| {
        let _ = observation_tx.send(observation);
    })));
    let (mut host, _world, diagnostics) = host_with_state_components_and_stage_manager(
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(fake.clone()),
    );
    fake.set_state(Err("defaults unavailable".into()));
    host.start();
    assert_eq!(host.pause_reason(), None);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().any(|event| {
            event.message == "stage manager state unreadable"
                && event.fields.get("reason") == Some(&"defaults unavailable".into())
        }),
        "{events:?}"
    );
    drop(events);

    fake.set_state(Ok(true));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));

    fake.set_state(Ok(false));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), None);
}

#[test]
fn shutdown_while_stage_manager_is_paused_still_restores_once() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    let writes_before_shutdown = world.borrow().writes;

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(report.unrestored, 0);
    assert!(
        world.borrow().writes > writes_before_shutdown,
        "lifecycle restore is the explicit shutdown exception to paused layout writes"
    );
    assert!(!host.shutdown().restore_executed);
}

#[test]
fn manual_reconcile_corrects_geometry_before_returning_ran() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_id = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let expected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
    let displaced = Rect::new(
        expected.origin.x + 120.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), displaced);
    let writes_before = world.borrow().writes;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    assert_eq!(world.borrow().writes, writes_before + 1);
}

#[test]
fn manual_reconcile_on_a_converged_scripted_desktop_writes_nothing_and_preserves_chain_profile_and_focus()
 {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.32,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let chain_before = current_view(&host.engine).window_chain().clone();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let focus_before = host.engine.focus_owner();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(writer.writes().borrow().is_empty());
    assert_eq!(current_view(&host.engine).window_chain(), &chain_before);
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(host.engine.focus_owner(), focus_before);
}

#[test]
fn repeated_scripted_reconcile_has_zero_window_writes() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        writer.writes().borrow().is_empty(),
        "repeated reconcile must not rewrite windows already at their target frames"
    );
}

/// A pass that could not read the display inventory read no membership fact,
/// so it is not a completed reconcile. Counting it would tell the user the
/// engine had converged while it is still retrying (ADR-0032 constraint 3).
/// The stable display failure still must not leave a membership retry mark:
/// the display/Space event sources own it.
#[test]
fn a_tick_without_a_readable_display_inventory_does_not_count_a_completed_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read no membership fact is not a completed reconcile"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "visible display Spaces unreadable"),
        "the unreadable inventory is still diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stable display inventory failure must not schedule a membership retry"
    );
}

/// The complementary half: an unreadable membership read is a pass the engine
/// must retry, and it also must not count as completed.
#[test]
fn a_tick_with_unreadable_membership_facts_does_not_count_a_completed_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_windows = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass is not a completed reconcile"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "an unreadable membership read still schedules the retry"
    );

    world.borrow_mut().fail_windows = false;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles,
        completed_before + 1,
        "a readable pass counts"
    );
}

/// One Space's unreadable membership leaves the pass unfinished even though a
/// sibling Space was readable and still reconciled: the user must not be told
/// the whole pass converged, and the failed Space still owns the retry.
#[test]
fn a_tick_that_reads_only_some_visible_spaces_does_not_count_a_completed_reconcile() {
    let readable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(readable), live_window(unreadable)];
    world.borrow_mut().spaces =
        HashMap::from([(readable, vec![SpaceId(1)]), (unreadable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;
    let target = world.borrow().frames[&readable];

    world
        .borrow_mut()
        .frames
        .insert(readable, Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().fail_windows_for_display = Some(DisplayId("right".into()));
    host.on_window_fact(WindowFactChange::Vanished(unreadable));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read only some Spaces is not a completed reconcile"
    );
    assert_eq!(
        world.borrow().frames.get(&readable).copied(),
        Some(target),
        "the readable Space still reconciles its membership and layout"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "the unreadable Space still owns the retry"
    );
}

/// Manual Reconcile must not answer `ran` when the membership read failed.
/// The failed pass is deferred, not dropped: the scheduler keeps a retry mark
/// so the next engine loop re-reads through the snapshot gate, and the caller
/// is told the reconcile is retrying.
#[test]
fn manual_reconcile_retries_when_membership_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    // Displace a window so a completed reconcile would have to write it.
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_windows = true;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "an unreadable membership must not be reported as a completed reconcile"
    );
    assert_eq!(
        host.completed_reconciles, reconciles_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "no layout may run for a Space whose membership facts could not be read"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("an incomplete manual reconcile must schedule the retry");
    assert!(mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    world.borrow_mut().fail_windows = false;
    let retry_baseline = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, retry_baseline + 1);
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1" || event == "animated-write:1"),
        "the retry reconciles membership and writes the displaced window"
    );
}

/// A Manual Reconcile that cannot read the display inventory never read a
/// membership fact either: it reports `Retrying` and leaves the completion
/// count alone, without scheduling a membership retry the stable display
/// failure does not own.
#[test]
fn manual_reconcile_without_a_readable_display_inventory_stays_retrying_and_uncounted() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "a pass that read no membership fact did not finish"
    );
    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the stable display failure must not leave a membership retry mark"
    );
}

/// The RM-RECON-001 probe asserts that one Manual Reconcile request adds
/// exactly one completed reconcile. A manual pass therefore re-reads through
/// the snapshot gate inside the same request instead of leaving the retry for
/// the engine loop to count as another reconcile.
#[test]
fn manual_reconcile_rereads_membership_inside_the_request() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.engine).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(WindowId(1)).unwrap().0;
        layouts[&node_id]
    };
    let ensures_before = world.borrow().snapshot_ensures;
    {
        let mut world = world.borrow_mut();
        // The first bounded wait still sees the invalidated generation; the
        // next one publishes before the read.
        world.fail_windows_until_ensure_count = ensures_before + 2;
    }

    let reconciles_before = host.completed_reconciles;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.completed_reconciles,
        reconciles_before + 1,
        "the retry stays inside the one manual request"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 2,
        "the manual request re-reads instead of trusting the invalidated generation"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the successful re-read applies the displaced window at its target frame"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a manual re-read that succeeds must not leave an automatic retry mark"
    );
}

/// A Manual Reconcile whose first pass reads every fact it needs must stop
/// there: the bounded re-read exists only for an unfinished pass, so a healthy
/// request pays for exactly one snapshot generation.
#[test]
fn manual_reconcile_that_finishes_first_time_reads_one_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before = world.borrow().snapshot_commits;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 1,
        "a completed first pass must not spend a second bounded snapshot wait"
    );
    assert_eq!(
        world.borrow().snapshot_commits,
        commits_before + 1,
        "the request releases the one generation it read"
    );
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a completed manual reconcile leaves no retry mark"
    );
}

#[test]
fn manual_reconcile_keeps_layout_facts_of_an_unrelated_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some()
    );

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some()
        );
    }

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![WindowId(3), WindowId(4)],
        "Manual Reconcile must leave members of an unrelated Known Space alone"
    );
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some(),
            "Manual Reconcile must not clear an unrelated Known Space's layout facts"
        );
    }
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some(),
        "the current Known Space keeps its own layout facts"
    );
}

#[test]
fn window_facts_only_mark_dirty_until_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let reads = world.borrow().reads;
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        world.borrow().reads,
        reads,
        "the event itself must not reconcile"
    );
    host.on_tick();
    assert!(
        world.borrow().reads > reads,
        "the next tick runs the sync pass"
    );
}

#[test]
fn appeared_window_is_placed_from_a_single_live_read_before_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    let snapshot_reads_before = world.borrow().reads;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the appearance itself writes the window, without waiting for a tick"
    );
    assert_eq!(
        world.borrow().reads,
        snapshot_reads_before,
        "the fast path reads one named window, never the snapshot inventory"
    );
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .expect("the new window joins the current chain");
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the fast-path frame is exactly the chain's target for this window"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the settled pass is still scheduled as the correction"
    );
}

#[test]
fn the_settled_pass_after_a_fast_path_write_does_not_write_the_window_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    assert_eq!(writes_to_window(&world, window_id), 1);
    let writes_before_tick = world.borrow().writes;

    host.on_tick();

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the settled pass finds the window at the frame the fast path wrote"
    );
    // Neighbours still reflow: the single-window write does not pretend to
    // have moved the rest of the chain.
    assert!(
        world.borrow().writes > writes_before_tick,
        "the chain's other windows are written by the settled pass"
    );
}

#[test]
fn a_known_window_reannounced_as_appeared_is_not_written_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let writes_before = world.borrow().writes;

    // A Space change re-registers observation and announces the windows that
    // became enumerable, including ones already at their target.
    host.on_window_fact(WindowFactChange::Appeared(WindowId(1)));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "an already-placed window owes no fast-path write"
    );
}

#[test]
fn an_unreadable_appeared_window_defers_to_the_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_window_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a read failure never becomes a write attempt"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("appeared window fast path deferred")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the reconcile still owns the window"
    );

    world.borrow_mut().fail_live_window_for = None;
    host.on_tick();

    assert!(
        host.engine.contains_window_in_space(SpaceId(7), window_id),
        "the fallback reconcile still adopts the window"
    );
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the reconcile lands the same frame the fast path would have"
    );
}

#[test]
fn an_appeared_window_the_classifier_does_not_tile_is_never_written() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a floating window owes no tiled frame write"
    );
    assert!(
        host.engine.is_floating_container(window_id),
        "the same classification the reconcile would apply happened now"
    );
    assert!(
        !current_view(&host.engine)
            .window_chain()
            .contains(window_id),
        "a floating window never joins the Window Chain"
    );
}

#[test]
fn an_appeared_window_on_an_invisible_space_is_not_written() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(8)],
    );
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a window whose Space no display shows is left alone"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event
            .message
            .contains("window on a Space that is not visible")),
        "the skip is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn unreadable_membership_places_the_appeared_window_by_display_geometry() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_spaces_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the largest-overlap display is the geometry fallback"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("window Space membership unreadable")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_parked_from_its_live_limits() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    // A Slot this narrow cannot hold the application's minimum width, so the
    // settled pass would cover it with a stand-in and park the real window.
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );
    let display = host.target_display().unwrap().visible_frame;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the real window is parked instead of staying on its default frame: {parked:?}"
    );
    let view = current_view(&host.engine);
    let tree = view.spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    let container = tree.compute_layout(display)[&node];
    assert!(
        container.size.width < 900.0,
        "the fixture really is below the application's minimum"
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_covered_before_it_is_parked() {
    let stand_ins = RecordingEngineStandIns::default();
    let presentations = Rc::clone(&stand_ins.presentations);
    let registered = Rc::clone(&stand_ins.registered);
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(stand_ins));
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let presented = presentations
        .borrow()
        .iter()
        .find(|(window, _, _)| *window == window_id)
        .cloned();
    let (_, cover_rect, _) =
        presented.expect("the Slot is covered before the real window is parked");
    assert!(
        spool_domain::frame_is_visible(cover_rect, &[host.target_display().unwrap().visible_frame]),
        "the cover sits in the Slot, not at the offscreen park frame: {cover_rect:?}"
    );
    assert!(
        registered
            .borrow()
            .iter()
            .any(|(window, _)| *window == window_id),
        "the cover is registered for a snapshot, as a settled pass would"
    );
    // Cover first, park second: a park before the cover would expose the Slot.
    assert!(
        presentations
            .borrow()
            .iter()
            .any(|(window, _, _)| *window == window_id),
        "the cover was presented in the same call as the park"
    );
}

#[test]
fn the_fast_path_judges_geometry_by_windowserver_bounds_not_the_ax_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    // Accessibility already echoes the frame Spool is about to ask for, while
    // the compositor still shows the application's default frame. Judging by
    // the AX frame would conclude "already in place" and skip the write the
    // user needs; the WindowServer bounds are what the decision must use.
    //
    // The target is computed from the chain the fast path will create, so it
    // is the frame the write is about to request.
    let display = host.target_display().unwrap().visible_frame;
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    {
        let mut world = world.borrow_mut();
        world
            .windows
            .iter_mut()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame = Some(expected_target_frame(&host.engine, window_id, display));
        world.frames.insert(window_id, default_frame);
        world.window_server_frames.insert(window_id, default_frame);
    }
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the stale AX echo must not make the compositor's default frame look placed"
    );
}

#[test]
fn the_fast_path_runs_without_waiting_for_a_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A whole-session capture is outstanding: every generation-gated read
    // fails until a caller waits, which is the 1.1s tail this path exists to
    // bypass. The fast path must still place the window.
    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the fast path never waits for the snapshot generation"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the window is placed while the generation is still invalidated"
    );
}

#[test]
fn external_geometry_membership_and_system_events_each_mark_dirty() {
    let (mut host, _world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    for (fact, reason) in [
        (
            WindowFactChange::Moved(WindowId(1)),
            spool_domain::DirtyReason::WindowMoved,
        ),
        (
            WindowFactChange::Resized(WindowId(2)),
            spool_domain::DirtyReason::WindowResized,
        ),
        (
            WindowFactChange::Appeared(WindowId(3)),
            spool_domain::DirtyReason::WindowAppeared,
        ),
        (
            WindowFactChange::Vanished(WindowId(3)),
            spool_domain::DirtyReason::WindowVanished,
        ),
    ] {
        host.on_window_fact(fact);
        assert!(
            host.scheduler
                .take_for_tick()
                .is_some_and(|mark| mark.contains(reason))
        );
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| { mark.contains(spool_domain::DirtyReason::SpaceChanged) })
    );
}

#[test]
fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    let space_one_tree = current_view(&host.engine).spine_tree().clone();

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4)]
    );

    let root = current_view(&host.engine)
        .spine_tree()
        .root()
        .unwrap()
        .clone();
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(5), vec![SpaceId(8)]);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        current_view(&host.engine).spine_tree().root().unwrap().id(),
        root.id()
    );
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(5)]
    );

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(current_view(&host.engine).spine_tree(), space_one_tree);
}

#[test]
fn reconcile_evicts_a_window_that_floats_in_a_background_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    // The window belongs to both Spaces, so the background Space keeps it in
    // its own membership. What reconcile must drop is the stale Floating Layer
    // entry: the window is showing in the current Space, not there.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7), SpaceId(8)]);
    host.start();
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1)]
    );

    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(1))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| layer.contains(WindowId(1)))
    );

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| !layer.contains(WindowId(1))),
        "a window reconciled into the current Known Space must not stay floating in a background one"
    );
    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), WindowId(1)),
        "the current Known Space keeps the window"
    );
}

#[test]
fn hidden_and_minimized_windows_release_their_slot_and_rejoin() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows[0].is_hidden = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_hidden = false;
    world.borrow_mut().windows[0].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_minimized = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );
}

#[test]
fn scripted_desktop_restores_multiple_windows_in_stable_first_seen_order() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    for index in [2, 1] {
        desktop.state().borrow_mut().windows[index].is_hidden = true;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = false;
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(4)]
    );

    for index in [1, 2] {
        desktop.state().borrow_mut().windows[index].is_hidden = false;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = true;
    }
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    let restored_activations = writer.writes().borrow()[writes_before_restore..]
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Activate)
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    assert_eq!(restored_activations, vec![WindowId(2), WindowId(3)]);
}

#[test]
fn unreadable_visible_window_does_not_prevent_adopting_readable_windows() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    host.start();

    let managed = host.engine.managed_window_ids();
    assert!(managed.contains(&WindowId(2)));
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window fact unreadable"
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn unreadable_space_membership_is_diagnosed_not_treated_as_empty() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1)),
        "a read failure is not evidence that the window left"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_a = spool_domain::ContainerNode::leaf(spool_domain::NodeId(101), WindowId(1));
    let leaf_b = spool_domain::ContainerNode::leaf(spool_domain::NodeId(102), WindowId(2));
    let root = spool_domain::ContainerNode::Split {
        id: spool_domain::NodeId(103),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.35, 0.65],
    };
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().tiled(root.clone()),
    );
    let imported_tree = current_view(&host.engine).spine_tree();
    let imported_leaf = imported_tree.find_leaf(WindowId(1)).unwrap().0;
    let initial_expected =
        imported_tree.compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&imported_leaf];
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            initial_expected.origin.x + 80.0,
            initial_expected.origin.y,
            initial_expected.size.width,
            initial_expected.size.height,
        ),
    );
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    let profile = current_view(&host.engine).slot_profile();
    assert!((profile.ratio(0) - 0.35).abs() < 1e-12);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .find_leaf(WindowId(3))
            .is_some()
    );
    let corrected_leaf = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let corrected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
    assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
}

#[test]
fn a_permanently_clamped_window_stops_being_rewritten_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x - 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    // Every application answer arrives as a new `Moved` fact, exactly like the
    // write's own echo does in production, so the engine keeps reconciling.
    for _ in 0..12 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    for _ in 0..5 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }

    assert_eq!(
        world.borrow().writes,
        writes_at_rest,
        "a settled clamp must not keep rewriting the same target"
    );
    let events = diagnostics.0.borrow();
    let terminals = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        terminals.len(),
        1,
        "the give-up is one terminal line, not one per pass: {events:?}"
    );
    assert_eq!(
        terminals[0].fields.get("giveUpReason").map(String::as_str),
        Some("application-clamped")
    );
    assert_eq!(
        terminals[0].fields.get("retryDecision").map(String::as_str),
        Some("stop")
    );
    assert_eq!(
        terminals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    let retries = events
        .iter()
        .filter(|event| event.message == "window frame not as requested on consecutive passes")
        .map(|event| {
            event
                .fields
                .get("retryStreak")
                .and_then(|streak| streak.parse::<usize>().ok())
                .expect("every retry names its streak")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        retries,
        (1..4).collect::<Vec<_>>(),
        "the streak is bounded by CLAMPED_RETRY_LIMIT and never reaches the 54 seen on the real machine"
    );
    assert!(
        events
            .iter()
            .filter(|event| event.message.contains("frame"))
            .all(
                |event| event.message != "window frame stays clamped after repeated writes"
                    || event.fields.get("retryDecision").map(String::as_str) == Some("stop")
            ),
        "no retry line follows the terminal one"
    );
}

#[test]
fn a_queued_manual_reconcile_also_rearms_a_clamped_window() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..8 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    // The user asks for a reconcile while a gesture gate is closed: the pass
    // runs on the next engine loop, and it must still be the user's request.
    host.set_gate(ReconcileGate::Dragging, false);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    world.borrow_mut().clamp_frames_to = None;
    host.set_gate(ReconcileGate::Dragging, true);
    host.on_tick();

    assert!(
        world.borrow().writes > writes_at_rest,
        "the queued manual reconcile rewrites the window the bound had silenced"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().all(|event| event.message
            != "window frame not as requested on consecutive passes"
            || event.fields.get("retryStreak").map(String::as_str) != Some("5")),
        "a re-armed window starts a fresh bounded episode: {events:?}"
    );
}

#[test]
fn manual_reconcile_corrects_geometry_after_a_transient_clamp() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..2 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame not as requested on consecutive passes"
    }));
    world.borrow_mut().clamp_frames_to = None;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().writes > writes);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}

#[test]
fn toggling_a_parked_window_to_floating_restores_it_and_dismisses_its_standin() {
    let (mut host, world, standins) = {
        let first = WindowId(1);
        let world = TestWorld {
            windows: vec![live_window(first)],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(first, Rect::new(20.0, 20.0, 1_500.0, 1_200.0))]),
            spaces: HashMap::from([(first, vec![SpaceId(7)])]),
            space: SpaceId(7),
            reads: 0,
            live_read_ids: Vec::new(),
            limits_reads: 0,
            writes: 0,
            interactive_writes: 0,
            fail_spaces_for: None,
            fail_live_window_for: None,
            fail_live_until_snapshot_ensured: false,
            fail_live_after_write_for: None,
            fail_displays: false,
            fail_displays_for_reads: Cell::new(0),
            fail_windows_for_display: None,
            fail_active_space: false,
            fail_windows: false,
            fail_windows_until_snapshot_ensured: false,
            fail_windows_until_ensure_count: 0,
            cg_inventory_readable: false,
            clamp_frames_to: None,
            reject_writes_for: None,
            reject_activation_for: None,
            vanish_activation_for: None,
            vanish_all_activations: false,
            reject_pointer_writes: false,
            ignore_space_filter_for_display_enumeration: false,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            backdrop_spaces: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            hit_test_order: Vec::new(),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            fail_focused_now: false,
            latest_focused: None,
            latest_window_facts: HashMap::new(),
            window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
            move_window_limit: None,
            window_move_memberships: None,
            window_move_requests: Vec::new(),
            space_switch_requests: Vec::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            activation_order: Vec::new(),
            switch_space_outcome: SpaceSwitchOutcome::Switched,
            snapshot_pending: false,
            snapshot_prepares: 0,
            snapshot_ensures: 0,
            snapshot_commits: 0,
            pinned_frames: None,
            bounds_reads: 0,
            ax_facts_missing: BTreeSet::new(),
            unlisted_windows: BTreeSet::new(),
            unlocatable_windows: BTreeSet::new(),
            off_space_writes: Vec::new(),
            window_server_frames: HashMap::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            reject_presses_for: None,
            closed: Vec::new(),
            events: Rc::new(RefCell::new(Vec::new())),
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let host = EngineHost::new(
            LayoutConfig::default(),
            EngineHostDependencies {
                desktop: TestDesktop(state.clone()),
                writer: TestWriter(state.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(standins.clone()),
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, standins)
    };

    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert!(host.engine.parks_real_window(WindowId(1)));

    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert!(!host.engine.parks_real_window(WindowId(1)));
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let restored_frame = world.borrow().frames.get(&WindowId(1)).copied().unwrap();
    assert!(
        restored_frame.origin.x < 100.0,
        "floating toggle must restore parked window onscreen: {restored_frame:?}"
    );
}

#[test]
fn rescue_skips_the_engines_own_parked_window_and_moves_a_genuine_orphan() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));

    let orphan = live_window(WindowId(9));
    world.borrow_mut().windows.push(orphan);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    // The orphan is on the visible Space: rescue may move it.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        Rect::new(999.0, 774.0, 2000.0, 1_493.927_125_506_073)
    );
    assert!(world.borrow().frames[&WindowId(9)].origin.x < 1000.0);
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn startup_runs_orphan_rescue_before_the_initial_layout() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    host.start();
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn rescue_reports_an_unreadable_frame_instead_of_claiming_nothing_to_do() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    let outcome = host.rescue();
    assert_eq!(outcome.scanned, 3);
    assert_eq!(outcome.unreadable(), 1);
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"9".to_string())
    }));
}

#[test]
fn graceful_restore_counts_each_refused_window_exactly_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
        world.reject_writes_for = Some(WindowId(2));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 1);
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .filter(|event| {
                event.level == spool_domain::DiagnosticLevel::Error
                    && event.fields.get("window") == Some(&"2".to_string())
            })
            .count(),
        1
    );
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn graceful_restore_observes_the_writes_it_made_through_a_pinned_snapshot() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
    }
    // Model the shutdown path pinning a generation before it restores: the
    // writes still land, but a readback through the pinned generation reports
    // the parked frames and every restored window is counted as unrestored.
    let pinned = world.borrow().frames.clone();
    world.borrow_mut().pinned_frames = Some(pinned);
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    for window_id in [WindowId(1), WindowId(2)] {
        let frame = world.borrow().frames[&window_id];
        assert!(
            frame_is_visible(frame, &[display]),
            "{window_id:?} is back on screen even though a generation was pinned first: {frame:?}"
        );
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// Accessibility can fail to describe a window the WindowServer still knows
/// about while the window is on the visible Space (the snapshot is scoped to
/// what it enumerated, the generation may be stale, or permission is partial).
/// Landing must come from the WindowServer: waiting for an AX snapshot that
/// never describes the window would report every restored window as unrestored.
#[test]
fn graceful_restore_lands_a_parked_window_without_a_readable_ax_frame() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    // The WindowServer still reports the frame while Accessibility describes
    // nothing, even though restore's Space scope admits the window.
    world.borrow_mut().ax_facts_missing.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(frame, &[display]),
        "the parked window is back on screen: {frame:?}"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// An application can accept a geometry write without updating its
/// Accessibility frame — a native full-screen transition owns the window while
/// the WindowServer already shows it on screen. Restore must judge the
/// user-visible WindowServer frame, not only the application's claim.
#[test]
fn graceful_restore_accepts_a_window_server_frame_the_application_did_not_report() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let on_screen = Rect::new(100.0, 100.0, 700.0, 500.0);
    {
        let mut world = world.borrow_mut();
        let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        world.ignore_writes = true;
        world.window_server_frames.insert(WindowId(1), on_screen);
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a window the WindowServer shows on screen must not be reported as unrestored"
    );
}

/// Accessibility can report no frame and an immovable window while the
/// WindowServer still knows it exists, even for a window restore's Space scope
/// admits. Restore must attempt it and report the failure instead of dropping
/// it silently and exiting with a clean status.
#[test]
fn graceful_restore_reports_a_parked_window_accessibility_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    {
        let mut world = world.borrow_mut();
        let parked = world.frames[&WindowId(1)];
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a parked window Accessibility cannot describe must be reported, not skipped"
    );
}

/// A managed window can be offscreen without this engine having parked it:
/// the user or another process moved it there before the daemon adopted it.
/// `plan` selects it from the WindowServer inventory, and restore must attempt
/// the write even when Accessibility cannot describe the window. Reading the
/// adapter's default `is_movable == false` as an application refusal skipped
/// the window and reported `unrestored: 0` while it stayed offscreen
/// (ADR-0032: a skipped write is not a success). RM-RESTORE-001 reproduces
/// this on the real machine: the probe parks the helper before the daemon
/// starts, `AXWindows` cannot enumerate the offscreen window, and `quit`
/// printed a clean exit with the window still at the parked frame.
#[test]
fn graceful_restore_restores_a_managed_offscreen_window_without_ax_facts() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        // `AXWindows` cannot enumerate an offscreen window either: only the
        // bounded off-Space locator can write it.
        world.unlisted_windows.insert(WindowId(1));
    }
    assert!(
        host.engine.parked_window_ids().is_empty(),
        "the window is offscreen without this engine having parked it"
    );
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let restored = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(restored, &[display]),
        "the managed offscreen window is back on screen: {restored:?}"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "restore used the locator that can write an unenumerated window"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// The same window with a write that is accepted but never lands. Restore must
/// count it and report it, never exit cleanly as if the window came back.
#[test]
fn graceful_restore_counts_a_managed_offscreen_window_whose_write_does_not_land() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.unlisted_windows.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window did not come back on screen"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a managed window that did not come back must be reported, not skipped"
    );
}

/// A minimized window is not restore's to move, but the shared snapshot can
/// stop describing it: `AXWindows` is scoped to the displayed Space's
/// on-screen windows, and a minimized window is not on-screen. Its AX fields
/// then sit at their defaults, so `is_minimized` reads false. Restore must ask
/// the window's owner directly before rewriting the frame — RM-RESTORE-001
/// caught this when the minimized boundary helper was moved to the centered
/// restore frame instead of being left alone. Leaving it alone is still not a
/// silent success: the skipped candidate is diagnosed and counted, so `quit`
/// cannot report a clean exit while a candidate window stays where it was
/// (ADR-0032 — a skipped write is not a success).
#[test]
fn graceful_restore_leaves_a_minimized_window_the_snapshot_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        // The application reports the window minimized; the snapshot cannot
        // enumerate it, so its AX defaults say otherwise.
        window.is_minimized = true;
        world.ax_facts_missing.insert(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "the skipped candidate is counted: the window stays where the application put it"
    );

    assert_eq!(
        world.borrow().writes,
        writes,
        "a minimized window must not be written"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a minimized window must keep the frame its application owns"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "the skip is diagnosed, not silent"
    );
}

#[test]
fn graceful_restore_includes_managed_floating_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(2));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), offscreen);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(offscreen);
        window.window.cg_bounds = Some(offscreen);
    }
    assert_eq!(host.graceful_restore(), 0);
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(2)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn hidden_and_minimized_managed_windows_are_not_restored() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        let hidden = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        hidden.is_hidden = true;
        hidden.frame = Some(Rect::new(2_000.0, 100.0, 500.0, 400.0));
        hidden.window.cg_bounds = hidden.frame;
        let minimized = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        minimized.is_minimized = true;
        minimized.frame = Some(Rect::new(2_100.0, 100.0, 500.0, 400.0));
        minimized.window.cg_bounds = minimized.frame;
        world
            .frames
            .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
        world
            .frames
            .insert(WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(
        host.graceful_restore(),
        2,
        "each skipped candidate is counted: the application keeps both windows out of the way"
    );
    let skipped = diagnostics.0.borrow()[before..]
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
        })
        .count();
    assert_eq!(skipped, 2, "each skip is diagnosed, not silent");
}

/// Leaves the active display on a Known Space that owns no window, so every
/// parked window of the engine belongs to a background Known Space.
///
/// The engine switch and the desktop's visible Space move together: restore
/// scopes its candidates to the Spaces the fake display currently shows, so a
/// test that only changed the engine would leave the display reporting the old
/// Space.
fn switch_to_an_empty_background_space(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    let mut world = world.borrow_mut();
    world.space = SpaceId(8);
    for display in &mut world.displays {
        display.current_space = Some(SpaceId(8));
    }
}

#[test]
fn rescue_skips_a_parked_window_that_belongs_to_a_background_known_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "a window parked by another Known Space is still this engine's own"
    );

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(1, 1, 0, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked_frame,
        "rescue must not move a window the engine parked in another Known Space"
    );
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

/// A parked window of a background Known Space is restored at quit, through
/// the adapter's off-Space locator. `AXWindows` cannot enumerate it (the window
/// is on a Space no display shows), so the ordinary write answers
/// `WindowNotFound`; the bounded locator finds the element and the frame write
/// is accepted without switching Spaces. Space membership is a read fact here:
/// the write must leave it exactly as it was.
#[test]
fn graceful_restore_restores_a_parked_window_of_a_background_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the parked window still belongs to the background Known Space"
    );
    // Model the production locators: AXWindows misses the window, the bounded
    // off-Space locator reaches it.
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        0,
        "a background-Space parked window is restored, not silently skipped"
    );

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the window was written through the off-Space locator"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        frame_is_visible(world.borrow().frames[&WindowId(1)], &[display]),
        "the parked window is back on screen"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(7)],
        "a frame write must not change the window's Space membership"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// `AXWindows` can miss a window that is on the visible Space too (a
/// multi-window application, a stale snapshot). The ordinary write answers
/// `WindowNotFound`; restore must ask the off-Space locator before counting the
/// window as unrestored.
#[test]
fn graceful_restore_uses_the_off_space_locator_when_axwindows_misses_a_visible_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let writes = world.borrow().writes;

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the locator must be the path that wrote the window"
    );
    assert!(
        world.borrow().writes > writes,
        "the ordinary attempt is made first and then falls back"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[display]
    ));
}

/// When neither locator can find the window, the restore is not a clean exit:
/// it counts as unrestored and the diagnostic names both the window and the
/// Space it belongs to. Reporting `WindowNotFound` here would claim the window
/// is gone, which the WindowServer frame contradicts.
#[test]
fn graceful_restore_counts_a_window_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    switch_to_an_empty_background_space(&mut host, &world);
    {
        let mut world = world.borrow_mut();
        world.unlisted_windows.insert(WindowId(1));
        world.unlocatable_windows.insert(WindowId(1));
    }
    let parked = world.borrow().frames[&WindowId(1)];
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window no locator can reach is unrestored, not a clean quit"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a failed lookup must not move the window"
    );
    let reported = diagnostics.0.borrow().iter().skip(before).any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"1".to_string())
            && event.fields.get("spaces") == Some(&"7".to_string())
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("off-Space AX token"))
    });
    assert!(
        reported,
        "the diagnostic must name the window, its Space and the failed locator"
    );
}

/// The restore target belongs to the display that owns the window's Space, not
/// to the active display. Centring a background-Space window on the wrong
/// display would leave it invisible the next time the user visits that Space.
#[test]
fn graceful_restore_centers_a_background_space_window_on_its_own_display() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let active = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let other = Rect::new(1000.0, 25.0, 800.0, 575.0);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![
            DisplayInfo {
                id: DisplayId("active".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: active,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(7)),
                name: "Active".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("other".into()),
                frame: Rect::new(1000.0, 0.0, 800.0, 600.0),
                visible_frame: other,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(9)),
                name: "Other".into(),
                is_active: false,
            },
        ];
        // The window lives on the other display's Space.
        world.spaces.insert(WindowId(1), vec![SpaceId(9)]);
        world.unlisted_windows.insert(WindowId(1));
    }

    assert_eq!(host.graceful_restore(), 0);

    let expected = spool_domain::centered(spool_domain::RESTORE_SIZE, other);
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected,
        "the window is centred on the display that owns its Space"
    );
    assert!(!spool_domain::frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[active]
    ));
}

/// ADR-0032: a failed Space read is a missing fact, not "the window belongs
/// nowhere". The window is left untouched, the failure is diagnosed, and the
/// skipped write is not reported as success.
#[test]
fn graceful_restore_leaves_a_window_alone_when_its_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
        world.fail_spaces_for = Some(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window that was not moved because its Space is unreadable is unrestored"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        offscreen,
        "an unreadable Space must not be written through"
    );
    assert_eq!(world.borrow().writes, writes);
    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window Space unreadable during restore"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "an unreadable Space membership must leave a diagnostic"
    );
}

/// Orphan rescue handles a genuine orphan parked offscreen on a background
/// Space the same way restore does: the frame is put back on the display that
/// owns that Space, through the bounded off-Space locator, and the Space
/// membership is untouched.
#[test]
fn rescue_restores_an_orphan_parked_in_a_background_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(
        outcome,
        RescueOutcome::new(2, 2, 1, 1),
        "the background-Space orphan is readable and is written through the off-Space locator"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(9)],
        "the orphan is reached through the off-Space locator, not the ordinary one"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        !is_offscreen(world.borrow().frames[&WindowId(9)], &[display]),
        "the orphan is back inside the display"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(9)],
        vec![SpaceId(8)],
        "rescue must not change the orphan's Space membership"
    );
}

/// A background-Space orphan neither locator can find is not silently
/// dropped: it stays put, the write counts as attempted-and-refused, and the
/// diagnostic names the window and its Space.
#[test]
fn rescue_counts_an_orphan_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
        world.unlocatable_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(9)],
        orphan_frame,
        "a failed lookup must not move the orphan"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"9".to_string())
            && event.fields.get("spaces") == Some(&"8".to_string())
    }));
}

#[test]
fn shutdown_restores_once_and_reuses_the_same_result() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    let first = host.shutdown();
    assert!(first.restore_executed);
    assert_eq!(first.unrestored, 0);
    let writes = world.borrow().writes;
    let diagnostics_after_first = diagnostics.0.borrow().len();
    let second = host.shutdown();
    assert!(!second.restore_executed);
    assert_eq!(second.unrestored, first.unrestored);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
}

/// A quit with an unreadable window inventory cannot claim a clean restore,
/// even when the engine has no parked windows to fall back on: the pass never
/// learned which managed windows still need moving. The failure must reach
/// `ShutdownReport`, which is the value the quit RPC hands to the CLI.
#[test]
fn shutdown_reports_an_unreadable_restore_inventory_as_incomplete() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        // Snapshot waits cannot rescue this generation: the inventory stays
        // invalid for the whole pass, the way it did in the 0.77s quit run.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert!(
        report.unrestored > 0,
        "an unreadable inventory must not produce a clean quit: {report:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "restore window enumeration failed"
                || event.message == "graceful restore incomplete"
        }),
        "the failure is visible in diagnostics as well as the RPC payload"
    );
}

#[test]
fn focus_command_activates_the_winner_and_presents_the_same_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2)))
    );

    host.execute(EngineCommand::Toggle);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
}

#[test]
fn disabled_backdrop_config_presents_no_focus_surface() {
    let zero_padding = spool_domain::LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: zero_padding,
            backdrop: spool_domain::BackdropConfig {
                enabled: false,
                ..spool_domain::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "backdrop.enabled = false must stop presenting even a focused tiling window"
    );
}

#[test]
fn focus_command_presents_tree_geometry_before_known_full_screen_coverage() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .expect("winner is a live window")
        .is_full_screen = true;

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "focus adoption must publish the new Focus Owner's tree geometry before coverage is known"
    );
}

#[test]
fn focus_command_presents_tree_geometry_while_snapshot_is_pending_and_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an invalidated snapshot and refused live read must not block tree placement"
    );
}

#[test]
fn focus_command_keeps_tree_geometry_when_coverage_fact_is_unknown() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an unknown coverage fact must not hide the new Focus Owner's bubble"
    );
}

#[test]
fn focus_command_hides_for_a_known_full_screen_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: None,
            is_full_screen: true,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a known full-screen fact must keep the border from being drawn"
    );
}

#[test]
fn focus_command_hides_for_a_known_screen_covering_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: false,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a remembered frame that covers the visible frame must count as coverage"
    );
}

#[test]
fn focus_command_uses_the_latest_remembered_coverage_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(Rect::new(0.0, 25.0, 400.0, 300.0)),
            is_full_screen: false,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Left,
        floating_entry: None,
    });
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "a newer non-covering fact must replace the earlier full-screen fact"
    );
}

#[test]
fn system_activation_adopts_background_focus_while_snapshot_is_pending() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "background focus facts must be adopted without waiting for a full snapshot"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the adopted focus before the snapshot gate opens"
    );
}

/// The click that activates an application must move the Focus Owner and the
/// backdrop in the same event turn, not on the next reconcile after a full AX
/// inventory capture. The snapshot generation still names the previous owner
/// here; only the live read names the clicked window.
#[test]
fn application_activation_adopts_the_live_focus_without_waiting_for_a_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().backdrop.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the live focus fact must be adopted in the event handler itself"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the live fact before any reconcile runs"
    );
}

/// The engine loop keeps calling the pending-snapshot fast path for as long as
/// the next generation is being captured. That path must not re-adopt the
/// previous application's retained fact and undo the live answer.
#[test]
fn a_live_focus_adoption_is_not_undone_by_a_stale_background_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().latest_focused = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    for _ in 0..3 {
        host.on_tick();
        assert_eq!(
            host.focused_window_id(),
            Some(WindowId(2)),
            "the retained fact must follow the live read, not revert to the old owner"
        );
    }
}

/// An unreadable live read must not steal focus; the reconcile the event
/// schedules still adopts the fresh fact.
#[test]
fn an_unreadable_live_focus_read_keeps_the_previous_owner_until_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_now = true;
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable live read is not evidence that focus moved"
    );

    world.borrow_mut().fail_focused_now = false;
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the reconcile that follows adopts the readable fact"
    );
}

#[test]
fn system_activation_without_a_background_focus_fact_keeps_the_previous_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unknown focus fact must never guess a new Focus Owner"
    );
}

#[test]
fn system_activation_fast_path_still_requeues_the_full_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::ApplicationActivated)
            .copied(),
        Some(1),
        "the early focus adoption must not consume the dirty mark"
    );

    assert!(
        !host.scheduler.dirty_reason_counts().is_empty(),
        "the clock must retain the dirty mark while the snapshot is pending"
    );
    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert!(
        world.borrow_mut().snapshot_commits > 0,
        "the next snapshot must run the full reconcile and commit"
    );
}

#[test]
fn background_focus_adoption_follows_a_changed_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(2)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "the early path must adopt the latest background focused fact"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(1)))
    );
}

#[test]
fn background_focus_adoption_raises_the_floating_layer_like_the_slow_path() {
    let (mut host, world, _, floating) = host_with_dialog();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().raised.clear();
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(floating);

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(floating));
    assert!(
        world.borrow().raised.contains(&floating),
        "a floating focus adopted from background facts must still be raised"
    );
}

#[test]
fn background_focus_adoption_ignores_suppressed_system_focus_until_the_pointer_moves() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.suppressed_system_focus = Some((WindowId(2), world.borrow().pointer));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a refused activation must not reclaim focus before the pointer moves"
    );
}

#[test]
fn background_focus_adoption_clears_suppression_when_a_new_focus_wins() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.suppressed_system_focus = Some((WindowId(2), Point::new(50.0, 50.0)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.suppressed_system_focus, None,
        "adopting a new focus fact must release the stale suppression"
    );
}

/// An unreadable AX focus read must not freeze the Focus Owner silently.
///
/// The engine keeps the previous owner (an unreadable fact is not evidence
/// that focus moved), reports the failure once so it is diagnosable, and
/// schedules a bounded number of retries so a transient AX failure heals
/// without waiting for an unrelated system event.
#[test]
fn unreadable_focus_is_retried_a_bounded_number_of_times_and_reported_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    for _ in 0..12 {
        host.on_tick();
    }

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable focus read must never guess a new Focus Owner"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(u64::from(FOCUS_READ_RETRY_LIMIT)),
        "the engine retries an unreadable focus read a bounded number of times"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count(),
        1,
        "a persistent focus failure is reported once, not once per retry"
    );
}

#[test]
fn directional_hotkey_moves_a_floating_window_by_the_configured_step_in_all_four_directions() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 13.5);
    let start = Rect::new(300.0, 200.0, 400.0, 300.0);

    for (direction, expected) in [
        (FocusDirection::Left, Rect::new(286.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Right, Rect::new(313.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Up, Rect::new(300.0, 186.5, 400.0, 300.0)),
        (FocusDirection::Down, Rect::new(300.0, 213.5, 400.0, 300.0)),
    ] {
        world.borrow_mut().frames.insert(id, start);
        world.borrow_mut().writes = 0;

        assert_eq!(
            host.execute_directional_hotkey(direction),
            super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "{direction:?}"
        );
        assert_eq!(world.borrow().writes, 1, "{direction:?}");
        assert_eq!(world.borrow().frames[&id], expected, "{direction:?}");
    }
}

#[test]
fn a_floating_directional_hotkey_does_not_inherit_a_previous_layout_deferral() {
    let (mut host, _world, _, _) = host_with_dialog();
    host.layout_deferred = true;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert!(
        !host.layout_deferred(),
        "a command that runs no layout must not report the previous deferral"
    );
}

#[test]
fn repeated_keydowns_submit_one_independent_configured_floating_step_each() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 17.0);
    let truth = layout_truth_snapshot(&host);
    let start = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    let _ = host.scheduler.take_for_tick();

    for keydown in 1..=3 {
        assert_eq!(
            host.execute_directional_hotkey(FocusDirection::Right),
            super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "keydown {keydown}"
        );
        assert_eq!(
            world.borrow().frames[&id],
            Rect::new(
                start.origin.x + 17.0 * keydown as f64,
                start.origin.y,
                start.size.width,
                start.size.height,
            ),
            "keydown {keydown}"
        );
        assert_eq!(layout_truth_snapshot(&host), truth, "keydown {keydown}");
    }

    assert_eq!(world.borrow().writes, 3);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "fixed-step hotkey moves must not dirty layout truth"
    );
}

#[test]
fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let moved = host
        .move_floating(FocusDirection::Right)
        .expect("a focused float accepts a move");
    assert_eq!(moved, GeometryOutcome::Applied);
    let after_move = world.borrow().frames[&id];
    assert_eq!(
        after_move.origin.x,
        before.origin.x + spool_domain::MOVE_STEP
    );
    assert_eq!(after_move.origin.y, before.origin.y);

    let resized = host
        .resize_floating(FocusDirection::Down)
        .expect("a focused float accepts a resize");
    assert_eq!(resized, GeometryOutcome::Applied);
    let after_resize = world.borrow().frames[&id];
    assert_eq!(
        after_resize.size.height,
        after_move.size.height + spool_domain::RESIZE_STEP
    );
}

#[test]
fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
    let (mut host, world, diagnostics, id) = host_with_dialog();
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Refused)
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "floating geometry write refused"
            && event.fields.get("window") == Some(&id.0.to_string())
    }));
}

#[test]
fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let clamped = Rect::new(
        before.origin.x + 10.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().clamp_frames_to = Some(clamped);
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Clamped(clamped))
    );
}

#[test]
fn floating_move_reports_no_focus_refusal_and_unreadable_geometry_without_writes() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().writes = 0;
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    host.engine.set_focused_window(None);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    assert_eq!(world.borrow().writes, 0);

    let (mut host, world, _, id) = host_with_dialog();
    let truth = layout_truth_snapshot(&host);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = false;
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world.borrow_mut().fail_live_window_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
    world.borrow_mut().fail_live_window_for = None;
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = true;
    world.borrow_mut().frames.remove(&id);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = None;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
}

#[test]
fn floating_move_reports_clamping_and_still_writes_the_target_once() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.move_floating_by(1_000.0, 0.0),
        FloatingMoveOutcome::Clamped(Rect::new(600.0, 200.0, 400.0, 300.0))
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id].size, before.size);
}

#[test]
fn floating_move_reports_a_platform_clamp_from_the_observed_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let actual = Rect::new(350.0, 200.0, 400.0, 300.0);
    world.borrow_mut().writes = 0;
    world.borrow_mut().clamp_frames_to = Some(actual);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Clamped(actual)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id], actual);
}

#[test]
fn floating_move_fails_when_the_target_becomes_unreadable_after_the_write() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_live_after_write_for = Some(id);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 1);
    host.on_window_fact(WindowFactChange::Moved(id));
    host.on_window_fact(WindowFactChange::Resized(id));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a potentially applied write must suppress its geometry echoes even when readback failed"
    );
}

#[test]
fn subpoint_floating_moves_write_once_and_oversized_windows_keep_their_display() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(0.5, -0.25),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(
        world.borrow().frames[&id],
        Rect::new(
            before.origin.x + 0.5,
            before.origin.y - 0.25,
            before.size.width,
            before.size.height,
        )
    );

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = Some(Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(3_000.0, -3_000.0),
        FloatingMoveOutcome::Clamped(Rect::new(960.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Clamped(Rect::new(936.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(world.borrow().writes, 2);
}

#[test]
fn a_zero_floating_move_is_a_noop_and_a_platform_refusal_is_an_outcome() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(0.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(world.borrow().frames[&id], before);

    world.borrow_mut().fail_displays = false;
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
}

#[test]
fn floating_raise_is_bottom_to_top_and_active_float_is_activated() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().raised.clear();
    world.borrow_mut().activated.clear();
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(world.borrow().activated, vec![id]);
    assert_eq!(host.floating_order(), vec![id]);
    assert!(world.borrow().raised.contains(&id));
}

#[test]
fn active_floating_settle_rejects_reentrant_focus_toggle_and_geometry() {
    let (mut host, _, _, id) = host_with_dialog();
    host.set_floating_geometry_settling_for_test(true);
    let focused_before = host.focused_window_id();
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Tiling,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), focused_before);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None }
    );
    assert_eq!(host.move_floating(FocusDirection::Right), None);
    assert_eq!(host.focused_window_id(), Some(id));
    assert!(host.floating_order().contains(&id));
}

#[test]
fn a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let moved = WindowId(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(7)),
        vec![WindowId(2)]
    );
    assert_eq!(host.engine.window_ids_for_space(SpaceId(8)), vec![moved]);
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "a window that left a Known Space keeps no layout fact there"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "the target forgets the rect the window had before it arrived"
    );

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![moved],
        "the target's membership survives its first layout pass"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_some(),
        "the target's layout pass records the moved window"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "the source stays clean after the target lays the window out"
    );
}

#[test]
fn moving_a_floating_container_to_another_space_keeps_it_floating() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .is_none_or(|tree| !tree.all_window_ids().contains(&WindowId(9)))
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

#[test]
fn hidden_space_floating_containers_stay_out_of_the_tiling_tree_during_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn hidden_space_floating_containers_are_removed_when_their_window_closes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );
    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(9));

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn returning_to_a_space_restores_its_floating_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(77), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    let activated_before_return = world.borrow().activated.len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );
    assert_eq!(
        &world.borrow().activated[activated_before_return..],
        &[WindowId(77)]
    );
}

#[test]
fn floating_focus_rejects_display_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    floating.frame = Some(Rect::new(700.0, 100.0, 400.0, 300.0));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(700.0, 100.0, 400.0, 300.0));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let memberships_before = world.borrow().spaces.clone();
    let frames_before = world.borrow().frames.clone();
    let live_reads_before = world.borrow().live_read_ids.len();
    let writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let activated_before = world.borrow().activated.clone();
    let raised_before = world.borrow().raised.clone();
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| (display.id.clone(), display.current_space))
        .collect::<Vec<_>>();
    let chain_before = current_view(&host.engine).window_chain().clone();
    let profiles_before = host.engine.slot_profiles();
    let current_space_before = host.engine.current_space();
    let focus_display_before = host.focus_display_id.clone();
    let focus_owner_before = host.engine.focus_owner();
    let floating_order_before = current_view(&host.engine).floating_layer().order().to_vec();

    for target in [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            spool_domain::ContainerMoveOutcome::RequiresTilingContainer
        );
    }

    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().interactive_writes, interactive_writes_before);
    assert_eq!(world.borrow().activated, activated_before);
    assert_eq!(world.borrow().raised, raised_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| (display.id.clone(), display.current_space))
            .collect::<Vec<_>>(),
        display_spaces_before
    );
    assert_eq!(host.engine.current_space(), current_space_before);
    assert_eq!(host.focus_display_id, focus_display_before);
    assert_eq!(host.engine.focus_owner(), focus_owner_before);
    assert_eq!(current_view(&host.engine).window_chain(), &chain_before);
    assert_eq!(host.engine.slot_profiles(), profiles_before);
    assert_eq!(
        current_view(&host.engine).floating_layer().order(),
        floating_order_before
    );
}

/// §6.3 / Q11: a target display showing a native fullscreen Space refuses the
/// move with its own outcome and touches nothing. The full screen picture must
/// not gain a tiled window, and no Space, frame, focus or follow state moves.
#[test]
fn a_display_showing_a_fullscreen_space_refuses_the_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(8),
        kind: SpaceType::FullscreenApp,
    }]);
    displays[1].current_space = Some(SpaceId(8));
    world.borrow_mut().displays = displays;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    let source_tree = host
        .engine
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    let target_tree_before = host.engine.tree_for_space(SpaceId(8));
    let writes_before = world.borrow().writes;
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let memberships_before = world.borrow().spaces.clone();
    let current_space_before = host.engine.current_space();
    let focus_display_before = host.focus_display_id.clone();
    let focus_owner_before = host.engine.focus_owner();

    for target in [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            spool_domain::ContainerMoveOutcome::TargetSpaceFullscreen
        );
    }

    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree
    );
    assert_eq!(host.engine.tree_for_space(SpaceId(8)), target_tree_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(host.engine.current_space(), current_space_before);
    assert_eq!(host.focus_display_id, focus_display_before);
    assert_eq!(host.engine.focus_owner(), focus_owner_before);
}

#[test]
fn externally_moved_user_floating_container_stays_floating_in_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "StandardWindow"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    let _ = host.request_reconcile();

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
}

/// RM-RECON-001, second admission path: a window that leaves the current
/// Space is re-inserted into the target Space's membership. A readable read
/// that says it cannot tile must send it to that Space's Floating Layer, not
/// its Window Chain.
///
/// Inserting it into the chain would grow the target chain by a Slot that a
/// later classification demotes, so the chain length would change twice for a
/// window that was never eligible. This is the release-build analogue of the
/// probe seed's boot-time defect.
#[test]
fn a_non_resizable_window_moving_to_another_space_joins_its_floating_layer() {
    let moved = WindowId(9);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(moved));
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert_eq!(host.engine.window_space(moved), Some(SpaceId(7)));
    assert!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .contains(moved),
        "the fixture starts as a chain member"
    );

    // The window leaves for Space 8 and reports that it cannot be resized.
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == moved)
        .unwrap()
        .is_resizable = false;

    let _ = host.request_reconcile();

    assert_eq!(host.engine.window_space(moved), Some(SpaceId(8)));
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(moved),
        "a non-resizable window joins the target's Floating Layer"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty(),
        "it earns no Window Chain slot in the target Space"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(8))
            .unwrap()
            .ratios()
            .len(),
        0,
        "the target chain never grows a ratio for the moved window"
    );
}

#[test]
fn dirty_tick_waits_for_window_snapshot_without_losing_or_recounting_dirty_reasons() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_tick();

    let reconciles_before = host.completed_reconciles;
    let prepares_before = world.borrow().snapshot_prepares;
    let reads_before = world.borrow().reads;
    let commits_before = world.borrow().snapshot_commits;
    world.borrow_mut().snapshot_pending = true;

    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 1);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(world.borrow().reads, reads_before);
    assert_eq!(world.borrow().snapshot_commits, commits_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 2);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(world.borrow().reads > reads_before);
    assert!(world.borrow().snapshot_commits > commits_before);

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);

    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before_manual = world.borrow().snapshot_commits;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().snapshot_ensures > ensures_before);
    assert!(world.borrow().snapshot_commits > commits_before_manual);
}

fn three_proxied_windows_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: (1..=3).map(|id| live_window(WindowId(id))).collect(),
        limits: (1..=3)
            .map(|id| {
                (
                    WindowId(id),
                    WindowLimits {
                        min_width: Some(1_500.0),
                        min_height: Some(1_200.0),
                        ..WindowLimits::unconstrained()
                    },
                )
            })
            .collect(),
        spaces: (1..=3)
            .flat_map(|id| {
                [
                    (WindowId(id), vec![SpaceId(7)]),
                    (standin_window_number(WindowId(id)), vec![pinned_space]),
                ]
            })
            .collect(),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

#[test]
fn one_reconcile_rebuilds_at_most_two_standins_and_the_next_one_finishes_the_rest() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(three_proxied_windows_world(SpaceId(8)), standins.clone());
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "present:2", "present:3"]
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
        ],
        "one reconcile rebuilds at most two stand-ins"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::StandinRebuildPending)
            .copied(),
        Some(1),
        "the stand-in left over the per-tick budget marks the next reconcile dirty"
    );

    // The two rebuilt stand-ins land in their expected Space; the third is
    // still waiting for the budget.
    for id in [1, 2] {
        world
            .borrow_mut()
            .spaces
            .insert(standin_window_number(WindowId(id)), vec![SpaceId(7)]);
    }
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
            "present:3",
        ],
        "the next reconcile consumes the remaining pending rebuild"
    );
}

#[test]
fn three_failed_rebuilds_abandon_the_window_with_a_snapshotless_placeholder() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let screenshot = WindowScreenshot {
        data: vec![3],
        pixel_width: 4,
        pixel_height: 2,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );

    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let (presentation_count, last_content) = {
        let presentations = standins.presentations.borrow();
        let rebuilds = presentations
            .iter()
            .filter(|(_, _, content)| {
                *content == StandInContent::Snapshot(Some(screenshot.clone()))
            })
            .count();
        assert_eq!(
            rebuilds, 3,
            "the stand-in is rebuilt three times, never four"
        );
        (
            presentations.len(),
            presentations.last().map(|(_, _, content)| content.clone()),
        )
    };
    assert_eq!(
        last_content,
        Some(StandInContent::Snapshot(None)),
        "abandoning draws one snapshot-less placeholder for the container"
    );

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].message, "stand-in Space rebuild abandoned");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3")
    );
    assert!(errors[0].fields.contains_key("reason"));

    let events_after_abandon = standins.events.borrow().clone();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        events_after_abandon.as_slice(),
        "an abandoned window is not touched again in this round"
    );
    assert_eq!(standins.presentations.borrow().len(), presentation_count);
}

#[test]
fn an_unreadable_or_empty_space_membership_never_destroys_the_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let standin_window = standin_window_number(WindowId(1));

    world.borrow_mut().fail_spaces_for = Some(standin_window);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "a transient Space read failure must not tear the stand-in down"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    world.borrow_mut().fail_spaces_for = None;
    world.borrow_mut().spaces.insert(standin_window, Vec::new());
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(standins.presentations.borrow().len(), 1);

    let readable = standin_space_events(&diagnostics);
    let unreadable = readable
        .iter()
        .filter(|event| {
            event
                .message
                .starts_with("stand-in Space membership unreadable")
        })
        .collect::<Vec<_>>();
    assert_eq!(unreadable.len(), 2, "{readable:?}");
    assert!(
        unreadable
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice),
        "a newly presented stand-in whose Space is not listed yet is expected, not an Error"
    );
    assert!(
        unreadable
            .iter()
            .all(|event| event.message.contains("fail-closed")),
        "the wording names the fail-closed transient"
    );
    assert_eq!(
        unreadable[0]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        unreadable[1]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("2")
    );
    assert!(unreadable[0].fields.contains_key("reason"));
    assert!(unreadable[1].fields.contains_key("reason"));
}

#[test]
fn a_correctly_placed_standin_stays_quiet_on_the_default_path() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let presentations_before = standins.presentations.borrow().len();

    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert!(
        standin_space_events(&diagnostics).is_empty(),
        "a consistent stand-in is not logged on every reconcile"
    );
    assert_eq!(standins.presentations.borrow().len(), presentations_before);
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
}

#[test]
fn dismiss_all_and_stop_clear_pending_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    // Move the window's Space to the background; the stand-in follows the
    // front Space and a rebuild is now pending.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before_pause = standins.presentations.borrow().len();

    // Stage Manager pause dismisses every stand-in and drops the table, so a
    // later reconcile cannot resurrect the dismissed stand-in.
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before_pause,
        "dismiss_all must not leave a pending rebuild behind"
    );

    // `stop` clears the table as well: the next round starts from a zero
    // failure count instead of abandoning the window immediately.
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let failures_before_stop = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(failures_before_stop, ["0", "1", "2"]);

    host.shutdown();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow();
    assert!(
        !events.iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        }),
        "stop must not leave a pending rebuild behind: {events:?}"
    );
    let last_failure = events
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .next_back();
    assert_eq!(
        last_failure.as_deref(),
        Some("0"),
        "the cleared table starts a new failure count"
    );
}

#[test]
fn a_window_that_stops_being_a_proxy_drops_its_pending_rebuild() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before = standins.presentations.borrow().len();

    // The window now fits its container, so the layout memory records a real
    // window instead of a snapshot proxy.
    world
        .borrow_mut()
        .limits
        .insert(WindowId(1), WindowLimits::unconstrained());
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before,
        "a window that is no longer a proxy must not get a stand-in back"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the stale pending entry is dropped instead of rebuilt"
    );
}

#[test]
fn a_rect_mismatch_rewrites_the_standin_frame_once_and_never_dismisses() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // The platform clamped the stand-in beyond the layout tolerance.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first mismatch rewrites the frame in place instead of dismissing"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        2,
        "the first mismatch rewrites exactly one frame"
    );
    assert_eq!(
        presentations[1].1, expected,
        "the rewrite uses the cached layout rect"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rewriting a stand-in frame never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(WindowId(1))),
        "the comparison reads Spool's own frame, not the real window's live frame"
    );
    assert_eq!(
        standins.frame_reads.borrow().as_slice(),
        &[WindowId(1)],
        "rect convergence reads the Spool-owned stand-in frame exactly once"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(rect_events.len(), 1, "{rect_events:?}");
    assert_eq!(rect_events[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        diagnostics.category(),
        spool_domain::DiagnosticCategory::StandinSpace
    );
}

#[test]
fn a_second_rect_mismatch_dismisses_and_rebuilds_from_the_cached_rect() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 30.0,
            expected.origin.y + 30.0,
            expected.size.width,
            expected.size.height,
        ),
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first observation only rewrites"
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the second observation takes the dismiss-and-rebuild path"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        3,
        "one rewrite, then one rebuild from the pending table"
    );
    let (rebuilt_window, rebuilt_rect, rebuilt_content) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_eq!(
        *rebuilt_rect, expected,
        "the rebuild uses the cached interaction rect"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild keeps the content captured before dismiss"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("rewrote"))
            .count(),
        1,
        "{rect_events:?}"
    );
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("dismissed"))
            .count(),
        1,
        "{rect_events:?}"
    );
}

#[test]
fn a_persistently_clamped_rect_abandons_after_three_failed_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // AppKit rejects the frame on every rebuild: without the 3-strike bound
    // this would rewrite and destroy forever.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );

    for _ in 0..8 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "stand-in Space rebuild abandoned"
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3"),
        "three failed rebuilds end the round"
    );
    assert!(
        errors[0]
            .fields
            .get("reason")
            .is_some_and(|reason| reason.contains("frame")),
        "{errors:?}"
    );
    let rewrites = standin_rect_events(&diagnostics)
        .iter()
        .filter(|event| event.message.contains("rewrote"))
        .count();
    assert_eq!(
        rewrites, 4,
        "one rewrite per presented stand-in, including each rebuild"
    );

    // The abandoned placeholder is left alone from here on.
    let events_after_abandon = standins.events.borrow().clone();
    let presentations_after_abandon = standins.presentations.borrow().len();
    let reads_after_abandon = standins.frame_reads.borrow().len();
    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    assert_eq!(standins.events.borrow().as_slice(), events_after_abandon);
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_after_abandon,
        "an abandoned placeholder is not rewritten or rebuilt"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        reads_after_abandon,
        "an abandoned placeholder is not compared again"
    );
}

#[test]
fn rects_differing_exactly_at_the_tolerance_boundary_stay_untouched() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // 1pt of origin drift and exactly 2pt on each size dimension is inside the
    // tolerances, so the stand-in counts as consistent.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 1.0,
            expected.origin.y - 1.0,
            expected.size.width + 2.0,
            expected.size.height - 2.0,
        ),
    );

    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        standins.presentations.borrow().len(),
        1,
        "a frame inside the tolerance never triggers a rewrite"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        2,
        "the comparison runs on every reconcile even when it finds nothing"
    );
    assert!(standin_rect_events(&diagnostics).is_empty());
}

#[test]
fn focus_command_in_the_visible_space_activates_without_switching() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "a window already in the Visible Space needs no switch"
    );
}

#[test]
fn focus_command_refuses_activation_when_the_live_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_spaces_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(result, EngineCommandResult::Focused { .. }));
    assert!(
        world.borrow().activated.is_empty(),
        "an unreadable live Space membership fails closed"
    );
    assert!(world.borrow().space_switch_requests.is_empty());
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the unreadable membership is diagnosed once"
    );
}

#[test]
fn ax_focus_in_an_invisible_space_keeps_the_visible_space_and_backdrop() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .expect("Space 8 is known")
            .all_window_ids(),
        vec![WindowId(2)]
    );
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();
    let focus_before = host.engine.focused_window_id();

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.focused_window_id(),
        focus_before,
        "focus ownership must not move to the invisible Space"
    );
    assert!(
        !world.borrow().backdrop_spaces.contains(&Some(SpaceId(8))),
        "the focus backdrop must never be presented on the invisible Space"
    );
}

#[test]
fn background_focus_in_an_invisible_space_cannot_move_the_current_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Window 2 tiles in Space 7, then moves to the known but hidden Space 8.
    host.engine.set_focused_window(Some(WindowId(2)));
    let moved =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);
    assert_eq!(moved, spool_domain::ContainerMoveOutcome::Moved);
    // Space 7 keeps a different Focus Owner, so only the background fact could
    // drag the current Space to 8.
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_focused = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "a background focus fact in a hidden Space must not move the current Space"
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus ownership must stay on the visible Space"
    );
    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "the background path must not present a hidden Space's backdrop: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn ax_focus_in_a_visible_space_still_updates_focus_and_its_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(host.engine.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.focus_display_id,
        Some(DisplayId("test".into())),
        "a visible-Space focus still records the display that shows it"
    );
}

#[test]
fn repeated_ax_focus_in_the_same_invisible_space_is_diagnosed_once() {
    let (mut host, _world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == INVISIBLE_AX_FOCUS_MESSAGE)
            .count()
    };

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the invisible focus is diagnosed");

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "the same (focused_space, current_space) pair is diagnosed only once"
    );
}

/// macOS 27 cannot answer `AXMinSize` / `AXMaxSize`, so every layout pass
/// would otherwise re-learn the same missing source. The platform adapter
/// probes once; the engine records that conclusion once, not once per
/// reconcile.
#[test]
fn a_missing_accessibility_size_limit_source_is_diagnosed_once() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    world.borrow_mut().window_limits_availability =
        spool_domain::WindowLimitsAvailability::WindowServerOnly;
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the missing AX source is diagnosed");

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "later reconciles must not repeat the one-time capability line"
    );
}

/// A fake adapter that has not probed must not claim a source, and a host
/// where Accessibility does answer keeps the diagnostic off.
#[test]
fn an_unprobed_or_answering_accessibility_source_is_not_diagnosed() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    world.borrow_mut().window_limits_availability = spool_domain::WindowLimitsAvailability::Unknown;
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        0,
        "an unprobed source is not a finding"
    );

    world.borrow_mut().window_limits_availability =
        spool_domain::WindowLimitsAvailability::Accessibility;
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        0,
        "an answering Accessibility source leaves the WindowServer as the secondary source"
    );
}

/// The engine only ever holds `Box<dyn EngineStandIns>`, and production puts
/// `ManagedStandIns` there. A recording `EngineStandIns` bypasses that wrapper,
/// so hover can look correct in tests while the platform never hears about it.
/// This test drives the real wrapper and asserts the platform-side presenter
/// records the fade and the hover/pressed presentation.
#[test]
fn hover_reaches_the_platform_presenter_through_the_production_standin_wrapper() {
    let platform = RecordingPlatformPresenter::default();
    let visibility = platform.visibility.clone();
    let presentations = platform.presentations.clone();
    let mut managed = ManagedStandIns::new(
        Box::new(platform),
        Box::new(NoopSnapshotRuntime),
        Box::new(NoopWriter),
        Box::new(ScriptedDesktop::default()),
        Box::new(ScriptedDesktop::default()),
        Box::new(TestDiagnostics::default()),
    );
    managed.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        Box::new(managed),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the wrapper must forward the fade-in, not fall into the trait default"
    );
    let presentation = presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls to the platform");
    assert_eq!(presentation.0, WindowId(1));
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "leaving the stand-in must reach the platform and hide the cluster"
    );
}

#[test]
fn hovering_a_standin_reveals_the_cluster_and_leaving_hides_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls");
    assert_eq!(presentation.0, WindowId(1));
    assert_eq!(
        presentation.1.controls,
        vec![
            StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Minimize,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Fullscreen,
                enabled: true,
            },
        ],
        "all three wired controls draw enabled when the window supports them"
    );
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn a_space_return_reuses_the_known_capabilities_instead_of_drawing_a_dead_cluster() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // Leaving and returning to the Space hides the cluster. The real window's
    // capabilities did not change with the Space, so the engine must not throw
    // away what it already read.
    host.on_system_event(SystemEvent::SpaceChanged);

    // The pointer reaches the re-presented stand-in before the next reconcile
    // boundary can read Accessibility again.
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the hovered cluster is presented");
    assert_eq!(presentation.0, WindowId(1));
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stand-in whose capabilities were already read keeps its live cluster, got {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_window_fact_keeps_the_last_known_cluster_until_the_next_read() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    // The window moved, so what was read for it is stale. The cluster keeps
    // drawing the last known state until the next boundary confirms it.
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.update_standin_control_hover(Point::new(700.0, 700.0));
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("re-entering the stand-in presents the cluster");
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stale entry is confirmed by the next reconcile, not drawn dead meanwhile: {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_cluster_with_no_capability_read_yet_is_never_drawn_dead() {
    let (mut host, _world, standins, _diagnostics) = control_host();

    // No capability read has landed for this window yet.
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(
        standins
            .control_presentations
            .borrow()
            .iter()
            .all(|(_, presentation)| presentation.controls.iter().all(|state| state.enabled)),
        "the cluster must wait for its capability read instead of drawing a row of dead buttons: {:?}",
        standins.control_presentations.borrow()
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "nothing is revealed until the window's capabilities are known"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::StandinCapabilityPending)),
        "the hover asks the next reconcile boundary to take the read"
    );

    // The read lands and the same hover now reveals a live cluster.
    host.refresh_standin_control_capabilities();
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the read presents the cluster");
    assert!(presentation.1.controls.iter().all(|state| state.enabled));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );
}

#[test]
fn hover_reveals_the_cluster_without_waiting_for_a_window_snapshot_generation() {
    let (mut host, world, standins, _diagnostics) = control_host();

    // The hovered stand-in has no capability read yet. The reconcile pass that
    // would take it is gated on a fresh AX snapshot generation, which is still
    // being captured; hovering must not wait for that capture to reveal the
    // cluster the user is already pointing at.
    world.borrow_mut().snapshot_pending = true;

    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "nothing is revealed before the window's capabilities are known"
    );

    host.on_tick();

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the hovered window takes its capability read at the engine-loop boundary, \
         so the reveal no longer waits for a snapshot-gated reconcile"
    );
    assert_eq!(
        world.borrow().control_capability_reads,
        1,
        "only the hovered stand-in is read on the pointer-driven boundary"
    );
}

#[test]
fn a_rebuilt_standin_reuses_the_capabilities_already_read_for_its_window() {
    let standins = RecordingEngineStandIns::default();
    let mut world = proxied_window_world(SpaceId(7));
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
    let (mut host, _world, _diagnostics) = host_with_standin_space_probe(world, standins.clone());

    host.start();
    host.refresh_standin_control_capabilities();
    let rect = *standins
        .rects
        .borrow()
        .get(&WindowId(1))
        .expect("the proxied window starts covered");
    let point = Point::new(rect.origin.x + 10.0, rect.origin.y + 10.0);
    host.update_standin_control_hover(point);
    assert!(
        standins
            .control_presentations
            .borrow()
            .last()
            .is_some_and(|(_, presentation)| presentation
                .controls
                .iter()
                .all(|state| state.enabled))
    );

    // The presented frame drifts from the remembered layout rect: the first
    // reconcile rewrites it, the second destroys and re-presents the stand-in.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            rect.origin.x + 40.0,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
        ),
    );
    host.sync_windows(spool_domain::PassOrigin::Background);
    let presentations_before_rebuild = standins.control_presentations.borrow().len();
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        standins
            .events
            .borrow()
            .iter()
            .any(|event| event == "dismiss:1"),
        "the drifted stand-in is destroyed and re-presented: {:?}",
        standins.events.borrow()
    );
    let presentations = standins.control_presentations.borrow();
    assert!(
        presentations.len() > presentations_before_rebuild,
        "the re-presented stand-in re-pushes its cluster instead of leaving the new platform window blank"
    );
    let (window, presentation) = presentations.last().expect("a post-rebuild presentation");
    assert_eq!(*window, WindowId(1));
    assert!(
        presentation.controls.iter().all(|state| state.enabled),
        "the rebuild keeps the capabilities the engine already read, got {:?}",
        presentation.controls
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the pointer never left, so the rebuilt cluster stays revealed"
    );
}

#[test]
fn hovering_outside_the_pointer_space_keeps_the_cluster_hidden() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(
        standins.control_visibility.borrow().is_empty()
            || standins
                .control_visibility
                .borrow()
                .iter()
                .all(|(_, visible)| !visible),
        "a stand-in in another Space must not reveal controls"
    );
}

#[test]
fn clicking_the_red_light_dispatches_close_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
    assert_eq!(
        world.borrow().interactive_writes,
        1,
        "reveal-first places the real window"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn the_vanished_fact_clears_the_grace_period() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the confirming fact ends the grace period without waiting for the timeout"
    );
}

#[test]
fn a_click_on_a_hidden_cluster_focuses_the_real_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::default(),
        origin: PointerOrigin::Local,
        point: Point::new(10.0, 10.0),
    });

    assert!(
        world.borrow().closed.is_empty(),
        "a click with no prior hover is not a control press"
    );
    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "it falls through to the existing stand-in focus path"
    );
}

#[test]
fn the_reveal_starts_centred_on_the_standin_when_the_capture_size_is_known() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.register_snapshot(
        WindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: spool_domain::Size::new(800.0, 400.0),
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(DomainRect::new(-200.0, -50.0, 800.0, 400.0)),
        "the 800x400 capture is centred on the 400x300 stand-in"
    );
}

#[test]
fn a_closed_window_dismisses_its_standin() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(standins.presented.borrow().contains_key(&WindowId(1)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile dismisses the cover after the close landed"
    );
}

#[test]
fn disabling_the_feature_restores_the_plain_standin() {
    let config = LayoutConfig {
        standin_controls: spool_domain::StandInControlsConfig {
            enabled: false,
            blur: true,
        },
        ..LayoutConfig::default()
    };
    let (mut host, world, standins, _diagnostics) = host_with_control_standin(config);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        world.borrow().control_capability_reads,
        0,
        "disabled controls do not probe Accessibility"
    );
    assert!(standins.control_visibility.borrow().is_empty());
    assert!(standins.control_presentations.borrow().is_empty());
}

#[test]
fn losing_the_pointer_space_hides_a_visible_cluster() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );

    // A Space switch clears hover immediately; the next pointer move over the
    // now-invisible Space keeps it hidden.
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn minimizing_clears_grace_and_dismisses_the_standin_then_restoring_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    world.borrow_mut().windows[0].is_minimized = true;
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the Minimized fact ends the grace period"
    );
    assert!(
        standins.control_grace.borrow().is_empty(),
        "the published grace set is cleared too"
    );

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile removes the minimized window and dismisses its stand-in"
    );
    assert!(
        !host.engine.tiling_window_ids().contains(&WindowId(1)),
        "a minimized window is no longer layout writable"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_minimized = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "restoring re-adds the window and the layout builds its stand-in again"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again instead of reusing stale ones"
    );
}

#[test]
fn clicking_the_green_control_enters_fullscreen_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    assert_eq!(
        world.borrow().fullscreen_attempts,
        vec![WindowId(1)],
        "the green control asks the real window to enter full screen exactly once"
    );
    assert_eq!(
        world.borrow().events.borrow().as_slice(),
        &["write:1", "activate:1", "fullscreen:1"],
        "reveal-first: place the real window, activate it, then press"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(world.borrow().interactive_writes, 1);
    assert!(
        standins.control_grace.borrow().contains(&WindowId(1)),
        "the action holds layout writes for its window"
    );
    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "the stand-in stays presented until a fact dismisses it"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn an_unconfirmed_fullscreen_clears_on_timeout_and_is_an_error() {
    let (mut host, _world, standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(standins.control_grace.borrow().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("fullscreen")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == spool_domain::DiagnosticLevel::Error
        }),
        "a fullscreen no fact confirmed is an Error, unlike close or minimize"
    );
}

#[test]
fn the_is_full_screen_fact_confirms_and_clears_the_grace() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            is_full_screen: true,
            ..all_controls_enabled()
        },
    );
    let reads_before = world.borrow().control_capability_reads;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the fact invalidated the capability cache and the reconcile re-read it"
    );
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "is_full_screen is the fullscreen confirmation"
    );
    assert!(standins.control_grace.borrow().is_empty());
}

#[test]
fn fullscreen_removes_the_window_and_dismisses_the_standin_then_the_exit_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().windows[0].is_full_screen = true;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.engine.tiling_window_ids().contains(&WindowId(1)),
        "a full-screen window is no longer layout writable"
    );
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile dismisses the stand-in of the full-screen window"
    );
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the dismissed stand-in also ends the grace period"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_full_screen = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "leaving full screen re-adds the window and rebuilds its stand-in"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again"
    );
}

#[test]
fn the_menu_waits_for_the_green_control_dwell() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.controls
        .set_menu_open_delay(std::time::Duration::from_secs(1));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    host.update_standin_control_menu();

    assert!(
        last_presented_menu(&standins).is_none(),
        "the loop boundary before the dwell elapses opens nothing"
    );

    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    host.update_standin_control_menu();
    let menu = last_presented_menu(&standins)
        .flatten()
        .expect("the dwell elapsed and the menu opened");
    assert_eq!(menu.rect, fixture_menu_layout().rect);
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].title, "进入全屏");
    assert!(menu.items[0].enabled);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "opening the menu keeps the cluster visible"
    );
}

#[test]
fn entering_the_menu_keeps_the_cluster_visible_and_leaving_the_union_closes_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.update_standin_control_hover(menu_item_center());

    assert!(
        last_presented_menu(&standins)
            .flatten()
            .expect("the menu stays open")
            .items[0]
            .hovered,
        "the row under the pointer highlights"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "moving into the menu never fades the cluster"
    );

    // Still inside the stand-in (not the menu) keeps both open as well.
    host.update_standin_control_hover(Point::new(300.0, 200.0));
    assert!(last_presented_menu(&standins).flatten().is_some());

    host.update_standin_control_hover(Point::new(900.0, 700.0));

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "leaving the stand-in ∪ menu closes the menu"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn stage_manager_pause_closes_the_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

/// Shutdown restore is a seam: the production composition root installs the
/// per-application parallel runner, and every other host keeps the sequential
/// default. This proves the lifecycle calls whichever runner is installed
/// instead of hard-coding one strategy.
#[test]
fn shutdown_restore_dispatches_to_the_installed_runner() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    let managed = host.engine.managed_window_ids();
    let parked = host.engine.parked_window_ids();
    assert_eq!(parked, vec![WindowId(1)]);

    type RestoreCalls = std::sync::Arc<std::sync::Mutex<Vec<(Vec<WindowId>, Vec<WindowId>)>>>;
    struct RecordingRunner(RestoreCalls);
    impl GracefulRestoreRunner for RecordingRunner {
        fn restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
            self.0
                .lock()
                .unwrap()
                .push((managed.to_vec(), parked.to_vec()));
            7
        }
    }

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    host.restore_runner = Some(Box::new(RecordingRunner(std::sync::Arc::clone(&calls))));

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(
        report.unrestored, 7,
        "the installed runner's count is what quit reports"
    );
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[(managed, parked)],
        "the runner receives the engine's managed and parked projections"
    );
}

#[test]
fn a_floating_rule_applies_once_to_a_new_window_and_the_user_toggle_wins() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();

    // The window that existed at startup is never adopted (adoptExisting=false).
    assert!(managed_layers(&host, WindowId(1)).0);

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("rule").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        decisions[0].fields.get("name").map(String::as_str),
        Some("scripted-floats")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("floating")
    );
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert!(
        decisions[0]
            .fields
            .values()
            .all(|value| !value.contains("Scripted 2")),
        "window titles never enter diagnostic bodies"
    );

    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the rule-floated window is in the dump");
    let rule = window.rule.as_ref().expect("dump names the matched rule");
    assert_eq!(rule.index, 1);
    assert_eq!(rule.name.as_deref(), Some("scripted-floats"));
    assert_eq!(rule.action, "floating");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));

    // Reconciles do not replay the rule.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);

    // The user toggles it back to Tiled; the rule must not pull it back.
    assert!(host.engine.focus_floating_window(WindowId(2)));
    host.execute(EngineCommand::ToggleFloating);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}

#[test]
fn first_window_of_app_is_the_first_window_observed_for_the_pid() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    let mut first = scripted_window(3);
    let mut second = scripted_window(4);
    second.window.pid = first.window.pid;
    second.title = Some("Scripted second".into());
    first.title = Some("Scripted first".into());
    desktop.state().borrow_mut().windows = vec![first, second];

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        managed_layers(&host, WindowId(3)),
        (false, true),
        "the first observed window of the pid matches"
    );
    assert_eq!(managed_layers(&host, WindowId(4)), (true, false));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_user_toggle_adopts_a_rule_ignored_window_as_floating() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));

    // The user focuses the ignored window and presses the toggle chord.
    desktop.state().borrow_mut().focused = Some(scripted_window(2));
    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "the user's toggle clears the rule override"
    );
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );

    // A later reconcile keeps the user's choice and does not replay the rule.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_fullscreen_window_matches_now_and_a_class_action_applies_without_exiting_full_screen() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                fullscreen: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();

    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    let writes_before = writer.writes().borrow().len();
    host.sync_windows(spool_domain::PassOrigin::Background);

    // Q16 and ticket 06: `ignore`/`floating` are class overrides, not window
    // writes, so they apply while the window is fullscreen. Spool never exits
    // full screen on its own to apply a rule.
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Floating)
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before,
        "a class override never writes the window"
    );
    assert!(
        desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|window| window.id() == WindowId(2))
            .unwrap()
            .is_full_screen,
        "Spool never leaves full screen to satisfy a rule"
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );

    // Once the user leaves full screen the recorded decision is not
    // re-evaluated; the classifier reads the override the rule wrote.
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_fullscreen_window_defers_a_space_move_until_it_is_writable() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows(spool_domain::PassOrigin::Background);

    // Q16: the window matches, but a move waits for writability. Spool never
    // exits full screen on its own and never writes a Space move. An
    // unwritable window is not classified into a Space, so the dump has no row
    // for it yet; the decision is observable through its diagnostic.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));
    assert_eq!(
        rule_diagnostics(&diagnostics)[0]
            .fields
            .get("result")
            .map(String::as_str),
        Some("deferred")
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(spool_domain::PassOrigin::Background);

    // The writable pass dispatches exactly one move and waits for readback.
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_floating_window_migrates_as_a_floating_container() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut panel = scripted_window(2);
    panel.subrole = Some("AXDialog".into());
    panel.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(panel);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "a floating window keeps its layer while changing Space"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(2))
            .is_none_or(|tree| tree.all_window_ids().is_empty()),
        "a floating window never joins the target chain"
    );
}

#[test]
fn an_unreadable_membership_readback_defers_instead_of_failing() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "an unreadable readback is not evidence the move failed"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership stays uncommitted"
    );

    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .clear();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_platform_that_applies_membership_immediately_confirms_on_the_next_tick() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop.state().borrow_mut().move_applies_membership = true;
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "the dispatch tick still waits for the next reconcile's read"
    );

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_move_recorded_outside_the_sync_pass_marks_the_scheduler_dirty() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    // Establish the baseline with only the startup window present.
    host.sync_windows(spool_domain::PassOrigin::Background);
    let _ = host.scheduler.take_for_tick();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let display = desktop.state().borrow().displays[0].clone();

    // The focus-display adoption path evaluates rules without a following
    // reconcile; the Pending move must still schedule its dispatch pass.
    host.apply_window_rules(&display);

    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Pending)
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a pending move schedules a pass");
    assert!(
        mark.contains(spool_domain::DirtyReason::SpaceChanged),
        "{mark:?}"
    );
}

#[test]
fn a_failed_space_and_floating_action_rolls_the_floating_override_back() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(9),
                follow: false,
                floating: true,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "a failed action leaves no part of itself behind"
    );

    // The next classification is the classifier's, not the rule's.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}

#[test]
fn adopt_existing_true_defers_a_fullscreen_startup_window_without_exiting_it() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "Spool never exits full screen or writes the window to satisfy a rule"
    );
    assert!(
        desktop.state().borrow().windows[0].is_full_screen,
        "the rule never leaves full screen on its own"
    );

    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
    }
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}

#[test]
fn a_fullscreen_startup_window_retries_after_leaving_its_fullscreen_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(3)]);
        // A real fullscreen window lives on its own fullscreen Space, which is
        // the display's current Space while it is fullscreen.
        state.displays[0].spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(3),
                kind: SpaceType::FullscreenApp,
            },
        ]);
        state.displays[0].current_space = Some(SpaceId(3));
        state.current_space = SpaceId(3);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // Leaving full screen returns the window to its user Space. That is the
    // transition the rule waited for, not a user move: the retry must land.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(1));
        state.current_space = SpaceId(1);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))],
        "the deferred action retries once the fullscreen transition lands"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(1)), Some(SpaceId(2)));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}

#[test]
fn a_startup_window_with_unreadable_membership_resolves_against_the_visible_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        for id in [1u32, 2] {
            let mut minimized = scripted_window(id);
            minimized.is_minimized = true;
            minimized.window.is_on_screen = false;
            state.windows.push(minimized);
        }
        // The baseline cannot read where either window lives.
        state.unreadable_window_spaces.insert(WindowId(1));
        state.unreadable_window_spaces.insert(WindowId(2));
        // The platform adapter enumerates every window and leaves the Space
        // decision to the caller, so the hidden window reaches the rule
        // candidate filter instead of being dropped by display scoping.
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.rule_decisions.contains(WindowId(1)) && !host.rule_decisions.contains(WindowId(2)),
        "an unreadable startup membership records no Decision"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("membershipUnreadable").map(String::as_str),
        Some("2")
    );

    // Once readable, each window resolves against the visible Space: the
    // hidden one closes as notAdopted even though it is minimized, the
    // visible one is adopted like any startup window.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.unreadable_window_spaces.clear();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_decisions.get(WindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "neither resolution may move a window that is still minimized"
    );
}

#[test]
fn application_launch_attaches_observation_in_the_launch_batch() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4242)],
        "a launch must attach the observer before the first window exists"
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the launch still schedules the settled reconcile");
    assert!(
        mark.contains(spool_domain::DirtyReason::ApplicationLaunched),
        "registration must not replace the launch dirty mark"
    );
}

#[test]
fn application_activation_retries_observation() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(4343)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4343)],
        "activation is the retry point for a failed launch registration"
    );
}

#[test]
fn failed_application_observation_is_diagnosed_with_its_polling_fallback() {
    let observer = TestObserver::default();
    observer
        .event_failures
        .borrow_mut()
        .insert(ProcessId(4242), "AXObserverCreate failed".into());
    let (mut host, _world, diagnostics, _observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        observer,
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .find(|event| event.message == "window observation could not be established")
        .expect("a failed registration must be diagnosed");
    assert_eq!(failure.fields.get("pid").map(String::as_str), Some("4242"));
    assert_eq!(
        failure.fields.get("fallback").map(String::as_str),
        Some("sessionWindowSetPoll"),
        "the diagnostic must name how the application is still covered"
    );
}

#[test]
fn an_application_that_undoes_the_fast_path_write_is_reasserted_and_then_hands_off() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    host.on_window_fact(WindowFactChange::Appeared(window_id));
    let target = expected_target_frame(&host.engine, window_id, display);
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));
    let writes_after_fast_path = writes_to_window(&world, window_id);

    // A newly launched application's opening animation restores its default
    // frame after the fast-path write and posts no further notification.
    world.borrow_mut().frames.insert(window_id, default_frame);
    let mut clock = std::time::Instant::now();
    let mut later = || {
        clock += Duration::from_secs(1);
        clock
    };
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 1,
        "the confirmation re-asserts the settled target"
    );
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));

    // The first confirmation can still race the animation, so one more loss
    // gets one more attempt.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2
    );

    // A third loss is diagnosed and handed back to the reconcile instead of
    // rewriting the frame forever.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2,
        "confirmation attempts are bounded"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.fields.get("reason").map(String::as_str) == Some("frame not retained")
        }),
        "an application that keeps rejecting its target must be diagnosed"
    );
}

/// Checkbox 1 + 2: a window on the fullscreen Space joins no chain and no
/// floating layer, and the sibling display's own window is still adopted and
/// laid out on the sibling display's `visibleFrame`.
///
/// The fullscreen window deliberately does *not* report the per-window
/// full-screen flag: the Space's own kind is what must keep it out, so this
/// test fails if the adoption rule only leaned on `is_full_screen`.
#[test]
fn a_fullscreen_sibling_still_tiles_the_other_display() {
    let tiled = WindowId(51);
    let fullscreen = WindowId(52);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let fullscreen_window = window_on_display(&displays[1], fullscreen);
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), fullscreen_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &fullscreen_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (fullscreen, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    // The platform enumerates by CG bounds, not by Space ownership (§2.1).
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let fullscreen_frame_before = world.borrow().frames[&fullscreen];

    host.start();

    assert_eq!(
        host.engine.window_space(tiled),
        Some(SpaceId(1)),
        "the sibling display's user desktop still adopts its window"
    );
    assert_eq!(
        host.engine.window_space(fullscreen),
        None,
        "a window on a native fullscreen Space is never managed (§6.2)"
    );
    assert!(
        !host
            .engine
            .initialized_spaces()
            .into_iter()
            .any(|space| host.engine.contains_window_in_space(space, fullscreen)),
        "the fullscreen window appears in no chain and no floating layer"
    );
    let tiled_frame = world.borrow().frames[&tiled];
    assert!(
        frame_contains_point(
            displays[0].visible_frame,
            Point::new(tiled_frame.origin.x + 1.0, tiled_frame.origin.y + 1.0)
        ),
        "the sibling window is laid out inside the left display: {tiled_frame:?}"
    );
    assert_eq!(
        world.borrow().frames[&fullscreen],
        fullscreen_frame_before,
        "Spool writes no geometry for a fullscreen window it does not manage"
    );
    assert!(
        !diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&fullscreen.0.to_string())
        }),
        "a window on a native fullscreen Space is excluded by design, not \
         diagnosed as an unmanaged window on every pass: {:?}",
        diagnostics.0.borrow()
    );
}

/// Checkbox 3: one display entering native fullscreen does not pause the
/// engine. Pause still comes only from the user switch or Stage Manager (Q8).
#[test]
fn one_display_in_fullscreen_does_not_pause_the_engine() {
    let (mut host, world, _) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let window = window_on_display(&displays[0], WindowId(53));
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(53), vec![SpaceId(1)]);
    world.borrow_mut().displays = displays;

    host.start();

    assert_eq!(
        host.engine.pause_reason(),
        None,
        "a fullscreen Space is a per-display fact, not a global pause (Q8)"
    );
    assert!(
        host.engine.effective_tiling_enabled(),
        "the engine keeps tiling the sibling display"
    );
}

/// Checkbox 6: a fullscreen Space appearing or disappearing only changes that
/// display's Space strip and `alt+N` resolution. Leaving full screen re-adopts
/// the window by the existing unbind/rebind rule, and no sibling is disturbed.
#[test]
fn leaving_fullscreen_readopts_the_window_and_leaves_the_sibling_alone() {
    let tiled = WindowId(61);
    let returning = WindowId(62);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    let mut returning_window = window_on_display(&displays[1], returning);
    returning_window.is_full_screen = true;
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), returning_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &returning_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (returning, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(returning), None);
    assert_eq!(host.engine.window_space(tiled), Some(SpaceId(1)));
    // The fullscreen Space is a real entry in the display's own strip, so it
    // is a real `alt+N` step. The Space ids interleave, so index 2 on the
    // right display is the fullscreen Space, not "id 2".
    assert_eq!(
        spool_domain::space_at_index(&displays[1], 2),
        Some(SpaceId(2)),
        "the fullscreen Space stays in the strip while it exists"
    );

    // The user leaves full screen: the window returns to the right display's
    // user desktop (Space 1), and the right display shows Space 1 again.
    world.borrow_mut().windows[1].is_full_screen = false;
    world
        .borrow_mut()
        .spaces
        .insert(returning, vec![SpaceId(1)]);
    displays[1].current_space = Some(SpaceId(1));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(1),
        kind: SpaceType::UserDesktop,
    }]);
    world.borrow_mut().displays = displays;
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.engine.window_space(returning),
        Some(SpaceId(1)),
        "leaving full screen re-adopts the window by the existing rule (§4.2)"
    );
    assert_eq!(
        host.engine.window_space(tiled),
        Some(SpaceId(1)),
        "the sibling display's window is untouched by the transition"
    );
    // Leaving full screen may move focus; what it must never do is leave the
    // Focus Owner naming a window outside every Known Space.
    let owner = host.engine.focus_owner();
    assert!(
        match owner {
            FocusOwner::None => true,
            FocusOwner::Tiling(window) | FocusOwner::Floating(window) => host
                .engine
                .initialized_spaces()
                .into_iter()
                .any(|space| host.engine.contains_window_in_space(space, window)),
        },
        "the transition never strands the Focus Owner outside every Known Space: {owner:?}"
    );
}

/// A fullscreen Space the *active* display shows must not become the engine's
/// current Space when the pass restores it afterwards: the engine keeps a
/// Owned Space (spec §6.4), even though the active display is the fullscreen
/// one. The model starts on Space 8 — a Visible but fullscreen Space — which is
/// exactly the residue a naive "active display wins" restore would keep.
#[test]
fn a_fullscreen_active_display_never_becomes_the_engine_current_space() {
    let tiled = WindowId(71);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    // Make the fullscreen display the active one: the trap this test targets.
    displays[0].is_active = false;
    displays[1].is_active = true;
    let window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world.borrow_mut().spaces.insert(tiled, vec![SpaceId(1)]);
    world.borrow_mut().displays = displays.clone();
    // The active-Space reader reports the fullscreen Space, the way a reader
    // that only looks at the frontmost display would. It must not be adopted.
    world.borrow_mut().space = SpaceId(2);
    host.start();
    // Sit the model on the fullscreen Space, as a traversal or a previous
    // focus could have left it.
    host.engine.ensure_space(SpaceId(2));
    host.engine.switch_space(SpaceId(2));

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(1)),
        "the engine leaves the fullscreen Space for a Managed one"
    );
    assert_eq!(host.engine.window_space(tiled), Some(SpaceId(1)));
}

/// RM-RECON-001: a Fixed Floating Window (no `AXSize`) must never enter the
/// Window Chain.
///
/// The probe daemon seeds its chain from a named id set before any window
/// facts are read. When that set names a non-resizable window, the old seed
/// put it in a Slot: the chain was one slot long at boot, the first layout pass
/// wrote `AXSize` to it (refused with `AXError(-25200)`), and the reconcile that
/// followed demoted it. The chain length therefore changed mid-case, which is
/// the deterministic RM-RECON-001 failure. A non-resizable window is a Floating
/// Layer member from the first read, never a chain member.
#[test]
fn a_non_resizable_window_never_enters_the_window_chain() {
    let resizable = WindowId(41);
    let fixed = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    // The active-Space reader must name the Space the display shows, or the
    // seed would build its chain somewhere the assertions never look.
    world.borrow_mut().space = SpaceId(1);
    let fixed_live = LiveWindow {
        is_resizable: false,
        ..live_window(fixed)
    };
    world.borrow_mut().windows = vec![live_window(resizable), fixed_live];
    world.borrow_mut().spaces =
        HashMap::from([(resizable, vec![SpaceId(1)]), (fixed, vec![SpaceId(1)])]);

    host.seed_restore_probe_windows(&[resizable, fixed]);

    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![resizable, fixed],
        "the seed accounts for every named window"
    );
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "only the resizable window earns a Window Chain slot"
    );
    assert_eq!(
        host.engine
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .order(),
        &[fixed],
        "a non-resizable window is a Floating Layer member"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(1))
            .unwrap()
            .ratios()
            .len(),
        0,
        "a one-slot chain has no slot ratios to grow"
    );

    // A real seeded Space is laid out next; the fixed window must receive no
    // write, and the chain must not shrink when classification reads it.
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "classification keeps the fixed window out of the chain"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("write:{}", fixed.0)),
        "a non-resizable window is never written by a layout pass"
    );
}

/// The seed's demotion needs a readable fact. A window whose AX element could
/// not be read is a missing fact, not a window saying it cannot tile
/// (ADR-0032), so the seed keeps the chain membership the fixture was built
/// around and the next readable reconcile decides.
#[test]
fn an_unreadable_seed_window_keeps_its_chain_slot() {
    let resizable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![live_window(resizable), live_window(unreadable)];
    world.borrow_mut().spaces = HashMap::from([
        (resizable, vec![SpaceId(1)]),
        (unreadable, vec![SpaceId(1)]),
    ]);
    // Every AX-derived field is a default, the shape a failed element read
    // produces.
    world.borrow_mut().ax_facts_missing.insert(unreadable);

    host.seed_restore_probe_windows(&[resizable, unreadable]);

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable, unreadable],
        "a seed cannot demote a window on a missing read"
    );
}

#[test]
fn the_visible_difference_follows_the_window_stack_without_polling() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let handle = last_slot_handle_placement(&interaction).handle_rect;
    // An occluder covering the handle's right half, in front of everything.
    let occluder_rect = Rect::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y,
        handle.size.width,
        handle.size.height,
    );
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        occluder_rect,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let refreshed = last_slot_handle_placement(&interaction);
    assert!(
        !refreshed.visible_rects.is_empty(),
        "the handle keeps its uncovered left half"
    );
    let visible = &refreshed.visible_rects[0];
    assert!(
        visible.size.width < handle.size.width && visible.origin.x <= handle.origin.x,
        "only the left (uncovered) half survives: {visible:?} of {handle:?}"
    );
    let point = handle_hit_point(&refreshed).expect("the left half has a centre");
    assert!(
        refreshed.handle_rect.contains(point) && !occluder_rect.contains(point),
        "the surviving pixel is handle pixels outside the occluder"
    );
}

#[test]
fn a_fully_covered_handle_carries_an_empty_difference_and_no_hoverable_pixel() {
    let (mut host, world, interaction, diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        Rect::new(0.0, 0.0, 10_000.0, 10_000.0),
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let covered = last_slot_handle_placement(&interaction);
    assert!(
        covered.visible_rects.is_empty(),
        "a handle behind a full-screen window has no reachable pixel"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("slot drag handle visibility")),
        "an empty difference is a first-class answer, not an error: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn a_pointer_inside_the_difference_enters_and_a_pass_through_never_reveals() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();
    let point = handle_hit_point(&last_slot_handle_placement(&interaction))
        .expect("an unoccluded handle has a visible centre");

    // A quick crossing: inside then out before the enter delay elapses.
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point,
    });
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: Point::new(5000.0, 5000.0),
    });
    host.on_tick();
    assert!(
        last_slot_handle_placement(&interaction)
            .handle_rect
            .contains(point),
        "the placement survives a pass-through: the machine never got to reveal"
    );
}

#[test]
fn gestures_freeze_the_reveal_machine() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    let point = handle_hit_point(&last_slot_handle_placement(&interaction))
        .expect("an unoccluded handle has a visible centre");
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point,
    });
    // A Split Handle drag takes the pointer; motion events must not touch the
    // machine afterwards.
    let tree = host.engine.current_space_view().unwrap().spine_tree();
    let split =
        spool_domain::split_handle_placements(&tree, host.target_display().unwrap().visible_frame)
            .into_iter()
            .next()
            .expect("two windows expose one split handle");
    let split_point = Point::new(
        split.handle_rect.origin.x + split.handle_rect.size.width / 2.0,
        split.handle_rect.origin.y + split.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: split_point,
    });
    assert!(
        host.split_handle_drag.is_active(),
        "the Split Handle drag started"
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: split_point,
    });
    host.on_tick();
    assert!(
        last_slot_handle_placement(&interaction)
            .handle_rect
            .contains(point),
        "a frozen machine leaves the placement untouched"
    );
}

#[test]
fn tiling_off_resets_the_reveal_context() {
    let (mut host, _world, interaction, _diagnostics) = hover_handle_host();
    host.execute(EngineCommand::Toggle);
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "clear-presentation"),
        "tiling-off clears the interaction presentation: {:?}",
        interaction.events.borrow()
    );
}
