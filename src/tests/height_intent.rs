use super::*;
use crate::commands::{Action, Operation, ResizeAxis, ResizeDirection};
use crate::config::Config;
use crate::ecs::layout::{LayoutStrip, WindowItem};
use crate::events::Event;
use bevy::prelude::*;
use spool_shared_types::commands::SpaceLayoutOperation;

fn action(harness: &mut TestHarness, action: Action) {
    harness
        .world()
        .write_message(Event::action_requested(action));
    harness.world().run_schedule(PreUpdate);
}
fn stack(harness: &mut TestHarness, id: i32) {
    action(
        harness,
        Action::TargetedWindow {
            window_id: id,
            operation: Operation::ToggleStack,
        },
    );
}

#[test]
fn stack_balance_default_is_configurable_per_new_column() {
    for (balanced, expected) in [
        (true, crate::ecs::layout::HeightPolicy::Balanced),
        (false, crate::ecs::layout::HeightPolicy::Custom),
    ] {
        let config: Config = (
            crate::config::MainOptions {
                stack_balance_on_enter: Some(balanced),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = TestHarness::new().with_config(config).with_windows(1);
        harness.pump_frames(10);
        let strip = harness
            .world()
            .query::<&LayoutStrip>()
            .single(harness.world())
            .unwrap();
        assert_eq!(strip.column_state(0).unwrap().height_policy, expected);
    }
}
fn owner(harness: &mut TestHarness, id: i32) -> (Entity, Entity) {
    let window = find_window_entity(id, harness.world());
    let world = harness.world();
    let strip = world
        .query::<(Entity, &LayoutStrip)>()
        .iter(world)
        .find(|(_, strip)| strip.contains(window))
        .unwrap()
        .0;
    (strip, window)
}

/// A retained stack height edit on a Space the user is not looking at is
/// admitted and realized on that Space's windows without activating the Space
/// or moving focus, and only the latest intent has a frame.
#[test]
fn background_stack_and_last_item_height_realize_only_latest_intent() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, 77],
        )
        .with_workspace_window(0, 77, |_| {})
        .with_workspace_window(1, 77, |_| {});
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    stack(&mut harness, 1);
    let (owner, window) = owner(&mut harness, 1);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    assert_eq!(strip.len(), 1);
    assert_eq!(strip.column_height_items(0).unwrap().len(), 2);
    let viewport = strip.height_viewport().unwrap();
    let initial = strip.effective_stack_heights(0, Some(viewport)).unwrap()[1].requested;
    let step = f64::from(
        harness
            .world()
            .resource::<crate::config::Config>()
            .floating_window_resize_step(),
    );
    for _ in 0..2 {
        action(
            &mut harness,
            Action::TargetedWindow {
                window_id: 1,
                operation: Operation::Resize {
                    axis: ResizeAxis::Height,
                    direction: ResizeDirection::Grow,
                },
            },
        );
    }
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    let heights = strip.effective_stack_heights(0, Some(viewport)).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        crate::ecs::layout::HeightPolicy::Custom
    );
    assert!(
        (heights[1].requested - initial - 2.0 * step).abs() < 0.01,
        "initial={initial}, final={:?}, content={}, weights={:?}",
        heights[1],
        heights.content_height,
        strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::weight)
            .collect::<Vec<_>>(),
    );
    let expected = heights[1].slot;
    let latest = strip.height_state(window).unwrap().clone();
    harness.pump_frames(40);
    // Space 77 stays off screen and unactivated throughout.
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "realizing a background layout edit must not move focus"
    );
    assert!(
        harness.mock_state.native_space_intents().is_empty(),
        "realizing a background layout edit must not activate a Space"
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(1).unwrap().height(),
        expected,
        "the latest retained intent must reach the invisible Space's window"
    );
    let current = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .height_state(window)
        .unwrap();
    assert_eq!(current.id(), latest.id());
    assert_eq!(current.weight().to_bits(), latest.weight().to_bits());
}

#[test]
fn overflowing_balanced_stack_projects_a_scrollable_content_height() {
    let mut harness = TestHarness::new().with_windows(4);
    harness.pump_frames(15);
    harness.mock_state.take_focus_requests();
    for id in 1..4 {
        stack(&mut harness, id);
    }
    let (owner, _) = owner(&mut harness, 0);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    assert_eq!(strip.len(), 1);
    assert_eq!(strip.all_windows().len(), 4);
    let viewport = strip.height_viewport().unwrap();
    let projection = strip.effective_stack_heights(0, Some(viewport)).unwrap();
    assert_eq!(projection.content_height, 800);
    assert!(projection.content_height > viewport);
    assert_eq!(
        projection
            .iter()
            .map(|height| height.slot)
            .collect::<Vec<_>>(),
        [200, 200, 200, 200]
    );
    harness.pump_frames(20);
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn focus_already_on_the_last_item_is_revealed_after_stacking() {
    let mut harness = TestHarness::new().with_windows(4).with_focused_window(3);
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();

    for id in 1..4 {
        stack(&mut harness, id);
    }
    harness.pump_frames(30);

    let (owner, focused) = owner(&mut harness, 3);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    let viewport = strip.height_viewport().unwrap();
    let projection = strip.effective_stack_heights(0, Some(viewport)).unwrap();
    assert_eq!(projection.content_height, 800);
    assert_eq!(
        strip.scroll_offset_y(0),
        Some(projection.content_height - viewport),
        "the focused last item must be scrolled into the column after the structure changes"
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::FocusedMarker>(focused)
            .is_some(),
        "revealing the committed focus must not require a synthetic focus request"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn native_height_floor_expands_balanced_content_and_reveals_the_focused_item() {
    let floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 700),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let config: Config = (
        crate::config::MainOptions {
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        })
        .with_window(1, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        });
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.mock_state.focus_window(1);
    harness.pump_frames(30);

    let (owner, _) = owner(&mut harness, 1);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    let viewport = strip.height_viewport().unwrap();
    let projection = strip.effective_stack_heights(0, Some(viewport)).unwrap();
    assert_eq!(
        projection
            .iter()
            .map(|height| height.slot)
            .collect::<Vec<_>>(),
        [700, 700]
    );
    assert_eq!(projection.content_height, 1400);
    assert_eq!(strip.scroll_offset_y(0), Some(1400 - viewport));
    assert_eq!(
        harness.mock_state.actual_window_frame(1).unwrap().height(),
        700
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one regression covers the drag, the content extent, and the projected split"
)]
fn external_top_edge_resize_realizes_above_viewport_with_constrained_content() {
    let first_floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 240),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let second_floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 640),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let config: Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                first_floor,
            ));
        })
        .with_window(1, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                second_floor,
            ));
        });
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.pump_frames(30);

    let (owner, lower) = owner(&mut harness, 1);
    let (viewport, content_before, lower_before) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let projection = strip
            .effective_stack_heights(0, strip.height_viewport())
            .expect("balanced projection");
        (
            strip.height_viewport().expect("viewport"),
            projection.content_height,
            harness
                .mock_state
                .actual_window_frame(1)
                .expect("lower frame"),
        )
    };
    assert!(
        content_before > viewport,
        "fixture content {content_before} must exceed the viewport {viewport}"
    );

    let incarnation = harness
        .world()
        .get::<crate::manager::Window>(lower)
        .expect("lower window")
        .incarnation();
    let holder = harness
        .world()
        .spawn(crate::ecs::MouseHeldMarker(lower))
        .id();
    let observed = IRect::from_corners(lower_before.min - IVec2::new(0, 200), lower_before.max);
    harness.mock_state.os_set_window_frame_silently(1, observed);
    harness
        .world()
        .write_message(crate::events::Event::WindowResized {
            window_id: 1,
            incarnation,
        });
    harness.pump_frames(5);
    harness.world().entity_mut(holder).despawn();
    harness.pump_frames(20);

    let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
    let projection = strip
        .effective_stack_heights(0, strip.height_viewport())
        .expect("custom projection");
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        crate::ecs::layout::HeightPolicy::Custom
    );
    assert!(
        projection.content_height > viewport,
        "the edit must keep content above the viewport"
    );
    assert_eq!(
        projection.iter().map(|height| height.slot).sum::<i32>(),
        projection.content_height,
        "the slots must still add up to the content total"
    );
    assert!(
        projection[1]
            .slot
            .abs_diff(harness.mock_state.actual_window_frame(1).unwrap().height())
            <= 1,
        "the projection must reproduce the observed split"
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().height(),
        projection[0].slot
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(1).unwrap().height(),
        projection[1].slot
    );
}

#[test]
fn native_height_ceiling_leaves_slack_instead_of_expanding_past_the_maximum() {
    let ceiling = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(100, 100),
        max: crate::manager::Size::new(i32::MAX, 300),
    };
    let mut harness = TestHarness::new()
        .with_window(0, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(ceiling));
        })
        .with_window(1, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(ceiling));
        });
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.pump_frames(30);

    let (owner, _) = owner(&mut harness, 1);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    let viewport = strip.height_viewport().unwrap();
    let projection = strip.effective_stack_heights(0, Some(viewport)).unwrap();
    assert_eq!(
        projection
            .iter()
            .map(|height| height.slot)
            .collect::<Vec<_>>(),
        [300, 300]
    );
    assert_eq!(projection.content_height, 600);
    assert!(projection.content_height < viewport);
    assert_eq!(strip.scroll_offset_y(0), Some(0));
}

#[test]
fn equalize_without_viewport_changes_only_raw_height_intent() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    stack(&mut harness, 1);
    let (owner, window) = owner(&mut harness, 1);
    {
        let mut strip = harness.world().get_mut::<LayoutStrip>(owner).unwrap();
        strip.set_height_weight(window, 3.0).unwrap();
        strip.set_height_context(None);
    }
    harness.world().entity_mut(owner).remove::<ChildOf>();
    let writes = harness.mock_state.frame_write_attempts(1);
    action(
        &mut harness,
        Action::SpaceLayout {
            space_id: Some(TEST_WORKSPACE_ID),
            operation: SpaceLayoutOperation::Equalize { column: Some(1) },
        },
    );
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    assert!(
        strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .all(|item| item.weight().to_bits() == 1.0_f64.to_bits())
    );
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        crate::ecs::layout::HeightPolicy::Balanced
    );
    assert_eq!(harness.mock_state.frame_write_attempts(1), writes);
}

fn ordered_out_entities(harness: &mut TestHarness) -> std::collections::HashSet<Entity> {
    let world = harness.world();
    world
        .query_filtered::<Entity, With<crate::ecs::reconcile::WindowUnavailable>>()
        .iter(world)
        .filter(|entity| {
            world
                .get::<crate::ecs::reconcile::WindowUnavailable>(*entity)
                .is_some_and(
                    crate::ecs::reconcile::WindowUnavailable::excludes_from_layout_projection,
                )
        })
        .collect()
}

/// A drag on one participant must not readmit, corrupt, or consult an
/// ordered-out sibling: the adopted weights keep the excluded raw weight and
/// the participating cohort keeps its own total weight units.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one ordered-out cohort assertion covers exclusion, donation and preservation"
)]
fn external_height_adoption_ignores_an_ordered_out_middle_member() {
    let config: crate::config::Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config).with_windows(3);
    harness.pump_frames(30);
    for id in 1..3 {
        stack(&mut harness, id);
    }
    let (owner, _) = owner(&mut harness, 0);
    {
        let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
        assert_eq!(strip.column_height_items(0).unwrap().len(), 3);
        let viewport = strip.height_viewport().unwrap();
        let heights = strip.effective_stack_heights(0, Some(viewport)).unwrap();
        assert_eq!(heights.len(), 3);
        assert_eq!(
            heights.iter().map(|height| height.slot).sum::<i32>(),
            viewport
        );
    }
    // Order the middle member out through the real lifecycle, not by hand.
    harness.mock_state.update_window(1, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
    harness.pump_frames(40);
    let middle = find_window_entity(1, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(middle)
            .is_some_and(crate::ecs::reconcile::WindowUnavailable::excludes_from_layout_projection),
        "the middle member must be ordered out before adoption is exercised"
    );
    let excluded_before = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .height_state(middle)
        .unwrap()
        .weight();
    let viewport = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .height_viewport()
        .unwrap();
    let ordered_out = ordered_out_entities(&mut harness);
    let visible = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .effective_stack_heights_for(0, Some(viewport), &|entity| !ordered_out.contains(&entity))
        .unwrap();
    let half = viewport / 2;
    let mut expected = vec![half, half];
    expected[usize::try_from(viewport % 2).unwrap()] += viewport % 2;
    // Deterministic remainder assignment puts the extra point on the first item.
    expected = vec![viewport - viewport / 2, viewport / 2];
    assert_eq!(
        visible
            .iter()
            .map(|(_, height)| height.slot)
            .collect::<Vec<_>>(),
        expected
    );

    // Bottom-edge drag on the lower participant grows only the participants.
    let lower = find_window_entity(2, harness.world());
    let lower_before = harness.mock_state.actual_window_frame(2).unwrap();
    let incarnation = harness.world().get::<Window>(lower).unwrap().incarnation();
    let holder = harness
        .world()
        .spawn(crate::ecs::MouseHeldMarker(lower))
        .id();
    harness.mock_state.os_set_window_frame_silently(
        2,
        IRect::from_corners(lower_before.min, lower_before.max + IVec2::new(0, 200)),
    );
    harness.world().write_message(Event::WindowResized {
        window_id: 2,
        incarnation,
    });
    harness.pump_frames(5);
    harness.world().entity_mut(holder).despawn();
    harness.pump_frames(20);

    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    assert_eq!(
        strip.height_state(middle).unwrap().weight().to_bits(),
        excluded_before.to_bits(),
        "an ordered-out member's raw height weight must survive an external drag"
    );
    let total = strip
        .column_height_items(0)
        .unwrap()
        .iter()
        .filter(|item| item.id() != strip.height_state(middle).unwrap().id())
        .map(WindowItem::weight)
        .sum::<f64>();
    assert!(
        (total - 2.0).abs() < 0.000_001,
        "the participating cohort must keep its raw weight units, got {total}"
    );
}

/// A top-edge drag takes space from the previous *participant*, not from a
/// retained sibling that happens to sit between them in the strip.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one top-edge assertion covers the donor choice, weight units and clamped projection"
)]
fn external_top_edge_adoption_donates_from_the_previous_participant() {
    let config: crate::config::Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config).with_windows(3);
    harness.pump_frames(30);
    for id in 1..3 {
        stack(&mut harness, id);
    }
    let (owner, _) = owner(&mut harness, 0);
    harness.mock_state.update_window(1, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
    harness.pump_frames(40);
    let middle = find_window_entity(1, harness.world());
    let excluded_before = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .height_state(middle)
        .unwrap()
        .weight();
    let viewport = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .height_viewport()
        .unwrap();
    let ordered_out = ordered_out_entities(&mut harness);
    let (weights_before, middle_before) = {
        let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
        let middle_id = strip.height_state(middle).unwrap().id();
        let items = strip.column_height_items(0).unwrap();
        (
            items.iter().map(WindowItem::weight).collect::<Vec<_>>(),
            items
                .iter()
                .position(|item| item.id() == middle_id)
                .unwrap(),
        )
    };

    // Top-edge drag on the last participant: shift its top edge up by 200.
    let lower = find_window_entity(2, harness.world());
    let lower_before = harness.mock_state.actual_window_frame(2).unwrap();
    let incarnation = harness.world().get::<Window>(lower).unwrap().incarnation();
    let holder = harness
        .world()
        .spawn(crate::ecs::MouseHeldMarker(lower))
        .id();
    harness.mock_state.os_set_window_frame_silently(
        2,
        IRect::from_corners(lower_before.min + IVec2::new(0, -200), lower_before.max),
    );
    harness.world().write_message(Event::WindowResized {
        window_id: 2,
        incarnation,
    });
    harness.pump_frames(5);
    harness.world().entity_mut(holder).despawn();
    harness.pump_frames(20);

    let projection = harness
        .world()
        .get::<LayoutStrip>(owner)
        .unwrap()
        .effective_stack_heights_for(0, Some(viewport), &|entity| !ordered_out.contains(&entity))
        .unwrap()
        .iter()
        .map(|(_, height)| height.slot)
        .collect::<Vec<_>>();
    assert_eq!(projection, [200, viewport - 200]);
    let strip = harness.world().get::<LayoutStrip>(owner).unwrap();
    // The participating donor is the first retained item; the ordered-out
    // middle item must not move even though it sits directly above the target.
    let after = strip
        .column_height_items(0)
        .unwrap()
        .iter()
        .map(WindowItem::weight)
        .collect::<Vec<_>>();
    assert_eq!(
        after[middle_before].to_bits(),
        weights_before[middle_before].to_bits(),
        "the ordered-out member must keep its exact raw weight"
    );
    assert_eq!(after[middle_before].to_bits(), excluded_before.to_bits());
    let donors = (0..after.len())
        .filter(|index| *index != middle_before && after[*index] < weights_before[*index])
        .collect::<Vec<_>>();
    let growth = (0..after.len())
        .filter(|index| *index != middle_before && after[*index] > weights_before[*index])
        .collect::<Vec<_>>();
    assert_eq!(
        donors.len(),
        1,
        "exactly the previous participant donates, got {donors:?}"
    );
    assert_eq!(growth.len(), 1, "exactly the dragged item grows");
    assert_eq!(
        donors[0], 0,
        "the ordered-out middle member must not be the donor"
    );
    assert_eq!(
        growth[0],
        middle_before + 1,
        "the dragged item is the lower one"
    );
    assert!(
        (weights_before[donors[0]]
            - after[donors[0]]
            - (after[growth[0]] - weights_before[growth[0]]))
            .abs()
            < 0.000_001,
        "the donated and received weight units must match"
    );
    // The 200-point drag moves that much across the boundary between the two
    // participants: the donor requests half minus the delta and the dragged
    // item requests half plus the delta, while every untouched share holds.
    let half = f64::from(viewport) / 2.0;
    let heights = strip
        .effective_stack_heights_for(0, Some(viewport), &|entity| !ordered_out.contains(&entity))
        .unwrap();
    assert!(
        (heights[0].1.requested - (half - 200.0)).abs() < 0.000_001,
        "the donor requests half the viewport minus the drag, got {:?}",
        heights[0].1
    );
    assert!(
        (heights[1].1.requested - (half + 200.0)).abs() < 0.000_001,
        "the dragged item requests half the viewport plus the drag, got {:?}",
        heights[1].1
    );
    assert_eq!(
        heights.iter().map(|(_, height)| height.slot).sum::<i32>(),
        viewport
    );
    // The donor's requested 174 points is below the 200-point stack minimum,
    // so the water fill pins it there and the dragged item takes the rest.
    assert_eq!(heights[0].1.slot, 200);
    assert_eq!(heights[1].1.slot, viewport - 200);
    assert_eq!(projection.len(), 2);
}

/// A height edit the display never realized follows the display once its round is
/// over: the item's authored weight becomes the one that derives the height the
/// window actually shows, so state and display agree again (ADR 0011). Before
/// that decision the edited share was kept forever.
#[test]
fn a_constrained_height_edit_aligns_to_what_the_window_shows() {
    use crate::ecs::alignment::{AlignedField, AlignmentReason, RealizationAlignments};

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.pump_frames(10);
    let (owner, window) = owner(&mut harness, 1);
    let (viewport, prior_weight) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        (
            strip.height_viewport().expect("a known viewport"),
            strip.height_state(window).expect("item state").weight(),
        )
    };
    let observed_height = harness
        .world()
        .get::<crate::ecs::Bounds>(window)
        .expect("bounds")
        .0
        .y;
    assert!(observed_height > 0);

    // The platform stops moving either window, then the owner asks for a much
    // taller item. The split cannot change, so the round never reaches its target.
    harness.mock_state.constrain_frame_writes(0, true);
    harness.mock_state.constrain_frame_writes(1, true);
    harness
        .world()
        .get_mut::<LayoutStrip>(owner)
        .expect("strip")
        .set_height_weight(window, prior_weight * 4.0)
        .expect("weight edit");
    harness.pump_frames(60);

    let (weight, derived) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let item = strip.height_state(window).expect("item state");
        let heights = strip
            .effective_stack_heights_for(0, Some(viewport), &|_| true)
            .expect("a complete projection");
        let derived = heights
            .iter()
            .find(|(id, _)| *id == item.id())
            .map(|(_, height)| height.slot)
            .expect("the item's derived height");
        (item.weight(), derived)
    };
    assert!(
        (weight - prior_weight).abs() < 0.001,
        "the authored weight follows the displayed split: {weight} vs {prior_weight}"
    );
    assert_eq!(
        derived, observed_height,
        "and it derives exactly the height the window shows"
    );
    let records = {
        let alignments = harness.world().resource::<RealizationAlignments>();
        alignments
            .records(window)
            .map(|record| (record.field, record.reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        records,
        vec![(
            AlignedField::StackItemHeight {
                item: {
                    let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
                    strip.height_state(window).expect("item state").id()
                },
                prior: prior_weight * 4.0,
                adopted: weight,
            },
            AlignmentReason::NotRealizedWithinGrace,
        )],
        "one alignment is recorded, with both values"
    );
}

/// A failed height edit is aligned against the projected content extent, which
/// may be taller than the viewport. Treating the viewport as the total would
/// manufacture a much larger weight and make the authored split disagree with
/// the displayed one.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one regression covers the content extent, the projection, and the alignment formula"
)]
fn constrained_height_alignment_uses_projected_content_above_the_viewport() {
    let first_floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 240),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let second_floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 640),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let config: Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                first_floor,
            ));
        })
        .with_window(1, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                second_floor,
            ));
        });
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.pump_frames(30);

    let (owner, lower) = owner(&mut harness, 1);
    let observed_height = harness
        .mock_state
        .actual_window_frame(1)
        .expect("lower frame")
        .height();
    let (viewport, content_height, observed_height, upper_weight, prior_weight) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let projection = strip
            .effective_stack_heights(0, strip.height_viewport())
            .expect("balanced projection");
        let lower_state = strip.height_state(lower).expect("lower item");
        let upper = strip
            .column_height_items(0)
            .expect("height items")
            .iter()
            .find(|item| item.id() != lower_state.id())
            .expect("upper item");
        (
            strip.height_viewport().expect("viewport"),
            projection.content_height,
            observed_height,
            upper.weight(),
            lower_state.weight(),
        )
    };
    assert!(
        content_height > viewport,
        "fixture content {content_height} must exceed the viewport {viewport}"
    );
    assert!(observed_height.abs_diff(640) <= 1, "{observed_height}");

    harness.mock_state.constrain_frame_writes(0, true);
    harness.mock_state.constrain_frame_writes(1, true);
    harness
        .world()
        .get_mut::<LayoutStrip>(owner)
        .expect("strip")
        .set_height_weight(lower, prior_weight * 4.0)
        .expect("failed height edit");
    harness.pump_frames(60);

    let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
    let projection = strip
        .effective_stack_heights_for(0, Some(viewport), &|_| true)
        .expect("aligned projection");
    let lower_state = strip.height_state(lower).expect("lower item");
    let derived = projection
        .iter()
        .find(|(id, _)| *id == lower_state.id())
        .map(|(_, height)| height.slot)
        .expect("lower projection");
    let expected_weight =
        upper_weight * f64::from(observed_height) / f64::from(content_height - observed_height);
    assert!(
        (lower_state.weight() - expected_weight).abs() < 0.001,
        "aligned weight {} should use content total {content_height}, expected {expected_weight}",
        lower_state.weight()
    );
    assert!(
        derived.abs_diff(observed_height) <= 1,
        "aligned projection {derived} should reproduce observed {observed_height}"
    );
    assert_eq!(projection.content_height, content_height);
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        crate::ecs::layout::HeightPolicy::Custom
    );
    assert_eq!(
        strip.column_state(0).unwrap().custom_content_height,
        Some(content_height)
    );
}

/// Alignment uses the projected content extent when native ceilings underfill
/// the viewport. A failed edit must adopt the displayed split against that
/// shorter extent, keep the Custom policy and content total, and re-project the
/// same effective slots rather than inventing viewport slack.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one regression covers content extent, policy, slots, and alignment history"
)]
fn constrained_height_alignment_uses_projected_content_below_the_viewport() {
    use crate::ecs::alignment::{AlignedField, AlignmentReason, RealizationAlignments};

    let limits = [
        crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 0),
            max: crate::manager::Size::new(i32::MAX, 300),
        },
        crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 0),
            max: crate::manager::Size::new(i32::MAX, 600),
        },
    ];
    let config: Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                limits[0],
            ));
        })
        .with_window(1, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                limits[1],
            ));
        });
    harness.pump_frames(15);
    stack(&mut harness, 1);
    harness.pump_frames(30);

    let (owner, lower) = owner(&mut harness, 1);
    let observed_height = harness
        .mock_state
        .actual_window_frame(1)
        .expect("lower frame")
        .height();
    let (viewport, content_height, observed_height, upper_weight, prior_weight, initial_slots) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let projection = strip
            .effective_stack_heights(0, strip.height_viewport())
            .expect("balanced projection");
        let lower_state = strip.height_state(lower).expect("lower item");
        let upper = strip
            .column_height_items(0)
            .expect("height items")
            .iter()
            .find(|item| item.id() != lower_state.id())
            .expect("upper item");
        (
            strip.height_viewport().expect("viewport"),
            projection.content_height,
            observed_height,
            upper.weight(),
            lower_state.weight(),
            projection
                .iter()
                .map(|height| height.slot)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(content_height, 600);
    assert!(content_height < viewport);
    assert_eq!(initial_slots, [300, 300]);
    assert!(observed_height.abs_diff(300) <= 1, "{observed_height}");

    harness.mock_state.constrain_frame_writes(0, true);
    harness.mock_state.constrain_frame_writes(1, true);
    harness
        .world()
        .get_mut::<LayoutStrip>(owner)
        .expect("strip")
        .set_height_weight(lower, prior_weight * 4.0)
        .expect("failed height edit");
    harness.pump_frames(60);

    let (projection, lower_id, aligned_weight, aligned_policy, aligned_custom_content) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let projection = strip
            .effective_stack_heights_for(0, Some(viewport), &|_| true)
            .expect("aligned projection");
        let lower_state = strip.height_state(lower).expect("lower item");
        let column_state = strip.column_state(0).expect("column state");
        (
            projection,
            lower_state.id(),
            lower_state.weight(),
            column_state.height_policy,
            column_state.custom_content_height,
        )
    };
    let expected_weight =
        upper_weight * f64::from(observed_height) / f64::from(content_height - observed_height);
    assert_eq!(
        projection
            .iter()
            .map(|(_, height)| height.slot)
            .collect::<Vec<_>>(),
        [300, 300]
    );
    assert_eq!(projection.content_height, content_height);
    assert_eq!(aligned_policy, crate::ecs::layout::HeightPolicy::Custom);
    assert_eq!(aligned_custom_content, Some(content_height));
    let records = harness
        .world()
        .resource::<RealizationAlignments>()
        .records(lower)
        .map(|record| (record.field, record.reason))
        .collect::<Vec<_>>();
    assert!(
        (aligned_weight - expected_weight).abs() < 0.001,
        "aligned weight {aligned_weight} should use content total {content_height}, expected {expected_weight}"
    );
    assert_ne!(
        aligned_weight.to_bits(),
        (prior_weight * 4.0).to_bits(),
        "the failed edit should not survive alignment"
    );
    assert_eq!(
        records,
        vec![(
            AlignedField::StackItemHeight {
                item: lower_id,
                prior: prior_weight * 4.0,
                adopted: aligned_weight,
            },
            AlignmentReason::NotRealizedWithinGrace,
        )]
    );
}

/// Alignment only consults the cohort that currently projects. An ordered-out
/// sibling keeps both its raw weight and its native floor out of the conversion.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one regression covers cohort filtering, content total, and policy preservation"
)]
fn constrained_height_alignment_uses_only_the_eligible_cohort() {
    let floors = [
        crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 240),
            max: crate::manager::Size::new(i32::MAX, i32::MAX),
        },
        crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 700),
            max: crate::manager::Size::new(i32::MAX, i32::MAX),
        },
        crate::manager::WindowSizeRange {
            min: crate::manager::Size::new(300, 640),
            max: crate::manager::Size::new(i32::MAX, i32::MAX),
        },
    ];
    let config: Config = (
        crate::config::MainOptions {
            animation_speed: Some(10_000.0),
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config);
    for (id, floor) in (0..3).zip(floors) {
        harness = harness.with_window(id, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        });
    }
    harness.pump_frames(30);
    stack(&mut harness, 1);
    stack(&mut harness, 2);
    harness.pump_frames(40);
    let (owner, lower) = owner(&mut harness, 2);
    let middle = find_window_entity(1, harness.world());

    harness.mock_state.update_window(1, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
    harness.pump_frames(40);
    let ordered_out = ordered_out_entities(&mut harness);
    assert!(ordered_out.contains(&middle));
    let eligible = |entity: Entity| !ordered_out.contains(&entity);
    let observed_height = harness
        .mock_state
        .actual_window_frame(2)
        .expect("lower frame")
        .height();
    let (viewport, content_height, observed_height, excluded_before) = {
        let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
        let projection = strip
            .effective_stack_heights_for(0, strip.height_viewport(), &eligible)
            .expect("eligible projection");
        (
            strip.height_viewport().expect("viewport"),
            projection.content_height,
            observed_height,
            strip.height_state(middle).expect("middle item").weight(),
        )
    };
    assert!(
        content_height > viewport,
        "fixture content {content_height} must exceed the viewport {viewport}"
    );
    assert!(observed_height.abs_diff(640) <= 1, "{observed_height}");

    harness.mock_state.constrain_frame_writes(0, true);
    harness.mock_state.constrain_frame_writes(2, true);
    harness
        .world()
        .get_mut::<LayoutStrip>(owner)
        .expect("strip")
        .resize_height_for(lower, 200.0, Some(viewport), &eligible)
        .expect("failed height edit");
    harness.pump_frames(60);

    let strip = harness.world().get::<LayoutStrip>(owner).expect("strip");
    let projection = strip
        .effective_stack_heights_for(0, Some(viewport), &eligible)
        .expect("aligned projection");
    let lower_state = strip.height_state(lower).expect("lower item");
    let upper_weight = strip
        .column_height_items(0)
        .expect("height items")
        .iter()
        .find(|item| {
            item.id() != lower_state.id() && item.members().iter().any(|member| eligible(*member))
        })
        .expect("upper item")
        .weight();
    let expected_weight =
        upper_weight * f64::from(observed_height) / f64::from(content_height - observed_height);
    assert!(
        (lower_state.weight() - expected_weight).abs() < 0.001,
        "aligned weight {} should exclude the ordered-out cohort, expected {expected_weight}",
        lower_state.weight()
    );
    assert_eq!(
        strip.height_state(middle).unwrap().weight().to_bits(),
        excluded_before.to_bits()
    );
    assert!(
        projection
            .iter()
            .all(|(_, height)| height.slot.abs_diff(observed_height) <= 1),
        "the participating cohort should re-project its observed split"
    );
    assert_eq!(projection.content_height, content_height);
    assert_eq!(
        strip.column_state(0).unwrap().height_policy,
        crate::ecs::layout::HeightPolicy::Custom
    );
    assert_eq!(
        strip.column_state(0).unwrap().custom_content_height,
        Some(content_height)
    );
}
