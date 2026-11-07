const DEFAULT_TILED_WIDTH: i32 = TEST_WINDOW_WIDTH;

use bevy::prelude::*;
use objc2_core_foundation::CGPoint;

use crate::commands::{Action, Direction, MoveFocus, Operation};
use crate::config::{Config, MainOptions, WindowParams, parse_action};
use crate::ecs::display::FloatingLayer;
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::workspace::{PendingSpaceDestruction, WindowSpaceReassignmentPending};
use crate::position::PositionMode;

#[test]
fn space_recovery_keeps_geometry_frozen_until_membership_is_confirmed() {
    let omitted_space = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, omitted_space],
        )
        .with_display(
            EXT_DISPLAY_ID,
            IRect::new(1200, 0, 2800, 1200),
            vec![EXT_WORKSPACE_ID],
        )
        .with_windows(1)
        .with_workspace_window(1, omitted_space, |_| {});
    harness.pump_frames(30);
    let window = find_window_entity(1, harness.world());
    let source = {
        let world = harness.world();
        world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find_map(|(entity, strip)| (strip.id() == omitted_space).then_some(entity))
            .unwrap()
    };
    let destination = IRect::new(1300, 100, 1700, 900);
    harness.mock_state.update_window(1, |window| {
        window.workspace_id = EXT_WORKSPACE_ID;
    });
    harness
        .mock_state
        .os_set_window_frame_silently(1, destination);
    for space in [TEST_WORKSPACE_ID, omitted_space, EXT_WORKSPACE_ID] {
        harness
            .mock_state
            .script_workspace_membership_queries(space, std::iter::repeat_n(Err(()), 1000));
    }
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, omitted_space);
    harness.world().write_message(Event::DisplayConfigured {
        display_id: TEST_DISPLAY_ID,
    });
    harness.pump_frames(1);
    assert!(
        harness
            .world()
            .get::<PendingSpaceDestruction>(source)
            .is_some()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(window)
            .is_some()
    );
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, omitted_space, false);
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    let writes = harness.mock_state.frame_write_attempts(1);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(30);
    assert_eq!(harness.mock_state.actual_window_frame(1), Some(destination));
    assert_eq!(harness.mock_state.frame_write_attempts(1), writes);
    assert!(
        harness
            .world()
            .get::<PendingSpaceDestruction>(source)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(window)
            .is_some(),
        "Space existence alone cannot confirm its windows' membership"
    );

    for space in [TEST_WORKSPACE_ID, omitted_space, EXT_WORKSPACE_ID] {
        harness
            .mock_state
            .script_workspace_membership_queries(space, []);
    }
    harness.pump_frames(40);
    let world = harness.world();
    let owners = world
        .query::<&LayoutStrip>()
        .iter(world)
        .filter(|strip| strip.contains(window))
        .map(LayoutStrip::id)
        .collect::<Vec<_>>();
    assert_eq!(owners, vec![EXT_WORKSPACE_ID]);
    assert!(
        world
            .get::<WindowSpaceReassignmentPending>(window)
            .is_none()
    );
}

#[test]
fn native_space_move_suspends_source_frame_until_membership_confirmation() {
    use crate::ecs::{DesiredWindowFrame, PresentedWindowFrame, WindowFrameMotion};
    use bevy::ecs::system::RunSystemOnce as _;
    let target_space = TEST_WORKSPACE_ID + 1;
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(1)
        .with_display(
            TEST_DISPLAY_ID + 1,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![target_space],
        );
    harness.mock_state.enable_native_space_control();
    harness.pump_frames(30);
    let entity = find_window_entity(0, harness.world());
    let source = harness
        .world()
        .get::<DesiredWindowFrame>(entity)
        .expect("source")
        .0;
    let mut next = source;
    next.max.x += 100;
    harness.world().entity_mut(entity).insert((
        DesiredWindowFrame(next),
        PresentedWindowFrame(source),
        WindowFrameMotion,
    ));
    harness.world().write_message(Event::ActionRequested {
        action: Action::MoveWindowToSpace {
            window_id: 0,
            space_id: target_space,
            move_focus: MoveFocus::Stay,
        },
    });
    harness
        .world()
        .run_system_once(crate::commands::dispatch_actions)
        .expect("submit move");
    let offset = IVec2::new(TEST_DISPLAY_WIDTH, 0);
    let destination = IRect::from_corners(source.min + offset, source.max + offset);
    harness
        .mock_state
        .os_set_window_frame_silently(0, destination);
    let writes = harness.mock_state.frame_write_attempts(0);
    harness.world().run_schedule(PostUpdate);
    assert_eq!(harness.mock_state.actual_window_frame(0), Some(destination));
    assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
    harness.world().resource_mut::<Messages<Event>>().clear();
    harness.pump_frames(40);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none()
    );
    assert_eq!(harness.mock_state.window_workspace(0), Some(target_space));
    assert_eq!(
        harness
            .mock_state
            .actual_window_frame(0)
            .expect("frame")
            .min,
        destination.min
    );
}

#[test]
fn native_space_move_timeout_keeps_geometry_frozen_until_membership_recovers() {
    use bevy::ecs::system::RunSystemOnce as _;
    let target = TEST_WORKSPACE_ID + 1;
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(1)
        .with_display(
            TEST_DISPLAY_ID + 1,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![target],
        );
    harness.mock_state.enable_native_space_control();
    harness.pump_frames(30);
    let entity = find_window_entity(0, harness.world());
    harness.world().write_message(Event::ActionRequested {
        action: Action::MoveWindowToSpace {
            window_id: 0,
            space_id: target,
            move_focus: MoveFocus::Stay,
        },
    });
    harness
        .world()
        .run_system_once(crate::commands::dispatch_actions)
        .expect("submit move");
    harness.world().resource_mut::<Messages<Event>>().clear();
    harness
        .mock_state
        .script_workspace_membership_queries(target, std::iter::repeat_n(Err(()), 1000));
    let destination = IRect::new(
        TEST_DISPLAY_WIDTH,
        TEST_MENUBAR_HEIGHT,
        TEST_DISPLAY_WIDTH + 400,
        TEST_DISPLAY_HEIGHT,
    );
    harness
        .mock_state
        .os_set_window_frame_silently(0, destination);
    let writes = harness.mock_state.frame_write_attempts(0);
    harness.pump_frames(35);
    assert!(
        harness
            .world()
            .get::<crate::ecs::native_space::NativeMoveOwner>(entity)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some()
    );
    assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
    assert_eq!(harness.mock_state.actual_window_frame(0), Some(destination));
    harness
        .mock_state
        .script_workspace_membership_queries(target, []);
    harness.pump_frames(50);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none()
    );
    let world = harness.world();
    assert_eq!(
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .filter(|strip| strip.contains(entity))
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![target]
    );
}

#[test]
fn reappearing_native_space_resumes_its_retained_layout() {
    let omitted_space = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, omitted_space],
        )
        .with_windows(1)
        .with_workspace_window(1, omitted_space, |_| {});
    harness.pump_frames(30);
    let window = find_window_entity(1, harness.world());
    let source = {
        let world = harness.world();
        world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find_map(|(entity, strip)| (strip.id() == omitted_space).then_some(entity))
            .expect("inactive Space")
    };
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, omitted_space);
    harness.world().write_message(Event::DisplayConfigured {
        display_id: TEST_DISPLAY_ID,
    });
    harness.pump_frames(1);
    assert!(
        harness
            .world()
            .get::<PendingSpaceDestruction>(source)
            .is_some()
    );
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, omitted_space, false);
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(40);
    let world = harness.world();
    assert!(
        world
            .get::<LayoutStrip>(source)
            .is_some_and(|strip| strip.contains(window))
    );
    assert!(
        world.get::<PendingSpaceDestruction>(source).is_none(),
        "recovered Space must not remain tombstoned"
    );
    assert!(
        world
            .get::<WindowSpaceReassignmentPending>(window)
            .is_none(),
        "recovered member must resume"
    );
}
use crate::ecs::{
    ActiveWorkspaceMarker, Floating, FocusedMarker, NativeFullscreen, Position, PreviousTiledStrip,
    WindowVisibility, layout::LayoutStrip,
};
use crate::ecs::{RepositionMarker, SpawnWindowTrigger, StripOffset};
use crate::events::{DestroySource, Event, FocusSource, ReconcileScope};
use crate::manager::{Origin, Size, Window};
use crate::platform::Modifiers;
use crate::{assert_focused, assert_window_at, assert_window_size};

use super::*;

/// The id of every strip that currently owns `window`. A native fullscreen
/// window owns none: it has left the layout and returns through admission.
fn strips_owning(harness: &mut TestHarness, window: Entity) -> Vec<WorkspaceId> {
    let mut strips = harness.world().query::<&LayoutStrip>();
    strips
        .iter(harness.world())
        .filter(|strip| strip.contains(window))
        .map(LayoutStrip::id)
        .collect()
}

#[test]
fn fullscreen_membership_failure_retries_without_losing_the_source_layout() {
    const FULLSCREEN: WorkspaceId = TEST_WORKSPACE_ID + 100;
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(30);
    let window = find_window_entity(1, harness.world());
    let source = {
        let world = harness.world();
        let (entity, _) = world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find(|(_, strip)| strip.contains(window))
            .unwrap();
        entity
    };
    harness.mock_state.update_window(1, |window| {
        window.workspace_id = FULLSCREEN;
        window.is_full_screen = true;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN, true);
    harness
        .mock_state
        .script_workspace_membership_queries(FULLSCREEN, std::iter::repeat_n(Err(()), 100));
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(1);
    assert!(
        harness
            .world()
            .get::<LayoutStrip>(source)
            .unwrap()
            .contains(window),
        "a failed fullscreen read must preserve the original layout for retry"
    );
    harness
        .mock_state
        .script_workspace_membership_queries(FULLSCREEN, []);
    harness.pump_frames(20);
    {
        let world = harness.world();
        assert!(
            world.get::<NativeFullscreen>(window).is_some(),
            "heartbeat completes fullscreen migration"
        );
        assert!(
            world
                .query::<&LayoutStrip>()
                .iter(world)
                .all(|strip| !strip.contains(window)),
            "a fullscreen window leaves every strip; no temporary Space holds it"
        );
    }
    harness.mock_state.update_window(1, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN,
    });
    harness.pump_frames(20);
    let world = harness.world();
    assert!(
        world.get::<NativeFullscreen>(window).is_none(),
        "exiting fullscreen clears the window fact"
    );
    assert!(
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .any(|strip| strip.id() == TEST_WORKSPACE_ID && strip.contains(window)),
        "the window returns through ordinary admission"
    );
}

#[test]
fn fullscreen_transition_recovers_when_the_space_changed_event_is_lost() {
    const FULLSCREEN: WorkspaceId = TEST_WORKSPACE_ID + 100;
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = FULLSCREEN;
        window.is_full_screen = true;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN, true);
    harness.pump_frames(20);
    let world = harness.world();
    assert!(
        world.get::<NativeFullscreen>(window).is_some(),
        "the heartbeat records the window-level fullscreen fact"
    );
    assert!(
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .all(|strip| !strip.contains(window)),
        "no strip holds a native fullscreen window"
    );
}

#[test]
fn ambiguous_fullscreen_membership_preserves_sources_until_a_unique_read() {
    const FULLSCREEN: WorkspaceId = TEST_WORKSPACE_ID + 100;
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let window = find_window_entity(0, harness.world());
    let sibling = find_window_entity(1, harness.world());
    let source = {
        let world = harness.world();
        world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find(|(_, strip)| strip.contains(window))
            .unwrap()
            .0
    };
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = FULLSCREEN;
        window.is_full_screen = true;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN, true);
    harness
        .mock_state
        .script_workspace_membership_queries(FULLSCREEN, std::iter::repeat_n(Ok(vec![0, 1]), 100));
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(1);
    let strip = harness.world().get::<LayoutStrip>(source).unwrap();
    assert!(strip.contains(window) && strip.contains(sibling));
    harness
        .mock_state
        .script_workspace_membership_queries(FULLSCREEN, []);
    harness.pump_frames(20);
    let world = harness.world();
    assert!(
        world.get::<NativeFullscreen>(window).is_some(),
        "a unique read records the window-level fullscreen fact"
    );
    assert!(
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .all(|strip| !strip.contains(window))
    );
    let strip = world.get::<LayoutStrip>(source).unwrap();
    assert!(strip.contains(sibling));
    assert!(!strip.contains(window));
}

#[test]
fn native_fullscreen_transition_removes_window_from_original_strip_without_focus_marker() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_windows(2)
        .on_iteration(0, |world, state| {
            let focused = world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .iter(world)
                .collect::<Vec<_>>();
            for entity in focused {
                world.entity_mut(entity).remove::<FocusedMarker>();
            }

            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
        })
        .on_iteration(1, |world, state| {
            let fullscreen_window = find_window_entity(0, world);
            let sibling_window = find_window_entity(1, world);
            let marked = world.get::<NativeFullscreen>(fullscreen_window).is_some();
            let mut strips = world.query::<&LayoutStrip>();

            let original_strip = strips
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("original strip");
            assert!(
                !original_strip.contains(fullscreen_window),
                "fullscreen window must not leave a reserved column in the original strip"
            );
            assert!(original_strip.contains(sibling_window));
            assert!(
                marked,
                "entry records the window-level fullscreen fact, with no temporary strip"
            );
            assert!(
                strips
                    .iter(world)
                    .all(|strip| !strip.contains(fullscreen_window)),
                "no strip of any shape holds a native fullscreen window"
            );

            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
        })
        .on_iteration(2, |world, _state| {
            let fullscreen_window = find_window_entity(0, world);
            let sibling_window = find_window_entity(1, world);
            let mut strips = world.query::<&LayoutStrip>();

            let original_strip = strips
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("original strip");
            assert!(original_strip.contains(fullscreen_window));
            assert!(original_strip.contains(sibling_window));
            // Exiting fullscreen is ordinary new-window admission: the window
            // returns to its Space exactly once, without a temporary strip.
            assert_eq!(
                strips
                    .iter(world)
                    .filter(|strip| strip.contains(fullscreen_window))
                    .count(),
                1
            );
            assert!(
                strips
                    .iter(world)
                    .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
            );
        })
        .run(vec![
            Event::ActionRequested {
                action: Action::PrintState,
            },
            Event::SpaceChanged,
            Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            },
        ]);
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the regression follows the complete startup fullscreen to windowed lifecycle"
)]
fn startup_fullscreen_window_reenters_layout_strip_when_fullscreen_space_is_destroyed() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        })
        .with_workspace_window(1, TEST_WORKSPACE_ID, |_| {});
    let native_fullscreen_frame = harness
        .mock_state
        .actual_window_frame(0)
        .expect("native fullscreen frame before Spool layout");
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    assert!(
        harness
            .world()
            .get::<NativeFullscreen>(fullscreen_window)
            .is_some(),
        "a startup window in a native fullscreen Space takes the window-level fact"
    );
    assert!(
        strips_owning(&mut harness, fullscreen_window).is_empty(),
        "no strip holds a native fullscreen window"
    );
    assert!(harness.world().get::<Floating>(fullscreen_window).is_none());
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(fullscreen_window)
            .is_some(),
        "fullscreen physical geometry must remain deferred layout input"
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(0),
        Some(native_fullscreen_frame),
        "normal layout and animation commits must yield while macOS owns native fullscreen"
    );

    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(5);

    let fullscreen_window = find_window_entity(0, harness.world());
    let sibling_window = find_window_entity(1, harness.world());
    let mut strips = harness.world().query::<&LayoutStrip>();
    let normal_strip = strips
        .iter(harness.world())
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .expect("normal strip");
    assert!(
        normal_strip.contains(fullscreen_window),
        "window that leaves startup fullscreen must reenter a layout strip"
    );
    assert!(normal_strip.contains(sibling_window));
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(fullscreen_window)
            .is_none(),
        "leaving fullscreen must release the deferred defaults transaction"
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::WindowDefaultsPending>(fullscreen_window)
            .is_none(),
        "windowed geometry must be incorporated before the transaction completes"
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1,
        "a restored window must belong to exactly one layout strip"
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID],
        "fullscreen exit must leave exactly one usable active strip"
    );
}

#[test]
fn startup_fullscreen_exit_recovers_when_space_destroyed_notification_is_missing() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(2);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(fullscreen_window)),
        "topology reconciliation must recover when SpaceDestroyed is lost"
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID]
    );
    let mut visible_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<VisibleNativeSpaceMarker>>();
    assert_eq!(
        visible_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID]
    );
}

#[test]
fn startup_fullscreen_exit_recovers_without_any_space_notification() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);

    // The harness advances virtual time by 100 ms per frame. No Space event is
    // emitted; only the periodic topology audit can observe this transition.
    harness.pump_frames(12);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(fullscreen_window)),
        "the topology heartbeat must recover a completely silent fullscreen exit"
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID]
    );
    let mut visible_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<VisibleNativeSpaceMarker>>();
    assert_eq!(
        visible_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID]
    );
}

#[test]
fn startup_fullscreen_exit_is_order_independent_when_space_events_share_a_frame() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    for destroyed_first in [false, true] {
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
                vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
            )
            .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
                window.is_full_screen = true;
            });
        harness
            .mock_state
            .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
        harness.pump_frames(10);

        let fullscreen_window = find_window_entity(0, harness.world());
        harness.mock_state.update_window(0, |window| {
            window.workspace_id = TEST_WORKSPACE_ID;
            window.is_full_screen = false;
        });
        harness
            .mock_state
            .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
        harness
            .mock_state
            .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
        let destroyed = Event::SpaceDestroyed {
            space_id: FULLSCREEN_WORKSPACE_ID,
        };
        if destroyed_first {
            harness.world().write_message(destroyed);
            harness.world().write_message(Event::SpaceChanged);
        } else {
            harness.world().write_message(Event::SpaceChanged);
            harness.world().write_message(destroyed);
        }
        harness.pump_frames(3);

        assert_eq!(
            strips_owning(&mut harness, fullscreen_window),
            vec![TEST_WORKSPACE_ID],
            "message order must not orphan or duplicate the window"
        );
        let mut strips = harness.world().query::<&LayoutStrip>();
        assert!(
            strips
                .iter(harness.world())
                .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
        );
    }
}

#[test]
fn repeated_space_destruction_preserves_pending_active_state() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    // One shared visibility observation fails; the next destruction epoch
    // succeeds. Both projection and membership recovery see the same result.
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, [Err(()), Ok(TEST_WORKSPACE_ID)]);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .any(|strip| strip.id() == FULLSCREEN_WORKSPACE_ID),
        "an active-state read failure must keep the pending source recoverable"
    );
    assert!(
        strips_owning(&mut harness, fullscreen_window).len() <= 1,
        "active-state uncertainty must not duplicate the window"
    );

    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(3);

    assert_eq!(
        strips_owning(&mut harness, fullscreen_window),
        vec![TEST_WORKSPACE_ID],
        "active-state uncertainty must not orphan the window"
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID],
        "a repeated invalidation must not erase the original active-state obligation"
    );
}

#[test]
fn startup_fullscreen_exit_waits_for_live_space_membership_before_destroying_strip() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        })
        .with_workspace_window(1, TEST_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .get::<NativeFullscreen>(fullscreen_window)
            .is_some(),
        "a window still reported fullscreen stays out of the layout"
    );
    assert!(strips_owning(&mut harness, fullscreen_window).is_empty());

    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness.pump_frames(3);

    assert_eq!(
        strips_owning(&mut harness, fullscreen_window),
        vec![TEST_WORKSPACE_ID]
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID]
    );
}

#[test]
fn startup_fullscreen_exit_retries_after_membership_query_failure() {
    const SECOND_DISPLAY_ID: u32 = TEST_DISPLAY_ID + 1;
    const SECOND_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            SECOND_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![FULLSCREEN_WORKSPACE_ID, SECOND_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = SECOND_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, SECOND_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness
        .mock_state
        .script_workspace_membership_queries(SECOND_WORKSPACE_ID, [Err(()), Err(()), Ok(vec![0])]);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        strips_owning(&mut harness, fullscreen_window).is_empty(),
        "a failed membership read leaves the window pending admission, not guessed into a Space"
    );

    harness.pump_frames(8);

    let mut strips = harness.world().query::<&LayoutStrip>();
    let normal_strip = strips
        .iter(harness.world())
        .find(|strip| strip.id() == SECOND_WORKSPACE_ID)
        .expect("normal strip");
    assert!(normal_strip.contains(fullscreen_window));
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID],
        "retrying an inactive display must not steal global activation"
    );
}

#[test]
fn destroyed_space_tombstone_waits_for_source_display_topology_after_transient_omission() {
    const SECOND_DISPLAY_ID: u32 = TEST_DISPLAY_ID + 1;
    const SECOND_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            SECOND_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![FULLSCREEN_WORKSPACE_ID, SECOND_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = SECOND_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, SECOND_WORKSPACE_ID, false);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(2);

    let mut pending = harness
        .world()
        .query::<(&LayoutStrip, Has<PendingSpaceDestruction>)>();
    assert!(pending.iter(harness.world()).any(|(strip, pending)| {
        strip.id() == FULLSCREEN_WORKSPACE_ID && pending && strip.all_windows().is_empty()
    }));
    assert_eq!(
        strips_owning(&mut harness, fullscreen_window),
        vec![SECOND_WORKSPACE_ID],
        "the window returns to its live Space through admission"
    );

    harness
        .mock_state
        .destroy_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness
        .mock_state
        .script_present_display_topology_queries(SECOND_DISPLAY_ID, [Err(())]);

    // Force one observation epoch with a failed source-display query.
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(2);
    assert!(
        !harness
            .world()
            .resource::<crate::ecs::topology::NativeTopology>()
            .is_complete()
    );
    let mut pending = harness
        .world()
        .query::<(&LayoutStrip, Has<PendingSpaceDestruction>)>();
    assert!(
        pending.iter(harness.world()).any(|(strip, pending)| {
            strip.id() == FULLSCREEN_WORKSPACE_ID && pending && strip.all_windows().is_empty()
        }),
        "a missing source-display observation must preserve the tombstone"
    );

    // Once the next successful observation confirms that the source display no
    // longer contains the Space, the empty tombstone can be removed.
    harness.pump_frames(30);
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
}

#[test]
fn destroyed_space_waits_for_a_complete_membership_snapshot() {
    const SECOND_DISPLAY_ID: u32 = TEST_DISPLAY_ID + 1;
    const FIRST_TARGET_ID: WorkspaceId = TEST_WORKSPACE_ID + 10;
    const SECOND_TARGET_ID: WorkspaceId = TEST_WORKSPACE_ID + 11;
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            SECOND_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![FULLSCREEN_WORKSPACE_ID, FIRST_TARGET_ID, SECOND_TARGET_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = SECOND_TARGET_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, SECOND_TARGET_ID, false);
    harness
        .mock_state
        .destroy_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    // Repeat the first result so debug-only membership logging cannot consume
    // the state transition this test is meant to exercise.
    harness.mock_state.script_workspace_membership_queries(
        FIRST_TARGET_ID,
        [Ok(vec![0]), Ok(vec![0]), Ok(vec![])],
    );
    harness
        .mock_state
        .script_workspace_membership_queries(SECOND_TARGET_ID, [Err(()), Err(()), Ok(vec![0])]);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        strips_owning(&mut harness, fullscreen_window).is_empty(),
        "a partial snapshot must not choose a stale successful candidate"
    );
    assert!(
        harness.world().get::<Window>(fullscreen_window).is_some(),
        "the window stays tracked while its destination is unresolved"
    );

    harness.pump_frames(8);

    let mut strips = harness.world().query::<&LayoutStrip>();
    let target = strips
        .iter(harness.world())
        .find(|strip| strip.id() == SECOND_TARGET_ID)
        .expect("settled target strip");
    assert!(target.contains(fullscreen_window));
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
}

#[test]
fn destroyed_space_waits_for_unique_membership() {
    const SECOND_DISPLAY_ID: u32 = TEST_DISPLAY_ID + 1;
    const FIRST_TARGET_ID: WorkspaceId = TEST_WORKSPACE_ID + 10;
    const SECOND_TARGET_ID: WorkspaceId = TEST_WORKSPACE_ID + 11;
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            SECOND_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![FULLSCREEN_WORKSPACE_ID, FIRST_TARGET_ID, SECOND_TARGET_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = SECOND_TARGET_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, SECOND_TARGET_ID, false);
    harness
        .mock_state
        .destroy_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.mock_state.script_workspace_membership_queries(
        FIRST_TARGET_ID,
        [Ok(vec![0]), Ok(vec![0]), Ok(vec![])],
    );
    harness.mock_state.script_workspace_membership_queries(
        SECOND_TARGET_ID,
        [Ok(vec![0]), Ok(vec![0]), Ok(vec![0])],
    );
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        strips_owning(&mut harness, fullscreen_window).is_empty(),
        "a window reported by two Spaces must not be guessed into either one"
    );
    assert!(
        harness.world().get::<Window>(fullscreen_window).is_some(),
        "the window stays tracked while its destination is unresolved"
    );

    harness.pump_frames(8);

    let mut strips = harness.world().query::<&LayoutStrip>();
    let target = strips
        .iter(harness.world())
        .find(|strip| strip.id() == SECOND_TARGET_ID)
        .expect("settled target strip");
    assert!(target.contains(fullscreen_window));
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID)
    );
}

#[test]
fn hidden_window_during_space_reassignment_retiles_into_its_live_target() {
    const SOURCE_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![SOURCE_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, SOURCE_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID, false);
    harness.pump_frames(10);

    let entity = find_window_entity(0, harness.world());
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: SOURCE_WORKSPACE_ID,
    });
    harness.pump_frames(1);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some(),
        "the window must be pending before visibility changes"
    );

    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
    });
    harness
        .world()
        .entity_mut(entity)
        .insert(WindowVisibility::Minimized);
    harness.pump_frames(2);

    let previous = harness
        .world()
        .get::<PreviousTiledStrip>(entity)
        .copied()
        .expect("hidden window must remember its live destination");
    assert_eq!(previous.workspace_id, TEST_WORKSPACE_ID);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none(),
        "resolved hidden windows must leave the Space-reassignment state"
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| !strip.contains(entity)),
        "a hidden window must not be inserted into a live layout"
    );
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != SOURCE_WORKSPACE_ID)
    );

    harness
        .world()
        .entity_mut(entity)
        .remove::<WindowVisibility>();
    harness.pump_frames(1);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity)),
        "showing the window must retile it into the live destination"
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(entity))
            .count(),
        1
    );
    assert!(harness.world().get::<PreviousTiledStrip>(entity).is_none());
}

#[test]
fn hidden_before_space_destroy_rehomes_from_live_membership() {
    const SOURCE_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![SOURCE_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, SOURCE_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID, false);
    harness.pump_frames(10);

    let entity = find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(WindowVisibility::Hidden);
    harness.pump_frames(1);

    assert_eq!(
        harness
            .world()
            .get::<PreviousTiledStrip>(entity)
            .expect("hidden window must remember its source Space")
            .workspace_id,
        SOURCE_WORKSPACE_ID
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| !strip.contains(entity))
    );

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: SOURCE_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some(),
        "destroy invalidation must include hidden windows detached from the source strip"
    );

    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
    });
    harness.pump_frames(2);

    let previous = harness
        .world()
        .get::<PreviousTiledStrip>(entity)
        .copied()
        .expect("live membership must replace the destroyed source");
    assert_eq!(previous.workspace_id, TEST_WORKSPACE_ID);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none()
    );

    harness
        .world()
        .entity_mut(entity)
        .remove::<WindowVisibility>();
    harness.pump_frames(1);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity))
    );
    assert!(harness.world().get::<Floating>(entity).is_none());
    assert!(harness.world().get::<PreviousTiledStrip>(entity).is_none());
}

#[test]
#[allow(clippy::too_many_lines)]
fn restored_unavailable_pending_window_rehomes_while_source_still_exists() {
    const SOURCE_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![SOURCE_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, SOURCE_WORKSPACE_ID, |_| {})
        .with_workspace_window(1, SOURCE_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID, false);
    harness.pump_frames(10);

    let entity = find_window_entity(0, harness.world());
    let sibling = find_window_entity(1, harness.world());
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == SOURCE_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity) && strip.contains(sibling)),
        "fixture must keep a sibling in the disappearing source"
    );

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: SOURCE_WORKSPACE_ID,
    });
    harness.pump_frames(1);
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some()
    );

    harness.mock_state.os_withdraw_window(0);
    harness.world().write_message(Event::ReconcileWindows {
        scope: ReconcileScope::Application(TEST_PROCESS_ID),
    });
    harness.pump_frames(2);
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entity)
            .is_some()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some(),
        "transient lifecycle suspension must preserve Space reassignment"
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == SOURCE_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity) && strip.contains(sibling)),
        "lifecycle suspension must preserve the source layout until membership can settle"
    );

    harness.mock_state.os_restore_withdrawn_window(0);
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness.world().write_message(Event::ReconcileWindows {
        scope: ReconcileScope::Application(TEST_PROCESS_ID),
    });
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: SOURCE_WORKSPACE_ID,
    });
    harness.pump_frames(4);

    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entity)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none(),
        "restoration into the pending source must not cancel destination reconciliation"
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity))
    );
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == SOURCE_WORKSPACE_ID)
            .is_some_and(|strip| !strip.contains(entity) && strip.contains(sibling))
    );
}

#[test]
fn unavailable_before_space_destroy_waits_in_source_then_rehomes() {
    const SOURCE_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![SOURCE_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, SOURCE_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID, false);
    harness.pump_frames(10);

    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.world().write_message(Event::ReconcileWindows {
        scope: ReconcileScope::Application(TEST_PROCESS_ID),
    });
    harness.pump_frames(2);
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entity)
            .is_some()
    );
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none(),
        "the Space has not been invalidated yet"
    );

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, SOURCE_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: SOURCE_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some(),
        "destroy invalidation must include unavailable windows retained in the source strip"
    );
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == SOURCE_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity)),
        "the destroyed source must remain as a tombstone while its window is suspended"
    );

    harness.mock_state.os_restore_withdrawn_window(0);
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness.world().write_message(Event::ReconcileWindows {
        scope: ReconcileScope::Application(TEST_PROCESS_ID),
    });
    harness.pump_frames(2);

    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entity)
            .is_none()
    );
    assert!(harness.world().get::<Floating>(entity).is_none());
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_none(),
        "live target reconciliation must terminate the pending state"
    );
    assert!(harness.world().get::<PreviousTiledStrip>(entity).is_none());
    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(entity)),
        "the restored window must tile into its live target Space"
    );
}

#[test]
fn startup_fullscreen_on_inactive_display_reenters_its_live_user_space() {
    const SECOND_DISPLAY_ID: u32 = TEST_DISPLAY_ID + 1;
    const SECOND_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            SECOND_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![FULLSCREEN_WORKSPACE_ID, SECOND_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        })
        .with_workspace_window(1, SECOND_WORKSPACE_ID, |_| {});
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = SECOND_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(SECOND_DISPLAY_ID, SECOND_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(SECOND_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(2);

    let mut strips = harness.world().query::<&LayoutStrip>();
    let second_display_strip = strips
        .iter(harness.world())
        .find(|strip| strip.id() == SECOND_WORKSPACE_ID)
        .expect("second display user Space strip");
    assert!(second_display_strip.contains(fullscreen_window));
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| !strip.contains(fullscreen_window)),
        "global active Space must not be guessed as the destination"
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TEST_WORKSPACE_ID],
        "an inactive display transition must not replace the global active Space"
    );
}

#[test]
fn destroyed_user_space_rehomes_every_window_from_live_membership() {
    const TARGET_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET_WORKSPACE_ID],
        )
        .with_windows(2);
    harness.pump_frames(10);

    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    for window_id in [0, 1] {
        harness.mock_state.update_window(window_id, |window| {
            window.workspace_id = TARGET_WORKSPACE_ID;
        });
    }
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: TEST_WORKSPACE_ID,
    });
    harness.pump_frames(1);

    let mut strips = harness.world().query::<&LayoutStrip>();
    let target = strips
        .iter(harness.world())
        .find(|strip| strip.id() == TARGET_WORKSPACE_ID)
        .expect("target strip");
    assert!(target.contains(first));
    assert!(target.contains(second));
    assert_eq!(target.index_of(first).expect("first window index"), 0);
    assert_eq!(target.index_of(second).expect("second window index"), 1);
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != TEST_WORKSPACE_ID)
    );
    let mut active_strips = harness
        .world()
        .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
    assert_eq!(
        active_strips
            .iter(harness.world())
            .map(LayoutStrip::id)
            .collect::<Vec<_>>(),
        vec![TARGET_WORKSPACE_ID]
    );
}

#[test]
fn destroyed_space_cleans_up_every_strip_with_the_same_stable_id() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![FULLSCREEN_WORKSPACE_ID, TEST_WORKSPACE_ID],
        )
        .with_workspace_window(0, FULLSCREEN_WORKSPACE_ID, |window| {
            window.is_full_screen = true;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.pump_frames(10);

    let display_entity = {
        let world = harness.world();
        world
            .query::<(Entity, &crate::manager::Display)>()
            .iter(world)
            .find_map(|(entity, display)| (display.id() == TEST_DISPLAY_ID).then_some(entity))
            .expect("test display entity")
    };
    for _ in 0..2 {
        harness.world().spawn((
            LayoutStrip::new(FULLSCREEN_WORKSPACE_ID),
            Position(Origin::ZERO),
            ChildOf(display_entity),
        ));
    }
    let duplicate_count = {
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        strips
            .iter(world)
            .filter(|strip| strip.id() == FULLSCREEN_WORKSPACE_ID)
            .count()
    };
    assert_eq!(
        duplicate_count, 3,
        "fixture must contain duplicate ECS projections of one native Space"
    );

    let fullscreen_window = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: FULLSCREEN_WORKSPACE_ID,
    });
    harness.pump_frames(2);

    let mut strips = harness.world().query::<&LayoutStrip>();
    assert!(
        strips
            .iter(harness.world())
            .all(|strip| strip.id() != FULLSCREEN_WORKSPACE_ID),
        "all duplicate projections of a destroyed stable Space ID must be removed"
    );
    assert!(
        strips
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .is_some_and(|strip| strip.contains(fullscreen_window))
    );
    assert_eq!(
        strips
            .iter(harness.world())
            .filter(|strip| strip.contains(fullscreen_window))
            .count(),
        1
    );
}

#[test]
fn native_window_move_submits_stable_space_intent_and_reconciles_os_membership() {
    const TARGET_SPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            ..MainOptions::default()
        },
        Vec::new(),
    )
        .into();
    let harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET_SPACE_ID],
        )
        .with_config(config)
        .with_windows(1);
    harness.mock_state.enable_native_space_control();

    harness
        .on_iteration(1, |world, state| {
            assert_eq!(
                state.native_space_intents(),
                vec![crate::manager::NativeSpaceIntent::MoveWindows {
                    window_ids: vec![0],
                    space_id: TARGET_SPACE_ID,
                }]
            );
            assert_eq!(state.window_workspace(0), Some(TARGET_SPACE_ID));

            let window_entity = find_window_entity(0, world);
            let mut strips = world.query::<&LayoutStrip>();
            let source = strips
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("source Space strip");
            assert!(!source.contains(window_entity));
            let target = strips
                .iter(world)
                .find(|strip| strip.id() == TARGET_SPACE_ID)
                .expect("target Space strip");
            assert!(target.contains(window_entity));
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: Action::MoveWindowToSpace {
                    window_id: 0,
                    space_id: TARGET_SPACE_ID,
                    move_focus: MoveFocus::Stay,
                },
            },
        ]);
}

#[test]
fn native_window_move_follow_switches_space_and_refocuses_window() {
    const TARGET_SPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            space_switch_animation: Some(true),
            ..MainOptions::default()
        },
        Vec::new(),
    )
        .into();
    let harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET_SPACE_ID],
        )
        .with_config(config)
        .with_windows(1);
    harness.mock_state.enable_native_space_control();

    harness
        .on_iteration(1, |world, state| {
            assert_eq!(
                state.native_space_intents(),
                vec![
                    crate::manager::NativeSpaceIntent::MoveWindows {
                        window_ids: vec![0],
                        space_id: TARGET_SPACE_ID,
                    },
                    crate::manager::NativeSpaceIntent::Focus {
                        space_id: TARGET_SPACE_ID,
                        animate: true,
                    },
                ]
            );
            assert_eq!(state.window_workspace(0), Some(TARGET_SPACE_ID));
            let active_space = world
                .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>()
                .single(world)
                .expect("one active Space");
            assert_eq!(active_space.id(), TARGET_SPACE_ID);
            assert_focused!(world, 0);
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: Action::MoveWindowToSpace {
                    window_id: 0,
                    space_id: TARGET_SPACE_ID,
                    move_focus: MoveFocus::Follow,
                },
            },
        ]);
}

#[test]
fn native_space_focus_submits_stable_space_id() {
    const TARGET_SPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            space_switch_animation: Some(true),
            ..MainOptions::default()
        },
        Vec::new(),
    )
        .into();
    let harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET_SPACE_ID],
        )
        .with_config(config);
    harness.mock_state.enable_native_space_control();

    harness
        .on_iteration(0, |_, state| {
            assert_eq!(
                state.native_space_intents(),
                vec![crate::manager::NativeSpaceIntent::Focus {
                    space_id: TARGET_SPACE_ID,
                    animate: true,
                }]
            );
        })
        .run(vec![Event::ActionRequested {
            action: Action::FocusSpace {
                space_id: TARGET_SPACE_ID,
            },
        }]);
}

#[test]
fn returning_to_a_space_focuses_its_previous_window() {
    const TARGET_SPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 1;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET_SPACE_ID],
        )
        .with_windows(2)
        .on_iteration(0, |_world, state| {
            state.focus_window(1);
        })
        .on_iteration(1, |world, state| {
            assert_focused!(world, 1);
            state.update_window(1, |window| {
                window.workspace_id = TARGET_SPACE_ID;
            });
            state.activate_workspace(TEST_DISPLAY_ID, TARGET_SPACE_ID, false);
        })
        .on_iteration(2, |_world, state| {
            state.take_focus_requests();
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
        })
        .on_iteration(3, |world, state| {
            assert_focused!(world, 0);
            assert_eq!(state.take_focus_requests(), vec![0]);
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: Action::PrintState,
            },
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

#[test]
fn frontmost_floating_window_is_focused_after_setup() {
    let mut params = WindowParams::new(".*", None);
    params.floating = Some(true);
    let config: Config = (MainOptions::default(), vec![params]).into();

    TestHarness::new()
        .with_config(config)
        .with_windows(1)
        .with_focused_window(0)
        .on_iteration(0, |world, _state| {
            assert_focused!(world, 0);
            let entity = find_window_entity(0, world);
            assert!(world.entity(entity).contains::<Floating>());
        })
        .run(vec![Event::MenuOpened { window_id: 0 }]);
}

#[test]
fn startup_without_confirmed_focus_does_not_focus_the_first_window() {
    TestHarness::new()
        .with_windows(1)
        .without_focused_window()
        .on_iteration(0, |world, state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(focused.iter(world).count(), 0);
            assert!(
                state.take_focus_requests().is_empty(),
                "startup without an AX focus must not issue a focus request"
            );
        })
        .run(vec![Event::MenuOpened { window_id: 0 }]);
}

#[test]
fn floating_window_stays_floating_after_minimize_restore() {
    let mut params = WindowParams::new(".*", None);
    params.floating = Some(true);
    let config: Config = (MainOptions::default(), vec![params]).into();

    TestHarness::new()
        .with_config(config)
        .with_windows(1)
        .on_iteration(0, |world, _state| {
            let entity = find_window_entity(0, world);
            assert!(world.entity(entity).contains::<Floating>());
        })
        .on_iteration(1, |world, _state| {
            let entity = find_window_entity(0, world);
            let window = world.entity(entity);
            assert!(window.contains::<Floating>());
            assert!(window.contains::<WindowVisibility>());
        })
        .on_iteration(2, |world, _state| {
            let entity = find_window_entity(0, world);
            let window = world.entity(entity);
            assert!(window.contains::<Floating>());
            assert!(!window.contains::<WindowVisibility>());
            let mut strips = world.query::<&LayoutStrip>();
            assert!(strips.iter(world).all(|strip| !strip.contains(entity)));
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::WindowMinimized {
                window_id: 0,
                incarnation: None,
            },
            Event::WindowDeminimized {
                window_id: 0,
                incarnation: None,
            },
        ]);
}

#[test]
fn minimizing_an_unfocused_window_does_not_change_focus() {
    TestHarness::new()
        .with_windows(3)
        .on_iteration(0, |_world, state| {
            state.take_focus_requests();
        })
        .on_iteration(1, |world, state| {
            assert_focused!(world, 0);
            assert!(
                state.take_focus_requests().is_empty(),
                "minimizing an unfocused window must not request another focus"
            );
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::WindowMinimized {
                window_id: 2,
                incarnation: None,
            },
        ]);
}

#[test]
fn destroying_an_unfocused_window_does_not_change_focus() {
    TestHarness::new()
        .with_windows(3)
        .on_iteration(0, |_world, state| {
            state.take_focus_requests();
            state.os_vanish_window(2);
        })
        .on_iteration(1, |world, state| {
            assert_focused!(world, 0);
            assert!(
                state.take_focus_requests().is_empty(),
                "destroying an unfocused window must not request another focus"
            );
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::WindowDestroyed {
                window_id: 2,
                source: DestroySource::WindowServer,
                incarnation: None,
            },
        ]);
}

/// Regression: a floating window placed by a grid rule must land at the active
/// display's usable origin (menubar + padding offset), not at (0, 0). Dropping
/// the display bounds origin previously sent grid windows to the primary
/// display's top-left corner (and onto the wrong display in multi-display
/// setups).
#[test]
fn floating_grid_window_uses_active_display_usable_origin() {
    let options = MainOptions {
        padding_left: Some(40),
        padding_top: Some(15),
        ..MainOptions::default()
    };

    let mut params = WindowParams::new(".*", None);
    params.floating = Some(true);
    // Cell (0,0) spanning the full 1x1 grid: origin should equal the usable
    // top-left, independent of the display size.
    params.grid = Some("1:1:0:0:1:1".to_string());
    let config: Config = (options, vec![params]).into();

    TestHarness::new()
        .with_config(config)
        .on_iteration(1, |world, state| {
            let origin = Origin::new(0, 0);
            let size = Size::new(TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT);
            let frame = IRect::from_corners(origin, origin + size);
            let window = state.spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 0, frame);
            world.trigger(SpawnWindowTrigger::new(vec![window]));
        })
        .on_iteration(3, |world, _state| {
            // usable origin = (pad_left, menubar + pad_top) = (40, 20 + 15).
            assert_window_at!(world, 0, 40, TEST_MENUBAR_HEIGHT + 15);
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: Action::PrintState,
            },
            Event::ActionRequested {
                action: Action::PrintState,
            },
            Event::ActionRequested {
                action: Action::PrintState,
            },
        ]);
}

#[test]
fn test_dont_focus() {
    // Keep all four columns visible so this tests focus policy, not parking.
    const DEFAULT_TILED_WIDTH: i32 = TEST_DISPLAY_WIDTH / 4;
    let commands = vec![
        Event::MenuOpened { window_id: 0 }, // 0
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        }, // 1
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::First)),
        }, // 2
        Event::ActionRequested {
            action: Action::PrintState,
        }, // 3
    ];

    let mut params = WindowParams::new(".*", None);
    params.dont_focus = Some(true);
    params.width = Some(0.25);
    let config: Config = (MainOptions::default(), vec![params]).into();

    let harness = TestHarness::new().with_config(config).with_windows(3);

    harness
        .on_iteration(1, move |world, state| {
            let origin = Origin::new(0, 0);
            let size = Size::new(DEFAULT_TILED_WIDTH, TEST_WINDOW_HEIGHT);
            let frame = IRect::from_corners(origin, origin + size);
            let window = state.spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 3, frame);
            world.trigger(SpawnWindowTrigger::new(vec![window]));
        })
        .on_iteration(3, move |world, _| {
            assert_window_at!(world, 0, 0, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 1, DEFAULT_TILED_WIDTH, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 2, 2 * DEFAULT_TILED_WIDTH, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 3, 3 * DEFAULT_TILED_WIDTH, TEST_MENUBAR_HEIGHT);
            assert_focused!(world, 0);
        })
        .run(commands);
}

#[test]
fn test_focus_window_by_ordinal() {
    assert!(parse_action(&["window", "focus", "--nth", "0"]).is_err());
    let action = parse_action(&["window", "focus", "--nth", "2"]).unwrap();

    TestHarness::new()
        .with_windows(3)
        .on_iteration(1, |world, _state| assert_focused!(world, 1))
        .on_iteration(2, |world, _state| assert_focused!(world, 1))
        .on_iteration(3, |world, _state| assert_focused!(world, 2))
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: action.clone(),
            },
            Event::ActionRequested {
                action: Action::Window(Operation::ToggleFloating),
            },
            Event::ActionRequested { action },
        ]);
}

#[test]
fn focus_next_and_previous_wrap_in_tiled_order() {
    let next = parse_action(&["window", "focus", "next"]).unwrap();
    let previous = parse_action(&["window", "focus", "previous"]).unwrap();

    TestHarness::new()
        .with_windows(3)
        .on_iteration(1, |world, _state| assert_focused!(world, 1))
        .on_iteration(2, |world, _state| assert_focused!(world, 2))
        .on_iteration(3, |world, _state| assert_focused!(world, 0))
        .on_iteration(4, |world, _state| assert_focused!(world, 2))
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: next.clone(),
            },
            Event::ActionRequested {
                action: next.clone(),
            },
            Event::ActionRequested { action: next },
            Event::ActionRequested { action: previous },
        ]);
}

#[test]
fn focus_next_and_previous_use_stable_floating_order() {
    let mut params = WindowParams::new(".*", None);
    params.floating = Some(true);
    let config: Config = (MainOptions::default(), vec![params]).into();
    let next = parse_action(&["window", "focus", "next"]).unwrap();
    let previous = parse_action(&["window", "focus", "previous"]).unwrap();

    TestHarness::new()
        .with_config(config)
        .with_window(30, |_| {})
        .with_window(20, |_| {})
        .with_window(10, |_| {})
        .with_focused_window(20)
        .on_iteration(0, |world, _state| assert_focused!(world, 20))
        .on_iteration(1, |world, _state| assert_focused!(world, 30))
        .on_iteration(2, |world, _state| assert_focused!(world, 10))
        .on_iteration(3, |world, _state| assert_focused!(world, 30))
        .run(vec![
            Event::MenuOpened { window_id: 20 },
            Event::ActionRequested {
                action: next.clone(),
            },
            Event::ActionRequested { action: next },
            Event::ActionRequested { action: previous },
        ]);
}

#[test]
fn focus_next_and_previous_cycle_across_the_floating_layer() {
    let tiled = WindowParams::new("^tiled$", None);
    let mut floating = WindowParams::new("^float$", None);
    floating.floating = Some(true);
    let config: Config = (MainOptions::default(), vec![tiled, floating]).into();
    let next = parse_action(&["window", "focus", "next"]).unwrap();
    let previous = parse_action(&["window", "focus", "previous"]).unwrap();

    TestHarness::new()
        .with_config(config)
        .with_window(10, |window| window.title = "tiled".into())
        .with_window(20, |window| window.title = "tiled".into())
        .with_window(30, |window| window.title = "float".into())
        .with_focused_window(10)
        .on_iteration(0, |world, _state| assert_focused!(world, 10))
        // Tiled order first, then the floating layer, then wrap back to tiled.
        .on_iteration(1, |world, _state| assert_focused!(world, 20))
        .on_iteration(2, |world, _state| assert_focused!(world, 30))
        .on_iteration(3, |world, _state| assert_focused!(world, 10))
        // Backwards from a tiled window reaches the floating layer too.
        .on_iteration(4, |world, _state| assert_focused!(world, 30))
        .run(vec![
            Event::MenuOpened { window_id: 10 },
            Event::ActionRequested {
                action: next.clone(),
            },
            Event::ActionRequested {
                action: next.clone(),
            },
            Event::ActionRequested { action: next },
            Event::ActionRequested { action: previous },
        ]);
}

#[test]
fn test_offscreen_windows_preserve_height() {
    let expected_height = TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT;

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::First)),
        },
    ];

    TestHarness::new()
        .with_windows(5)
        .on_iteration(1, move |world, _state| {
            assert_window_size!(world, 4, DEFAULT_TILED_WIDTH, expected_height);
            assert_window_size!(world, 3, DEFAULT_TILED_WIDTH, expected_height);
            assert_window_size!(world, 2, DEFAULT_TILED_WIDTH, expected_height);
            assert_window_size!(world, 1, DEFAULT_TILED_WIDTH, expected_height);
            assert_window_size!(world, 0, DEFAULT_TILED_WIDTH, expected_height);
        })
        .run(commands);
}

#[test]
fn test_sliver_smaller_than_edge_padding() {
    const PADDING: u16 = 8;
    const SLIVER: u16 = 1;

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::First)),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        },
    ];

    let top_edge = TEST_MENUBAR_HEIGHT + i32::from(PADDING);
    let right_edge = TEST_DISPLAY_WIDTH - i32::from(PADDING);
    let offscreen_right = TEST_DISPLAY_WIDTH - i32::from(SLIVER);
    let column_width = TEST_WINDOW_WIDTH;
    let offscreen_left = i32::from(SLIVER) - column_width;
    let left_edge = i32::from(PADDING);

    let config: Config = (
        MainOptions {
            sliver_width: Some(SLIVER),
            window_width_presets: vec![
                f64::from(column_width) / f64::from(TEST_DISPLAY_WIDTH - i32::from(2 * PADDING)),
            ],
            padding_top: Some(PADDING),
            padding_bottom: Some(PADDING),
            padding_left: Some(PADDING),
            padding_right: Some(PADDING),
            ..Default::default()
        },
        vec![],
    )
        .into();

    TestHarness::new()
        .with_config(config)
        .with_windows(5)
        .on_iteration(2, move |world, _state| {
            assert_window_at!(world, 0, left_edge, top_edge);
            assert_window_at!(world, 1, left_edge + column_width, top_edge);
            assert_window_at!(world, 2, left_edge + 2 * column_width, top_edge);
            assert_window_at!(world, 3, offscreen_right, top_edge);
            assert_window_at!(world, 4, offscreen_right, top_edge);
        })
        .on_iteration(3, move |world, _state| {
            assert_window_at!(world, 0, offscreen_left, top_edge);
            assert_window_at!(world, 1, offscreen_left, top_edge);
            assert_window_at!(world, 2, right_edge - 3 * column_width, top_edge);
            assert_window_at!(world, 3, right_edge - 2 * column_width, top_edge);
            assert_window_at!(world, 4, right_edge - column_width, top_edge);
        })
        .run(commands);
}

#[test]
fn test_scrolling() {
    // A swipe moves the strip, and the movement is state: the strip stays where
    // the gesture left it instead of returning to a retained offset.
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::First)),
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::Swipe {
            delta: 0.2,
            fingers: 3,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    let config: Config = (
        MainOptions {
            swipe_gesture_fingers: Some(3),
            window_width_presets: vec![
                f64::from(TEST_WINDOW_WIDTH) / f64::from(TEST_DISPLAY_WIDTH),
            ],
            ..Default::default()
        },
        vec![],
    )
        .into();

    TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .on_iteration(3, move |world, _state| {
            // Before the swipe the strip sits at its retained offset.
            assert_window_at!(world, 0, 0, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 1, TEST_WINDOW_WIDTH, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 2, 800, TEST_MENUBAR_HEIGHT);
        })
        .on_iteration(4, |world, _state| {
            // Mid-gesture the swipe has moved the strip left.
            let entity = find_window_entity(0, world);
            let frame = world
                .get::<Window>(entity)
                .expect("window 0")
                .cached_frame();
            assert!(frame.min.x < 0, "the swipe must move the strip left");
        })
        .on_iteration(6, |world, _state| {
            // A settled scroll is state: the strip stays where the gesture left
            // it rather than returning to a retained offset.
            let entity = find_window_entity(0, world);
            let frame = world
                .get::<Window>(entity)
                .expect("window 0")
                .cached_frame();
            assert!(
                frame.min.x < 0,
                "a scroll is state and must not be restored on settle"
            );
        })
        .run(commands);
}

#[test]
#[allow(clippy::float_cmp)]
fn test_scrolling_stop() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::Swipe {
            delta: 0.3,
            fingers: 3,
        },
        Event::TouchpadDown,
    ];

    let config: Config = (
        MainOptions {
            swipe_gesture_fingers: Some(3),
            ..Default::default()
        },
        vec![],
    )
        .into();

    TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .on_iteration(3, |world, _state| {
            use crate::ecs::Scrolling;
            let mut query = world.query::<&Scrolling>();
            let scroll = query.single(world).unwrap();
            assert_eq!(scroll.velocity, 0.0);
            assert!(scroll.is_user_swiping);
        })
        .run(commands);
}

/// A scroll moves the strip, so a window that was on screen is now off it. This
/// replaces the `window_hidden_ratio` test, whose option no longer exists — the
/// hidden fraction is no longer configurable, because `PositionMode::Visible`
/// exposes the focused window unconditionally.
///
/// The movement is asserted while the gesture runs, and after it settles: a
/// scroll is state, so the window stays off screen until a structural or focus
/// change overwrites the offset.
#[test]
fn a_scroll_moves_the_strip_and_the_movement_stays() {
    let config: Config = (
        MainOptions {
            position_mode: Some(PositionMode::Visible),
            animation_speed: Some(10000.0),
            swipe_gesture_fingers: Some(3),
            ..Default::default()
        },
        vec![],
    )
        .into();

    let mut harness = TestHarness::new().with_config(config).with_windows(2);
    harness.pump_frames(20);
    let entity = find_window_entity(0, harness.world());
    let on_screen = harness
        .world()
        .get::<crate::ecs::PresentedWindowFrame>(entity)
        .expect("presented frame")
        .0;
    assert!(
        on_screen.min.x >= 0,
        "the focused window must start on screen, got {on_screen:?}"
    );

    harness.world().write_message(Event::Swipe {
        delta: 0.3,
        fingers: 3,
    });
    harness.pump_frames(2);
    let window = harness
        .world()
        .get::<Window>(entity)
        .expect("finding window");
    assert!(
        window.cached_frame().min.x < 0,
        "mid-gesture the strip has moved, so the window is off screen"
    );

    // Let the gesture settle: the offset is state, so the window stays off
    // screen instead of returning under the focused column.
    harness.pump_frames(120);
    let window = harness
        .world()
        .get::<Window>(entity)
        .expect("finding window");
    assert!(
        window.cached_frame().min.x < 0,
        "a settled scroll stays where it left the strip"
    );
}

#[test]
fn test_window_swap_brings_focused_into_view() {
    // After Center, id=4 is at the centered position. Swap(Last) bubbles
    // id=4 to column 4 (layout x=1600); with the strip at +312 that would
    // put id=4 off-screen to the right (1912). ensure_visible_in_strip
    // scrolls the strip by exactly the shortfall so id=4 sits at the right
    // edge of the viewport (max.x - width = 624). The strip does NOT
    // re-anchor id=4 to its old centered position — there was room to the
    // right, so it slides there. id=0 takes the slot immediately to the
    // left.
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Center),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Move(Direction::Last)),
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    let config: Config = (
        MainOptions {
            animation_speed: Some(10000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();

    let centered = (TEST_DISPLAY_WIDTH - DEFAULT_TILED_WIDTH) / 2;
    let right_edge = TEST_DISPLAY_WIDTH - DEFAULT_TILED_WIDTH;

    TestHarness::new()
        .with_config(config)
        .with_windows(5)
        .on_iteration(2, move |world, _state| {
            assert_window_at!(world, 0, centered, TEST_MENUBAR_HEIGHT);
        })
        .on_iteration(4, move |world, _state| {
            assert_window_at!(world, 0, right_edge, TEST_MENUBAR_HEIGHT);
            assert_window_at!(
                world,
                4,
                right_edge - DEFAULT_TILED_WIDTH,
                TEST_MENUBAR_HEIGHT
            );
            assert_focused!(world, 0);
        })
        .run(commands);
}

#[test]
fn test_window_swap_keeps_strip_when_in_view() {
    // Two windows fit the viewport. Swap(West) on the focused (right)
    // window swaps the columns: both new layout slots are still inside the
    // viewport with the strip where it is, so ensure_visible_in_strip does
    // nothing. The per-window animation slides each window into the other's
    // old position.
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Move(Direction::West)),
        },
    ];

    let config: Config = (
        MainOptions {
            animation_speed: Some(10000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();

    TestHarness::new()
        .with_config(config)
        .with_windows(2)
        .on_iteration(2, |world, _state| {
            assert_window_at!(world, 1, 0, TEST_MENUBAR_HEIGHT);
            assert_window_at!(world, 0, DEFAULT_TILED_WIDTH, TEST_MENUBAR_HEIGHT);
            assert_focused!(world, 1);
        })
        .run(commands);
}

#[test]
fn test_rapid_focus_not_swallowed() {
    let mut harness = TestHarness::new().with_windows(5);

    harness.run(vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ]);

    assert_focused!(harness.world(), 4);

    let focus_west = Event::ActionRequested {
        action: Action::Window(Operation::Focus(Direction::West)),
    };
    for _ in 0..3 {
        harness
            .app
            .world_mut()
            .write_message::<Event>(focus_west.clone());
        harness.app.update();
    }

    let requested = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .snapshot()
        .requested_in_space(TEST_WORKSPACE_ID)
        .expect("rapid commands retain their requested navigation target");
    assert_eq!(entity_to_window_id(harness.world(), requested), 1);
    assert_focused!(harness.world(), 4);

    for _ in 0..5 {
        for event in harness.mock_state.drain_events() {
            harness.app.world_mut().write_message::<Event>(event);
        }
        harness.app.update();
    }
    assert_focused!(harness.world(), 1);
}

#[test]
fn keyboard_focus_request_makes_the_target_visible_without_a_second_confirmed_reflow() {
    let mut harness = TestHarness::new().with_windows(5);
    harness.pump_frames(15);
    assert_focused!(harness.world(), 0);

    let strip_position = |world: &mut World| {
        let mut strips =
            world.query_filtered::<&Position, (With<LayoutStrip>, With<ActiveWorkspaceMarker>)>();
        strips.single(world).expect("active strip position").0
    };
    let before = strip_position(harness.world());

    harness
        .world()
        .write_message::<Event>(Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::Last)),
        });
    harness.app.update();

    assert_focused!(harness.world(), 0);
    let requested = strip_position(harness.world());
    assert_ne!(
        requested, before,
        "requested focus is layout state and must make the target visible even when AX confirmation is delayed"
    );

    for event in harness.mock_state.drain_events() {
        harness.world().write_message::<Event>(event);
    }
    harness.pump_frames(5);

    assert_focused!(harness.world(), 4);
    assert_eq!(
        strip_position(harness.world()),
        requested,
        "confirming an already projected focus request must not move the strip a second time"
    );
}

#[test]
fn test_stale_focus_event_ignored() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
        Event::window_focused(4),
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_windows(5)
        .on_iteration(1, |world, _state| {
            assert_focused!(world, 1);
        })
        .on_iteration(2, |world, _state| {
            assert_focused!(world, 1);
        })
        .run(commands);
}

#[test]
fn stale_known_focus_event_does_not_trigger_automatic_recovery() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
        Event::window_focused(4),
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_windows(5)
        .on_iteration(2, |world, state| {
            assert_focused!(world, 1);
            state.take_focus_requests();
            let focused = world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .single(world)
                .expect("focus anchor before simulated marker loss");
            world.entity_mut(focused).remove::<FocusedMarker>();
        })
        .on_iteration(5, |world, state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(focused.iter(world).count(), 0);
            assert!(state.take_focus_requests().is_empty());
        })
        .run(commands);
}

#[test]
fn unknown_focus_clears_confirmed_focus_but_preserves_navigation() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::window_focused(999),
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
    ];

    TestHarness::new()
        .with_windows(3)
        .on_iteration(1, |world, _state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(
                focused.iter(world).count(),
                0,
                "an ignored window must not leave a tracked window confirmed"
            );
        })
        .on_iteration(2, |world, _state| {
            assert_focused!(world, 1);
        })
        .run(commands);
}

#[test]
fn ui_element_focus_notification_revalidates_the_app_focused_window() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::FocusRevalidationRequested {
            pid: TEST_PROCESS_ID,
            source: FocusSource::AccessibilityUiElement,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_windows(2)
        .on_iteration(0, |_world, state| {
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(1);
            });
        })
        .on_iteration(2, |world, _state| {
            assert_focused!(world, 1);
        })
        .run(commands);
}

#[test]
fn stale_focus_retry_cannot_override_a_newer_app_focus_resolution() {
    const SECOND_PID: i32 = TEST_PROCESS_ID + 1;
    const SECOND_WINDOW_ID: i32 = 10;

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::FocusRevalidationRequested {
            pid: TEST_PROCESS_ID,
            source: FocusSource::ApplicationFrontSwitch,
        },
        Event::FocusRevalidationRequested {
            pid: SECOND_PID,
            source: FocusSource::AccessibilityUiElement,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_app(SECOND_PID, "test.second", "SecondApp", |app| {
            app.focused_window_id = Some(SECOND_WINDOW_ID);
        })
        .with_windows(1)
        .with_app_window(SECOND_PID, SECOND_WINDOW_ID, |_| {})
        .on_iteration(0, |_world, state| {
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = None;
            });
        })
        .on_iteration(2, |world, state| {
            assert_focused!(world, SECOND_WINDOW_ID);
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(0);
            });
        })
        .on_iteration(3, |world, _state| {
            assert_focused!(world, SECOND_WINDOW_ID);
        })
        .run(commands);
}

#[test]
fn mouse_hit_on_an_untracked_window_confirms_focus_outside_spool() {
    const EXTERNAL_WINDOW_ID: i32 = 999;
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_windows(1)
        .on_iteration(0, |_world, state| {
            state.spawn_window(
                TEST_PROCESS_ID,
                TEST_WORKSPACE_ID,
                EXTERNAL_WINDOW_ID,
                IRect::new(800, 100, 900, 200),
            );
            // Keep this a genuinely untracked AX window even after the
            // inventory heartbeat discovers its element.
            state.update_window(EXTERNAL_WINDOW_ID, |window| {
                window.role = "AXUnknown".to_string();
            });
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(EXTERNAL_WINDOW_ID);
            });
            state.simulate_window_click(EXTERNAL_WINDOW_ID);
        })
        .on_iteration(1, |world, _state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(focused.iter(world).count(), 0);
        })
        .on_iteration(2, |world, _state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(
                focused.iter(world).count(),
                0,
                "confirmed external focus must suppress tiled-focus recovery"
            );
        })
        .run(commands);
}

#[test]
fn focus_query_timeout_never_focuses_an_arbitrary_window() {
    let mut commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::FocusRevalidationRequested {
            pid: TEST_PROCESS_ID,
            source: FocusSource::AccessibilityWindow,
        },
    ];
    commands.extend((0..7).map(|_| Event::ActionRequested {
        action: Action::PrintState,
    }));

    TestHarness::new()
        .with_windows(1)
        .on_iteration(0, |_world, state| {
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = None;
            });
        })
        .on_iteration(6, |_world, state| {
            state.take_focus_requests();
        })
        .on_iteration(8, |world, state| {
            let mut focused = world.query_filtered::<Entity, With<FocusedMarker>>();
            assert_eq!(focused.iter(world).count(), 0);
            assert!(
                state.take_focus_requests().is_empty(),
                "an unresolved observation must not issue a focus request"
            );
        })
        .run(commands);
}

/// A repeated confirmation of the already-focused window is not a focus change:
/// the marker already names that window and its reveal already ran, so the pass
/// re-derives nothing and the strip keeps the offset it rests at
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)). This
/// is the pass the captured Space-return log named as its third writer.
#[test]
fn test_repeated_external_focus_keeps_the_focused_window_where_the_strip_rests() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_windows(5)
        .on_iteration(1, |world, _state| {
            assert_focused!(world, 0);

            let mut query = world.query::<(Entity, &LayoutStrip, Has<ActiveWorkspaceMarker>)>();
            let (entity, _, _) = query
                .iter(world)
                .find(|(_, _, active)| *active)
                .expect("active strip");
            // The strip rests displaced, which is what leaves the focused
            // window off-screen: the retained offset is where the strip rests,
            // so a displaced strip is expressed by that value.
            world.commands().entity(entity).insert((
                Position(Origin::new(-TEST_DISPLAY_WIDTH, 0)),
                StripOffset(Origin::new(-TEST_DISPLAY_WIDTH, 0)),
            ));
        })
        .on_iteration(2, |_world, state| {
            state.focus_window(0);
        })
        .on_iteration(4, |world, _state| {
            assert_focused!(world, 0);
            let mut query = world.query::<(
                &LayoutStrip,
                Option<&StripOffset>,
                Has<ActiveWorkspaceMarker>,
            )>();
            let (_, offset, _) = query
                .iter(world)
                .find(|(_, _, active)| *active)
                .expect("active strip");
            assert_eq!(
                offset.map(|offset| offset.0),
                Some(Origin::new(-TEST_DISPLAY_WIDTH, 0)),
                "a repeated confirmation may not re-derive the strip it already rests on"
            );
        })
        .run(commands);
}

// When the focused window leaves the active strip (e.g. it just became
// floating, or the OS handed focus to an off-strip window), window_focus
// east/west must enter the strip from the appropriate side rather than
// silently doing nothing.
fn focused_window_id(world: &mut World) -> i32 {
    let mut q = world.query::<(&Window, Has<crate::ecs::FocusedMarker>)>();
    q.iter(world)
        .find_map(|(w, f)| f.then_some(w.id()))
        .expect("a focused window")
}

fn entity_to_window_id(world: &mut World, entity: Entity) -> i32 {
    let mut q = world.query::<(&Window, Entity)>();
    q.iter(world)
        .find_map(|(w, e)| (e == entity).then_some(w.id()))
        .expect("entity must be a Window")
}

fn active_strip_first_id(world: &mut World) -> i32 {
    let entity = {
        let mut q = world.query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
        let strip = q.single(world).expect("a single active strip");
        strip
            .first()
            .expect("strip should have a column")
            .representative(None)
            .expect("column should have a top entity")
    };
    entity_to_window_id(world, entity)
}

fn active_strip_last_id(world: &mut World) -> i32 {
    let entity = {
        let mut q = world.query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>();
        let strip = q.single(world).expect("a single active strip");
        strip
            .last()
            .expect("strip should have a column")
            .representative(None)
            .expect("column should have a top entity")
    };
    entity_to_window_id(world, entity)
}

// Strip the currently focused entity out of every LayoutStrip so the
// "focused window not in active strip" condition is reproduced regardless
// of how the harness happened to populate the strip. Without this, the
// init-time duplicate-insertion in the test scheduler keeps the entity in
// the strip and the bug is masked.
fn remove_focused_from_all_strips(world: &mut World) {
    let entity = {
        let mut q = world.query_filtered::<Entity, With<crate::ecs::FocusedMarker>>();
        q.single(world).expect("a single focused entity")
    };
    let mut q = world.query::<&mut LayoutStrip>();
    for mut strip in q.iter_mut(world) {
        while strip.contains(entity) {
            strip.remove(entity);
        }
    }
}

#[test]
fn test_focus_recovers_when_focused_window_is_outside_strip() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
    ];

    TestHarness::new()
        .with_windows(3)
        .on_iteration(0, |world, _state| {
            // Make the focused entity genuinely live outside any strip,
            // mirroring the state the user reported: the OS handed focus
            // to a window Spool doesn't track on its active strip.
            remove_focused_from_all_strips(world);
        })
        .on_iteration(1, |world, _state| {
            // Before the fix: get_window_in_direction returns None because
            // active_strip.index_of(focused) fails for a window that's not
            // in the strip, so East is a silent no-op and focus stays on 0.
            let focused = focused_window_id(world);
            assert_ne!(
                focused, 0,
                "focus must leave the off-strip window 0 when pressing East",
            );
            let expected = active_strip_first_id(world);
            assert_eq!(
                focused, expected,
                "East from outside the strip enters at the first (leftmost) column",
            );
        })
        .run(commands);
}

#[test]
fn test_focus_west_from_outside_strip_enters_at_last_column() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::West)),
        },
    ];

    TestHarness::new()
        .with_windows(3)
        .on_iteration(0, |world, _state| {
            remove_focused_from_all_strips(world);
        })
        .on_iteration(1, |world, _state| {
            let focused = focused_window_id(world);
            let expected = active_strip_last_id(world);
            assert_ne!(focused, 0);
            assert_eq!(
                focused, expected,
                "West from outside the strip enters at the last (rightmost) column",
            );
        })
        .run(commands);
}

#[test]
fn mouse_in_bottom_right_corner_does_not_change_focus() {
    // Focus window 2 explicitly, then move cursor into the bottom-right 30x30
    // dead zone. The corner gate should suppress the focus-follow-mouse event,
    // so focus stays on window 2.
    //
    // Test display is 1024x768 with no Dock, so the dead zone is
    // x >= 994, y >= 738. Cursor at (1010, 750) is inside it. The mock's
    // find_window_at_point always returns window 0, so without the gate the
    // FFM event would shift focus to window 0; with the gate it should not.
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::West)),
        },
        Event::MouseMoved {
            point: CGPoint {
                x: 1010.0,
                y: 750.0,
            },
            modifiers: Modifiers::empty(),
        },
    ];

    TestHarness::new()
        .with_windows(3)
        .on_iteration(2, |world, _state| {
            // After MouseMoved into corner dead zone: focus should remain on window 2
            // because the corner gate suppressed the focus-follow-mouse event.
            assert_focused!(world, 0);
        })
        .run(commands);
}

#[test]
fn mouse_outside_corner_still_changes_focus() {
    use crate::events::Event;
    use crate::platform::Modifiers;
    use objc2_core_foundation::CGPoint;

    // Cursor at (500, 400), middle of the display, outside the dead zone.
    // FFM should fire normally and switch focus.
    //
    // Focus window 2 first, then move cursor away from the corner. The mock's
    // find_window_at_point always returns window 0, so FFM lands focus on
    // window 0.
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::West)),
        },
        Event::MouseMoved {
            point: CGPoint { x: 500.0, y: 400.0 },
            modifiers: Modifiers::empty(),
        },
    ];

    TestHarness::new()
        .with_windows(3)
        .on_iteration(2, |world, _state| {
            // After MouseMoved outside corner: FFM should have fired and changed focus.
            assert_focused!(world, 1);
        })
        .run(commands);
}

#[test]
fn hit_test_reads_the_observed_projection_not_the_cache() {
    use crate::ecs::ObservedWindowFrame;
    use crate::ecs::params::Windows;
    use crate::manager::origin_from;
    use bevy::ecs::system::RunSystemOnce;

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let focused = find_window_entity(0, harness.world());
    let other = find_window_entity(1, harness.world());

    // A point above every padded tiled window: no cached frame covers it.
    let pointer = origin_from(CGPoint { x: 512.0, y: 2.0 });
    assert!(
        !harness
            .world()
            .get::<Window>(focused)
            .expect("window")
            .cached_frame()
            .contains(pointer),
        "the cache must not cover the pointer, or the test proves nothing"
    );

    // The observation, however, puts the focused window under the pointer and
    // keeps every other window clear of it.
    harness
        .world()
        .entity_mut(focused)
        .insert(ObservedWindowFrame(IRect::new(400, 0, 624, 100)));
    harness
        .world()
        .entity_mut(other)
        .insert(ObservedWindowFrame(IRect::new(5000, 5000, 5100, 5100)));

    let inside = harness
        .world()
        .run_system_once(move |windows: Windows| {
            crate::ecs::mouse::pointer_unambiguously_inside(&windows, focused, pointer)
        })
        .unwrap();
    assert!(
        inside,
        "the hit test must read ObservedWindowFrame, not the write-through cache"
    );
}

#[test]
fn focus_other_layer_tracks_the_focused_tier() {
    fn current_layer(world: &mut World) -> FloatingLayer {
        let mut query = world.query::<(&LayoutStrip, &FloatingLayer)>();
        *query
            .query(world)
            .iter()
            .find(|(strip, _)| strip.id() == TEST_WORKSPACE_ID)
            .expect("active workspace has FloatingLayer")
            .1
    }

    let commands = vec![
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::Window(Operation::FocusTiled),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::FocusOtherLayer),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::FocusOtherLayer),
        },
    ];

    let mut floating = WindowParams::new("^Window 2$", None);
    floating.floating = Some(true);
    let config: Config = (MainOptions::default(), vec![floating]).into();

    TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .on_iteration(0, |world, _state| {
            assert!(!current_layer(world).front);
        })
        .on_iteration(2, |world, _state| {
            assert!(current_layer(world).front);
        })
        .on_iteration(3, |world, _state| {
            assert!(!current_layer(world).front);
        })
        .run(commands);
}

/// The focus history carries no tiled/floating classification, so
/// `FocusFloating` selects the newest focus that is floating *now*. Both
/// windows below were focused while tiled and floated afterwards; a per-layer
/// view would have found no float in history and fallen back to window-id
/// order (window 0).
#[test]
fn focus_floating_selects_newest_history_entry_that_is_a_float_now() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    harness.world().entity_mut(first).insert(Floating);
    harness.pump_frames(30);
    harness.mock_state.focus_window(1);
    harness.pump_frames(30);
    harness.world().entity_mut(second).insert(Floating);
    harness.pump_frames(30);
    harness.mock_state.take_focus_requests();

    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::FocusFloating),
    });
    harness.pump_frames(10);

    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
}

#[test]
fn focus_floating_ignores_floats_from_other_spaces() {
    let workspaces = vec![TEST_WORKSPACE_ID, TEST_WORKSPACE_ID + 1];
    let harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            workspaces,
        )
        .with_workspace_window(0, TEST_WORKSPACE_ID, |_| {})
        .with_workspace_window(99, TEST_WORKSPACE_ID + 1, |w| {
            w.frame = IRect::new(600, 0, 600 + TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT);
        })
        .with_focused_window(0);

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::FocusFloating),
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
    ];

    harness
        .on_iteration(2, |world, _state| {
            let off_workspace_float = find_window_entity(99, world);
            world.entity_mut(off_workspace_float).insert(Floating);
            assert_focused!(world, 0);
        })
        .on_iteration(3, |world, _state| {
            let active_float = find_window_entity(0, world);
            world.entity_mut(active_float).insert(Floating);
            assert_focused!(world, 0);
        })
        .on_iteration(4, |world, _state| {
            assert_focused!(world, 0);
        })
        .run(commands);
}

/// Stacking the focused window must leave the merged column fully in view.
/// Regression: `stack_windows_handler` mutated the strip but never reshuffled,
/// so the merge moved the focused window's column slot while the strip kept its
/// old offset, pushing the stack off-screen even though the window kept focus.
///
/// The strip is held at the left edge by `PositionMode::Left`: a scroll is
/// state, so a retained offset written by the mode is the only way to keep the
/// strip scrolled when the stack runs.
#[test]
fn test_stacking_keeps_the_focused_window_on_screen() {
    let config: Config = (
        MainOptions {
            focus_follows_mouse: Some(false),
            position_mode: Some(PositionMode::Left),
            animation_speed: Some(10_000.0),
            window_width_presets: vec![
                f64::from(TEST_WINDOW_WIDTH) / f64::from(TEST_DISPLAY_WIDTH),
            ],
            ..Default::default()
        },
        vec![],
    )
        .into();

    // 5 windows @ 400px = 2000px strip on a 1024px display → scrollable.
    let harness = TestHarness::new().with_config(config).with_windows(5);

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::Window(Operation::Focus(Direction::East)),
        },
        Event::ActionRequested {
            action: Action::Window(Operation::ToggleStack),
        },
    ];

    harness
        .on_iteration(1, |world, _state| {
            // Left pins the focused second column to the left edge, leaving the
            // first column off-screen.
            assert_window_at!(world, 1, 0, TEST_MENUBAR_HEIGHT);
            let entity = find_window_entity(0, world);
            let frame = world
                .get::<Window>(entity)
                .expect("window 0")
                .cached_frame();
            assert!(frame.min.x < 0, "window 0 must start off-screen");
        })
        .on_iteration(2, |world, _state| {
            // The merge moved the focused column to layout x 0; the strip must
            // expose it instead of leaving it at the old offset.
            assert_window_at!(world, 0, 0, 20);
            assert_window_at!(world, 1, 0, 394);
        })
        .run(commands);
}

/// The reveal command is the way back after the user scrolls the focused window
/// out of view by hand: exactly one scroll-into-view under the given mode,
/// through the same writer a focus change uses.
///
/// The strip is displaced directly to the state a manual scroll leaves it in —
/// the offset *is* retained state — so nothing about the command's own path
/// produces the exposure. A no-op handler leaves the focused window off screen
/// and the final assertion fails.
#[test]
fn reveal_brings_the_focused_window_back_into_view() {
    let config: Config = (
        MainOptions {
            animation_speed: Some(10_000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();

    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::Window(Operation::Reveal {
                mode: Some(PositionMode::Visible),
            }),
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    TestHarness::new()
        .with_config(config)
        .with_windows(2)
        .on_iteration(0, |world, _state| {
            let strip = world
                .query_filtered::<Entity, With<LayoutStrip>>()
                .single(world)
                .expect("one strip");
            let displaced = Origin::new(-TEST_DISPLAY_WIDTH, 0);
            world
                .commands()
                .entity(strip)
                .insert((Position(displaced), StripOffset(displaced)));
            assert_focused!(world, 0);
        })
        .on_iteration(1, |world, _state| {
            let focused = find_window_entity(0, world);
            let frame = world.get::<Window>(focused).expect("window 0").cached_frame();
            assert!(
                frame.min.x < 0,
                "the displaced strip must leave the focused window not fully on screen, got {frame:?}"
            );
        })
        .on_iteration(4, |world, _state| {
            let focused = find_window_entity(0, world);
            let frame = world.get::<Window>(focused).expect("window 0").cached_frame();
            assert!(
                frame.min.x >= 0 && frame.max.x <= TEST_DISPLAY_WIDTH,
                "reveal must bring the focused window fully on screen, got {frame:?}"
            );
        })
        .run(commands);
}

/// A window parked on a hidden virtual row must stay parked when its app
/// hides and re-shows itself (e.g. 1Password self-activating periodically),
/// which runs the whole hide/show cycle unprompted. Regression: the restore
/// path used to reshuffle around the window's popped frame, dragging
/// the hidden strip back on screen and making the window unreachable to
/// commands that only act on the active strip.
/// A `WindowMoved` notification for a window spool is not currently moving is
/// the app (or the user) moving it. For a tiled window that displacement is
/// transient: it becomes neither the authored origin nor a new layout target,
/// and the window returns to the column it still belongs to.
#[test]
fn test_foreign_tiled_move_is_transient() {
    let commands = vec![
        Event::MenuOpened { window_id: 0 },
        Event::ActionRequested {
            action: Action::PrintState,
        },
        Event::ActionRequested {
            action: Action::PrintState,
        },
    ];

    let config: Config = (
        MainOptions {
            // Snappy, so no `RepositionMarker` is still in flight when the
            // notification below arrives, and the return trip finishes inside
            // the same harness iteration that reports it.
            animation_speed: Some(10000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();

    TestHarness::new()
        .with_config(config)
        .with_windows(2)
        .on_iteration(0, |_world, state| {
            state.os_move_window(0, Origin::new(77, 88));
        })
        .on_iteration(2, |world, state| {
            let entity = find_window_entity(0, world);
            let desired = world
                .get::<crate::ecs::DesiredWindowFrame>(entity)
                .expect("desired frame")
                .0;
            let position = world.get::<Position>(entity).expect("window position");
            assert_eq!(
                position.0, desired.min,
                "`Position` projects the layout target, never the foreign origin"
            );
            assert_ne!(
                position.0,
                Origin::new(77, 88),
                "a title-bar move may not be adopted as authored position"
            );
            assert_eq!(
                state.actual_window_frame(0),
                Some(desired),
                "the tiled window returns to its column without a further command"
            );
        })
        .run(commands);
}

/// A `WindowMoved` echo of a move spool itself just made must not perturb the
/// in-flight animation — reading it back naively made the animation and the
/// echo chase each other, causing jitter on every reflow.
///
/// Driven directly at the system instead of through the harness loop: the mock
/// applies its reposition synchronously, so a normal frame would resolve the
/// move before the notification could ever be read back.
#[test]
fn test_own_window_move_echo_is_ignored() {
    use bevy::ecs::system::RunSystemOnce as _;

    let mut harness = TestHarness::new().with_windows(2);
    harness.app.update();

    let state = harness.mock_state.clone();
    let world = harness.world();
    let entity = find_window_entity(0, world);
    let before = world.get::<Position>(entity).expect("window position").0;
    let incarnation = world
        .get::<Window>(entity)
        .expect("tracked window")
        .incarnation();

    // A move of ours is in flight, and the app reports a frame we didn't ask
    // for. Displaced on the axis the animation leaves alone, so the assertion
    // can't be confused by how far the lerp has run.
    world
        .entity_mut(entity)
        .insert(RepositionMarker(Origin::new(5000, before.y)));
    state.os_move_window(0, Origin::new(before.x, before.y + 888));
    world.write_message(Event::WindowMoved {
        window_id: 0,
        incarnation,
    });

    world
        .run_system_once(crate::ecs::window_geometry::observe_external_window_geometry)
        .expect("running external geometry observer");

    assert_eq!(
        world.get::<Position>(entity).expect("window position").0,
        before,
        "the echo of our own move must not be read back over the animation"
    );
}

#[test]
fn targeted_window_focus_uses_window_id() {
    TestHarness::new()
        .with_windows(2)
        .on_iteration(1, |world, _state| {
            assert_focused!(world, 1);
        })
        .run(vec![
            Event::MenuOpened { window_id: 0 },
            Event::ActionRequested {
                action: Action::FocusWindow { window_id: 1 },
            },
        ]);
}

/// Exiting native fullscreen must go through ordinary new-window admission:
/// the existing entity is re-armed for the defaults/placement pipeline, so it
/// is placed by the configured policy rather than at its saved pre-fullscreen
/// index. Column membership and stack placement are deliberately forgotten with
/// the source column; the width is the one thing the trip decides, and it is
/// the width of the frame macOS restored (see
/// `fullscreen_exit_takes_the_restored_frame_width`).
#[allow(
    clippy::too_many_lines,
    reason = "the regression follows the complete fullscreen-to-windowed lifecycle"
)]
#[test]
fn fullscreen_exit_uses_ordinary_admission_and_forgets_custom_placement() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        )
        .with_windows(3)
        .on_iteration(0, |world, state| {
            for entity in world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .iter(world)
                .collect::<Vec<_>>()
            {
                world.entity_mut(entity).remove::<FocusedMarker>();
            }

            // A distinctive custom width that ordinary admission would not
            // reproduce for this column.
            let departing = find_window_entity(0, world);
            for mut strip in world
                .query::<&mut crate::ecs::layout::LayoutStrip>()
                .iter_mut(world)
            {
                if strip.contains(departing)
                    && let Some(id) = strip.column_id(departing)
                {
                    strip
                        .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(317.0))
                        .expect("custom width on the departing member's column");
                }
            }

            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
        })
        .on_iteration(1, |world, state| {
            // The fullscreen fact lives on the window; no strip holds it.
            let fullscreen_window = find_window_entity(0, world);
            assert!(
                world.get::<NativeFullscreen>(fullscreen_window).is_some(),
                "entry records the window-level fullscreen fact"
            );
            assert!(
                world
                    .query::<&LayoutStrip>()
                    .iter(world)
                    .all(|strip| !strip.contains(fullscreen_window)),
                "no temporary strip holds the fullscreen window"
            );

            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
            world.write_message(Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            });
        })
        .on_iteration(2, |world, _| {
            let entity = find_window_entity(0, world);
            let strip = world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("normal strip")
                .clone();

            assert!(strip.contains(entity), "the returning window must rejoin");
            assert_eq!(
                world
                    .query::<&LayoutStrip>()
                    .iter(world)
                    .filter(|candidate| candidate.contains(entity))
                    .count(),
                1,
                "exactly one strip may own the returning entity"
            );
            assert!(world.get::<Floating>(entity).is_none(), "must be tiled");
            assert!(
                world
                    .get::<crate::ecs::WindowDefaultsPending>(entity)
                    .is_none(),
                "ordinary admission must complete for the returning entity"
            );
            assert!(
                world
                    .get::<crate::ecs::FullscreenDefaultsDeferred>(entity)
                    .is_none(),
                "the deferred fullscreen defaults transaction must be released"
            );
            assert!(
                world.get::<NativeFullscreen>(entity).is_none(),
                "exiting fullscreen clears the window fact"
            );
            // It left from index 0; ordinary admission must not resurrect that
            // saved slot, which would bypass the configured placement policy.
            assert_ne!(
                strip.index_of(entity).expect("returned index"),
                0,
                "exiting fullscreen must not be re-inserted at its saved index"
            );
        })
        .run(vec![
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

/// The width a fullscreen window returns with is the width of the frame macOS
/// restored, taken as an absolute value on that one transition — not a value
/// remembered from the column it left, and not a ratio. Ordinary admission still
/// decides *where* the returning window lands.
#[test]
fn fullscreen_exit_takes_the_restored_frame_width() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        )
        .with_windows(3)
        .on_iteration(0, |world, state| {
            for entity in world
                .query_filtered::<Entity, With<FocusedMarker>>()
                .iter(world)
                .collect::<Vec<_>>()
            {
                world.entity_mut(entity).remove::<FocusedMarker>();
            }

            let departing = find_window_entity(0, world);
            for mut strip in world
                .query::<&mut crate::ecs::layout::LayoutStrip>()
                .iter_mut(world)
            {
                if strip.contains(departing)
                    && let Some(id) = strip.column_id(departing)
                {
                    strip
                        .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(317.0))
                        .expect("custom width on the departing member's column");
                }
            }

            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
        })
        .on_iteration(1, |world, state| {
            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
            world.write_message(Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            });
        })
        .on_iteration(2, |world, _| {
            let entity = find_window_entity(0, world);
            let restored = world
                .get::<crate::ecs::ObservedWindowFrame>(entity)
                .expect("the returning window has an observed frame")
                .0;
            let strip = world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("normal strip")
                .clone();
            let index = strip
                .index_of(entity)
                .expect("the returning window must rejoin");
            assert_eq!(
                strip.column_state(index).expect("column state").width,
                crate::ecs::layout::WidthIntent::Absolute(f64::from(restored.width())),
                "the returned column takes the restored frame width, not the pre-fullscreen intent"
            );
        })
        .run(vec![
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

/// Records the entity/incarnation observed before native fullscreen so a later
/// iteration can prove continuity without inferring it from window ids.
#[derive(Component, Clone, Copy)]
struct OriginalFullscreenIdentity {
    entity: Entity,
    incarnation: crate::platform::WindowIncarnation,
}

/// On native fullscreen-to-windowed restoration the restored window must own
/// focus as continuity of the current focus state — not as a late focus switch
/// attached to layout insertion completing, and not stolen by stale
/// source-Space focus restoration.
///
/// The native fact (which window macOS focuses) is modelled separately from the
/// notification that reports it, so a delayed/lost focus event cannot hide a
/// race: the native fact is set first and the Space activation is driven on its
/// own.
#[test]
fn fullscreen_restoration_keeps_focus_on_the_restored_window() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        )
        .with_windows(3)
        .with_focused_window(1)
        .on_iteration(0, |world, state| {
            // The Space's remembered focus is window 1, not the window about to
            // go fullscreen (window 0).
            let fullscreen_window = find_window_entity(0, world);
            let incarnation = world
                .get::<Window>(fullscreen_window)
                .map(|window| window.incarnation())
                .expect("fullscreen candidate");
            world
                .entity_mut(fullscreen_window)
                .insert(OriginalFullscreenIdentity {
                    entity: fullscreen_window,
                    incarnation,
                });
            state.take_focus_requests();

            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
            state.focus_window(0);
        })
        .on_iteration(1, |world, state| {
            // macOS restores the windowed surface and keeps window 0 focused.
            // Set the native fact directly, without queueing the notification,
            // so delivery order cannot mask the race.
            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(0);
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
            world.write_message(Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            });
        })
        .on_iteration(2, |world, state| {
            let identity = world
                .query::<&OriginalFullscreenIdentity>()
                .iter(world)
                .next()
                .copied()
                .expect("recorded identity");
            let restored = find_window_entity(0, world);
            assert_eq!(
                restored, identity.entity,
                "the fullscreen window must keep its ECS entity across exit"
            );
            assert_eq!(
                world
                    .get::<Window>(restored)
                    .map(|window| window.incarnation()),
                Some(identity.incarnation),
                "the fullscreen window must keep its native incarnation"
            );

            let strip = world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("user strip")
                .clone();
            assert!(
                strip.contains(restored),
                "the restored window must be admitted to its user Space"
            );
            assert_eq!(
                world
                    .query::<&LayoutStrip>()
                    .iter(world)
                    .filter(|candidate| candidate.contains(restored))
                    .count(),
                1,
                "the restored window must belong to exactly one strip"
            );

            // Continuity: no focus request may target the stale remembered
            // window for as long as the transition runs.
            let requests = state.take_focus_requests();
            assert!(
                requests.iter().all(|id| *id == 0),
                "no stale source-Space window may be focused on restore, got {requests:?}"
            );
            assert_focused!(world, 0);
            let remembered = find_window_entity(1, world);
            assert!(
                world.get::<FocusedMarker>(remembered).is_none(),
                "the Space's remembered window must not steal restored focus"
            );
        })
        .run(vec![
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

/// An unreadable native focus read is *unknown*, not evidence that focus left
/// the activating Space. Restoring remembered focus on unknown would reproduce
/// focus theft during an ordinary AX transition failure.
#[test]
fn unreadable_native_focus_does_not_restore_stale_space_focus() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        )
        .with_windows(3)
        .with_focused_window(1)
        .on_iteration(0, |_world, state| {
            state.take_focus_requests();
            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
            state.focus_window(0);
        })
        .on_iteration(1, |world, state| {
            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(0);
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
            world.write_message(Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            });
            // The AX read for the frontmost app starts failing: focus is now
            // genuinely unknown while the Space transition completes.
            state.fail_focused_window_queries(TEST_PROCESS_ID, 200);
        })
        .on_iteration(2, |_world, state| {
            let requests = state.take_focus_requests();
            assert!(
                requests.iter().all(|id| *id == 0),
                "unknown native focus must not fall back to stale Space history, got {requests:?}"
            );
        })
        .run(vec![
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

/// A failed native **membership** read is unknown, not evidence that focus left
/// the activating Space. Classifying it as `Elsewhere` would let remembered
/// Space history steal focus whenever the membership query is transiently
/// failing.
#[test]
fn failed_membership_read_does_not_restore_stale_space_focus() {
    const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

    TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        )
        .with_windows(3)
        .with_focused_window(1)
        .on_iteration(0, |_world, state| {
            state.take_focus_requests();
            state.update_window(0, |window| {
                window.workspace_id = FULLSCREEN_WORKSPACE_ID;
                window.is_full_screen = true;
            });
            state.activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
            state.focus_window(0);
        })
        .on_iteration(1, |world, state| {
            state.update_window(0, |window| {
                window.workspace_id = TEST_WORKSPACE_ID;
                window.is_full_screen = false;
            });
            state.update_app(TEST_PROCESS_ID, |app| {
                app.focused_window_id = Some(0);
            });
            state.activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
            state.destroy_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
            world.write_message(Event::SpaceDestroyed {
                space_id: FULLSCREEN_WORKSPACE_ID,
            });
            // Native membership for the user Space becomes unreadable, so the
            // classifier cannot positively place the focused window.
            state.script_workspace_membership_queries(
                TEST_WORKSPACE_ID,
                std::iter::repeat_n(Err(()), 400),
            );
        })
        .on_iteration(2, |world, state| {
            let requests = state.take_focus_requests();
            assert!(
                requests.iter().all(|id| *id == 0),
                "a failed membership read must not request stale Space focus, got {requests:?}"
            );
            // The native effect can be blocked downstream by the same failing
            // membership query, so assert on the admitted focus *intent*: that
            // is where a stale restoration would actually steal focus.
            let requested = world
                .resource::<crate::ecs::focus::FocusCoordinator>()
                .snapshot()
                .requested_entity();
            let remembered = find_window_entity(1, world);
            assert_ne!(
                requested,
                Some(remembered),
                "a failed membership read must not admit intent for stale Space focus"
            );
        })
        .run(vec![
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
            Event::SpaceChanged,
        ]);
}

/// A scroll writes the strip's offset directly. There is no overlay: the
/// gesture's displacement *is* the strip's displacement, and the render reads
/// the offset like any other. A settled scroll therefore stays where it left the
/// strip.
#[test]
fn a_scroll_writes_the_strip_offset_directly() {
    use crate::ecs::layout::LayoutStrip;
    use crate::ecs::{Position, StripOffset};

    let config: Config = (
        MainOptions {
            swipe_gesture_fingers: Some(3),
            animation_speed: Some(10_000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();

    let mut harness = TestHarness::new().with_config(config).with_windows(2);
    harness.pump_frames(20);
    let strip = harness
        .world()
        .query_filtered::<Entity, With<LayoutStrip>>()
        .single(harness.world())
        .unwrap();
    let origin_before = harness
        .world()
        .get::<StripOffset>(strip)
        .expect("a strip offset")
        .0
        .x;

    harness.world().write_message(Event::Swipe {
        delta: 0.3,
        fingers: 3,
    });
    // Let the gesture and its momentum settle.
    harness.pump_frames(120);

    let offset = harness
        .world()
        .get::<StripOffset>(strip)
        .expect("a strip offset")
        .0
        .x;
    assert_ne!(
        offset, origin_before,
        "the gesture must move the strip, otherwise the probe proves nothing"
    );
    // The render reads the offset: the strip's own position follows it, rather
    // than a separate overlay composing with it.
    assert_eq!(
        harness
            .world()
            .get::<Position>(strip)
            .expect("a strip origin")
            .0
            .x,
        offset,
        "the render reads the strip's offset"
    );
}

/// A marked window that is not the focus does not move the strip.
///
/// Exposing a non-focused column used to clamp it into the viewport and rewrite
/// the strip offset with the result — which carried the *focused* window off the
/// position its mode had just chosen. Measured before the change, with
/// `position_mode = center`: the focused column sat at 312 (centered), and
/// marking either neighbour dragged it to 400 or 224. A column outside the
/// viewport is drawn as a sliver at the edge, so it is never invisible and there
/// is nothing to expose; placement belongs to the focused window's mode.
#[test]
fn a_non_focused_exposure_does_not_move_the_strip() {
    use crate::ecs::{PresentedWindowFrame, ReshuffleAroundMarker};

    let config: Config = (
        MainOptions {
            position_mode: Some(PositionMode::Center),
            animation_speed: Some(10_000.0),
            window_width_presets: vec![
                f64::from(TEST_WINDOW_WIDTH) / f64::from(TEST_DISPLAY_WIDTH),
            ],
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config).with_windows(3);
    harness.pump_frames(20);
    harness
        .world()
        .write_message(Event::action_requested(Action::FocusWindow {
            window_id: 1,
        }));
    harness.pump_frames(20);
    harness.world().write_message(Event::window_focused(1));
    harness.pump_frames(20);

    let focused = find_window_entity(1, harness.world());
    let centered = (TEST_DISPLAY_WIDTH - TEST_WINDOW_WIDTH) / 2;
    let x = |h: &mut TestHarness| {
        h.world()
            .get::<PresentedWindowFrame>(focused)
            .expect("the focused window presents")
            .0
            .min
            .x
    };
    assert_eq!(
        x(&mut harness),
        centered,
        "the mode centers the focused window"
    );

    for neighbour in [0, 2] {
        let other = find_window_entity(neighbour, harness.world());
        harness
            .world()
            .entity_mut(other)
            .insert(ReshuffleAroundMarker);
        harness.pump_frames(3);
        assert_eq!(
            x(&mut harness),
            centered,
            "marking non-focused window {neighbour} must leave the focused window where \
             its mode put it"
        );
        harness.world().write_message(Event::window_focused(1));
        harness.pump_frames(10);
    }
}

/// An explicit focus change must fully expose the focused window even when a
/// member of the strip is ordered out of the layout projection.
///
/// The placement path derives the focused window's layout x from the strip's
/// columns, so it must skip exactly the columns the render and layout passes
/// skip. A retained window whose absence is confirmed (`WindowUnavailable`
/// with `excludes_from_layout_projection`) still sits in the strip — a close
/// not yet retired, a dormant duplicate slot — but it holds no slot in the
/// projection. Counting it placed the focused window one slot width to the
/// right of where the render draws it, so the offset the focus path wrote left
/// the focused window off screen instead of fully visible.
///
/// Discriminating: with the placement path counting the excluded column, the
/// focused window lands at x=-395 — a 5-point sliver — and this fails.
#[test]
fn explicit_focus_exposes_the_focused_window_past_an_ordered_out_column() {
    let config: Config = (
        MainOptions {
            position_mode: Some(PositionMode::Visible),
            animation_speed: Some(10_000.0),
            swipe_gesture_fingers: Some(3),
            ..Default::default()
        },
        vec![],
    )
        .into();

    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(5)
        .without_focused_window();
    harness.pump_frames(20);

    // Order the first column out of the layout projection through the real
    // lifecycle while it stays in the strip. The renderer then lays the
    // survivors out from x=0, as if the column were not there.
    harness.mock_state.update_window(0, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
    harness.pump_frames(40);
    let excluded = find_window_entity(0, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(excluded)
            .is_some_and(crate::ecs::reconcile::WindowUnavailable::excludes_from_layout_projection),
        "precondition: the first column is ordered out of the projection"
    );

    // Scroll the strip left so the first surviving column sits partly
    // off-screen, otherwise the focus would be a no-op.
    harness.world().write_message(Event::Swipe {
        delta: 0.3,
        fingers: 3,
    });
    harness.pump_frames(60);
    let before = harness.mock_state.actual_window_frame(1).unwrap();
    assert!(
        before.min.x < 0,
        "precondition: the first surviving column is partly off-screen, got {before:?}"
    );

    harness
        .world()
        .write_message(Event::action_requested(Action::FocusWindow {
            window_id: 1,
        }));
    harness.pump_frames(20);
    harness.world().write_message(Event::window_focused(1));
    harness.pump_frames(40);

    let after = harness.mock_state.actual_window_frame(1).unwrap();
    assert!(
        after.min.x >= 0 && after.max.x <= TEST_DISPLAY_WIDTH,
        "explicit focus must fully expose the focused window, got {after:?}"
    );
}
