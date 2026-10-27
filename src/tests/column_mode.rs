//! Column mode: one decision, one override per column, one command.
//!
//! The model these tests pin:
//!
//! * `ColumnMode` has exactly two real modes, Stack and Tabs. `Auto` is not a
//!   mode: it is the configured default telling a column to derive its mode from
//!   its own content.
//! * A column's `mode_override` wins over the default outright, so a forced Stack
//!   column keeps Stack however tall its content is and a forced Tabs column keeps
//!   Tabs however small its content is.
//! * The override is column state, so it travels with the column, and only a
//!   rebuilt column starts again without one.
//! * `column-mode` is the only writer, and it addresses the focused column of the
//!   active Space.

use bevy::prelude::*;

use super::*;
use crate::column_tabs::{ColumnDefaultMode, ColumnMode, resolve_column_mode};
use crate::commands::Action;
use crate::config::{Config, MainOptions};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{DesiredWindowFrame, Floating, FocusedMarker};
use crate::events::Event;
use spool_shared_types::commands::{ColumnModeCommand, Placement, SpaceLayoutOperation};

fn config_with(mode: ColumnDefaultMode) -> Config {
    let preferences = crate::config::column_tabs::ColumnTabsPreferences {
        bar_position: crate::config::column_tabs::TabsBarPosition::Right,
        ..Default::default()
    };
    Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(mode),
            ..Default::default()
        },
        preferences,
    )
}

fn harness_with(mode: ColumnDefaultMode) -> TestHarness {
    TestHarness::new()
        .with_windows(2)
        .with_config(config_with(mode))
}

fn dispatch_mode(harness: &mut TestHarness, command: ColumnModeCommand) {
    harness
        .world()
        .write_message(Event::action_requested(Action::SpaceLayout {
            space_id: None,
            operation: SpaceLayoutOperation::ColumnMode { command },
        }));
    harness.world().run_schedule(PreUpdate);
}

fn strip_of(harness: &mut TestHarness, window: Entity) -> Entity {
    let world = harness.world();
    world
        .query::<(Entity, &LayoutStrip)>()
        .iter(world)
        .find(|(_, strip)| strip.contains(window))
        .map(|(entity, _)| entity)
        .expect("the window belongs to a layout strip")
}

fn column_index(harness: &mut TestHarness, strip: Entity, window: Entity) -> usize {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .index_of(window)
        .expect("the window belongs to a column")
}

fn override_of(harness: &mut TestHarness, strip: Entity, index: usize) -> Option<ColumnMode> {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .mode_override(index)
}

fn rendered(app: &App, window: Entity) -> IRect {
    app.world()
        .get::<DesiredWindowFrame>(window)
        .expect("the window has a rendered frame")
        .0
}

/// Stacks every window onto the first one's column, so one column holds them all.
fn stack_all(harness: &mut TestHarness, windows: &[Entity]) {
    let strip = strip_of(harness, windows[0]);
    let mut strip = harness.world().get_mut::<LayoutStrip>(strip).unwrap();
    for window in &windows[1..] {
        strip.stack(*window).expect("stack the window");
    }
}

fn focus(harness: &mut TestHarness, window: Entity) {
    let id = harness
        .world()
        .get::<crate::manager::Window>(window)
        .expect("window")
        .id();
    harness.mock_state.focus_window(id);
    harness.pump_frames(3);
    if harness.world().get::<FocusedMarker>(window).is_none() {
        harness.world().entity_mut(window).insert(FocusedMarker);
    }
}

fn pin(harness: &mut TestHarness, strip: Entity, index: usize, mode: Option<ColumnMode>) {
    let id = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(index)
        .expect("column")
        .id;
    assert!(
        harness
            .world()
            .get_mut::<LayoutStrip>(strip)
            .expect("strip")
            .set_mode_override(id, mode)
            .expect("column identity"),
        "the fixture pin must change the state"
    );
}

fn item_id(
    harness: &mut TestHarness,
    strip: Entity,
    item: usize,
) -> crate::ecs::layout::StackItemId {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_height_items(0)
        .expect("first column")
        .get(item)
        .expect("stack item")
        .id()
}

fn selection_change_tick(harness: &mut TestHarness) -> u32 {
    harness
        .world()
        .get_resource_change_ticks::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .expect("Tabs selection state")
        .changed
        .get()
}

/// A repeated pin with valid remembered selection must not touch the resource's
/// change detector. Render reads exactly this signal to reproject every Tabs
/// column, so a no-op command must leave it clear as well as preserving the
/// selection revision.
#[test]
fn a_repeated_tabs_pin_with_valid_memory_is_a_change_detected_no_op() {
    let mut harness = harness_with(ColumnDefaultMode::Stack);
    harness.pump_frames(15);
    let windows = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    stack_all(&mut harness, &windows);
    harness.pump_frames(10);
    let strip = strip_of(&mut harness, windows[0]);
    let column = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(0)
        .expect("first column")
        .id;
    let remembered = item_id(&mut harness, strip, 1);
    focus(&mut harness, windows[1]);

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    harness.pump_frames(3);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip, column),
        Some(remembered),
        "fixture: the first pin establishes valid remembered selection"
    );

    harness.world().clear_trackers();
    let revision = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .revision();
    let change_tick = selection_change_tick(&mut harness);

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .revision(),
        revision,
        "a repeated pin must not edit selection"
    );
    assert_eq!(
        selection_change_tick(&mut harness),
        change_tick,
        "a repeated pin must not mark TabsSelectionState changed"
    );
    assert!(
        !harness
            .world()
            .resource_ref::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .is_changed(),
        "Render must not observe a selection change for the repeated pin"
    );
}

/// The no-op fast path above must not suppress the one initialization a fresh
/// Tabs selection needs. The revision advances once, and that single edit is the
/// only reason the resource is observably changed.
#[test]
fn an_empty_tabs_selection_is_initialized_and_marked_changed_once() {
    let mut harness = harness_with(ColumnDefaultMode::Stack);
    harness.pump_frames(15);
    let windows = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    stack_all(&mut harness, &windows);
    harness.pump_frames(10);
    let strip = strip_of(&mut harness, windows[0]);
    let column = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(0)
        .expect("first column")
        .id;
    let expected = item_id(&mut harness, strip, 1);
    focus(&mut harness, windows[1]);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip, column),
        None,
        "fixture: the selection starts empty"
    );

    harness.world().clear_trackers();
    let revision = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .revision();
    let change_tick = selection_change_tick(&mut harness);

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);

    let selection = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>();
    assert_eq!(selection.get(strip, column), Some(expected));
    assert_eq!(
        selection.revision(),
        revision + 1,
        "initialization must make exactly one selection edit"
    );
    assert_ne!(
        selection_change_tick(&mut harness),
        change_tick,
        "the real initialization must mark TabsSelectionState changed"
    );
    assert!(
        harness
            .world()
            .resource_ref::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .is_changed(),
        "Render must observe the one real initialization"
    );
}

/// A fresh pin commits the confirmed focused item immediately, once, while valid
/// remembered selection remains authoritative.
#[test]
fn a_fresh_tabs_pin_initializes_once_without_overwriting_remembered_selection() {
    let mut harness = harness_with(ColumnDefaultMode::Stack);
    harness.pump_frames(15);
    let windows = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    stack_all(&mut harness, &windows);
    harness.pump_frames(10);
    let strip = strip_of(&mut harness, windows[0]);
    let column = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(0)
        .expect("first column")
        .id;
    let first_item = item_id(&mut harness, strip, 0);
    let second_item = item_id(&mut harness, strip, 1);
    focus(&mut harness, windows[1]);
    let before = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .revision();

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    let selection = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>();
    assert_eq!(selection.get(strip, column), Some(second_item));
    assert_eq!(
        selection.revision(),
        before + 1,
        "one fresh initialization must bump the selection revision once"
    );
    let initialized = selection.revision();

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .revision(),
        initialized,
        "pinning the same mode again must not reinitialize"
    );

    assert!(
        harness
            .world()
            .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .set(strip, column, first_item)
    );
    let remembered = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .revision();
    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip, column),
        Some(first_item),
        "valid remembered selection must survive a repeated pin"
    );
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .revision(),
        remembered
    );
}

/// Initialization asks only confirmed focus. A pending focus request must not
/// become remembered selection before macOS confirms it.
#[test]
fn a_fresh_tabs_pin_does_not_commit_pending_focus() {
    let mut harness = harness_with(ColumnDefaultMode::Stack);
    harness.pump_frames(15);
    let windows = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    stack_all(&mut harness, &windows);
    harness.pump_frames(10);
    let strip = strip_of(&mut harness, windows[0]);
    let column = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(0)
        .expect("first column")
        .id;
    focus(&mut harness, windows[0]);
    let confirmed_item = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_height_items(0)
        .expect("first column")
        .iter()
        .find(|item| item.members().contains(&windows[0]))
        .expect("confirmed window belongs to an item")
        .id();
    harness
        .world()
        .insert_resource(crate::ecs::focus::FocusSubmissionGate {
            hold: true,
            held: false,
        });
    harness
        .world()
        .write_message(Event::action_requested(Action::FocusWindow {
            window_id: 1,
        }));
    harness.world().run_schedule(PreUpdate);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity(),
        Some(windows[1]),
        "fixture: focus on the second item is pending"
    );
    assert!(
        harness.world().get::<FocusedMarker>(windows[1]).is_none(),
        "fixture: the pending target is not confirmed"
    );

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip, column),
        Some(confirmed_item),
        "a fresh pin remembers confirmed focus, never the pending target"
    );
    assert_ne!(
        confirmed_item,
        item_id(&mut harness, strip, 1),
        "fixture: the pending window belongs to the other item"
    );
}

/// The single mode resolution rule, exercised without an ECS.
#[test]
fn auto_derives_the_two_real_modes_from_content_and_never_stores_itself() {
    let viewport = 780;
    assert_eq!(
        resolve_column_mode(None, ColumnDefaultMode::Auto, viewport, viewport),
        ColumnMode::Stack,
        "content that exactly fits stays Stack"
    );
    assert_eq!(
        resolve_column_mode(None, ColumnDefaultMode::Auto, viewport + 1, viewport),
        ColumnMode::Tabs,
        "only strict overflow selects Tabs"
    );
    assert_eq!(
        resolve_column_mode(None, ColumnDefaultMode::Stack, viewport * 4, viewport),
        ColumnMode::Stack
    );
    assert_eq!(
        resolve_column_mode(None, ColumnDefaultMode::Tabs, 1, viewport),
        ColumnMode::Tabs
    );
}

#[test]
fn an_override_wins_over_both_the_content_and_the_default() {
    let viewport = 780;
    for default in [
        ColumnDefaultMode::Auto,
        ColumnDefaultMode::Stack,
        ColumnDefaultMode::Tabs,
    ] {
        assert_eq!(
            resolve_column_mode(Some(ColumnMode::Stack), default, viewport * 4, viewport),
            ColumnMode::Stack,
            "a forced Stack column stays Stack however tall its content is under {default:?}"
        );
        assert_eq!(
            resolve_column_mode(Some(ColumnMode::Tabs), default, 1, viewport),
            ColumnMode::Tabs,
            "a forced Tabs column stays Tabs however small its content is under {default:?}"
        );
    }
}

/// Forced Stack keeps overflowing content in Stack and leaves it scrollable
/// rather than converting the column into Tabs.
#[test]
fn a_forced_stack_column_keeps_overflowing_content_stacked_and_scrollable() {
    // 400pt floors: each item fits the 748pt viewport, and two of them overflow it.
    let floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 400),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let mut harness = TestHarness::new()
        .with_windows(2)
        .with_config(config_with(ColumnDefaultMode::Stack))
        .with_window(0, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        })
        .with_window(1, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        });
    harness.pump_frames(15);
    let windows = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    stack_all(&mut harness, &windows);
    harness.pump_frames(20);

    let strip = strip_of(&mut harness, windows[0]);
    let (content_height, viewport) = {
        let strip = harness.world().get::<LayoutStrip>(strip).expect("strip");
        let viewport = strip.height_viewport().expect("viewport");
        let projection = strip
            .effective_stack_heights(0, Some(viewport))
            .expect("stack projection");
        (projection.content_height, viewport)
    };
    assert!(
        content_height > viewport,
        "fixture: {content_height} must overflow the {viewport}pt viewport"
    );
    assert_eq!(
        override_of(&mut harness, strip, 0),
        None,
        "the Stack default states no override"
    );
    let max_scroll = content_height - viewport;
    let mut strip_row = harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip");
    assert!(
        strip_row
            .set_scroll_offset_y(0, max_scroll)
            .expect("store the offset"),
        "an overflowing Stack column stores a scroll offset"
    );
    assert_eq!(
        strip_row.scroll_offset_y(0),
        Some(max_scroll),
        "an overflowing Stack column allows vertical scrolling"
    );
    assert_eq!(
        strip_row
            .clamped_scroll_offset(0, Some(viewport), &|_| true)
            .expect("clamp"),
        None,
        "the offset it allows is already inside the column's scroll range"
    );
    let upper = rendered(&harness.app, windows[0]);
    let lower = rendered(&harness.app, windows[1]);
    assert_eq!(
        upper.max.y, lower.min.y,
        "Stack items are laid out one below the other"
    );
}

/// Forced Tabs keeps a column in Tabs even when its content would fit as Stack.
#[test]
fn a_forced_tabs_column_stays_tabs_even_when_its_content_fits() {
    let mut harness = harness_with(ColumnDefaultMode::Auto);
    harness.pump_frames(15);
    let window = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, window);
    let index = column_index(&mut harness, strip, window);
    focus(&mut harness, window);
    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    harness.pump_frames(10);

    assert_eq!(
        override_of(&mut harness, strip, index),
        Some(ColumnMode::Tabs),
        "the command pins the focused column"
    );
    let (content_height, viewport) = {
        let strip = harness.world().get::<LayoutStrip>(strip).expect("strip");
        let viewport = strip.height_viewport().expect("viewport");
        let projection = strip
            .effective_stack_heights(0, Some(viewport))
            .expect("stack projection");
        (projection.content_height, viewport)
    };
    assert!(
        content_height <= viewport,
        "fixture: {content_height} fits in the {viewport}pt viewport"
    );
    assert_eq!(
        rendered(&harness.app, window).height(),
        viewport,
        "a forced Tabs column fills the whole viewport: the bar is beside the content"
    );
}

/// A configuration reload changes the default, and therefore every column that
/// states no override, but never overrides a pin.
#[test]
fn a_reload_moves_unpinned_columns_and_leaves_a_pinned_one_alone() {
    let mut harness = harness_with(ColumnDefaultMode::Stack);
    harness.pump_frames(15);
    let pinned = find_window_entity(0, harness.world());
    let free = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, pinned);
    assert_ne!(
        column_index(&mut harness, strip, pinned),
        column_index(&mut harness, strip, free),
        "fixture: the two windows start in different columns"
    );
    let pinned_index = column_index(&mut harness, strip, pinned);
    focus(&mut harness, pinned);
    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    harness.pump_frames(10);
    assert_eq!(
        override_of(&mut harness, strip, pinned_index),
        Some(ColumnMode::Tabs),
        "fixture: the command pins the column"
    );
    let pinned_frame = rendered(&harness.app, pinned);

    let mut config = harness.world().resource_mut::<Config>();
    config.replace_inner_from(&config_with(ColumnDefaultMode::Tabs));
    config.set_changed();
    harness.pump_frames(10);

    assert_eq!(
        override_of(&mut harness, strip, pinned_index),
        Some(ColumnMode::Tabs),
        "a reload must not rewrite an explicit pin"
    );
    assert_eq!(
        rendered(&harness.app, pinned),
        pinned_frame,
        "a reload that agrees with the pin changes nothing"
    );

    dispatch_mode(&mut harness, ColumnModeCommand::Stack);
    harness.pump_frames(10);
    let stacked_frame = rendered(&harness.app, pinned);
    let stacked_extent = extent_of(&mut harness, strip, pinned_index);
    dispatch_mode(&mut harness, ColumnModeCommand::Clear);
    harness.pump_frames(10);
    assert_eq!(
        override_of(&mut harness, strip, pinned_index),
        None,
        "clear removes the pin"
    );
    assert_eq!(
        rendered(&harness.app, pinned),
        stacked_frame,
        "the window content is the same size in both modes: a floating bar adds nothing"
    );
    assert_eq!(
        extent_of(&mut harness, strip, pinned_index),
        stacked_extent,
        "clearing the pin returns the column to the Tabs default the reload set, and the column keeps its content width"
    );
}

/// The column's width, which is its content width: a floating Column Tabs bar
/// adds nothing to it.
fn extent_of(harness: &mut TestHarness, strip: Entity, index: usize) -> i32 {
    let strip_row = harness.world().get::<LayoutStrip>(strip).expect("strip");
    strip_row
        .effective_column_width(index)
        .expect("the column width resolves")
        .slot
}

/// The mode the column presents in, which is the only thing a Column Tabs bar
/// asks before it publishes.
fn resolved_mode_of(harness: &mut TestHarness, strip: Entity, index: usize) -> ColumnMode {
    let strip_row = harness.world().get::<LayoutStrip>(strip).expect("strip");
    strip_row.resolved_mode(index, strip_row.height_viewport())
}

/// `cycle` pins the mode the column presents, and the resolved mode is the same
/// answer the bar planner reads: one command changes both, so no bar can lag the
/// pin.
#[test]
fn cycle_pins_the_mode_the_column_actually_presents() {
    let mut harness = harness_with(ColumnDefaultMode::Auto);
    harness.pump_frames(15);
    let window = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, window);
    let index = column_index(&mut harness, strip, window);
    focus(&mut harness, window);
    assert_eq!(
        override_of(&mut harness, strip, index),
        None,
        "fixture: the column follows the default mode and states no pin"
    );
    assert_eq!(
        resolved_mode_of(&mut harness, strip, index),
        ColumnMode::Stack,
        "fixture: content that fits presents Stack, so no bar is published"
    );

    dispatch_mode(&mut harness, ColumnModeCommand::Cycle);
    harness.pump_frames(10);
    assert_eq!(
        override_of(&mut harness, strip, index),
        Some(ColumnMode::Tabs),
        "cycle from a Stack-presenting column pins Tabs"
    );
    assert_eq!(
        resolved_mode_of(&mut harness, strip, index),
        ColumnMode::Tabs,
        "the column now presents Tabs, so the same change publishes a bar"
    );

    dispatch_mode(&mut harness, ColumnModeCommand::Cycle);
    harness.pump_frames(10);
    assert_eq!(
        override_of(&mut harness, strip, index),
        Some(ColumnMode::Stack),
        "cycle back from a Tabs-presenting column pins Stack"
    );
    assert_eq!(
        resolved_mode_of(&mut harness, strip, index),
        ColumnMode::Stack,
        "a Stack column publishes no bar, so the bar goes away with the pin"
    );
}

/// The column's mode has one owner: only `LayoutStrip::resolved_mode` resolves it,
/// so the Tabs permit, the bar planner and the `column-mode` command
/// cannot each answer it a different way.
#[test]
fn only_the_strip_resolves_a_column_mode() {
    for (name, source) in [
        ("ecs/render.rs", include_str!("../ecs/render.rs")),
        (
            "ecs/column_tabs_presentation.rs",
            include_str!("../ecs/column_tabs_presentation.rs"),
        ),
        (
            "ecs/tabs_bar/mod.rs",
            include_str!("../ecs/tabs_bar/mod.rs"),
        ),
        (
            "commands/column_mode.rs",
            include_str!("../commands/column_mode.rs"),
        ),
    ] {
        let production = source.split("#[cfg(test)]").next().unwrap_or(source);
        assert!(
            !production.contains("resolve_column_mode("),
            "{name} resolves a column mode on its own; ask `LayoutStrip::resolved_mode` instead"
        );
    }
    let layout = include_str!("../ecs/layout.rs");
    assert!(
        layout.contains("resolve_column_mode("),
        "`LayoutStrip::resolved_mode` is the one production caller of the mode rule"
    );
}

/// The override is column state: a reorder moves the whole column, and a Space
/// handover appends whole columns.
#[test]
fn a_column_keeps_its_override_through_a_reorder_and_a_handover() {
    let mut strip = LayoutStrip::new(7);
    let mut world = World::new();
    let windows = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
    for window in &windows {
        strip.append(*window);
    }
    let moved = strip.column_state(0).expect("first column").id;
    strip
        .set_mode_override(moved, Some(ColumnMode::Tabs))
        .expect("pin the first column");

    assert!(strip.move_column_relative(windows[0], windows[2], Placement::After));
    let moved_index = strip.index_of(windows[0]).expect("moved column");
    assert_eq!(
        strip.mode_override(moved_index),
        Some(ColumnMode::Tabs),
        "a reorder moves the column, so its pin moves with it"
    );

    let mut destination = LayoutStrip::new(9);
    destination.append_strip(&mut strip);
    let handed_over = destination
        .index_of(windows[0])
        .expect("handed-over column");
    assert_eq!(
        destination.mode_override(handed_over),
        Some(ColumnMode::Tabs),
        "a Space handover appends whole columns, so the pin travels"
    );
}

/// Merging into a column keeps that column's state; splitting off a new column
/// starts it again at the default.
#[test]
fn a_merge_keeps_the_target_pin_and_a_split_takes_the_default() {
    let mut strip = LayoutStrip::new(7);
    let mut world = World::new();
    let target = world.spawn_empty().id();
    let joining = world.spawn_empty().id();
    strip.append(target);
    strip.append(joining);
    let target_id = strip.column_state(0).expect("target column").id;
    strip
        .set_mode_override(target_id, Some(ColumnMode::Tabs))
        .expect("pin the target column");

    strip.stack(joining).expect("stack into the target column");
    assert_eq!(strip.len(), 1, "fixture: the merge leaves one column");
    assert_eq!(
        strip.mode_override(0),
        Some(ColumnMode::Tabs),
        "a merge keeps the target column's pin"
    );

    let split_off = strip.column_state(0).expect("target column").split();
    assert_eq!(
        split_off.mode_override, None,
        "the column a split creates starts again at the configured default"
    );
}

/// Every command spelling, and the column it resolves to from either kind of
/// member.
#[test]
fn the_command_pins_clears_and_cycles_the_focused_column() {
    for member in [0, 1] {
        let mut harness = harness_with(ColumnDefaultMode::Auto);
        harness.pump_frames(15);
        let windows = [
            find_window_entity(0, harness.world()),
            find_window_entity(1, harness.world()),
        ];
        stack_all(&mut harness, &windows);
        harness.pump_frames(10);
        let strip = strip_of(&mut harness, windows[0]);
        let index = column_index(&mut harness, strip, windows[0]);
        focus(&mut harness, windows[member]);
        assert_eq!(
            column_index(&mut harness, strip, windows[member]),
            index,
            "fixture: both members share one column"
        );

        dispatch_mode(&mut harness, ColumnModeCommand::Stack);
        assert_eq!(
            override_of(&mut harness, strip, index),
            Some(ColumnMode::Stack),
            "`stack` pins the column the focus is in, member {member}"
        );
        dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
        assert_eq!(
            override_of(&mut harness, strip, index),
            Some(ColumnMode::Tabs),
            "`tabs` pins the same column"
        );
        dispatch_mode(&mut harness, ColumnModeCommand::Clear);
        assert_eq!(
            override_of(&mut harness, strip, index),
            None,
            "`clear` removes the pin"
        );
    }
}

/// `cycle` pins the opposite of what the column presents *now*, from either
/// starting mode.
#[test]
fn cycle_pins_the_opposite_of_the_current_effective_mode() {
    for (start, expected) in [
        (ColumnMode::Stack, ColumnMode::Tabs),
        (ColumnMode::Tabs, ColumnMode::Stack),
    ] {
        let mut harness = harness_with(ColumnDefaultMode::Auto);
        harness.pump_frames(15);
        let window = find_window_entity(0, harness.world());
        let strip = strip_of(&mut harness, window);
        let index = column_index(&mut harness, strip, window);
        pin(&mut harness, strip, index, Some(start));
        focus(&mut harness, window);

        dispatch_mode(&mut harness, ColumnModeCommand::Cycle);
        assert_eq!(
            override_of(&mut harness, strip, index),
            Some(expected),
            "cycle from {start:?} must pin {expected:?}"
        );
        dispatch_mode(&mut harness, ColumnModeCommand::Cycle);
        assert_eq!(
            override_of(&mut harness, strip, index),
            Some(start),
            "cycle back from {expected:?} must pin {start:?}"
        );
    }

    // Under the default rule, cycle starts from the mode the content derives.
    let mut harness = harness_with(ColumnDefaultMode::Auto);
    harness.pump_frames(15);
    let window = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, window);
    let index = column_index(&mut harness, strip, window);
    focus(&mut harness, window);
    dispatch_mode(&mut harness, ColumnModeCommand::Cycle);
    assert_eq!(
        override_of(&mut harness, strip, index),
        Some(ColumnMode::Tabs),
        "a column whose content fits presents Stack, so cycle pins Tabs"
    );
}

/// The command needs a focused column: no focus, or a floating focus, is refused
/// with its own code and changes nothing.
#[test]
fn the_command_refuses_without_a_tiled_focused_column() {
    let mut harness = harness_with(ColumnDefaultMode::Auto);
    harness.pump_frames(15);
    let window = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, window);
    let index = column_index(&mut harness, strip, window);
    for holder in harness
        .world()
        .query_filtered::<Entity, With<FocusedMarker>>()
        .iter(harness.world())
        .collect::<Vec<_>>()
    {
        harness.world().entity_mut(holder).remove::<FocusedMarker>();
    }
    *harness
        .world()
        .resource_mut::<crate::ecs::focus::FocusCoordinator>() =
        crate::ecs::focus::FocusCoordinator::default();

    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    assert_eq!(
        override_of(&mut harness, strip, index),
        None,
        "without a focused window there is no column to pin"
    );

    harness.world().entity_mut(window).insert(FocusedMarker);
    harness.world().entity_mut(window).insert(Floating);
    harness.pump_frames(3);
    dispatch_mode(&mut harness, ColumnModeCommand::Tabs);
    assert_eq!(
        override_of(&mut harness, strip, index),
        None,
        "a floating focus names no column"
    );
}

/// Production code carries no runtime-mode vocabulary any more.
#[test]
fn the_removed_runtime_mode_names_are_gone_from_production() {
    for (name, source) in [
        ("config.rs", include_str!("../config.rs")),
        ("ecs.rs", include_str!("../ecs.rs")),
        ("layout.rs", include_str!("../ecs/layout.rs")),
        ("render.rs", include_str!("../ecs/render.rs")),
        ("tabs_bar.rs", include_str!("../ecs/tabs_bar/mod.rs")),
        (
            "column_tabs_presentation.rs",
            include_str!("../ecs/column_tabs_presentation.rs"),
        ),
    ] {
        let production = source.split("#[cfg(test)]").next().unwrap_or(source);
        for removed in [
            "TabsRuntimeMode",
            "TabsRuntimeDiagnostics",
            "sync_tabs_runtime_mode",
        ] {
            assert!(
                !production.contains(removed),
                "{name} still names the removed `{removed}`"
            );
        }
    }
    let config = include_str!("../config.rs");
    assert!(
        config.contains("column_default_mode"),
        "the documented key must be the one production reads"
    );
}
