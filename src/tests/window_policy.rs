use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use super::harness::{TestHarness, find_window_entity};
use super::{
    TEST_DISPLAY_ID, TEST_PROCESS_ID, TEST_WINDOW_HEIGHT, TEST_WINDOW_WIDTH, TEST_WORKSPACE_ID,
};
use crate::commands::{Action, Operation};
use crate::config::Config;
use crate::ecs::layout::{LayoutStrip, StackItemId};
use crate::ecs::tiling_state::Tiling;
use crate::ecs::{
    ActiveWorkspaceMarker, BProcess, Floating, FreshMarker, RetilePending, RetileWindow,
    WindowDefaultsPending,
};
use crate::events::Event;
use crate::manager::Application;
use crate::platform::WinID;
use crate::tiling_core::{FloatingReason, TilingState, TooLargeAxes};

fn assert_outside_layout(harness: &mut TestHarness, id: WinID) -> Entity {
    let world = harness.world();
    let entity = find_window_entity(id, world);
    assert!(world.get::<Floating>(entity).is_some());
    let mut strips = world.query::<&LayoutStrip>();
    assert!(strips.iter(world).all(|strip| !strip.contains(entity)));
    entity
}

fn assert_tiled(harness: &mut TestHarness, id: WinID) {
    let world = harness.world();
    let entity = find_window_entity(id, world);
    assert!(world.get::<Floating>(entity).is_none());
    let mut strips = world.query::<&LayoutStrip>();
    assert_eq!(
        strips
            .iter(world)
            .filter(|strip| strip.contains(entity))
            .count(),
        1
    );
}

fn active_strip(world: &mut World) -> Entity {
    world
        .query_filtered::<Entity, With<ActiveWorkspaceMarker>>()
        .single(world)
        .expect("one active strip")
}

fn too_large_horizontal() -> TooLargeAxes {
    TooLargeAxes {
        horizontal: true,
        vertical: false,
    }
}

/// The sticky record tabs policy leaves behind, built the way the Tiling writer
/// builds it: the state carries the reason, the axes and the phase.
fn policy_record(strip: Entity) -> Tiling {
    Tiling::sticky(
        strip,
        StackItemId(999),
        TilingState::FloatingTooLarge(too_large_horizontal()),
    )
    .expect("a too-large state is sticky floating")
}

#[test]
fn policy_floating_suppresses_cosmetic_observer_geometry() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let entity = find_window_entity(0, harness.world());
    let strip = active_strip(harness.world());
    let writes_before = harness.mock_state.frame_write_attempts(0);

    harness
        .world()
        .entity_mut(entity)
        .insert(policy_record(strip));
    harness.world().entity_mut(entity).insert(Floating);
    harness.pump_frames(5);

    assert_eq!(harness.mock_state.frame_write_attempts(0), writes_before);
    assert_outside_layout(&mut harness, 0);
}

#[test]
fn policy_floating_rejects_retile_without_scheduling_retry() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let entity = find_window_entity(0, harness.world());
    let strip = active_strip(harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(policy_record(strip));
    harness.world().entity_mut(entity).insert(Floating);
    harness.pump_frames(5);
    assert_outside_layout(&mut harness, 0);

    harness
        .world()
        .entity_mut(entity)
        .insert(RetilePending(std::time::Duration::from_secs(1)));
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(5);

    assert_outside_layout(&mut harness, 0);
    let world = harness.world();
    assert!(
        world.get::<Tiling>(entity).is_some(),
        "a refused retile keeps the sticky record"
    );
    assert!(
        world.get::<Floating>(entity).is_some(),
        "the compatibility placement bit stays in step with the record"
    );
    assert_eq!(
        world
            .get::<Tiling>(entity)
            .and_then(|tiling| tiling.reason()),
        Some(FloatingReason::TooLarge(too_large_horizontal())),
        "a refusal changes no recorded reason"
    );
    assert!(world.get::<RetilePending>(entity).is_none());
}

#[test]
fn an_ordinary_floating_entry_point_records_no_sticky_tiling_state() {
    // `Floating` alone is an ordinary entry point (a rule, a capability refusal,
    // a user choice). Only the Tiling writer records sticky policy, so this
    // window holds the placement bit and no sticky state.
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    let entity = assert_outside_layout(&mut harness, 1);
    let world = harness.world();
    assert!(world.get::<Floating>(entity).is_some());
    assert!(
        world.get::<Tiling>(entity).is_none(),
        "an ordinary float must not fabricate a tabs policy record"
    );
}

#[test]
fn an_accepted_explicit_retile_clears_the_placement_bit_through_the_writer() {
    // The writer's `Retile` decision owns both removals, so an accepted retile
    // cannot leave `Floating` (or a stale record) behind.
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    let entity = assert_outside_layout(&mut harness, 1);
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(30);

    assert_tiled(&mut harness, 1);
    let world = harness.world();
    assert!(world.get::<Floating>(entity).is_none());
    assert!(world.get::<Tiling>(entity).is_none());
    assert!(world.get::<RetilePending>(entity).is_none());
}

#[test]
fn window_policy_fallback_defaults_to_float_without_geometry_writes() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    assert_outside_layout(&mut harness, 1);
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);
}

#[test]
fn window_policy_explicit_rule_overrides_fallback_float() {
    let config =
        Config::try_from(r#"{"windows":{"preview":{"subrole":"Quick Look","floating":false}}}"#)
            .unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(1, |window| {
            window.subrole = "Quick Look".into();
            window.default_floating = true;
        });
    harness.pump_frames(30);
    assert_tiled(&mut harness, 1);
}

#[test]
fn window_policy_manual_retile_overrides_fallback_float() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    let entity = assert_outside_layout(&mut harness, 1);
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(30);
    assert_tiled(&mut harness, 1);
}

#[test]
fn window_policy_fallback_identity_survives_missing_admission_candidate() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    let entity = assert_outside_layout(&mut harness, 1);
    // The mock inventory retains the raw AX identity but omits this candidate.
    harness.mock_state.update_window(1, |window| {
        window.role = "AXUnknown".into();
        window.ordered_out = true;
    });
    harness.pump_frames(80);
    assert_eq!(assert_outside_layout(&mut harness, 1), entity);
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);
}

#[test]
fn window_policy_nonstandard_subroles_float_without_geometry_writes() {
    for subrole in ["AXFloatingWindow", "AXDialog", "AXSystemDialog"] {
        let mut harness = TestHarness::new().with_window(1, |window| {
            window.title = "Settings".into();
            window.subrole = subrole.into();
        });
        harness.pump_frames(20);
        assert_outside_layout(&mut harness, 1);
        assert_eq!(
            harness.mock_state.frame_write_attempts(1),
            0,
            "automatic float for {subrole} must not write geometry"
        );
    }
}

#[test]
fn window_policy_user_rule_can_override_dialog_preference() {
    let config = Config::try_from(
        r#"{"windows": {
        "dialog_default": {"subrole": "AXDialog", "floating": true, "priority": -100},
        "my_dialog": {"title": "Settings", "floating": false}
    }}"#,
    )
    .unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(1, |window| {
            window.title = "Settings".into();
            window.subrole = "AXDialog".into();
        });
    harness.pump_frames(20);
    assert_tiled(&mut harness, 1);
}

#[test]
fn window_policy_nonmovable_and_fixed_windows_cannot_bypass_retile() {
    for resizable in [false, true] {
        let config =
            Config::try_from(r#"{"windows": {"force_tile": {"floating": false}}}"#).unwrap();
        let mut harness = TestHarness::new()
            .with_config(config)
            .with_window(1, |window| {
                window.resizable = resizable;
                window.movable = !resizable;
            });
        harness.pump_frames(20);
        let entity = assert_outside_layout(&mut harness, 1);
        harness.world().trigger(RetileWindow(entity));
        harness.pump_frames(10);
        assert_outside_layout(&mut harness, 1);
        assert_eq!(harness.mock_state.frame_write_attempts(1), 0);
    }
}

#[test]
fn window_policy_unknown_capability_retries_initial_defaults() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.capabilities_available = false;
    });
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 1);
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(entity)
            .is_some()
    );
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);
    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_tiled(&mut harness, 1);
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(entity)
            .is_none()
    );
}

#[test]
fn window_policy_deferred_startup_window_keeps_its_native_space() {
    let background = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1200, 800),
            vec![TEST_WORKSPACE_ID, background],
        )
        .with_workspace_window(1, background, |window| {
            window.capabilities_available = false;
        });
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 1);
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);

    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    harness.pump_frames(70);

    assert_tiled(&mut harness, 1);
    assert_eq!(harness.mock_state.window_workspace(1), Some(background));
    let world = harness.world();
    let owners = world
        .query::<&LayoutStrip>()
        .iter(world)
        .filter(|strip| strip.contains(entity))
        .map(LayoutStrip::id)
        .collect::<Vec<_>>();
    assert_eq!(owners, vec![background]);
    let layout = world
        .run_system_once(|state: crate::ecs::state::QueryStateParams| state.extract_window_set())
        .unwrap();
    let projected_owners = layout
        .displays()
        .iter()
        .flat_map(|display| display.workspaces.iter())
        .filter(|space| {
            space
                .columns
                .iter()
                .any(|column| column.windows().any(|window| window.id == 1))
        })
        .map(|space| space.space_id)
        .collect::<Vec<_>>();
    assert_eq!(projected_owners, vec![background]);
    assert!(world.get::<WindowDefaultsPending>(entity).is_none());
}

#[test]
fn window_policy_deferred_placement_waits_for_unique_native_membership() {
    let background = TEST_WORKSPACE_ID + 1;
    for (space, membership) in [
        (TEST_WORKSPACE_ID, Ok(vec![1])),
        (background, Ok(vec![])),
        (background, Err(())),
    ] {
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, 1200, 800),
                vec![TEST_WORKSPACE_ID, background],
            )
            .with_workspace_window(1, background, |window| {
                window.capabilities_available = false;
            });
        harness.pump_frames(20);
        let entity = assert_outside_layout(&mut harness, 1);
        harness
            .mock_state
            .update_window(1, |window| window.capabilities_available = true);
        harness
            .mock_state
            .script_workspace_membership_queries(space, std::iter::repeat_n(membership, 1000));
        harness.pump_frames(70);
        assert_outside_layout(&mut harness, 1);
        assert!(
            harness
                .world()
                .get::<WindowDefaultsPending>(entity)
                .is_some()
        );
        assert_eq!(harness.mock_state.frame_write_attempts(1), 0);

        harness
            .mock_state
            .script_workspace_membership_queries(space, []);
        harness.pump_frames(10);
        assert_tiled(&mut harness, 1);
        let world = harness.world();
        let owners = world
            .query::<&LayoutStrip>()
            .iter(world)
            .filter(|strip| strip.contains(entity))
            .map(LayoutStrip::id)
            .collect::<Vec<_>>();
        assert_eq!(owners, vec![background]);
    }
}

#[test]
fn window_policy_unknown_startup_fullscreen_recovers_after_exit() {
    let fullscreen = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1200, 800),
            vec![TEST_WORKSPACE_ID, fullscreen],
        )
        .with_workspace_window(1, fullscreen, |window| {
            window.is_full_screen = true;
            window.capabilities_available = false;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, fullscreen, true);
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 1);
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(entity)
            .is_some()
    );
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);

    harness.mock_state.update_window(1, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
        window.is_full_screen = false;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, fullscreen);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: fullscreen,
    });
    harness.pump_frames(20);
    assert_outside_layout(&mut harness, 1);
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);

    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_tiled(&mut harness, 1);
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(entity)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(entity)
            .is_none()
    );
}

#[test]
fn window_policy_deferred_fullscreen_exit_recovers_without_a_final_event() {
    let fullscreen = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1200, 800),
            vec![TEST_WORKSPACE_ID, fullscreen],
        )
        .with_workspace_window(1, fullscreen, |window| {
            window.is_full_screen = true;
            window.capabilities_available = false;
        });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, fullscreen, true);
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 1);

    harness.mock_state.update_window(1, |window| {
        window.workspace_id = TEST_WORKSPACE_ID;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .mock_state
        .destroy_workspace(TEST_DISPLAY_ID, fullscreen);
    harness.world().write_message(Event::SpaceDestroyed {
        space_id: fullscreen,
    });
    harness.pump_frames(20);
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(entity)
            .is_some()
    );
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);

    // AX settles after the only native event. The heartbeat must retry it.
    harness.mock_state.update_window(1, |window| {
        window.is_full_screen = false;
        window.capabilities_available = true;
    });
    harness.pump_frames(70);
    assert_tiled(&mut harness, 1);
    assert!(
        harness
            .world()
            .get::<crate::ecs::FullscreenDefaultsDeferred>(entity)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(entity)
            .is_none()
    );
}

#[test]
fn window_policy_manual_tile_intent_survives_a_failed_capability_read() {
    let config = Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
    let mut harness = TestHarness::new().with_config(config).with_windows(1);
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 0);
    let writes_before = harness.mock_state.frame_write_attempts(0);
    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = false);
    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::ToggleFloating),
    });
    harness.pump_frames(10);
    assert_outside_layout(&mut harness, 0);
    assert!(harness.world().get::<RetilePending>(entity).is_some());
    assert_eq!(harness.mock_state.frame_write_attempts(0), writes_before);
    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_tiled(&mut harness, 0);
    assert!(harness.world().get::<RetilePending>(entity).is_none());
}

#[test]
fn window_policy_deferred_manual_retile_keeps_its_native_space() {
    let other = TEST_WORKSPACE_ID + 1;
    let config = Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1200, 800),
            vec![TEST_WORKSPACE_ID, other],
        )
        .with_windows(1);
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 0);
    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = false);
    harness.world().trigger(RetileWindow(entity));
    harness.world().flush();
    assert!(harness.world().get::<RetilePending>(entity).is_some());

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, other, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);
    assert_outside_layout(&mut harness, 0);
    let world = harness.world();
    assert_eq!(
        world
            .query_filtered::<&LayoutStrip, With<crate::ecs::ActiveWorkspaceMarker>>()
            .single(world)
            .unwrap()
            .id(),
        other
    );

    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_tiled(&mut harness, 0);
    assert_eq!(
        harness.mock_state.window_workspace(0),
        Some(TEST_WORKSPACE_ID)
    );
    let world = harness.world();
    let owners = world
        .query::<&LayoutStrip>()
        .iter(world)
        .filter(|strip| strip.contains(entity))
        .map(LayoutStrip::id)
        .collect::<Vec<_>>();
    assert_eq!(owners, vec![TEST_WORKSPACE_ID]);
    assert!(world.get::<RetilePending>(entity).is_none());
}

#[test]
fn window_policy_retile_uses_native_owner_display_dimensions() {
    let mut harness = native_owner_retile_harness();
    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_tiled(&mut harness, 1);
    assert_eq!(
        harness.mock_state.window_workspace(1),
        Some(TEST_WORKSPACE_ID + 1)
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(1).unwrap().width(),
        1000,
        "half of the native owner's 2000px display, not the active 1200px display"
    );
}

#[test]
fn window_policy_retile_uses_native_owner_without_an_active_display() {
    let mut harness = native_owner_retile_harness();
    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    let world = harness.world();
    let active_displays = world
        .query_filtered::<Entity, With<crate::ecs::ActiveDisplayMarker>>()
        .iter(world)
        .collect::<Vec<_>>();
    for entity in active_displays {
        world
            .entity_mut(entity)
            .remove::<crate::ecs::ActiveDisplayMarker>();
    }
    let entity = find_window_entity(1, world);
    world.trigger(RetileWindow(entity));
    world.flush();
    assert_tiled(&mut harness, 1);
    harness.pump_frames(10);
    assert_eq!(
        harness.mock_state.actual_window_frame(1).unwrap().width(),
        1000
    );
}

fn native_owner_retile_harness() -> TestHarness {
    let config =
        Config::try_from(r#"{"windows": {"float": {"floating": true, "width": 0.5}}}"#).unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1200, 800),
            vec![TEST_WORKSPACE_ID],
        )
        .with_display(
            TEST_DISPLAY_ID + 1,
            IRect::new(1200, 0, 3200, 1000),
            vec![TEST_WORKSPACE_ID + 1],
        )
        .with_workspace_window(1, TEST_WORKSPACE_ID + 1, |_| {});
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 1);
    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = false);
    harness.world().trigger(RetileWindow(entity));
    harness.world().flush();
    assert!(harness.world().get::<RetilePending>(entity).is_some());
    harness
}

#[test]
fn window_policy_manual_retile_waits_for_unique_native_membership() {
    let other = TEST_WORKSPACE_ID + 1;
    for (space, membership) in [
        (other, Ok(vec![0])),
        (TEST_WORKSPACE_ID, Ok(vec![])),
        (other, Err(())),
    ] {
        let config = Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
        let mut harness = TestHarness::new()
            .with_config(config)
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, 1200, 800),
                vec![TEST_WORKSPACE_ID, other],
            )
            .with_windows(1);
        harness.pump_frames(20);
        let entity = assert_outside_layout(&mut harness, 0);
        let writes_before = harness.mock_state.frame_write_attempts(0);
        harness
            .mock_state
            .script_workspace_membership_queries(space, std::iter::repeat_n(membership, 1000));
        harness.world().trigger(RetileWindow(entity));
        harness.pump_frames(70);
        assert_outside_layout(&mut harness, 0);
        assert!(harness.world().get::<RetilePending>(entity).is_some());
        assert_eq!(harness.mock_state.frame_write_attempts(0), writes_before);

        harness
            .mock_state
            .script_workspace_membership_queries(space, []);
        harness.pump_frames(70);
        assert_tiled(&mut harness, 0);
        let world = harness.world();
        let owners = world
            .query::<&LayoutStrip>()
            .iter(world)
            .filter(|strip| strip.contains(entity))
            .map(LayoutStrip::id)
            .collect::<Vec<_>>();
        assert_eq!(owners, vec![TEST_WORKSPACE_ID]);
        assert!(world.get::<RetilePending>(entity).is_none());
    }
}

#[test]
fn window_policy_second_toggle_cancels_a_pending_tile_request() {
    let config = Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
    let mut harness = TestHarness::new().with_config(config).with_windows(1);
    harness.pump_frames(20);
    let entity = assert_outside_layout(&mut harness, 0);
    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = false);
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(5);
    assert!(harness.world().get::<RetilePending>(entity).is_some());
    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::ToggleFloating),
    });
    harness.pump_frames(5);
    assert!(harness.world().get::<RetilePending>(entity).is_none());
    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = true);
    harness.pump_frames(70);
    assert_outside_layout(&mut harness, 0);
}

#[test]
fn window_policy_fixed_window_grid_does_not_issue_impossible_writes() {
    let config = Config::try_from(
        r#"{"windows": {"float": {
        "floating": true, "grid": "2:2:1:1:1:1"
    }}}"#,
    )
    .unwrap();
    let mut harness = TestHarness::new().with_config(config);
    harness.pump_frames(10);
    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        1,
        IRect::new(40, 50, 440, 350),
    );
    harness
        .mock_state
        .update_window(1, |window| window.resizable = false);
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(30);
    assert_outside_layout(&mut harness, 1);
    assert_eq!(harness.mock_state.frame_write_attempts(1), 0);
}

#[test]
fn window_policy_empty_application_survives_and_discovers_a_later_window() {
    let mut harness = TestHarness::new();
    harness.pump_frames(10);
    let pid = TEST_PROCESS_ID + 1;
    harness
        .mock_state
        .spawn_app(pid, "accessory.test", "Accessory");
    let process = harness.mock_state.create_process(pid);
    harness
        .world()
        .spawn((BProcess(Box::new(process)), FreshMarker));
    harness.pump_frames(80);
    let world = harness.world();
    let mut apps = world.query::<&Application>();
    assert!(apps.iter(world).any(|app| app.pid() == pid));
    let _window =
        harness
            .mock_state
            .spawn_window(pid, TEST_WORKSPACE_ID, 2, IRect::new(0, 0, 400, 400));
    harness.pump_frames(30);
    assert_tiled(&mut harness, 2);
}

#[test]
fn window_policy_existing_process_waits_for_readiness_before_observing_ax() {
    let mut harness = TestHarness::new();
    harness.pump_frames(10);
    let pid = TEST_PROCESS_ID + 1;
    harness
        .mock_state
        .spawn_app(pid, "accessory.test", "Accessory Helper");
    harness.mock_state.update_app(pid, |app| app.ready = false);
    let process = harness.mock_state.create_process(pid);
    let entity = harness
        .world()
        .spawn((BProcess(Box::new(process)), crate::ecs::ExistingMarker))
        .id();
    harness
        .world()
        .run_system_once(crate::ecs::systems::add_existing_process)
        .unwrap();
    harness.pump_frames(20);
    let world = harness.world();
    assert!(
        world.get::<FreshMarker>(entity).is_some(),
        "unready processes must stay pending"
    );
    let mut apps = world.query::<&Application>();
    assert!(!apps.iter(world).any(|app| app.pid() == pid));
    assert_eq!(harness.mock_state.application_ax_attempts(pid), (0, 0));

    harness.mock_state.update_app(pid, |app| app.ready = true);
    harness.pump_frames(20);
    let world = harness.world();
    assert!(world.get::<FreshMarker>(entity).is_none());
    let mut apps = world.query::<&Application>();
    assert!(apps.iter(world).any(|app| app.pid() == pid));
    assert!(harness.mock_state.application_ax_attempts(pid).0 > 0);
}

/// Whether the ECS tracks this window id at all, without panicking.
fn tracked(harness: &mut TestHarness, id: WinID) -> bool {
    let world = harness.world();
    let mut query = world.query::<&crate::manager::Window>();
    query.iter(world).any(|window| window.id() == id)
}

/// A surface no Space presents and no Space lists is not a window: this is the
/// Spotlight and Control Center case, where the panel answers the same AX facts
/// as a borderless application window (see
/// `docs/research/window-admission-rule-set-2026-09-18.md` §2.5).
#[test]
fn a_surface_the_window_server_does_not_count_is_not_tracked() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);

    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        9,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness.mock_state.set_window_server_window(9, false);
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(30);
    assert!(
        !tracked(&mut harness, 9),
        "a surface in no Space's window lists must not be tracked"
    );

    // The same surface counted as a window is tracked: the refusal is about the
    // window server's answer, not about the window itself.
    harness.mock_state.set_window_server_window(9, true);
    harness.pump_frames(60);
    assert!(tracked(&mut harness, 9));
}

/// A minimized window leaves the presentation list but stays in its Space's
/// window list, so it must remain a window: losing track of a minimized window
/// would drop its layout membership.
#[test]
fn a_minimized_window_is_still_a_window() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);

    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        9,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness.mock_state.update_window(9, |window| {
        window.minimized = true;
    });
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(30);
    assert!(
        tracked(&mut harness, 9),
        "a minimized window is still listed by its Space"
    );
}

/// The desktop-lyrics case: a borderless window answers `AXPosition` and
/// `AXSize` as writable but carries no system chrome, and tiling it produced a
/// 63-pixel column. It starts outside the strip unless a rule asks for tiling.
#[test]
fn a_chromeless_window_starts_outside_the_strip() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);

    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        9,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness.mock_state.set_window_system_chrome(9, Some(false));
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(30);
    assert_outside_layout(&mut harness, 9);

    // An explicit `floating = false` is a statement: capability allows tiling,
    // so the window tiles.
    let mut params = crate::config::WindowParams::new(".*", None);
    params.floating = Some(false);
    let config: Config = (crate::config::MainOptions::default(), vec![params]).into();
    harness.world().insert_resource(config);
    let entity = find_window_entity(9, harness.world());
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(30);
    assert_tiled(&mut harness, 9);
}

/// A surface that declares itself a system dialog and carries no system chrome
/// is a panel even when the window server currently lists it: the daemon's own
/// geometry writes moved the window server's answer for the Spotlight panel
/// (`attributes` 0x0 → 0x2, `tags` 0x2003000d0002 → 0x2003000d2022 while it was
/// being tiled), but the application's own declaration did not move.
#[test]
fn a_system_dialog_without_chrome_is_not_tracked() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);

    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        9,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness.mock_state.update_window(9, |window| {
        window.subrole = "AXSystemDialog".to_string();
    });
    harness.mock_state.set_window_system_chrome(9, Some(false));
    // It is presented and listed: only the declaration marks it, which is the
    // state the Spotlight panel reached once the old build had resized it.
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(30);
    assert!(!tracked(&mut harness, 9));
}
