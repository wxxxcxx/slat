use super::{
    TEST_DISPLAY_HEIGHT, TEST_DISPLAY_WIDTH, TEST_PROCESS_ID, TestHarness, find_window_entity,
};
use crate::column_tabs::ColumnMode;
use crate::commands::{Action, Direction, FocusStep, Operation};
use crate::config::{Config, MainOptions};
use crate::ecs::FocusedMarker;
use crate::ecs::column_tabs_presentation::TabsSelectionState;
use crate::ecs::layout::{Column, LayoutStrip, WindowItem};
use crate::ecs::params::Windows;
use crate::ecs::reconcile::WindowUnavailable;
use crate::events::Event;
use crate::manager::Window;
use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::{Entity, With};
use spool_shared_types::commands::{ColumnModeCommand, SpaceLayoutOperation};

#[test]
fn directional_navigation_skips_retained_unavailable_middle_window() {
    for (start, operation, expected) in [
        (2, Operation::Focus(Direction::West), 0),
        (0, Operation::Focus(Direction::East), 2),
        (2, Operation::Focus(Direction::First), 0),
        (0, Operation::Focus(Direction::Last), 2),
        (0, Operation::Focus(Direction::Nth(1)), 2),
        (0, Operation::FocusStep(FocusStep::Next), 2),
        (2, Operation::FocusStep(FocusStep::Previous), 0),
    ] {
        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(20);
        let unavailable = find_window_entity(1, harness.world());
        harness.mock_state.os_withdraw_window(1);
        harness.world().write_message(Event::SpaceChanged);
        harness.pump_frames(2);
        assert!(
            harness
                .world()
                .get::<WindowUnavailable>(unavailable)
                .is_some()
        );
        let world = harness.world();
        assert!(
            world
                .query::<&LayoutStrip>()
                .iter(world)
                .any(|strip| strip.contains(unavailable))
        );
        harness.mock_state.focus_window(start);
        harness.world().write_message(Event::window_focused(start));
        harness.pump_frames(5);
        harness.world().write_message(Event::ActionRequested {
            action: Action::Window(operation),
        });
        harness.pump_frames(10);
        let target = find_window_entity(expected, harness.world());
        assert!(
            harness.world().get::<FocusedMarker>(target).is_some(),
            "directional navigation stopped at the unavailable middle identity"
        );
    }
}

#[test]
fn navigation_projection_preserves_stack_and_tab_structure_without_mutating_layout() {
    let mut harness = TestHarness::new().with_windows(6);
    harness.pump_frames(20);
    let entities = (0..6)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    harness.mock_state.os_withdraw_window(1);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(2);
    let mut original = LayoutStrip::new(super::TEST_WORKSPACE_ID);
    original.append_column(Column::of_items(vec![
        WindowItem::single(entities[0]),
        WindowItem::group(&[entities[1], entities[2], entities[3]]).unwrap(),
        WindowItem::single(entities[4]),
    ]));
    original.append(entities[5]);
    let retained = original.clone();
    let projected = harness
        .world()
        .run_system_once(move |windows: Windows| windows.navigable_strip(&original))
        .unwrap();
    assert!(retained.contains(entities[1]));
    assert!(!projected.contains(entities[1]));
    assert_eq!(projected.len(), 2);
    assert_eq!(
        projected.tab_group(entities[2]),
        Some(vec![entities[2], entities[3]])
    );
    assert_eq!(projected.index_of(entities[4]).unwrap(), 0);
    assert_eq!(
        projected.right_neighbour(entities[4], None),
        Some(entities[5])
    );
}

fn window_frame(harness: &mut TestHarness, id: i32) -> bevy::math::IRect {
    let entity = find_window_entity(id, harness.world());
    harness
        .world()
        .run_system_once(move |windows: Windows| windows.observed_frame(entity))
        .unwrap()
        .unwrap_or_else(|| panic!("window {id} has no frame"))
}

fn focused_ids(harness: &mut TestHarness) -> Vec<i32> {
    let world = harness.world();
    world
        .query_filtered::<&Window, With<FocusedMarker>>()
        .iter(world)
        .map(|window| window.id())
        .collect()
}

/// With no focused window, directional focus starts at the screen centre and
/// selects the nearest window in the pressed direction.
///
/// Discriminating: before this change the command refused with
/// `no_focused_window` and no window received focus.
#[test]
fn directional_focus_starts_at_the_screen_centre_without_a_focused_window() {
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);

    let centre = bevy::math::IVec2::new(TEST_DISPLAY_WIDTH / 2, TEST_DISPLAY_HEIGHT / 2);
    let left = window_frame(&mut harness, 0);
    let right = window_frame(&mut harness, 1);
    assert!(
        left.center().x < centre.x,
        "precondition: the left column is west of the screen centre, got {left:?}"
    );
    assert!(
        right.center().x > centre.x,
        "precondition: the right column is east of the screen centre, got {right:?}"
    );
    assert!(
        focused_ids(&mut harness).is_empty(),
        "precondition: no focus"
    );

    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::Focus(Direction::East)),
    });
    harness.pump_frames(10);

    assert_eq!(
        focused_ids(&mut harness),
        vec![1],
        "East from the screen centre must reach the east column"
    );
}

/// A compass direction with no window in its cone refuses instead of picking a
/// convenience target.
#[test]
fn directional_focus_from_the_screen_centre_has_no_fallback_pick() {
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);

    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::Focus(Direction::North)),
    });
    harness.pump_frames(10);

    assert!(
        focused_ids(&mut harness).is_empty(),
        "nothing lies north of the screen centre, so nothing may be focused"
    );
}

/// Two columns: a two-item Tabs column on the left and a single window on the
/// right. The remembered Tabs item is the one direction focus must enter.
fn tabs_column_focus_harness(
    remembered_index: Option<usize>,
    tabs_on_left: bool,
) -> (
    TestHarness,
    Entity,
    crate::ecs::layout::ColumnId,
    Entity,
    Entity,
) {
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(1);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let remembered = find_window_entity(1, harness.world());
    let neighbour = find_window_entity(2, harness.world());
    let (strip_entity, column) = {
        let world = harness.world();
        let (entity, mut strip) = world
            .query::<(Entity, &mut LayoutStrip)>()
            .iter_mut(world)
            .find(|(_, strip)| strip.contains(first))
            .expect("window 0 belongs to a strip");
        let tabs = Column::of_items(vec![
            WindowItem::single(first),
            WindowItem::single(remembered),
        ]);
        if tabs_on_left {
            strip.append_column(tabs);
            strip.append_column(Column::single(neighbour));
        } else {
            strip.append_column(Column::single(neighbour));
            strip.append_column(tabs);
        }
        let column = strip.column_id(first).expect("Tabs column identity");
        strip
            .set_mode_override(column, Some(ColumnMode::Tabs))
            .expect("Tabs column identity");
        (entity, column)
    };
    if let Some(remembered_index) = remembered_index {
        let item = harness
            .world()
            .get::<LayoutStrip>(strip_entity)
            .expect("strip")
            .column_height_items(usize::from(!tabs_on_left))
            .expect("Tabs column")
            .get(remembered_index)
            .expect("remembered item")
            .id();
        harness
            .world()
            .resource_mut::<TabsSelectionState>()
            .set(strip_entity, column, item);
    }
    harness.mock_state.focus_window(2);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();
    (harness, strip_entity, column, first, remembered)
}

fn focused_window_id(harness: &mut TestHarness) -> Option<i32> {
    let world = harness.world();
    world
        .query_filtered::<&Window, With<FocusedMarker>>()
        .iter(world)
        .map(|window| window.id())
        .next()
}

#[test]
fn directional_focus_returns_to_the_remembered_tabs_item() {
    let (mut harness, _strip, _column, _first, remembered) =
        tabs_column_focus_harness(Some(1), true);
    harness.mock_state.take_focus_requests();
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            Direction::West,
        ))));
    harness.pump_frames(10);
    assert!(
        harness.world().get::<FocusedMarker>(remembered).is_some(),
        "West must enter the Tabs column on its remembered second item"
    );
    assert_eq!(focused_window_id(&mut harness), Some(1));

    // Leave with East, then return with West. The remembered item, not the
    // column's first item, must still receive focus.
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            Direction::East,
        ))));
    harness.pump_frames(10);
    assert_eq!(focused_window_id(&mut harness), Some(2));
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            Direction::West,
        ))));
    harness.pump_frames(10);
    assert_eq!(focused_window_id(&mut harness), Some(1));
}

#[test]
fn directional_focus_uses_the_remembered_tabs_item_from_the_east() {
    let (mut harness, _strip, _column, _first, remembered) =
        tabs_column_focus_harness(Some(1), false);
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            Direction::East,
        ))));
    harness.pump_frames(10);
    assert!(
        harness.world().get::<FocusedMarker>(remembered).is_some(),
        "East must enter the Tabs column on its remembered second item"
    );
    assert_eq!(focused_window_id(&mut harness), Some(1));
}

/// The live failure shape: two columns become one stack while focus is on the
/// second item, then the column is freshly pinned to Tabs. Pin reconciliation
/// must establish remembered selection immediately, before any step or round
/// trip. Leaving East and returning West must therefore hit the second item on
/// both round trips, not fall back to the column's first item until a later
/// `tabs next` happens to move focus onto it.
#[test]
fn a_fresh_tabs_pin_remembers_the_last_focused_item_before_the_first_round_trip() {
    let config = Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        crate::config::column_tabs::ColumnTabsPreferences::default(),
    );
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .with_focused_window(1);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let neighbour = find_window_entity(2, harness.world());

    // `[first, second, neighbour]` -> focus second -> toggle stack: the stack
    // keeps input order, so second is its last item, exactly as in the live run.
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(
            Operation::ToggleStack,
        )));
    harness.pump_frames(10);
    let (strip_entity, column, second_item) = {
        let world = harness.world();
        let (strip_entity, strip) = world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find(|(_, strip)| strip.contains(first))
            .expect("window 0 belongs to a strip");
        assert_eq!(
            strip.len(),
            2,
            "the stack consumed the second item's column"
        );
        let column = strip.column_id(first).expect("stacked column identity");
        let items = strip.column_height_items(0).expect("stack height items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].members(), &[second]);
        (strip_entity, column, items[1].id())
    };

    harness
        .world()
        .write_message(Event::action_requested(Action::SpaceLayout {
            space_id: None,
            operation: SpaceLayoutOperation::ColumnMode {
                command: ColumnModeCommand::Tabs,
            },
        }));
    harness.pump_frames(10);
    assert_eq!(
        harness
            .world()
            .resource::<TabsSelectionState>()
            .get(strip_entity, column),
        Some(second_item),
        "fresh pin reconciliation must commit the already-shown second item"
    );
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    for round in 0..2 {
        // East leaves the two-item stack for the neighbour column.
        harness
            .world()
            .write_message(Event::action_requested(Action::Window(Operation::Focus(
                Direction::East,
            ))));
        harness.pump_frames(10);
        assert_eq!(
            focused_window_id(&mut harness),
            Some(2),
            "round {round}: East must leave the Tabs column"
        );
        // West returns to the remembered item, not the Stack's first fallback.
        harness
            .world()
            .write_message(Event::action_requested(Action::Window(Operation::Focus(
                Direction::West,
            ))));
        harness.pump_frames(10);
        assert_eq!(
            focused_window_id(&mut harness),
            Some(1),
            "round {round}: West must return to the remembered second item"
        );
        assert!(
            harness.world().get::<FocusedMarker>(second).is_some(),
            "round {round}: the second logical item is the focused representative"
        );
        assert!(
            harness.world().get::<FocusedMarker>(neighbour).is_none(),
            "round {round}: focus must actually be back inside the column"
        );
    }
}

/// The same fresh pin, but with the pin and both directions in one action batch.
///
/// Navigation runs in `PreUpdate` and used to read an empty selection until
/// Update's ownership reconciliation. Column-mode application must commit the
/// confirmed item before the next action in the batch runs, so East can leave
/// the column and West can return to the second item without an intervening
/// frame or a self-healing `tabs next`.
#[test]
fn a_fresh_tabs_pin_initializes_before_same_batch_navigation() {
    let config = Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        crate::config::column_tabs::ColumnTabsPreferences::default(),
    );
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .with_focused_window(1);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());

    harness
        .world()
        .write_message(Event::action_requested(Action::Window(
            Operation::ToggleStack,
        )));
    harness.pump_frames(10);
    let (strip_entity, column, second_item) = {
        let world = harness.world();
        let (strip_entity, strip) = world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find(|(_, strip)| strip.contains(first))
            .expect("window 0 belongs to a strip");
        assert_eq!(
            strip.len(),
            2,
            "fixture: the Tabs column has a neighbour to enter from the east"
        );
        let column = strip.column_id(first).expect("stacked column identity");
        let items = strip.column_height_items(0).expect("stack height items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].members(), &[second]);
        (strip_entity, column, items[1].id())
    };
    assert_eq!(
        harness
            .world()
            .resource::<TabsSelectionState>()
            .get(strip_entity, column),
        None,
        "fixture: the column is freshly pinned and has no remembered item"
    );
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    // One dispatch batch: pin Tabs, leave east, then return west. No frame runs
    // between these actions, so Update's ownership reconciliation cannot hide a
    // missing PreUpdate initialization.
    for action in [
        Action::SpaceLayout {
            space_id: None,
            operation: SpaceLayoutOperation::ColumnMode {
                command: ColumnModeCommand::Tabs,
            },
        },
        Action::Window(Operation::Focus(Direction::East)),
        Action::Window(Operation::Focus(Direction::West)),
    ] {
        harness
            .world()
            .write_message(Event::action_requested(action));
    }
    harness.world().run_schedule(bevy::prelude::PreUpdate);

    assert_eq!(
        harness
            .world()
            .resource::<TabsSelectionState>()
            .get(strip_entity, column),
        Some(second_item),
        "the pin must initialize before its same-batch navigation consumers"
    );
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![2, 1],
        "East must leave the Tabs column and West must return to its remembered item"
    );
    harness.pump_frames(10);
    assert_eq!(
        focused_window_id(&mut harness),
        Some(1),
        "West must land on the pinned item, not the column's first fallback"
    );
    assert!(harness.world().get::<FocusedMarker>(second).is_some());
}

#[test]
fn directional_focus_without_any_confirmed_focus_falls_back_to_first_item() {
    let (mut harness, _strip, _column, first, _remembered) = tabs_column_focus_harness(None, true);
    // Remove the confirmed focus after the fixture's focus change has settled.
    // Pin reconciliation therefore has no item to establish as memory; the pure
    // navigation fallback, not "no memory after a focused fresh pin", is what
    // this test exercises.
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    for entity in harness
        .world()
        .query_filtered::<Entity, With<FocusedMarker>>()
        .iter(harness.world())
        .collect::<Vec<_>>()
    {
        harness.world().entity_mut(entity).remove::<FocusedMarker>();
    }
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            Direction::West,
        ))));
    harness.pump_frames(10);
    assert!(
        harness.world().get::<FocusedMarker>(first).is_some(),
        "with no confirmed focus and no valid remembered item, West falls back to first"
    );
}
