//! `ActiveDisplayMarker`'s single owner and its freshness rule.
//!
//! The marker is a projection of one observation: the display macOS puts the
//! menu bar on. Three paths used to write it — the startup sample, a real-time
//! read on `DisplayChanged`, and the native-Space reconciliation pass — with two
//! different freshness rules. It now has one writer, `reconcile_native_spaces`,
//! and one rule: the holder is the display this epoch's observation names, and
//! an unavailable read keeps the last known holder instead of clearing it.
//!
//! These tests hold that line from startup through a `DisplayChanged` switch, a
//! focus-driven recheck, a hot-plug removal and re-add, and across the pairing
//! with `ActiveWorkspaceMarker` (both written in the same pass, same epoch).

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::ActiveDisplay;
use crate::ecs::state::StateEvent;
use crate::ecs::topology::NativeTopology;
use crate::ecs::{ActiveDisplayMarker, ActiveWorkspaceMarker};
use crate::events::Event;
use crate::manager::Display;
use crate::platform::WorkspaceId;
use crate::tests::*;

/// A third physical display, used only by the hot-plug leg of AC-6.
const NEW_DISPLAY_ID: u32 = 3;
const NEW_WORKSPACE_ID: WorkspaceId = 30;

fn ext_bounds() -> IRect {
    IRect::new(
        TEST_DISPLAY_WIDTH,
        0,
        TEST_DISPLAY_WIDTH + EXT_DISPLAY_WIDTH,
        EXT_DISPLAY_HEIGHT,
    )
}

fn new_bounds() -> IRect {
    IRect::new(0, -TEST_DISPLAY_HEIGHT, EXT_DISPLAY_WIDTH, 0)
}

fn active_display_ids(world: &mut World) -> Vec<u32> {
    let mut query = world.query_filtered::<&Display, With<ActiveDisplayMarker>>();
    query.iter(world).map(Display::id).collect()
}

fn active_display_entity(world: &mut World) -> Option<Entity> {
    let mut query = world.query_filtered::<Entity, With<ActiveDisplayMarker>>();
    query.iter(world).next()
}

fn active_workspace_ids(world: &mut World) -> Vec<WorkspaceId> {
    let mut query = world.query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    query.iter(world).map(LayoutStrip::id).collect()
}

fn active_workspace_entities(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<Entity, With<ActiveWorkspaceMarker>>();
    query.iter(world).collect()
}

/// Both markers written by the same pass share an epoch, so their holders are
/// zero together: a known epoch has exactly one of each, and an unavailable
/// read keeps both rather than moving one alone.
fn assert_paired_single_holder(harness: &mut TestHarness) {
    let displays = active_display_ids(harness.world());
    let workspaces = active_workspace_ids(harness.world());
    assert!(
        displays.len() <= 1,
        "at most one display may hold the marker, got {displays:?}"
    );
    assert!(
        workspaces.len() <= 1,
        "at most one strip may hold the marker, got {workspaces:?}"
    );
    assert_eq!(
        displays.is_empty(),
        workspaces.is_empty(),
        "display holders {displays:?} and workspace holders {workspaces:?} must be zero together"
    );
}

/// The holder strip's parent is the display carrying `ActiveDisplayMarker`, and
/// the document's `active` fields agree with the live observation.
fn assert_active_state_consistent(harness: &mut TestHarness) {
    let display_ids = active_display_ids(harness.world());
    assert_eq!(display_ids.len(), 1, "exactly one display is active");
    let display_id = display_ids[0];
    let visible = harness
        .world()
        .resource::<NativeTopology>()
        .visible_space(display_id);
    let holders = active_workspace_entities(harness.world());
    assert_eq!(holders.len(), 1, "exactly one marker holder");
    let parent = harness
        .world()
        .get::<ChildOf>(holders[0])
        .map(ChildOf::parent);
    assert_eq!(
        parent,
        active_display_entity(harness.world()),
        "the holder's parent must be the active display"
    );

    let state = extract(harness);
    assert_eq!(state.active.display_id, Some(display_id));
    assert_eq!(state.active.space_id, visible);
}

fn extract(harness: &mut TestHarness) -> crate::ecs::state::SpoolQueryState {
    harness
        .world()
        .run_system_once(|state: crate::ecs::state::QueryStateParams| state.extract())
        .unwrap()
        .unwrap()
}

// ---------------------------------------------------------------------------
// AC-1: the reconciliation pass is the marker's only production writer.
// ---------------------------------------------------------------------------

/// AC-1 (structural): a later change cannot quietly re-open a second write
/// path. The compiler cannot see this — the marker is a component, and any
/// system with a `Commands` may insert it — so the lock is a source scan, like
/// the R4 focus-gate lock in `selected_tab.rs`. Line numbers drift; the write
/// shapes do not.
#[test]
fn the_reconciliation_pass_is_the_only_marker_writer() {
    let systems = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ecs/systems.rs"));
    let display = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ecs/display.rs"));
    let native_space = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/ecs/native_space.rs"
    ));

    // The startup sample spawns a bare display: the marker is not a spawn
    // argument any more.
    assert!(
        !systems.contains("display.clone(), ActiveDisplayMarker"),
        "gather_displays must spawn a bare display; the marker is reconcile-owned"
    );

    // Insert: exactly one, in the reconciliation pass.
    assert_eq!(
        native_space
            .matches("try_insert(ActiveDisplayMarker)")
            .count(),
        1,
        "reconcile_native_spaces is the sole insert site"
    );
    assert_eq!(
        display.matches("try_insert(ActiveDisplayMarker)").count(),
        0,
        "the event relay must not insert the marker"
    );

    // Remove: the reconciliation pass and the cleanup safety net, nothing else.
    assert_eq!(
        native_space
            .matches("try_remove::<ActiveDisplayMarker>()")
            .count(),
        1,
        "reconcile_native_spaces is the sole removal site"
    );
    assert_eq!(
        display
            .matches("try_remove::<ActiveDisplayMarker>()")
            .count(),
        1,
        "the cleanup observer is the only removal in display.rs"
    );
}

// ---------------------------------------------------------------------------
// AC-2: startup establishes the holder in the first frame; a no-op epoch is a
// zero-write epoch.
// ---------------------------------------------------------------------------

#[test]
fn startup_marks_exactly_the_active_display() {
    let mut harness =
        TestHarness::new().with_display(EXT_DISPLAY_ID, ext_bounds(), vec![EXT_WORKSPACE_ID]);

    harness.pump_frames(1);

    assert_eq!(
        active_display_ids(harness.world()),
        vec![TEST_DISPLAY_ID],
        "the startup chain must leave exactly the active display marked"
    );
    let id = harness
        .world()
        .run_system_once(|active: ActiveDisplay| active.display().id())
        .expect("ActiveDisplay must be constructible after the first frame");
    assert_eq!(id, TEST_DISPLAY_ID);
    assert_paired_single_holder(&mut harness);

    let holder = active_display_entity(harness.world());
    harness.pump_frames(10);
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);
    assert_eq!(
        active_display_entity(harness.world()),
        holder,
        "a no-op epoch must not rewrite the holder entity"
    );
}

// ---------------------------------------------------------------------------
// AC-3: a DisplayChanged switch moves both markers on the same frame.
// ---------------------------------------------------------------------------

#[test]
fn a_display_change_moves_both_markers_on_the_same_frame() {
    let mut harness = TestHarness::new()
        .with_display(EXT_DISPLAY_ID, ext_bounds(), vec![EXT_WORKSPACE_ID])
        .with_windows(1);
    // Prime past a heartbeat so the switch cannot be served by the one-second
    // sample; only the DisplayChanged invalidation can move the marker in one
    // frame.
    harness.pump_frames(33);
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![TEST_WORKSPACE_ID]
    );

    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    harness.world().write_message(Event::DisplayChanged);
    harness.pump_frames(1);

    assert_eq!(
        active_display_ids(harness.world()),
        vec![EXT_DISPLAY_ID],
        "the display marker must follow the menu bar in one frame"
    );
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![EXT_WORKSPACE_ID],
        "the Space marker must move on the same frame, from the same pass"
    );
    assert_active_state_consistent(&mut harness);
}

// ---------------------------------------------------------------------------
// AC-4: an unavailable read keeps the holder; it is not evidence of a change.
// ---------------------------------------------------------------------------

#[test]
fn unknown_active_reads_keep_the_holder_and_active_display_usable() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(15);
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);
    let display_holder = active_display_entity(harness.world());
    let workspace_holder = active_workspace_entities(harness.world());

    harness
        .mock_state
        .script_active_display_queries(std::iter::repeat_n(Err(()), 400));
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, std::iter::repeat_n(Err(()), 400));
    harness.world().write_message(Event::DisplayChanged);

    for frame in 0..15 {
        harness.pump_frames(1);
        assert_eq!(
            active_display_ids(harness.world()),
            vec![TEST_DISPLAY_ID],
            "an unknown read must retain the last known display at frame {frame}"
        );
        assert_eq!(
            active_display_entity(harness.world()),
            display_holder,
            "the retained holder must be the same entity at frame {frame}"
        );
        assert_eq!(
            active_workspace_entities(harness.world()),
            workspace_holder,
            "the paired Space marker must be retained at frame {frame}"
        );
        let id = harness
            .world()
            .run_system_once(|active: ActiveDisplay| active.display().id())
            .unwrap_or_else(|error| panic!("ActiveDisplay must stay constructible: {error}"));
        assert_eq!(id, TEST_DISPLAY_ID, "at frame {frame}");
    }
}

// ---------------------------------------------------------------------------
// AC-5: the DisplayChanged → SpaceChanged nudge is not dropped, including when
// the active-display read fails.
// ---------------------------------------------------------------------------

/// The global-Spaces arrangement: both displays list the same Space, so moving
/// the menu bar does not move `ActiveWorkspaceMarker` and `Added<ActiveWorkspaceMarker>`
/// never fires. Only the nudge can publish the state change.
fn global_spaces_harness() -> TestHarness {
    TestHarness::new().with_display(EXT_DISPLAY_ID, ext_bounds(), vec![TEST_WORKSPACE_ID])
}

fn subscribe(
    name: &str,
    raw: bool,
) -> (
    std::thread::JoinHandle<Vec<StateEvent>>,
    spool_local_ipc::Subscriber,
) {
    let server = spool_local_ipc::Server::bind(name).unwrap();
    let owned = name.to_string();
    let client = std::thread::spawn(move || {
        let mut stream = spool_local_ipc::Client::connect(&owned)
            .unwrap()
            .subscribe(&spool_shared_types::wire::Request::Subscribe { raw })
            .unwrap();
        let mut events = Vec::new();
        while let Ok(event) = stream.recv_blocking() {
            events.push(event);
        }
        events
    });
    let delivery = server.recv_blocking().unwrap();
    delivery.acknowledgement.unwrap().accepted().unwrap();
    let subscriber = delivery.subscriber.unwrap();
    (client, subscriber)
}

/// AC-5 (first branch): the switch reaches subscribers as one `SpaceChanged`
/// naming the new active display and the unchanged Space, plus the
/// `DisplayChanged` that drove it.
#[test]
fn a_display_change_nudges_space_changed_for_subscribers() {
    let name = format!("spool-active-display-nudge-{}", std::process::id());
    let (client, subscriber) = subscribe(&name, false);

    let mut harness = global_spaces_harness();
    harness.pump_frames(33);
    harness.world().write_message(Event::StateSubscribe {
        subscriber: std::sync::Arc::new(subscriber),
        raw: false,
    });
    harness.pump_frames(2);

    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    harness.world().write_message(Event::DisplayChanged);
    harness.pump_frames(3);

    drop(harness);
    let events = client.join().unwrap();

    let space_changed = events
        .iter()
        .filter_map(|event| match event {
            StateEvent::SpaceChanged { active } => Some((active.display_id, active.space_id)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        space_changed,
        vec![(Some(EXT_DISPLAY_ID), Some(TEST_WORKSPACE_ID))],
        "the nudge must publish the new active display with the unchanged Space"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, StateEvent::DisplayChanged { .. })),
        "the DisplayChanged that drove the nudge must also reach subscribers"
    );
}

/// AC-5 (second branch): the nudge is unconditional, so a frame whose
/// active-display read fails still delivers it. The deduped `StateEvent::SpaceChanged`
/// is suppressed because the retained state did not change, so the raw stream
/// is where the nudge is visible — and it is exactly one.
#[test]
fn the_nudge_survives_a_failed_active_display_read() {
    let name = format!("spool-active-display-nudge-raw-{}", std::process::id());
    let (client, subscriber) = subscribe(&name, true);

    let mut harness = global_spaces_harness();
    harness.pump_frames(33);
    harness.world().write_message(Event::StateSubscribe {
        subscriber: std::sync::Arc::new(subscriber),
        raw: true,
    });
    harness.pump_frames(2);

    harness
        .mock_state
        .script_active_display_queries(std::iter::repeat_n(Err(()), 400));
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, std::iter::repeat_n(Err(()), 400));
    harness.world().write_message(Event::DisplayChanged);
    harness.pump_frames(3);

    drop(harness);
    let events = client.join().unwrap();

    let count_raw = |wanted: &str| {
        events
            .iter()
            .filter(|event| matches!(event, StateEvent::RawEvent { name, .. } if name == wanted))
            .count()
    };
    assert_eq!(
        count_raw("space_changed"),
        1,
        "the nudge must be sent exactly once even when the active-display read fails"
    );
    assert_eq!(
        count_raw("display_changed"),
        1,
        "the DisplayChanged that drove the nudge is delivered"
    );
}

// ---------------------------------------------------------------------------
// AC-6: the three ownership paths, plus a hot-plug, keep a single paired holder.
// ---------------------------------------------------------------------------

#[test]
fn the_marker_stays_a_single_paired_holder_across_all_three_paths() {
    let mut harness = TestHarness::new()
        .with_display(EXT_DISPLAY_ID, ext_bounds(), vec![EXT_WORKSPACE_ID])
        .with_windows(1)
        .with_workspace_window(2, EXT_WORKSPACE_ID, |_| {});
    harness.pump_frames(33);
    assert_paired_single_holder(&mut harness);
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);

    // DisplayChanged path.
    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    harness.world().write_message(Event::DisplayChanged);
    for _ in 0..3 {
        harness.pump_frames(1);
        assert_paired_single_holder(&mut harness);
    }
    assert_eq!(active_display_ids(harness.world()), vec![EXT_DISPLAY_ID]);

    // Focus-driven recheck path (no DisplayChanged).
    harness.mock_state.set_active_display(TEST_DISPLAY_ID);
    harness.mock_state.focus_window(0);
    for _ in 0..3 {
        harness.pump_frames(1);
        assert_paired_single_holder(&mut harness);
    }
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);

    // Hot-plug removal of the holder: with another display present the marker
    // hands over immediately.
    harness.mock_state.remove_display(TEST_DISPLAY_ID);
    harness.world().write_message(Event::DisplayRemoved {
        display_id: TEST_DISPLAY_ID,
    });
    for _ in 0..3 {
        harness.pump_frames(1);
        assert_paired_single_holder(&mut harness);
    }
    assert_eq!(active_display_ids(harness.world()), vec![EXT_DISPLAY_ID]);

    // ...and when the last display is gone, both markers fall to zero together.
    harness.mock_state.remove_display(EXT_DISPLAY_ID);
    harness.world().write_message(Event::DisplayRemoved {
        display_id: EXT_DISPLAY_ID,
    });
    for _ in 0..3 {
        harness.pump_frames(1);
        assert_paired_single_holder(&mut harness);
    }
    assert!(
        active_display_ids(harness.world()).is_empty(),
        "no display can hold the marker once every display is gone"
    );
    assert!(
        active_workspace_ids(harness.world()).is_empty(),
        "the paired Space marker must fall with it"
    );

    // Hot-plug addition of a new active display restores one paired holder.
    harness
        .mock_state
        .add_display(NEW_DISPLAY_ID, new_bounds(), vec![NEW_WORKSPACE_ID]);
    harness.mock_state.set_active_display(NEW_DISPLAY_ID);
    harness.world().write_message(Event::DisplayAdded {
        display_id: NEW_DISPLAY_ID,
    });
    for _ in 0..5 {
        harness.pump_frames(1);
        assert_paired_single_holder(&mut harness);
    }
    assert_eq!(
        active_display_ids(harness.world()),
        vec![NEW_DISPLAY_ID],
        "the new active display must hold the marker"
    );
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![NEW_WORKSPACE_ID]
    );
    assert_active_state_consistent(&mut harness);
}
