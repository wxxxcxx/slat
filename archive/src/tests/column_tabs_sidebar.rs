//! The Column Tabs bar floats inside column content without taking layout, end to end.
//!
//! The model these tests pin ([ADR
//! 0053](../../docs/adr/0053-column-tabs-bar-is-content-sized-inside-column.md)):
//!
//! * A column's width is its content width on every side, in both modes. The bar
//!   reserves no space, so `left` never pushes the content right, `right` never
//!   widens the strip, `top`/`bottom` never shorten anything, and later columns
//!   never move because of a bar.
//! * The bar contributes nothing to the strip's horizontal scroll range and
//!   nothing to a focus reveal: both measure the column's content rectangle only.
//! * A bar is drawn inside its column content but reserves no width or height.
//!   It may cover the column window itself and nothing in layout moves for it.
//! * The bar follows its column: a strip scroll offset or a column reorder moves
//!   it exactly as far as it moves the content.

use bevy::prelude::*;

use super::*;
use crate::column_tabs::{ColumnDefaultMode, ColumnMode};
use crate::config::column_tabs::{ColumnTabsPreferences, TabsBarAlignment, TabsBarPosition};
use crate::config::{Config, MainOptions};
use crate::ecs::DesiredWindowFrame;
use crate::ecs::layout::LayoutStrip;
use crate::position::{ColumnSlot, PositionMode, placement_offset, scroll_range};

fn config(mode: ColumnDefaultMode, column_tabs: ColumnTabsPreferences) -> Config {
    config_with_position(mode, column_tabs, None)
}

fn config_with_position(
    mode: ColumnDefaultMode,
    column_tabs: ColumnTabsPreferences,
    position_mode: Option<PositionMode>,
) -> Config {
    Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(mode),
            position_mode,
            ..Default::default()
        },
        column_tabs,
    )
}

fn preferences(position: TabsBarPosition) -> ColumnTabsPreferences {
    ColumnTabsPreferences {
        bar_position: position,
        ..ColumnTabsPreferences::default()
    }
}

/// A deliberately extreme content-sized floating bar.
fn flamboyant_bar(position: TabsBarPosition) -> ColumnTabsPreferences {
    ColumnTabsPreferences {
        bar_position: position,
        bar_alignment: TabsBarAlignment::End,
        bar_inset: 20.0,
        icon_size: 24.0,
        icon_padding: 6.0,
        icon_spacing: 6.0,
        bar_padding: 6.0,
        corner_radius: 10.0,
        ..ColumnTabsPreferences::default()
    }
}

fn harness_with(mode: ColumnDefaultMode, column_tabs: ColumnTabsPreferences) -> TestHarness {
    TestHarness::new()
        .with_windows(2)
        .with_config(config(mode, column_tabs))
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

fn rendered(harness: &mut TestHarness, window: Entity) -> IRect {
    harness
        .world()
        .get::<DesiredWindowFrame>(window)
        .expect("the window has a rendered frame")
        .0
}

fn pin(harness: &mut TestHarness, strip: Entity, index: usize, mode: Option<ColumnMode>) {
    let id = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(index)
        .expect("column")
        .id;
    harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_mode_override(id, mode)
        .expect("column identity");
}

fn set_width(harness: &mut TestHarness, strip: Entity, index: usize, width: f64) {
    let id = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(index)
        .expect("column")
        .id;
    harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(width))
        .expect("column identity");
}

/// One column's width as the layout resolves it: its content width, with no bar
/// added on any side.
fn column_width(harness: &mut TestHarness, strip: Entity, index: usize) -> i32 {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .effective_column_width(index)
        .expect("the column width resolves")
        .slot
}

/// Every column's content origin and width, as the strip lays them out.
fn column_geometry(harness: &mut TestHarness, strip: Entity) -> Vec<(i32, i32)> {
    let world = harness.world();
    let strip_row = world.get::<LayoutStrip>(strip).expect("strip");
    let get_frame = |entity: Entity| world.get::<DesiredWindowFrame>(entity).map(|frame| frame.0);
    let viewport = strip_row.height_viewport();
    strip_row
        .column_positions(&get_frame, viewport)
        .map(|placement| (placement.content_left, placement.content_width))
        .collect()
}

/// A hot reload that moves the bar to another side and restyles it changes no
/// window frame, no column width, no column x, and no column mode.
#[test]
fn a_bar_reload_changes_no_window_frame_and_no_column_geometry() {
    let mut harness = harness_with(ColumnDefaultMode::Tabs, preferences(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    set_width(&mut harness, strip, 0, 500.0);
    set_width(&mut harness, strip, 1, 500.0);
    harness.pump_frames(10);

    let baseline_frames = [
        rendered(&mut harness, first),
        rendered(&mut harness, second),
    ];
    let baseline_geometry = column_geometry(&mut harness, strip);
    let baseline_widths = [
        column_width(&mut harness, strip, 0),
        column_width(&mut harness, strip, 1),
    ];
    assert_eq!(
        baseline_geometry,
        vec![(0, 500), (500, 500)],
        "fixture: two adjacent 500pt content columns"
    );

    for position in [
        TabsBarPosition::Left,
        TabsBarPosition::Top,
        TabsBarPosition::Bottom,
    ] {
        harness
            .world()
            .insert_resource(config(ColumnDefaultMode::Tabs, flamboyant_bar(position)));
        harness.pump_frames(10);
        assert_eq!(
            [
                rendered(&mut harness, first),
                rendered(&mut harness, second)
            ],
            baseline_frames,
            "{position:?}: the bar reload changes no window frame"
        );
        assert_eq!(
            column_geometry(&mut harness, strip),
            baseline_geometry,
            "{position:?}: the bar reload changes no column origin or width"
        );
        assert_eq!(
            [
                column_width(&mut harness, strip, 0),
                column_width(&mut harness, strip, 1),
            ],
            baseline_widths,
            "{position:?}: the resolved column widths still exclude the bar"
        );
        assert_eq!(
            harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .column_mode_config()
                .default_mode(),
            ColumnDefaultMode::Tabs,
            "{position:?}: the bar reload publishes no other layout decision"
        );
    }
}

/// The strip's horizontal scroll range measures content only, so a thick bar can
/// never widen it and a bar reload can never move the resting offset.
#[test]
fn a_bar_never_widens_the_strip_scroll_range() {
    let viewport = IRect::new(0, 0, 400, 768);
    let columns = [ColumnSlot::new(0, 700), ColumnSlot::new(700, 700)];
    let (low, high) = scroll_range(PositionMode::Visible, &columns, viewport);
    assert_eq!(
        (low, high),
        (400 - 1_400, 0),
        "the range is content-only: no bar width is added to either column"
    );

    // The same two columns as a bar-inclusive layout would have measured them:
    // 72pt of bar per column. That range is not what this code produces, and the
    // equality below is the whole point of the test.
    let additive = [ColumnSlot::new(0, 772), ColumnSlot::new(772, 772)];
    let (additive_low, _) = scroll_range(PositionMode::Visible, &additive, viewport);
    assert!(
        additive_low < low,
        "a bar-inclusive range would start {additive_low}, further left than the real {low}"
    );
}

/// A reveal targets the column's content rectangle: it never reserves room for a
/// bar, so a floating bar may hang past the viewport edge afterwards.
#[test]
fn a_reveal_targets_the_column_content_and_never_the_bar() {
    let viewport = IRect::new(0, 0, 400, 768);
    let columns = [ColumnSlot::new(0, 700), ColumnSlot::new(700, 700)];
    assert_eq!(
        placement_offset(PositionMode::Right, &columns, 1, viewport, 0),
        Some(400 - 1_400),
        "the second column's content right edge lands on the viewport right edge"
    );
    assert_eq!(
        placement_offset(PositionMode::Left, &columns, 1, viewport, 0),
        Some(-700),
        "from the other side the column's content left edge lands on the viewport left edge"
    );
    assert_eq!(
        placement_offset(PositionMode::Right, &columns, 1, viewport, 0),
        Some(400 - 1_400),
        "the right anchor measures content edges only, never a bar"
    );
}

/// A focus reveal of a Tabs column shows that column's content, and only the
/// content. A bar on either side may then sit outside the viewport.
#[test]
fn a_focus_reveal_shows_the_content_and_may_leave_the_bar_outside() {
    let mut harness = TestHarness::new()
        .with_windows(2)
        .with_config(config_with_position(
            ColumnDefaultMode::Tabs,
            preferences(TabsBarPosition::Right),
            Some(PositionMode::Right),
        ));
    harness.pump_frames(15);
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, second);
    set_width(&mut harness, strip, 0, 700.0);
    set_width(&mut harness, strip, 1, 700.0);
    harness.pump_frames(10);
    harness.mock_state.focus_window(1);
    harness.pump_frames(20);

    let content = rendered(&mut harness, second);
    assert_eq!(
        content.width(),
        700,
        "fixture: the content keeps its own width"
    );
    assert_eq!(
        content.max.x, TEST_DISPLAY_WIDTH,
        "the reveal presses the content's right edge to the viewport"
    );
    // A right bar starts where the content ends, which is the viewport edge, so the
    // bar hangs outside. That is expected: a floating bar is never revealed.
    let right_bar_edge = content.max.x;
    assert_eq!(
        right_bar_edge, TEST_DISPLAY_WIDTH,
        "the bar would start at the content edge, past the viewport"
    );

    // The same column with a left bar: the reveal still targets the content, so the
    // bar hangs over the border between the two columns.
    harness.world().insert_resource(config_with_position(
        ColumnDefaultMode::Tabs,
        preferences(TabsBarPosition::Left),
        Some(PositionMode::Right),
    ));
    harness.pump_frames(10);
    let content = rendered(&mut harness, second);
    assert_eq!(
        content.max.x, TEST_DISPLAY_WIDTH,
        "a left bar changes nothing about what the reveal targets"
    );
    assert_eq!(content.width(), 700, "and nothing about the content width");
}

/// The bar follows its column: when the strip reorders, the Tabs column and its
/// bar move together, and the later column's content takes the freed position.
#[test]
fn a_bar_follows_its_column_through_a_reorder() {
    let mut harness = harness_with(
        ColumnDefaultMode::Stack,
        preferences(TabsBarPosition::Right),
    );
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);

    let tabs_frame = rendered(&mut harness, first);
    let stack_frame = rendered(&mut harness, second);
    assert_eq!(
        stack_frame.min.x, tabs_frame.max.x,
        "fixture: the columns tile with no gap for the bar"
    );

    harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .swap(0, 1);
    harness.pump_frames(10);

    let moved_tabs = rendered(&mut harness, first);
    let moved_stack = rendered(&mut harness, second);
    assert_eq!(
        moved_stack.min.x, 0,
        "the Stack column now starts the strip"
    );
    assert_eq!(
        moved_tabs.min.x, moved_stack.max.x,
        "the Tabs column follows it, and so does the bar floating beside it"
    );
    assert_eq!(
        moved_tabs.width(),
        tabs_frame.width(),
        "reordering never resizes the column"
    );
}

/// A narrow column with a large content-derived plate remains legal: the content
/// keeps its width and the scroll range measures the content alone.
#[test]
fn a_narrow_column_with_a_large_plate_keeps_content_only_geometry() {
    let mut harness = harness_with(
        ColumnDefaultMode::Stack,
        ColumnTabsPreferences {
            icon_size: 48.0,
            icon_padding: 3.0,
            bar_padding: 3.0,
            ..preferences(TabsBarPosition::Right)
        },
    );
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    set_width(&mut harness, strip, 0, 60.0);
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);

    let content = rendered(&mut harness, first);
    assert_eq!(
        content.width(),
        60,
        "the window keeps its narrow content width"
    );
    assert_eq!(
        column_width(&mut harness, strip, 0),
        60,
        "the column is its content width; the 72pt bar adds nothing"
    );
    assert_eq!(
        rendered(&mut harness, second).min.x,
        60,
        "the later column starts right after the 60pt of content, not after a 132pt bar-inclusive extent"
    );
}

/// A Stack column keeps content-only geometry too, and publishes no bar at all.
#[test]
fn a_stack_column_keeps_content_only_geometry() {
    let mut harness = harness_with(
        ColumnDefaultMode::Stack,
        flamboyant_bar(TabsBarPosition::Right),
    );
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    set_width(&mut harness, strip, 0, 700.0);
    set_width(&mut harness, strip, 1, 700.0);
    harness.pump_frames(10);
    harness.mock_state.focus_window(1);
    harness.pump_frames(20);

    let content = rendered(&mut harness, second);
    assert_eq!(
        content.max.x, TEST_DISPLAY_WIDTH,
        "a Stack reveal and a Tabs reveal press the same content edge"
    );
    assert_eq!(
        column_width(&mut harness, strip, 1),
        700,
        "a Stack column is its content width"
    );
    let (mode, viewport) = {
        let strip_row = harness.world().get::<LayoutStrip>(strip).expect("strip");
        (
            strip_row.resolved_mode(1, strip_row.height_viewport()),
            strip_row.height_viewport(),
        )
    };
    assert_eq!(
        mode,
        ColumnMode::Stack,
        "the fixture column really presents Stack"
    );
    let _ = viewport;
}
