//! The active-Space marker's single owner and the scoped semantics of the
//! document's `active.focused_*` fields.
//!
//! The marker is a projection of one observation: the Space the active display
//! shows. Focus never writes it — a cross-display focus only asks for one
//! targeted re-read. These tests hold that line under a single display, across
//! displays, across a shared Space list, and through destruction, and they pin
//! the scope of `active.focused_*` to the active Space.

use std::collections::HashMap;
use std::time::Duration;

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use crate::config::Config;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::ActiveDisplay;
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::state::{QueryStateParams, SpoolQueryState};
use crate::ecs::topology::NativeTopology;
use crate::ecs::workspace::PendingSpaceDestruction;
use crate::ecs::{ActiveDisplayMarker, ActiveWorkspaceMarker, Floating};
use crate::events::Event;
use crate::manager::Display;
use crate::platform::{WinID, WorkspaceId};
use crate::tests::*;

/// A second Space on the same display, never the visible one in these fixtures.
const B_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;

fn main_bounds() -> IRect {
    IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT)
}

fn ext_bounds() -> IRect {
    IRect::new(
        TEST_DISPLAY_WIDTH,
        0,
        TEST_DISPLAY_WIDTH + EXT_DISPLAY_WIDTH,
        EXT_DISPLAY_HEIGHT,
    )
}

fn active_workspace_ids(world: &mut World) -> Vec<WorkspaceId> {
    let mut query = world.query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    query.iter(world).map(LayoutStrip::id).collect()
}

fn marker_holders(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<Entity, With<ActiveWorkspaceMarker>>();
    query.iter(world).collect()
}

fn active_display_ids(world: &mut World) -> Vec<u32> {
    let mut query = world.query_filtered::<&Display, With<ActiveDisplayMarker>>();
    query.iter(world).map(Display::id).collect()
}

fn strip_for(world: &mut World, space: WorkspaceId) -> Option<Entity> {
    let mut query = world.query::<(Entity, &LayoutStrip)>();
    query
        .iter(world)
        .find_map(|(entity, strip)| (strip.id() == space).then_some(entity))
}

fn strip_owning(harness: &mut TestHarness, window: Entity) -> Option<WorkspaceId> {
    let world = harness.world();
    let mut query = world.query::<&LayoutStrip>();
    query
        .iter(world)
        .find(|strip| strip.contains(window))
        .map(LayoutStrip::id)
}

/// The Space the observation expects to hold the marker, including R1's
/// fallback to whichever display still carries `ActiveDisplayMarker`.
fn marker_expected(world: &mut World) -> Option<WorkspaceId> {
    let fallback = {
        let mut query = world.query_filtered::<&Display, With<ActiveDisplayMarker>>();
        query.iter(world).next().map(Display::id)
    };
    let topology = world.resource::<NativeTopology>();
    topology
        .active_display()
        .or(fallback)
        .and_then(|id| topology.visible_space(id))
}

/// The derived identity of AC-3, valid while every observation read succeeded:
/// the marker holder is exactly the visible strip of a display that is active,
/// and there is at most one.
fn assert_marker_identity(harness: &mut TestHarness) {
    let world = harness.world();
    let active_displays = {
        let mut query = world.query_filtered::<Entity, With<ActiveDisplayMarker>>();
        query.iter(world).collect::<Vec<_>>()
    };
    let mut marked = {
        let mut query = world.query_filtered::<Entity, With<ActiveWorkspaceMarker>>();
        query.iter(world).collect::<Vec<_>>()
    };
    let mut expected = {
        let mut query = world.query::<(
            Entity,
            &LayoutStrip,
            &ChildOf,
            Has<VisibleNativeSpaceMarker>,
            Has<PendingSpaceDestruction>,
        )>();
        query
            .iter(world)
            .filter(|(_, _, child, visible, pending)| {
                *visible && !*pending && active_displays.contains(&child.parent())
            })
            .map(|(entity, ..)| entity)
            .collect::<Vec<_>>()
    };
    marked.sort();
    expected.sort();
    assert_eq!(
        marked, expected,
        "the holder must be exactly the visible strip of an active display"
    );
    assert!(marked.len() <= 1, "at most one strip may hold the marker");
    if marker_expected(world).is_some() {
        assert!(
            !marked.is_empty(),
            "a known expected Space forbids an empty set"
        );
    }
}

fn assert_one_strip_per_space(harness: &mut TestHarness) {
    let world = harness.world();
    let mut counts: HashMap<WorkspaceId, usize> = HashMap::new();
    let mut query = world.query::<&LayoutStrip>();
    for strip in query.iter(world) {
        *counts.entry(strip.id()).or_insert(0) += 1;
    }
    for (space, count) in counts {
        assert_eq!(count, 1, "Space {space} must project exactly one strip");
    }
}

/// The document's active display and Space agree with the live observation, and
/// the marker's parent is the display carrying `ActiveDisplayMarker`.
fn assert_active_state_consistent(harness: &mut TestHarness) {
    let display_ids = active_display_ids(harness.world());
    assert_eq!(display_ids.len(), 1, "exactly one display is active");
    let display_id = display_ids[0];
    let visible = harness
        .world()
        .resource::<NativeTopology>()
        .visible_space(display_id);
    let holders = marker_holders(harness.world());
    assert_eq!(holders.len(), 1, "exactly one marker holder");
    let parent = harness
        .world()
        .get::<ChildOf>(holders[0])
        .map(ChildOf::parent);
    let expected_display = harness
        .world()
        .query_filtered::<Entity, With<ActiveDisplayMarker>>()
        .iter(harness.world())
        .next();
    assert_eq!(
        parent, expected_display,
        "the holder's parent must be the active display"
    );

    let state = extract(harness);
    assert_eq!(state.active.display_id, Some(display_id));
    assert_eq!(state.active.space_id, visible);
}

fn extract(harness: &mut TestHarness) -> SpoolQueryState {
    harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract())
        .unwrap()
        .unwrap()
}

/// AC-1: a focus observation in a non-visible Space of the active display never
/// moves the marker, and the navigation history still records that Space.
#[test]
fn focus_in_a_non_visible_space_does_not_move_the_marker() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_workspace_window(1, B_WORKSPACE_ID, |_| {});
    harness.pump_frames(15);
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![TEST_WORKSPACE_ID]
    );
    let window = find_window_entity(1, harness.world());
    assert_eq!(
        strip_owning(&mut harness, window),
        Some(B_WORKSPACE_ID),
        "precondition: the focused window is laid out in B"
    );

    harness.mock_state.focus_window(1);
    for frame in 0..15 {
        harness.pump_frames(1);
        assert_eq!(
            active_workspace_ids(harness.world()),
            vec![TEST_WORKSPACE_ID],
            "the marker must stay on the visible Space at frame {frame}"
        );
    }

    let recorded = harness
        .world()
        .resource::<FocusCoordinator>()
        .last_matching(B_WORKSPACE_ID, |_| true);
    assert_eq!(
        recorded,
        Some(window),
        "record_navigation must still see the focused window's Space"
    );
    let b = strip_for(harness.world(), B_WORKSPACE_ID).expect("B strip");
    assert!(
        harness.world().get::<ActiveWorkspaceMarker>(b).is_none(),
        "B must never hold the marker"
    );
}

/// AC-2: a cross-display focus follows within three frames — well under the
/// heartbeat — and the marker moves on the same frame as the display marker.
#[test]
fn cross_display_focus_follows_within_three_frames() {
    let mut harness = TestHarness::new()
        .with_display(EXT_DISPLAY_ID, ext_bounds(), vec![EXT_WORKSPACE_ID])
        .with_windows(1)
        .with_workspace_window(2, EXT_WORKSPACE_ID, |_| {});
    // Prime past a heartbeat (every 10 frames at `ManualDuration(100ms)`), so
    // the audit clock is near zero when the switch happens and the three-frame
    // assertion window below cannot contain a full `sample()`. Otherwise a
    // heartbeat at the first frame would move the display marker and the Space
    // marker together, and the test would pass with the recheck deleted.
    harness.pump_frames(33);
    harness.mock_state.take_focus_requests();
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![TEST_WORKSPACE_ID]
    );
    assert_eq!(active_display_ids(harness.world()), vec![TEST_DISPLAY_ID]);

    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    harness.mock_state.focus_window(2);
    harness.pump_frames(3);

    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![EXT_WORKSPACE_ID],
        "the active Space follows the menu-bar display within three frames"
    );
    assert_eq!(
        active_display_ids(harness.world()),
        vec![EXT_DISPLAY_ID],
        "the display marker must have moved on the same frame"
    );
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        Vec::<WinID>::new(),
        "the cross-display follow must not push focus anywhere"
    );
}

/// AC-3: the derived identity holds every frame across a shared Space list and
/// through a destruction.
#[test]
fn the_marker_identity_holds_through_shared_spaces_and_a_destruction() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_display(
            EXT_DISPLAY_ID,
            ext_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        );
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, B_WORKSPACE_ID, false);
    harness
        .mock_state
        .activate_workspace(EXT_DISPLAY_ID, B_WORKSPACE_ID, false);
    harness.mock_state.set_active_display(TEST_DISPLAY_ID);

    for _ in 0..25 {
        harness.pump_frames(1);
        assert_marker_identity(&mut harness);
    }

    // macOS moves both displays to a different Space, then the shared visible
    // Space is destroyed.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .activate_workspace(EXT_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, B_WORKSPACE_ID);
    harness
        .mock_state
        .destroy_workspace(EXT_DISPLAY_ID, B_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: B_WORKSPACE_ID,
    });
    harness.world().write_message(Event::SpaceChanged);

    for _ in 0..40 {
        harness.pump_frames(1);
        assert_marker_identity(&mut harness);
    }
}

/// A minimal tracing layer that records each event's `message` field, so a test
/// can count a diagnostic without a full subscriber stack. Mirrors the local
/// layer in `tests/native_focus.rs`.
#[derive(Clone, Default)]
struct Messages(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Messages {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Visitor(String);
        impl tracing::field::Visit for Visitor {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        let mut visitor = Visitor(String::new());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }
}

/// AC-4: an unknown active display / visible Space is not evidence that the
/// holder changed. The last known holder is retained and `ActiveDisplay` stays
/// constructible, so its consumers are not silently skipped.
#[test]
fn unknown_active_reads_keep_the_marker_and_active_display_usable() {
    use tracing_subscriber::prelude::*;

    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(15);
    assert_eq!(marker_holders(harness.world()).len(), 1);

    harness.mock_state.script_active_display_queries([Err(())]);
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, [Err(())]);
    harness.world().write_message(Event::SpaceChanged);

    // The diagnostic under test is emitted from `reconcile_native_spaces`. Run
    // the schedules inline so the thread-local capture below can see it: the
    // plain harness fans systems out to the task pool, where a thread-local
    // subscriber would miss the event.
    {
        use bevy::ecs::schedule::{ScheduleLabel as _, SingleThreadedExecutor};
        for label in [
            PreUpdate.intern(),
            Update.intern(),
            PostUpdate.intern(),
            Last.intern(),
        ] {
            harness.app.edit_schedule(label, |schedule| {
                schedule.set_executor(SingleThreadedExecutor::new());
            });
        }
    }

    let logs = Messages::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(logs.clone()), || {
        harness.pump_frames(2);
    });

    assert_eq!(
        marker_holders(harness.world()).len(),
        1,
        "an unknown read must retain the last known holder"
    );
    let unknown_read_reports = logs
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|message| message.contains("unable to read visible Space"))
        .count();
    assert_eq!(
        unknown_read_reports, 1,
        "one unknown visible-Space read in one epoch is reported exactly once \
         (at most one per epoch, never once per display pass)"
    );
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![TEST_WORKSPACE_ID]
    );
    let strip_id = harness
        .world()
        .run_system_once(|active: ActiveDisplay| active.active_strip().id())
        .expect("ActiveDisplay must remain constructible, or its systems are skipped");
    assert_eq!(strip_id, TEST_WORKSPACE_ID);
}

#[derive(Resource, Default)]
struct AddedActiveMarkers(usize);

fn count_added_active_markers(
    query: Query<Entity, Added<ActiveWorkspaceMarker>>,
    mut count: ResMut<AddedActiveMarkers>,
) {
    if !query.is_empty() {
        count.0 += 1;
    }
}

/// AC-5: a focus into another Space of the same display signals no
/// `SpaceChanged`, because no marker is added. The document instead reports the
/// focus scope as `None`.
#[test]
fn focus_in_a_non_visible_space_broadcasts_no_space_change() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_workspace_window(1, B_WORKSPACE_ID, |_| {});
    harness.world().init_resource::<AddedActiveMarkers>();
    harness.app.add_systems(Update, count_added_active_markers);
    harness.pump_frames(15);
    harness.world().resource_mut::<AddedActiveMarkers>().0 = 0;

    harness.mock_state.focus_window(1);
    harness.pump_frames(15);

    assert_eq!(
        harness.world().resource::<AddedActiveMarkers>().0,
        0,
        "focus must not add the marker, so no SpaceChanged is signalled"
    );
    let state = extract(&mut harness);
    assert_eq!(state.active.space_id, Some(TEST_WORKSPACE_ID));
    assert_eq!(state.active.focused_window_id, None);
}

/// AC-5 (broadcast half): the focus into another Space reaches subscribers as
/// exactly one `WindowFocused` naming no window and the active Space — the
/// derivation `query.rs` makes from `active.*` — while the marker never moves,
/// so no `SpaceChanged` is pushed.
#[test]
fn focus_in_a_non_visible_space_broadcasts_one_window_focused_with_no_window_id() {
    use crate::ecs::state::StateEvent;
    use spool_shared_types::wire::Request;

    let name = format!("spool-active-owner-focus-test-{}", std::process::id());
    let server = spool_local_ipc::Server::bind(&name).unwrap();
    let client = std::thread::spawn(move || {
        let mut stream = spool_local_ipc::Client::connect(&name)
            .unwrap()
            .subscribe(&Request::Subscribe { raw: false })
            .unwrap();
        let mut events = Vec::new();
        while let Ok(event) = stream.recv_blocking() {
            events.push(event);
        }
        events
    });
    let delivery = server.recv_blocking().unwrap();
    delivery.acknowledgement.unwrap().accepted().unwrap();

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_windows(1)
        .with_workspace_window(1, B_WORKSPACE_ID, |_| {});
    harness.pump_frames(15);
    assert_eq!(
        extract(&mut harness).active.focused_window_id,
        Some(0),
        "precondition: the active Space holds the focused window"
    );

    // Subscribe only once the baseline has settled, so the one event under test
    // is the focus transition rather than startup settling.
    harness.world().write_message(Event::StateSubscribe {
        subscriber: std::sync::Arc::new(delivery.subscriber.unwrap()),
        raw: false,
    });
    harness.pump_frames(2);

    harness.mock_state.focus_window(1);
    harness.pump_frames(15);

    drop(harness);
    let events = client.join().unwrap();
    let focused = events
        .iter()
        .filter_map(|event| match event {
            StateEvent::WindowFocused {
                window_id,
                space_id,
                ..
            } => Some((*window_id, *space_id)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        focused,
        vec![(None, Some(TEST_WORKSPACE_ID))],
        "focus into another Space is one WindowFocused with no window id, scoped to the active Space"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, StateEvent::SpaceChanged { .. })),
        "the marker did not move, so no SpaceChanged may be broadcast"
    );
}

/// AC-6(a): the projection is the focused window, taken from the same record the
/// Space row carries.
#[test]
fn active_focus_projection_is_the_focused_window_in_the_active_space() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(15);
    let state = extract(&mut harness);
    assert_eq!(state.active.space_id, Some(TEST_WORKSPACE_ID));
    assert_eq!(state.active.focused_window_id, Some(0));
    let record = state
        .spaces
        .iter()
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 0)
        .expect("window 0 record");
    assert_eq!(
        state.active.focused_bundle_id.as_deref(),
        Some(record.bundle_id.as_str())
    );
    assert_eq!(
        state.active.focused_app_name.as_deref(),
        Some(record.app_name.as_str())
    );
    assert_eq!(
        state.active.focused_window_title.as_deref(),
        Some(record.title.as_str())
    );
}

/// AC-6(b): a float declared in the active Space is part of the row, so its
/// focus is projected.
#[test]
fn active_focus_projection_follows_a_float_declared_in_the_active_space() {
    let config =
        Config::try_from(r#"{"windows":{"float":{"title":"^Floating$","floating":true}}}"#)
            .unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(1)
        .with_workspace_window(1, TEST_WORKSPACE_ID, |window| {
            window.title = "Floating".into();
        });
    harness.pump_frames(15);
    let entity = find_window_entity(1, harness.world());
    assert!(
        harness.world().get::<Floating>(entity).is_some(),
        "precondition: the window is a float"
    );
    harness.mock_state.focus_window(1);
    harness.pump_frames(5);
    assert_eq!(extract(&mut harness).active.focused_window_id, Some(1));
}

/// AC-6(c): focus in another Space yields `None` in every `active.focused_*`
/// field, while the Space row still marks the window — the divergence is
/// explicit.
#[test]
fn active_focus_projection_is_none_when_focus_is_in_another_space() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_workspace_window(1, B_WORKSPACE_ID, |_| {});
    harness.pump_frames(15);
    harness.mock_state.focus_window(1);
    harness.pump_frames(15);

    let state = extract(&mut harness);
    assert_eq!(state.active.space_id, Some(TEST_WORKSPACE_ID));
    assert_eq!(state.active.focused_window_id, None);
    assert_eq!(state.active.focused_bundle_id, None);
    assert_eq!(state.active.focused_app_name, None);
    assert_eq!(state.active.focused_window_title, None);

    let b = state
        .spaces
        .iter()
        .find(|space| space.space_id == B_WORKSPACE_ID)
        .expect("B Space row");
    assert!(
        b.windows
            .iter()
            .any(|window| window.window_id == 1 && window.focused),
        "the Space row must still mark the focused window"
    );
}

/// AC-6(d): a focused entity that is no longer a focus read projects `None`.
#[test]
fn active_focus_projection_is_none_for_an_unavailable_focused_window() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(15);
    let entity = find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(WindowUnavailable::suspended(
            None,
            false,
            None,
            Duration::ZERO,
        ));
    harness.pump_frames(1);
    let state = extract(&mut harness);
    assert_eq!(state.active.space_id, Some(TEST_WORKSPACE_ID));
    assert_eq!(state.active.focused_window_id, None);
}

/// AC-7 branch 2: destroying the active Space while macOS moves to a different
/// id closes without infinite backoff, and the marker moves to the new Space
/// through the single owner rather than a fallback writer.
#[test]
fn destroying_the_active_space_onto_a_different_id_closes_without_backoff() {
    let mut harness = TestHarness::new().with_display(
        TEST_DISPLAY_ID,
        main_bounds(),
        vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
    );
    harness.pump_frames(10);
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![TEST_WORKSPACE_ID]
    );

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, B_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: TEST_WORKSPACE_ID,
    });
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(40);

    assert!(
        strip_for(harness.world(), TEST_WORKSPACE_ID).is_none(),
        "the destroyed strip must despawn; a lingering tombstone is infinite backoff"
    );
    assert_eq!(active_workspace_ids(harness.world()), vec![B_WORKSPACE_ID]);
    let b = strip_for(harness.world(), B_WORKSPACE_ID).expect("B strip");
    assert!(harness.world().get::<ActiveWorkspaceMarker>(b).is_some());
    assert!(harness.world().get::<PendingSpaceDestruction>(b).is_none());
}

/// AC-8: two displays listing the same Spaces produce one strip per Space, one
/// marker on the active display, and consistent document state — including when
/// the active display switches.
#[test]
fn shared_space_lists_produce_one_strip_and_one_marker() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            main_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_display(
            EXT_DISPLAY_ID,
            ext_bounds(),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        );
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, B_WORKSPACE_ID, false);
    harness
        .mock_state
        .activate_workspace(EXT_DISPLAY_ID, B_WORKSPACE_ID, false);
    harness.mock_state.set_active_display(TEST_DISPLAY_ID);

    for _ in 0..25 {
        harness.pump_frames(1);
        assert_one_strip_per_space(&mut harness);
        assert_marker_identity(&mut harness);
        assert_active_state_consistent(&mut harness);
    }

    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    for _ in 0..15 {
        harness.pump_frames(1);
        assert_one_strip_per_space(&mut harness);
        assert_marker_identity(&mut harness);
        assert_active_state_consistent(&mut harness);
    }

    assert_eq!(active_display_ids(harness.world()), vec![EXT_DISPLAY_ID]);
    assert_eq!(
        active_workspace_ids(harness.world()),
        vec![B_WORKSPACE_ID],
        "the shared Space's marker must follow the active display"
    );
}
