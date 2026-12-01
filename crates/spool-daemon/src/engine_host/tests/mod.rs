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
mod floating;
mod floating_2;
mod floating_3;
mod focus;
mod focus_2;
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
mod membership;
mod membership_2;
mod park;
mod park_2;
mod park_3;
mod park_4;
mod reconcile;
mod reconcile_2;
mod reconcile_3;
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
pub(crate) use floating::*;
pub(crate) use floating_2::*;
pub(crate) use floating_3::*;
pub(crate) use focus::*;
pub(crate) use focus_2::*;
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
pub(crate) use membership::*;
pub(crate) use membership_2::*;
pub(crate) use park::*;
pub(crate) use park_2::*;
pub(crate) use park_3::*;
pub(crate) use park_4::*;
pub(crate) use reconcile::*;
pub(crate) use reconcile_2::*;
pub(crate) use reconcile_3::*;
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
