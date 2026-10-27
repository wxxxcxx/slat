use bevy::ecs::entity::EntityHashSet;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use crate::config::Config;
use crate::ecs::layout::*;
use crate::ecs::window_frame::checked_frame_size;
use crate::ecs::{
    EnsureVisibleMarker, LayoutPosition, Position, RepositionMarker, ReshuffleAroundMarker,
    StripOffset,
};
use crate::manager::{Origin, Size};
use spool_shared_types::commands::Placement;

#[test]
fn no_op_layout_edits_do_not_invalidate_structural_revision() {
    let (_, mut strip, entities) = setup_world_and_strip();
    let revision = strip.structure_revision();
    strip.swap(0, 0);
    strip.remove(Entity::PLACEHOLDER);
    strip.move_column_relative(entities[0], entities[1], Placement::Before);
    strip.append_tab_group(&[entities[0]]);
    strip.edit_column(0, |column| column.move_to_front(entities[0]));
    strip.append_strip(&mut LayoutStrip::default());
    assert_eq!(strip.structure_revision(), revision);
}

#[test]
fn regrouping_part_of_a_column_creates_an_independent_identity() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    let original = strip.column_id(entities[0]).unwrap();
    strip
        .set_width_intent(original, WidthIntent::Absolute(800.0))
        .unwrap();
    strip.insert_tab_group_at(1, &[entities[1]]);
    assert_eq!(strip.column_id(entities[0]), Some(original));
    assert_ne!(strip.column_id(entities[1]), Some(original));
    assert_eq!(strip.column_states().count(), strip.len());
    assert_eq!(
        strip.column_state(1).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
}

#[test]
fn column_identity_and_intent_survive_reordering_and_membership_changes() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(b);
    strip.append(c);
    let id = strip.column_id(a).unwrap();
    strip
        .set_width_intent(id, WidthIntent::Absolute(800.0))
        .unwrap();
    strip.swap(0, 2);
    assert_eq!(strip.column_id(a), Some(id));
    let revision = strip.column_state(2).unwrap().intent_revision;
    assert!(
        !strip
            .set_width_intent(id, WidthIntent::Absolute(800.0))
            .unwrap()
    );
    assert_eq!(strip.column_state(2).unwrap().intent_revision, revision);
    strip.convert_to_tab_group(a, b).unwrap();
    assert_eq!(strip.column_id(b), Some(id));
    strip.remove(a);
    assert_eq!(strip.column_id(b), Some(id));
    assert_eq!(
        strip
            .column_state(strip.index_of(b).unwrap())
            .unwrap()
            .width,
        WidthIntent::Absolute(800.0)
    );
}

#[test]
fn split_columns_copy_raw_width_without_sharing_identity_or_constraints() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(b);
    strip.stack(b).unwrap();
    let id = strip.column_id(a).unwrap();
    strip
        .set_width_intent(id, WidthIntent::Absolute(800.0))
        .unwrap();
    strip
        .set_column_constraints(
            id,
            vec![WidthConstraint::Interval {
                min: 1000.0,
                max: 1200.0,
            }],
        )
        .unwrap();
    let extracted = strip.take_windows_preserving_layout(&std::collections::HashSet::from([b]));
    assert_ne!(strip.column_id(a), Some(id));
    assert_ne!(extracted.column_id(b), Some(id));
    assert_ne!(strip.column_id(a), extracted.column_id(b));
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
    assert_eq!(
        extracted.column_state(0).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
    assert_eq!(extracted.effective_column_width(0).unwrap().slot, 800);
    assert!(
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .is_err()
    );
}

#[test]
fn layout_uses_one_effective_width_and_never_derives_intent_from_frames() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(b);
    strip.set_width_context(Some(1600), WidthIntent::Absolute(800.0));
    let id = strip.column_id(a).unwrap();
    strip
        .set_column_constraints(
            id,
            vec![WidthConstraint::Interval {
                min: 1000.0,
                max: 1200.0,
            }],
        )
        .unwrap();
    let output = strip
        .relative_positions(600, &|_| Some(IRect::new(0, 0, 350, 400)))
        .collect::<Vec<_>>();
    assert_eq!(output[0].1.width(), 1000);
    assert_eq!(output[1].1.min.x, 1000);
    assert_eq!(output[1].1.width(), 800);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::InheritConfig
    );
    assert_eq!(strip.column_state(0).unwrap().intent_revision, 0);
    strip
        .set_column_constraints(id, vec![WidthConstraint::Unsupported])
        .unwrap();
    let projected = strip
        .relative_positions(600, &|_| Some(IRect::new(0, 0, 350, 400)))
        .collect::<Vec<_>>();
    assert_eq!(projected, vec![(b, IRect::new(350, 0, 1150, 600))]);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::InheritConfig
    );
    assert_eq!(strip.column_state(0).unwrap().intent_revision, 0);
}

#[test]
fn height_failure_in_one_stack_does_not_block_another_column() {
    use crate::ecs::layout::HeightConstraint;

    let (_, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    for entity in &entities {
        let id = strip.column_id(*entity).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(300.0))
            .unwrap();
    }
    strip.initialize_height_policy(0, true).unwrap();
    let blocked_item = strip.column_height_items(0).unwrap()[0].id();
    strip
        .set_native_height_constraint(blocked_item, Some(HeightConstraint { min: 600, max: 300 }))
        .unwrap();

    let projected = strip
        .relative_positions(500, &|_| Some(IRect::new(0, 0, 300, 250)))
        .collect::<Vec<_>>();
    assert_eq!(projected, vec![(entities[2], IRect::new(300, 0, 600, 500))]);
}

#[test]
fn width_edit_without_viewport_is_accepted_and_full_width_restores_original_mode() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(a);
    let id = strip.column_id(a).unwrap();
    strip
        .set_width_intent(id, WidthIntent::ViewportRatio(0.4))
        .unwrap();
    assert_eq!(
        strip.effective_column_width(0),
        Err(WidthProjectionBlocked::UnknownViewport)
    );
    strip.toggle_full_width(id).unwrap();
    strip.toggle_full_width(id).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::ViewportRatio(0.4)
    );
    strip.set_width_context(Some(2000), WidthIntent::Absolute(900.0));
    assert_eq!(strip.effective_column_width(0).unwrap().slot, 800);
}

#[test]
fn projection_filters_invalid_frames_without_changing_membership() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    for invalid in [
        IRect::new(0, 0, 0, 400),
        IRect {
            min: Origin::new(100, 0),
            max: Origin::new(0, 400),
        },
        IRect::new(i32::MIN, 0, i32::MAX, 400),
    ] {
        let frame = |entity| {
            Some(if entity == entities[0] {
                invalid
            } else {
                IRect::new(0, 0, 400, 300)
            })
        };
        let projected = strip
            .fixture_relative_positions(600, &frame)
            .collect::<Vec<_>>();
        assert_eq!(
            projected,
            vec![
                (entities[1], IRect::new(0, 0, 400, 600)),
                (entities[2], IRect::new(400, 0, 800, 600)),
            ]
        );
        assert_eq!(strip.all_windows(), entities);
        for height in [0, -1, i32::MIN] {
            assert_eq!(strip.fixture_relative_positions(height, &frame).count(), 0);
        }
    }
}

#[test]
fn projected_frames_preserve_padding_swipe_and_stacked_height_rules() {
    let config: Config = (
        crate::config::MainOptions {
            padding_left: Some(3),
            padding_right: Some(7),
            sliver_width: Some(16),
            sliver_height: Some(0.5),
            ..Default::default()
        },
        vec![],
    )
        .into();
    for swiping in [false, true] {
        for stacked in [false, true] {
            let context = StripWindowContext {
                strip_position: Origin::new(-1024, 20),
                swiping,
                stacked,
            };
            for (x, expected_x) in [
                (-1000, -1403),
                (i32::MIN, -1403),
                (2000, -17),
                (i32::MAX, -17),
            ] {
                let frame = projected_window_frame(
                    Origin::new(x, 0),
                    Size::new(400, 748),
                    context,
                    IRect::new(-1024, 20, 0, 768),
                    8,
                    &config,
                )
                .unwrap();
                assert_eq!(
                    frame.min,
                    Origin::new(expected_x, if swiping || stacked { 20 } else { 207 })
                );
                assert_eq!(frame.size(), Size::new(400, 748));
            }
        }
    }
}

#[test]
fn projected_frames_reject_unrepresentable_final_endpoints() {
    let context = StripWindowContext {
        strip_position: Origin::ZERO,
        swiping: true,
        stacked: false,
    };
    let config = Config::default();
    for (origin, size, viewport) in [
        (
            Origin::new(0, i32::MAX - 100),
            Size::new(400, 200),
            IRect::new(0, 20, 1024, 768),
        ),
        (
            Origin::new(i32::MAX, 20),
            Size::new(400, 200),
            IRect::new(i32::MAX - 1024, 20, i32::MAX, 768),
        ),
        (
            Origin::ZERO,
            Size::new(0, 200),
            IRect::new(0, 20, 1024, 768),
        ),
    ] {
        assert!(projected_window_frame(origin, size, context, viewport, 0, &config).is_none());
    }
    assert_eq!(
        projected_window_frame(
            Origin::ZERO,
            Size::new(i32::MAX, 200),
            context,
            IRect::new(0, 20, 1024, 768),
            0,
            &config
        ),
        Some(IRect::new(0, 0, i32::MAX, 200))
    );
}

/// The marker is consumed whether or not it moves anything, and only the
/// shortfall is closed: the first window is already fully visible at the offset
/// the strip rests at, the second one overflows by 176 points.
#[test]
fn ensure_visible_consumes_every_marker_and_moves_only_the_shortfall() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let world = harness.world();
    let system = world.register_system(ensure_visible_in_strip);
    world.run_system(system).unwrap();
    let strip_entity = world
        .query_filtered::<Entity, With<LayoutStrip>>()
        .single(world)
        .unwrap();
    // Two 400-point columns on a 1024-point display. At 400 the first column is
    // still fully visible (400..800) and the second overflows (800..1200).
    world
        .entity_mut(strip_entity)
        .insert(StripOffset(Origin::new(400, 20)));
    world.entity_mut(strip_entity).remove::<RepositionMarker>();
    world.entity_mut(first).insert(EnsureVisibleMarker);
    world.entity_mut(second).insert(EnsureVisibleMarker);
    world.run_system(system).unwrap();
    assert_eq!(
        world.get::<RepositionMarker>(strip_entity).unwrap().0,
        Origin::new(224, 20),
        "the overflow is closed by the shortfall and the visible column adds no move"
    );
    assert!(world.get::<EnsureVisibleMarker>(first).is_none());
    assert!(world.get::<EnsureVisibleMarker>(second).is_none());
}

/// A column whose width intent has not resolved has no published slot, so the
/// reveal abstains — it does not fall back to the window's transient
/// `LayoutPosition`, which is what used to aim the strip at a provisional place.
/// The marker is still consumed: the intent was answered, by waiting.
#[test]
fn ensure_visible_abstains_while_the_column_has_no_published_slot() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let second = find_window_entity(1, harness.world());
    let strip_entity = harness
        .world()
        .query_filtered::<Entity, With<LayoutStrip>>()
        .single(harness.world())
        .unwrap();
    let world = harness.world();
    let system = world.register_system(ensure_visible_in_strip);
    // Prime the system so an activation marker that predates it is not read as
    // "added this tick"; the arrival frame is a different rule and would skip
    // before consuming the marker.
    world.run_system(system).unwrap();
    {
        let mut layout = world.get_mut::<LayoutStrip>(strip_entity).unwrap();
        let first_id = layout.column_state(0).unwrap().id;
        let second_id = layout.column_state(1).unwrap().id;
        layout
            .set_width_intent(first_id, WidthIntent::Absolute(400.0))
            .unwrap();
        layout
            .set_width_intent(second_id, WidthIntent::ViewportRatio(1.5))
            .unwrap();
        // No viewport context: the second column's ratio cannot resolve, which is
        // exactly the state in which the render publishes no place for it.
        layout.set_width_context(None, WidthIntent::Absolute(400.0));
    }
    world
        .entity_mut(strip_entity)
        .insert(StripOffset(Origin::new(200, 20)));
    world.entity_mut(strip_entity).remove::<RepositionMarker>();
    world.entity_mut(second).insert(EnsureVisibleMarker);
    world.run_system(system).unwrap();
    assert!(
        world.get::<RepositionMarker>(strip_entity).is_none(),
        "an unpublished column may not become a reveal target"
    );
    assert!(world.get::<EnsureVisibleMarker>(second).is_none());
}

#[test]
fn reshuffle_handles_discarded_y_translation_and_full_range_movement() {
    use crate::tests::{TestHarness, find_window_entity};
    for (logical_y, strip_x) in [(i32::MIN, 0), (0, i32::MIN)] {
        let mut harness = TestHarness::new().with_windows(1);
        harness.pump_frames(5);
        let entity = find_window_entity(0, harness.world());
        let world = harness.world();
        let system = world.register_system(reshuffle_layout_strip);
        world.run_system(system).unwrap();
        let strip_entity = world
            .query_filtered::<Entity, With<LayoutStrip>>()
            .single(world)
            .unwrap();
        // The reshuffle reads where the strip rests, so the extreme value
        // under test belongs on the retained offset.
        world
            .entity_mut(strip_entity)
            .insert(StripOffset(Origin::new(strip_x, 20)));
        world.entity_mut(entity).insert((
            ReshuffleAroundMarker,
            LayoutPosition(Origin::new(0, logical_y)),
        ));
        world.run_system(system).unwrap();
        assert!(world.get::<ReshuffleAroundMarker>(entity).is_none());
        if strip_x == i32::MIN {
            assert_eq!(
                world.get::<RepositionMarker>(strip_entity).unwrap().0,
                Origin::new(0, 20)
            );
        }
    }
}

#[test]
fn window_projection_clips_before_narrowing_global_coordinates() {
    let config: Config = (
        crate::config::MainOptions {
            padding_left: Some(0),
            padding_right: Some(3),
            sliver_width: Some(16),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let viewport = IRect::new(0, 20, 1024, 768);
    // Swiping and stacked keep the vertical inset out of this assertion;
    // only the horizontal clip is under test.
    let context = StripWindowContext {
        strip_position: Origin::new(1000, 20),
        swiping: true,
        stacked: true,
    };
    let size = Size::new(crate::tests::TEST_WINDOW_WIDTH, 748);
    let frame = projected_window_frame(
        Origin::new(i32::MAX - 400, 0),
        size,
        context,
        viewport,
        0,
        &config,
    )
    .expect("a global origin past the right edge still projects a representable sliver");
    assert_eq!(frame.min.x, 1024 - 16 + 3);
    assert_eq!(frame.width(), size.x);
    assert!(checked_frame_size(frame).is_some());
}

#[test]
fn a_viewport_change_translates_the_retained_offset_into_the_new_space() {
    use crate::tests::TestHarness;
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(5);
    let world = harness.world();
    let strip_entity = world
        .query_filtered::<Entity, With<LayoutStrip>>()
        .single(world)
        .unwrap();
    world.entity_mut(strip_entity).insert((
        LayoutViewport::new(IRect::new(i32::MIN, 20, i32::MIN + 1024, 768)),
        Position(Origin::new(i32::MIN + 100, 20)),
        StripOffset(Origin::new(i32::MIN + 100, 20)),
    ));
    world.run_system_once(display_viewport_changed).unwrap();
    // An origin move is the same decision in new coordinates: the offset and
    // its presentation follow the viewport, and the strip is then left
    // changed for the structural path to re-derive against the new size.
    assert_eq!(
        world.get::<StripOffset>(strip_entity).unwrap().0,
        Origin::new(100, 20)
    );
    assert_eq!(
        world.get::<Position>(strip_entity).unwrap().0,
        Origin::new(100, 20)
    );
    assert_eq!(
        world.get::<LayoutViewport>(strip_entity).unwrap().rect(),
        IRect::new(0, 20, 1024, 768)
    );
}

#[test]
fn projection_preserves_available_stack_items_when_any_sibling_is_missing() {
    for missing in 0..3 {
        let (mut world, mut strip, entities) = setup_world_and_strip();
        strip.stack(entities[1]).unwrap();
        strip.stack(entities[2]).unwrap();
        let last = world.spawn_empty().id();
        strip.append(last);
        let before = strip.all_windows();
        let frame = |entity| (entity != entities[missing]).then(|| IRect::new(0, 0, 400, 300));
        let projected = strip
            .fixture_relative_positions(600, &frame)
            .collect::<Vec<_>>();
        let expected = before
            .iter()
            .copied()
            .filter(|entity| *entity != entities[missing])
            .collect::<Vec<_>>();
        assert_eq!(
            projected
                .iter()
                .map(|(entity, _)| *entity)
                .collect::<Vec<_>>(),
            expected,
            "missing={missing}"
        );
        assert_eq!(projected[0].1, IRect::new(0, 0, 400, 300));
        assert_eq!(projected[1].1, IRect::new(0, 300, 400, 600));
        assert_eq!(projected[2].1, IRect::new(400, 0, 800, 600));
        assert_eq!(strip.all_windows(), before);
        let restored = strip
            .fixture_relative_positions(600, &|_| Some(IRect::new(0, 0, 400, 200)))
            .collect::<Vec<_>>();
        assert_eq!(
            restored
                .iter()
                .map(|(entity, _)| *entity)
                .collect::<Vec<_>>(),
            before
        );
    }
}

#[test]
fn projection_keeps_available_native_tabs_without_publishing_missing_members() {
    for missing in 0..2 {
        let (_, mut strip, entities) = setup_world_and_strip();
        // The shape this test needs is a stack whose first item is a native
        // tab pair. Build it through the public API rather than writing the
        // columns, and pin it so a change in that API shows up here instead of
        // silently testing a different strip.
        strip.insert_tab_group_at(0, &[entities[0], entities[1]]);
        strip.stack(entities[2]).unwrap();
        assert_eq!(
            strip.columns().next().unwrap().member_groups(),
            vec![vec![entities[0], entities[1]], vec![entities[2]]]
        );
        let frame = |entity| (entity != entities[missing]).then(|| IRect::new(0, 0, 400, 300));
        let projected = strip
            .fixture_relative_positions(600, &frame)
            .collect::<Vec<_>>();
        assert_eq!(
            projected,
            vec![
                (entities[1 - missing], IRect::new(0, 0, 400, 300)),
                (entities[2], IRect::new(0, 300, 400, 600)),
            ]
        );
        assert_eq!(strip.all_windows(), entities);
    }
}

#[test]
fn projection_uses_the_same_master_width_for_frames_and_column_offsets() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    let frame = |entity| {
        Some(IRect::new(
            0,
            0,
            if entity == entities[1] { 700 } else { 300 },
            300,
        ))
    };
    let projected = strip
        .fixture_relative_positions(600, &frame)
        .collect::<Vec<_>>();
    assert_eq!(
        projected,
        vec![
            (entities[0], IRect::new(0, 0, 300, 300)),
            (entities[1], IRect::new(0, 300, 300, 600)),
            (entities[2], IRect::new(300, 0, 600, 600)),
        ]
    );
}

#[test]
fn clamped_origins_and_endpoints_remain_representable_at_coordinate_limits() {
    for base in [i32::MIN, -2048, 0, i32::MAX - 1024] {
        let viewport = IRect::new(base, base, base + 1024, base + 768);
        for size in [1, 300, 2048, i32::MAX].map(Size::splat) {
            for origin in [i32::MIN, -999_999, -2048, 0, i32::MAX].map(Origin::splat) {
                let actual = clamp_origin_to_viewport(origin, size, viewport);
                assert!(crate::ecs::window_frame::checked_window_frame(actual, size).is_some());
                assert_eq!(clamp_origin_to_viewport(actual, size, viewport), actual);
                for (value, near, far, size) in [
                    (actual.x, viewport.min.x, viewport.max.x, size.x),
                    (actual.y, viewport.min.y, viewport.max.y, size.y),
                ] {
                    let near = i64::from(near);
                    let far = i64::from(far) - i64::from(size);
                    assert!((near.min(far)..=near.max(far)).contains(&i64::from(value)));
                }
            }
        }
    }
}

#[test]
fn centered_origin_preserves_existing_rounding_for_odd_sizes_and_negative_positions() {
    let viewport = IRect::new(-1024, -1024, 1024, 1024);
    for origin in [-101, -100, 0, 99, 100].map(Origin::splat) {
        for width in [99, 100, 101] {
            let frame = IRect::from_corners(origin, origin + Size::splat(width));
            for size in [200, 201].map(Size::splat) {
                assert_eq!(
                    centered_origin_in_viewport(frame, size, viewport),
                    clamp_origin_to_viewport(
                        IRect::from_center_size(frame.center(), size).min,
                        size,
                        viewport
                    )
                );
            }
        }
    }
}

#[test]
fn clamp_origin_supports_oversized_windows() {
    let viewport = IRect::new(0, 20, 1024, 768);
    let size = Size::new(2048, 748);

    assert_eq!(
        clamp_origin_to_viewport(Origin::new(300, 20), size, viewport),
        Origin::new(0, 20)
    );
    assert_eq!(
        clamp_origin_to_viewport(Origin::new(-1600, 20), size, viewport),
        Origin::new(-1024, 20)
    );
    assert_eq!(
        clamp_origin_to_viewport(Origin::new(-600, 20), size, viewport),
        Origin::new(-600, 20)
    );
}

#[test]
fn clamp_origin_keeps_regular_windows_inside_viewport() {
    let viewport = IRect::new(0, 20, 1024, 768);
    let size = Size::new(400, 300);

    assert_eq!(
        clamp_origin_to_viewport(Origin::new(-100, 900), size, viewport),
        Origin::new(0, 468)
    );
}

fn setup_world_and_strip() -> (World, LayoutStrip, Vec<Entity>) {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    strip.append(entities[0]);
    strip.append(entities[1]);
    strip.append(entities[2]);

    (world, strip, entities)
}

#[test]
fn column_placement_is_the_content_itself_on_every_column() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.set_width_context(Some(1200), WidthIntent::Absolute(400.0));
    // A Tabs default with a left-side floating bar: the mode changes what the
    // column's items do, never where the column is or how wide it is, because the
    // bar floats outside the layout.
    strip.set_column_mode_config(ColumnModeConfig::new(
        crate::column_tabs::ColumnDefaultMode::Tabs,
    ));
    let frame = |_| Some(IRect::new(0, 0, 400, 600));
    let placements = strip
        .column_positions(&frame, Some(600))
        .collect::<Vec<_>>();
    assert_eq!(placements.len(), 3);
    for (index, placement) in placements.iter().enumerate() {
        assert_eq!(placement.content_width, 400);
        assert_eq!(
            placement.extent, 400,
            "a column occupies its content width alone"
        );
        assert_eq!(
            placement.content_left,
            400 * i32::try_from(index).expect("three columns"),
            "columns are adjacent with no gap reserved for a bar"
        );
    }
    assert_eq!(entities.len(), placements.len());
}

#[test]
fn column_width_budget_checks_explicit_intents_without_observed_frames() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.set_width_context(None, WidthIntent::Absolute(400.0));
    let id = strip.column_id(entities[0]).unwrap();
    strip
        .set_width_intent(id, WidthIntent::Absolute(f64::from(i32::MAX - 800)))
        .unwrap();
    assert!(strip.width_budget_is_valid());
    strip
        .set_width_intent(id, WidthIntent::Absolute(f64::from(i32::MAX - 799)))
        .unwrap();
    assert!(!strip.width_budget_is_valid());
    strip
        .set_width_intent(id, WidthIntent::ViewportRatio(0.5))
        .unwrap();
    assert!(
        strip.width_budget_is_valid(),
        "unknown viewport blocks projection, not valid intent admission"
    );
}

#[test]
fn overflowing_column_offsets_publish_no_partial_layout_projection() {
    let (_, strip, entities) = setup_world_and_strip();
    let frame = |entity| {
        Some(IRect::new(
            0,
            0,
            if entity == entities[0] {
                i32::MAX - 1
            } else {
                1
            },
            500,
        ))
    };
    assert!(
        strip
            .column_positions(&frame, None)
            .collect::<Vec<_>>()
            .is_empty()
    );
    assert!(
        strip
            .fixture_relative_positions(500, &frame)
            .collect::<Vec<_>>()
            .is_empty()
    );
}

#[test]
fn maximum_representable_column_offsets_preserve_every_window() {
    let (_, strip, entities) = setup_world_and_strip();
    let frame = |entity| {
        Some(IRect::new(
            0,
            0,
            if entity == entities[0] {
                i32::MAX - 800
            } else {
                400
            },
            500,
        ))
    };
    let projected = strip
        .fixture_relative_positions(500, &frame)
        .collect::<Vec<_>>();
    assert_eq!(projected.len(), 3);
    assert_eq!(projected[0].1.min.x, 0);
    assert_eq!(projected[1].1.min.x, i32::MAX - 800);
    assert_eq!(projected[2].1.max.x, i32::MAX);
    assert!(
        projected
            .iter()
            .all(|(_, frame)| frame.width() > 0 && frame.height() == 500)
    );
}

#[test]
fn strip_has_changed_window_matches_nested_entities() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    strip
        .convert_to_tab_group(entities[0], entities[1])
        .unwrap();

    let mut changed = EntityHashSet::default();
    changed.insert(entities[1]);

    assert!(strip_has_changed_window(&strip, &changed));

    changed.clear();
    changed.insert(world.spawn_empty().id());

    assert!(!strip_has_changed_window(&strip, &changed));
}

#[test]
fn test_window_pane_index_of() {
    let (_world, strip, entities) = setup_world_and_strip();
    assert_eq!(strip.index_of(entities[0]).unwrap(), 0);
    assert_eq!(strip.index_of(entities[1]).unwrap(), 1);
    assert_eq!(strip.index_of(entities[2]).unwrap(), 2);
}

#[test]
fn test_window_pane_swap() {
    let (_world, mut strip, entities) = setup_world_and_strip();
    strip.swap(0, 2);
    assert_eq!(strip.index_of(entities[2]).unwrap(), 0);
    assert_eq!(strip.index_of(entities[0]).unwrap(), 2);
}

#[test]
fn test_window_pane_stack_and_unstack() {
    let (_world, mut strip, entities) = setup_world_and_strip();

    // Stack [1] onto [0]
    strip.stack(entities[1]).unwrap();
    assert_eq!(strip.len(), 2);
    assert_eq!(strip.index_of(entities[0]).unwrap(), 0);
    assert_eq!(strip.index_of(entities[1]).unwrap(), 0); // Both in the same panel

    // Check internal structure
    assert_eq!(
        strip.get(0).unwrap().member_groups(),
        vec![vec![entities[0]], vec![entities[1]]]
    );

    // Unstack [0]
    strip.unstack(entities[0]).unwrap();
    assert_eq!(strip.len(), 3);
    assert_eq!(strip.index_of(entities[1]).unwrap(), 0);
    assert_eq!(strip.index_of(entities[0]).unwrap(), 1);
    assert_eq!(strip.index_of(entities[2]).unwrap(), 2);
}

#[test]
fn test_layout_positioning() {
    let mut world = World::new();
    let entities = world
        .spawn_batch(vec![(), (), (), ()])
        .collect::<Vec<Entity>>();
    let sizes = [
        IRect::new(0, 0, 300, 300),
        IRect::new(0, 0, 300, 300),
        IRect::new(0, 0, 300, 300),
        IRect::new(0, 0, 300, 300),
    ];

    let mut strip = LayoutStrip::default();
    strip.append(entities[0]);
    strip.append(entities[1]);
    strip.append(entities[2]);
    strip.append(entities[3]);

    _ = strip.stack(entities[2]);
    let get_window_frame = |_| Some(sizes[0]);
    let out = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect::<Vec<_>>();

    let xpos = out.iter().map(|(_, frame)| frame.min.x).collect::<Vec<_>>();
    assert_eq!(xpos, vec![0, 300, 300, 600]);

    let height = out
        .iter()
        .map(|(_, frame)| frame.height())
        .collect::<Vec<_>>();
    assert_eq!(height, vec![500, 250, 250, 500]);
}

/// Every single-column window must fill the full viewport height.
#[test]
fn test_layout_singles_get_full_viewport_height() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    for &e in &entities {
        strip.append(e);
    }

    let get_window_frame = |_| Some(IRect::new(0, 0, 300, 400));
    let out: Vec<_> = strip
        .fixture_relative_positions(800, &get_window_frame)
        .collect();

    assert_eq!(out.len(), 3);
    for (_, f) in &out {
        assert_eq!(f.height(), 800, "single window should fill viewport height");
        assert_eq!(f.min.y, 0);
    }
    // x positions: 0, 300, 600
    let xs: Vec<_> = out.iter().map(|(_, f)| f.min.x).collect();
    assert_eq!(xs, vec![0, 300, 600]);
}

/// Stacked windows share the viewport height; all use the top window's width.
#[test]
fn test_layout_stack_shares_height_and_width() {
    let mut world = World::new();
    let entities = world
        .spawn_batch(vec![(), (), (), ()])
        .collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    for &e in &entities {
        strip.append(e);
    }
    // Stack e1, e2 onto e0: [Stack(e0, e1, e2), Single(e3)]
    strip.stack(entities[1]).unwrap();
    strip.stack(entities[2]).unwrap();

    // Give the master (e0) a distinct width so we can verify children
    // adopt it. Here e0 is 500px while its stacked children are 300px;
    // children must widen to the master's 500, not keep their own width.
    let get_window_frame = |e: Entity| {
        if e == entities[0] {
            Some(IRect::new(0, 0, 500, 200))
        } else if e == entities[1] || e == entities[2] {
            Some(IRect::new(0, 0, 300, 200))
        } else {
            Some(IRect::new(0, 0, 400, 500))
        }
    };

    let out: Vec<_> = strip
        .fixture_relative_positions(600, &get_window_frame)
        .collect();
    assert_eq!(out.len(), 4);

    // Every window in the stacked column must adopt the master's width.
    for e in [entities[0], entities[1], entities[2]] {
        let frame = out.iter().find(|(entity, _)| *entity == e).unwrap().1;
        assert_eq!(
            frame.width(),
            500,
            "stacked window must share the master's (top) width"
        );
    }

    // Stacked heights should sum to viewport height.
    let stack_heights: i32 = out
        .iter()
        .filter(|(e, _)| *e != entities[3])
        .map(|(_, f)| f.height())
        .sum();
    assert_eq!(stack_heights, 600, "stack heights must sum to viewport");

    // Stacked y positions should be contiguous from 0.
    let stack_frames: Vec<_> = out
        .iter()
        .filter(|(e, _)| *e != entities[3])
        .map(|(_, f)| *f)
        .collect();
    assert_eq!(stack_frames[0].min.y, 0);
    assert_eq!(stack_frames[0].max.y, stack_frames[1].min.y);
    assert_eq!(stack_frames[1].max.y, stack_frames[2].min.y);
    assert_eq!(stack_frames[2].max.y, 600);

    // e3 (single) gets full viewport height.
    let e3_frame = out.iter().find(|(e, _)| *e == entities[3]).unwrap().1;
    assert_eq!(e3_frame.height(), 600);
}

#[test]
fn test_native_tabs_in_stack() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let e3 = world.spawn_empty().id();
    let e4 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);
    strip.append(e2);
    strip.append(e3);

    // [Single(e1), Single(e2), Single(e3)]
    strip.stack(e2).unwrap();
    // [Stack([Single(e1), Single(e2)]), Single(e3)]

    // Convert e1 (in stack) to tabs with e4
    strip.convert_to_tab_group(e1, e4).unwrap();
    // [Stack([NativeTabs([e1, e4]), Single(e2)]), Single(e3)]

    assert_eq!(strip.len(), 2);
    assert_eq!(
        strip.get(0).unwrap().member_groups(),
        vec![vec![e4, e1], vec![e2]]
    );

    // relative_positions should yield e1, e4 (same frame) and e2
    let get_window_frame = |_| Some(IRect::new(0, 0, 100, 100));
    let out: Vec<_> = strip
        .fixture_relative_positions(400, &get_window_frame)
        .collect();

    // We expect e1, e4, e2 from the first column, and e3 from the second.
    assert_eq!(out.len(), 4);

    let e1_frame = out.iter().find(|(e, _)| *e == e1).unwrap().1;
    let e4_frame = out.iter().find(|(e, _)| *e == e4).unwrap().1;
    let e2_frame = out.iter().find(|(e, _)| *e == e2).unwrap().1;

    assert_eq!(e1_frame, e4_frame);
    assert_eq!(e1_frame.max.y, e2_frame.min.y);
}

/// Unstacking a window from a stack gives it its own column with full height.
#[test]
fn test_layout_unstack_gives_full_height() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    for &e in &entities {
        strip.append(e);
    }
    // [Stack(e0, e1), Single(e2)]
    strip.stack(entities[1]).unwrap();

    let get_window_frame = |_| Some(IRect::new(0, 0, 300, 250));

    // Before unstack: e0 and e1 share 500px height.
    let out: Vec<_> = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect();
    let e1_height = out
        .iter()
        .find(|(e, _)| *e == entities[1])
        .unwrap()
        .1
        .height();
    assert!(e1_height < 500, "stacked e1 should not have full height");

    // Unstack e1: [Single(e0), Single(e1), Single(e2)]
    strip.unstack(entities[1]).unwrap();
    assert_eq!(strip.len(), 3);

    let out: Vec<_> = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect();
    for (_, f) in &out {
        assert_eq!(
            f.height(),
            500,
            "after unstack every single column gets full viewport height"
        );
    }
}

/// Re-stacking after unstack restores shared height distribution.
#[test]
fn test_layout_restack_restores_shared_heights() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    strip.append(entities[0]);
    strip.append(entities[1]);

    let get_window_frame = |_| Some(IRect::new(0, 0, 300, 250));

    // Stack: [Stack(e0, e1)]
    strip.stack(entities[1]).unwrap();
    let out: Vec<_> = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect();
    let heights: Vec<_> = out.iter().map(|(_, f)| f.height()).collect();
    assert_eq!(heights.iter().sum::<i32>(), 500);
    assert_eq!(heights.len(), 2);

    // Unstack: [Single(e0), Single(e1)]
    strip.unstack(entities[1]).unwrap();
    let out: Vec<_> = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect();
    for (_, f) in &out {
        assert_eq!(f.height(), 500);
    }

    // Re-stack: [Stack(e0, e1)] — e1 stacks onto left neighbor e0
    strip.stack(entities[1]).unwrap();
    let out: Vec<_> = strip
        .fixture_relative_positions(500, &get_window_frame)
        .collect();
    let heights: Vec<_> = out.iter().map(|(_, f)| f.height()).collect();
    assert_eq!(heights.iter().sum::<i32>(), 500);
    assert_eq!(heights.len(), 2);
}

/// When window frames include padding (logical frame is wider than the visual
/// window), columns must be placed edge-to-edge using the full logical width.
/// This ensures the visual gap between windows equals the sum of their padding.
#[test]
fn test_column_positions_with_padded_frames() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    for &e in &entities {
        strip.append(e);
    }

    // Simulate windows with padding=8: logical width = OS_width + 2*8.
    // Window 0: OS width 284, logical width 300
    // Window 1: OS width 384, logical width 400
    // Window 2: OS width 484, logical width 500
    let padded_frames = [
        IRect::new(0, 0, 300, 600), // logical frame with padding included
        IRect::new(0, 0, 400, 600),
        IRect::new(0, 0, 500, 600),
    ];

    let get_window_frame = |e: Entity| {
        if e == entities[0] {
            Some(padded_frames[0])
        } else if e == entities[1] {
            Some(padded_frames[1])
        } else {
            Some(padded_frames[2])
        }
    };

    let out: Vec<_> = strip
        .fixture_relative_positions(600, &get_window_frame)
        .collect();
    assert_eq!(out.len(), 3);

    // Columns must be edge-to-edge: each column starts where the previous ends.
    let xs: Vec<_> = out.iter().map(|(_, f)| f.min.x).collect();
    assert_eq!(
        xs,
        vec![0, 300, 700],
        "columns must be edge-to-edge using logical widths"
    );

    // Right edge of each window must equal left edge of the next.
    for i in 0..out.len() - 1 {
        assert_eq!(
            out[i].1.max.x,
            out[i + 1].1.min.x,
            "window {} right edge must equal window {} left edge",
            i,
            i + 1
        );
    }
}

/// Frames with no padding (padding=0) should still produce edge-to-edge layout.
#[test]
fn test_column_positions_no_padding() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    for &e in &entities {
        strip.append(e);
    }

    let get_window_frame = |_| Some(IRect::new(0, 0, 300, 600));

    let out: Vec<_> = strip
        .fixture_relative_positions(600, &get_window_frame)
        .collect();
    let xs: Vec<_> = out.iter().map(|(_, f)| f.min.x).collect();
    assert_eq!(xs, vec![0, 300, 600]);

    // No gaps or overlaps.
    for i in 0..out.len() - 1 {
        assert_eq!(out[i].1.max.x, out[i + 1].1.min.x);
    }
}

#[test]
fn test_convert_to_tab_group() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let e3 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);
    strip.append(e3);

    // Convert e1 to a tab group with follower e2
    strip.convert_to_tab_group(e1, e2).unwrap();

    assert_eq!(strip.len(), 2);
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![e2, e1]]);

    // Add another tab e4
    let e4 = world.spawn_empty().id();
    strip.convert_to_tab_group(e1, e4).unwrap();
    assert_eq!(strip.len(), 2);
    assert_eq!(
        strip.get(0).unwrap().member_groups(),
        vec![vec![e4, e2, e1]]
    );
}

#[test]
fn test_remove_from_native_tabs() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let e3 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);
    strip.convert_to_tab_group(e1, e2).unwrap();
    strip.convert_to_tab_group(e1, e3).unwrap();

    assert_eq!(strip.len(), 1);

    // Remove e2 (follower)
    strip.remove(e2);
    assert_eq!(strip.len(), 1);
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![e3, e1]]);

    // Remove e1 (leader)
    strip.remove(e1);
    assert_eq!(strip.len(), 1);
    // Only e3 remains, as the column's one logical item.
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![e3]]);
}

#[test]
fn test_tab_group_returns_all_siblings() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let e3 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);
    strip.convert_to_tab_group(e1, e2).unwrap();
    strip.append(e3);

    assert_eq!(strip.tab_group(e1), Some(vec![e2, e1]));
    assert_eq!(strip.tab_group(e2), Some(vec![e2, e1]));
    assert_eq!(strip.tab_group(e3), None);
}

#[test]
fn test_append_tab_group_merges_existing_members_without_duplicate_columns() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();
    let e3 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e2);
    strip.append(e3);

    strip.append_tab_group(&[e1, e2]);

    assert_eq!(strip.len(), 2);
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![e1, e2]]);
    assert_eq!(strip.index_of(e1).unwrap(), 0);
    assert_eq!(strip.index_of(e2).unwrap(), 0);
    assert_eq!(strip.index_of(e3).unwrap(), 1);
    assert_eq!(strip.all_windows(), vec![e1, e2, e3]);
}

#[test]
fn test_tab_relative_positions_use_stable_slot_representative() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);
    strip.convert_to_tab_group(e1, e2).unwrap();
    strip
        .get_column_mut(0)
        .expect("tab column")
        .move_to_front(e2);

    let get_window_frame = |entity| {
        if entity == e1 {
            Some(IRect::new(0, 0, 300, 600))
        } else {
            Some(IRect::new(900, 0, 1200, 400))
        }
    };

    let out = strip
        .fixture_relative_positions(600, &get_window_frame)
        .collect::<Vec<_>>();

    assert_eq!(out.len(), 2);
    assert!(
        out.iter()
            .all(|(_, frame)| *frame == IRect::new(0, 0, 300, 600))
    );
}

#[test]
fn test_overlapping_frame_strategy_simulation() {
    let mut world = World::new();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(e1);

    // Simulate detection logic from spawn_window_trigger
    let leader_match = Some(e1); // Mocked match from frame comparison

    if let Some(leader) = leader_match {
        strip.convert_to_tab_group(leader, e2).unwrap();
    } else {
        strip.append(e2);
    }

    assert_eq!(strip.len(), 1);
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![e2, e1]]);
}

// Mirrors the real `detect_tabbed_windows` flow: spawn_window_trigger
// appends the new window to the strip first, and only then does the
// tab detector merge it into the leader's column. Before the fix, the
// follower was left in both columns, and right_neighbour from the
// duplicated entity would self-loop because index_of returned the NativeTabs
// column index, while the column at the next index was the orphaned
// Single(follower).
#[test]
fn test_convert_to_tab_group_removes_pre_existing_follower_column() {
    let mut world = World::new();
    let leader = world.spawn_empty().id();
    let follower = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(leader);
    strip.append(follower);

    strip.convert_to_tab_group(leader, follower).unwrap();

    assert_eq!(
        strip.len(),
        1,
        "follower must not remain in its own column after being tabbed onto leader",
    );
    assert_eq!(
        strip.get(0).unwrap().member_groups(),
        vec![vec![follower, leader]]
    );
}

#[test]
fn test_convert_to_tab_group_no_self_loop_on_neighbour() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let leader = world.spawn_empty().id();
    let follower = world.spawn_empty().id();
    let b = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(leader);
    strip.append(follower);
    strip.append(b);

    strip.convert_to_tab_group(leader, follower).unwrap();

    // Both leader-as-focus and follower-as-focus must navigate to `b`
    // east, not back onto themselves.
    assert_eq!(strip.right_neighbour(leader, None), Some(b));
    assert_eq!(strip.right_neighbour(follower, None), Some(b));
    assert_eq!(strip.left_neighbour(leader, None), Some(a));
    assert_eq!(strip.left_neighbour(follower, None), Some(a));
}

#[test]
fn test_convert_to_tab_group_handles_follower_left_of_leader() {
    let mut world = World::new();
    let follower = world.spawn_empty().id();
    let leader = world.spawn_empty().id();
    let b = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(follower);
    strip.append(leader);
    strip.append(b);

    strip.convert_to_tab_group(leader, follower).unwrap();

    assert_eq!(strip.len(), 2);
    assert_eq!(
        strip.get(0).unwrap().member_groups(),
        vec![vec![follower, leader]]
    );
    assert_eq!(strip.right_neighbour(leader, None), Some(b));
    assert_eq!(strip.right_neighbour(follower, None), Some(b));
}

#[test]
fn move_column_relative_moves_the_whole_stack() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();
    let d = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(b);
    strip.append(c);
    strip.append(d);
    strip.stack(c).expect("stack c onto b");

    assert!(strip.move_column_relative(c, d, Placement::After));
    assert_eq!(strip.all_windows(), vec![a, d, b, c]);
    let moved = strip.get(2).expect("moved column");
    assert_eq!(moved.len(), 2);
    assert!(moved.items()[0].contains(b));
    assert!(moved.items()[1].contains(c));
}

#[test]
fn append_column_preserves_native_tabs() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();

    let mut source = LayoutStrip::default();
    source.append(a);
    source.convert_to_tab_group(a, b).expect("tabs");
    let tabs = source.column_containing(a).expect("tab column");

    let mut target = LayoutStrip::default();
    target.append(c);
    target.append_column(tabs);
    assert_eq!(target.all_windows(), vec![c, b, a]);
    assert_eq!(target.get(1).unwrap().member_groups(), vec![vec![b, a]]);
}

// AC-1: the one resolver's truth table.
#[test]
fn representative_member_prefers_focus_then_memory() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();
    let tabs = [a, b];
    assert_eq!(representative_member(&tabs, None), Some(a));
    assert_eq!(representative_member(&tabs, Some(a)), Some(a));
    assert_eq!(representative_member(&tabs, Some(b)), Some(b));
    assert_eq!(representative_member(&tabs, Some(c)), Some(a));
    assert_eq!(representative_member(&[], Some(a)), None);
}

// AC-3 (pure truth table): the write gate asks the same representative.
#[test]
fn inactive_tab_follows_the_representative() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append_tab_group(&[a, b]);
    assert!(strip.is_inactive_tab(a, Some(b)));
    assert!(!strip.is_inactive_tab(b, Some(b)));

    let mut single = LayoutStrip::default();
    single.append(c);
    assert!(!single.is_inactive_tab(c, None));
}

/// The column's identity and intent belong to the column value, so splitting,
/// merging, and regrouping move both together. `TabsSelectionState` keys on
/// this `ColumnId`, which is why it has to survive the same edits the items do.
#[test]
fn column_identity_width_intent_and_height_policy_survive_splits_and_merges() {
    let (_, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).unwrap();
    strip.stack(entities[2]).unwrap();
    let id = strip.column_id(entities[0]).unwrap();
    strip
        .set_width_intent(id, WidthIntent::Absolute(700.0))
        .unwrap();
    strip.initialize_height_policy(0, false).unwrap();
    let width_revision = strip.column_state(0).unwrap().intent_revision;

    // A split keeps the identity on the remainder and copies the width
    // configuration onto the new column, which gets an identity of its own.
    strip.unstack(entities[2]).unwrap();
    assert_eq!(strip.column_state(0).unwrap().id, id);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(700.0)
    );
    assert_eq!(
        strip.column_state(0).unwrap().intent_revision,
        width_revision
    );
    let split = strip.column_state(1).unwrap();
    assert_ne!(split.id, id);
    assert_eq!(split.width, WidthIntent::Absolute(700.0));
    assert_eq!(split.height_policy, HeightPolicy::Custom);

    // Merging drops the source column's intent and keeps the target's.
    strip.stack(entities[2]).unwrap();
    assert_eq!(strip.len(), 1);
    assert_eq!(strip.column_state(0).unwrap().id, id);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(700.0)
    );
    assert_eq!(
        strip.column_state(0).unwrap().intent_revision,
        width_revision
    );
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        HeightPolicy::Custom
    );
    assert_eq!(strip.column_id(entities[2]), Some(id));

    // The structural collection and the state views cannot disagree, and item
    // identities stay unique because edits move values rather than rebuild them.
    assert_eq!(strip.column_states().count(), strip.len());
    let item_ids = strip
        .columns()
        .flat_map(Column::items)
        .map(WindowItem::id)
        .collect::<Vec<_>>();
    let unique = item_ids
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        unique.len(),
        item_ids.len(),
        "item identities must be unique"
    );
}

/// Structural edits used to pair two `VecDeque`s by index and unwrap the match,
/// so an out-of-range or already-satisfied edit was a panic path. Each edit now
/// answers through its return value and leaves the strip untouched.
#[test]
fn out_of_range_structural_edits_are_no_ops_instead_of_index_panics() {
    let (_, mut strip, entities) = setup_world_and_strip();
    let revision = strip.structure_revision();
    let missing = bevy::ecs::entity::Entity::from_bits(999);

    strip.swap(0, 9);
    strip.swap(9, 10);
    assert_eq!(strip.len(), 3, "an out-of-range swap moves nothing");
    strip.remove(missing);
    strip.append(entities[0]);
    assert_eq!(strip.len(), 3, "an existing window is not appended twice");
    assert!(!strip.move_column_relative(entities[0], missing, Placement::After));
    assert_eq!(
        strip.column_id(entities[0]),
        Some(strip.column_state(0).unwrap().id)
    );
    assert!(!strip.stack(entities[0]).unwrap(), "leftmost has no target");
    assert!(
        !strip.unstack(entities[0]).unwrap(),
        "a single-item column has nothing to split out"
    );
    assert_eq!(strip.structure_revision(), revision);

    // A split that would leave a column itemless is refused, not half-applied.
    strip.append(missing);
    assert_eq!(strip.len(), 4);
    assert!(!strip.unstack(missing).unwrap());
    assert_eq!(strip.len(), 4, "a refused unstack changes nothing");
    assert_eq!(strip.column_states().count(), strip.len());
}

// AC-12: a Stack keeps its column identity on the first item while the
// item-level readers bias inside the addressed item.
#[test]
fn stack_column_representative_only_biases_the_first_item() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let c = world.spawn_empty().id();
    let d = world.spawn_empty().id();

    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::group(&[a, b]).unwrap(),
        WindowItem::group(&[c, d]).unwrap(),
    ]));
    let column = strip.get(0).unwrap();
    // Column identity does not drift with focus in a later item.
    assert_eq!(column.representative(Some(d)), Some(a));
    // Focus inside the first item biases within it.
    assert_eq!(column.representative(Some(b)), Some(b));
    assert_eq!(column.representative(Some(d)), Some(a));
    // Item-level bias.
    assert_eq!(
        WindowItem::group(&[c, d]).unwrap().representative(Some(d)),
        Some(d)
    );
    assert_eq!(column.representative_at_or_last(1, Some(d)), Some(d));
    assert_eq!(column.representative_at_or_last(1, None), Some(c));
}

// ---------------------------------------------------------------------------
// Insertion: the strip API the placement rule calls
// ---------------------------------------------------------------------------

/// Every column's members, in column order, so an insertion test reads as the
/// arrangement it asserts.
fn arrangement(strip: &LayoutStrip) -> Vec<Vec<Entity>> {
    strip
        .columns()
        .map(|column| column.window_iter().collect())
        .collect()
}

#[test]
fn insert_after_opens_a_new_column_directly_behind_the_anchor_column() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    let arrival = world.spawn_empty().id();
    let revision = strip.structure_revision();

    let placed = strip
        .insert_after(entities[1], arrival)
        .expect("the anchor names a column of this strip");

    assert_eq!(
        arrangement(&strip),
        vec![
            vec![entities[0]],
            vec![entities[1]],
            vec![arrival],
            vec![entities[2]],
        ],
        "the arrival is its own column, between the anchor and the next column"
    );
    assert_eq!(strip.column_id(arrival), Some(placed));
    assert!(
        strip.structure_revision() > revision,
        "an insertion is a structure change"
    );
    assert_eq!(
        strip
            .column_state(strip.index_of(arrival).expect("placed"))
            .expect("column state")
            .width,
        WidthIntent::InheritConfig,
        "a fresh column starts from the default width intent"
    );
}

/// The anchor names a column, not a slot: a stack member anchors the whole stack.
#[test]
fn insert_after_a_stack_member_lands_behind_the_whole_column() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    strip.stack(entities[1]).expect("stack the neighbours");
    assert_eq!(
        arrangement(&strip),
        vec![vec![entities[0], entities[1]], vec![entities[2]]],
        "precondition: one stacked column"
    );
    let arrival = world.spawn_empty().id();

    strip
        .insert_after(entities[0], arrival)
        .expect("a stack member names its column");

    assert_eq!(
        arrangement(&strip),
        vec![
            vec![entities[0], entities[1]],
            vec![arrival],
            vec![entities[2]],
        ],
        "the arrival lands after every member of the stacked column"
    );
    let stacked = strip.get(0).expect("the stacked column");
    assert_eq!(stacked.items().len(), 2, "the stack keeps both items");
    assert_eq!(
        stacked.window_iter().collect::<Vec<_>>(),
        vec![entities[0], entities[1]],
        "the stack keeps its member order"
    );
}

/// An anchor that is not in this strip inserts nothing, so the caller can append.
#[test]
fn insert_after_an_unknown_anchor_reports_no_column() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    let outside = world.spawn_empty().id();
    let arrival = world.spawn_empty().id();
    let before = arrangement(&strip);
    let revision = strip.structure_revision();

    assert_eq!(
        strip.insert_after(outside, arrival),
        None,
        "a window in no column of this strip cannot anchor an insertion"
    );
    assert_eq!(arrangement(&strip), before, "the strip is untouched");
    assert_eq!(
        strip.structure_revision(),
        revision,
        "a refused insertion is not a structure change"
    );
    assert!(
        !strip.contains(arrival),
        "a refused anchor does not insert the arrival anywhere"
    );
    assert_eq!(strip.index_of(entities[0]).expect("first column"), 0);
}

/// Inserting a window the strip already holds reports that column and changes
/// nothing, exactly as `append` does.
#[test]
fn insert_after_never_places_the_same_window_twice() {
    let (_world, mut strip, entities) = setup_world_and_strip();
    let before = arrangement(&strip);
    let revision = strip.structure_revision();

    assert_eq!(
        strip.insert_after(entities[2], entities[0]),
        strip.column_id(entities[0]),
        "an already placed window reports the column it is in"
    );
    assert_eq!(arrangement(&strip), before);
    assert_eq!(strip.structure_revision(), revision);
}

/// `enter_layout` is the one entry point: it inserts when it has an anchor and
/// appends when it does not.
#[test]
fn enter_layout_inserts_behind_an_anchor_and_appends_without_one() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    let anchored = world.spawn_empty().id();
    enter_layout(
        &mut strip,
        anchored,
        EntryPlacement::AfterColumn(entities[0]),
    );
    let appended = world.spawn_empty().id();
    enter_layout(&mut strip, appended, EntryPlacement::LastColumn);

    assert_eq!(
        arrangement(&strip),
        vec![
            vec![entities[0]],
            vec![anchored],
            vec![entities[1]],
            vec![entities[2]],
            vec![appended],
        ]
    );
}

/// An anchor that no longer resolves degrades to the last column instead of
/// dropping the window, which is the fallback every caller relies on.
#[test]
fn enter_layout_appends_when_its_anchor_is_gone() {
    let (mut world, mut strip, entities) = setup_world_and_strip();
    strip.remove(entities[1]);
    let arrival = world.spawn_empty().id();

    enter_layout(
        &mut strip,
        arrival,
        EntryPlacement::AfterColumn(entities[1]),
    );

    assert_eq!(
        arrangement(&strip),
        vec![vec![entities[0]], vec![entities[2]], vec![arrival]],
        "a vanished anchor falls back to the last column"
    );
}
