//! Column Tabs sidebar geometry, end to end.
//!
//! The model these tests pin ([ADR
//! 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)):
//!
//! * `content_width` comes from the column's width intent alone. The bar never
//!   narrows a window and never shortens it.
//! * A Tabs column reserves `bar_width` beside its content, so its
//!   `column_extent` is `content_width + bar_width` and every later column starts
//!   after that extent. A Stack column reserves nothing.
//! * Switching Stack → Tabs widens the column and pushes later columns right;
//!   switching back removes only the bar width. The window content width is the
//!   same in both modes.
//! * The bar hugs the published content frame, so it can never overlap the
//!   content; `left` puts it before the content and `right` after it.

use bevy::prelude::*;

use super::*;
use crate::column_tabs::{ColumnDefaultMode, ColumnMode};
use crate::config::column_tabs::{ColumnTabsPreferences, TabsBarPosition};
use crate::config::{Config, MainOptions};
use crate::ecs::DesiredWindowFrame;
use crate::ecs::layout::LayoutStrip;
use crate::position::{ColumnSlot, PositionMode, scroll_range};

fn config(mode: ColumnDefaultMode, column_tabs: ColumnTabsPreferences) -> Config {
    Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(mode),
            ..Default::default()
        },
        column_tabs,
    )
}

fn side(position: TabsBarPosition) -> ColumnTabsPreferences {
    ColumnTabsPreferences {
        bar_position: position,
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

fn extent_of(harness: &mut TestHarness, strip: Entity, index: usize) -> (i32, i32) {
    let strip = harness.world().get::<LayoutStrip>(strip).expect("strip");
    let viewport = strip.height_viewport();
    let extent = strip
        .column_extent(index, viewport)
        .expect("the column width resolves");
    (
        extent.extent().expect("the extent is representable"),
        extent.bar_width(),
    )
}

/// Two Columns, each in its own column, with the default chrome: a right bar of
/// 28 points.
#[test]
fn a_tabs_column_reserves_its_bar_beside_the_content_and_pushes_later_columns_right() {
    let mut harness = harness_with(ColumnDefaultMode::Stack, side(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);

    // A Stack column: content width alone, and the next column starts right after.
    harness.pump_frames(5);
    let stack_first = rendered(&mut harness, first);
    let stack_second = rendered(&mut harness, second);
    assert_eq!(
        stack_second.min.x, stack_first.max.x,
        "fixture: the two columns tile with no gap"
    );
    assert_eq!(
        extent_of(&mut harness, strip, 0),
        (stack_first.width(), 0),
        "a Stack column occupies its content width and reserves no bar"
    );

    // The same column in Tabs mode: the content keeps its width and height, and
    // the column grows by exactly the bar width.
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(5);
    let tabs_first = rendered(&mut harness, first);
    let tabs_second = rendered(&mut harness, second);
    assert_eq!(
        tabs_first.width(),
        stack_first.width(),
        "the window content width never changes with the mode"
    );
    assert_eq!(
        tabs_first.height(),
        stack_first.height(),
        "the bar takes no height from the window"
    );
    assert_eq!(
        extent_of(&mut harness, strip, 0),
        (tabs_first.width() + 28, 28),
        "the Tabs column extent is content plus the configured bar width"
    );
    assert_eq!(
        tabs_second.min.x,
        tabs_first.max.x + 28,
        "the later column starts after the extent, not after the content"
    );
    assert_eq!(
        tabs_second.min.x,
        stack_second.min.x + 28,
        "Stack to Tabs moves the later column right by exactly the bar width"
    );

    // And back: only the bar width goes away, and the window keeps its width.
    pin(&mut harness, strip, 0, None);
    harness.pump_frames(5);
    let back_first = rendered(&mut harness, first);
    let back_second = rendered(&mut harness, second);
    assert_eq!(
        back_first.width(),
        stack_first.width(),
        "Tabs to Stack never shrinks the window"
    );
    assert_eq!(
        back_second.min.x, stack_second.min.x,
        "Tabs to Stack removes only the bar width"
    );
    assert_eq!(extent_of(&mut harness, strip, 0), (back_first.width(), 0));
}

/// Overflowing content selects Tabs on its own, and that is enough to reserve the
/// bar width without any override.
#[test]
fn auto_overflow_alone_reserves_the_bar_width() {
    let floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 500),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let mut harness = TestHarness::new()
        .with_windows(2)
        .with_config(config(
            ColumnDefaultMode::Auto,
            side(TabsBarPosition::Right),
        ))
        .with_window(0, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        })
        .with_window(1, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        });
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    // Stack both windows onto the first column so their content overflows.
    let strip_entity = strip;
    let mut strip_row = harness
        .world()
        .get_mut::<LayoutStrip>(strip_entity)
        .expect("strip");
    strip_row.stack(second).expect("stack the second window");
    harness.pump_frames(20);

    let content = rendered(&mut harness, first);
    assert_eq!(
        extent_of(&mut harness, strip_entity, 0).1,
        28,
        "content that overflows the viewport presents Tabs and reserves the bar"
    );
    assert_eq!(
        content.height(),
        harness
            .world()
            .get::<LayoutStrip>(strip_entity)
            .expect("strip")
            .height_viewport()
            .expect("viewport"),
        "a Tabs item fills the whole viewport height"
    );
}

/// `left` puts the bar first: the content keeps its width and starts after it.
#[test]
fn a_left_bar_moves_the_content_but_never_narrows_it() {
    let mut harness = harness_with(ColumnDefaultMode::Stack, side(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, first);
    let right_origin = rendered(&mut harness, first).min.x;
    let right_width = rendered(&mut harness, first).width();

    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(5);
    assert_eq!(
        rendered(&mut harness, first).min.x,
        right_origin,
        "a right bar leaves the content origin alone"
    );

    // A reload with the bar on the left re-derives the same content width.
    harness.world().insert_resource(config(
        ColumnDefaultMode::Stack,
        side(TabsBarPosition::Left),
    ));
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);
    let left = rendered(&mut harness, first);
    assert_eq!(
        left.width(),
        right_width,
        "a left bar narrows nothing: the window keeps its content width"
    );
    assert_eq!(
        left.min.x,
        right_origin + 28,
        "a left bar pushes the content right by exactly the bar width"
    );
    assert_eq!(
        harness
            .world()
            .get::<LayoutStrip>(strip)
            .expect("strip")
            .tabs_chrome()
            .side(),
        TabsBarPosition::Left,
        "the reload publishes the new side to the strip"
    );
}

/// A reload of `bar_width` widens the reserved space without touching the window.
#[test]
fn a_wider_bar_only_widens_the_reserved_space() {
    let mut harness = harness_with(ColumnDefaultMode::Stack, side(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(5);
    let narrow = rendered(&mut harness, first);
    let narrow_next = rendered(&mut harness, second);

    harness.world().insert_resource(config(
        ColumnDefaultMode::Stack,
        ColumnTabsPreferences {
            bar_position: TabsBarPosition::Right,
            bar_width: 40.0,
            icon_size: 16.0,
        },
    ));
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);
    let wide = rendered(&mut harness, first);
    assert_eq!(
        wide.width(),
        narrow.width(),
        "a wider bar never narrows the window"
    );
    assert_eq!(
        rendered(&mut harness, second).min.x,
        narrow_next.min.x + 12,
        "the extra 12 points of bar width move the later column right"
    );
    assert_eq!(
        extent_of(&mut harness, strip, 0),
        (wide.width() + 40, 40),
        "the extent follows the configured bar width"
    );
}

/// A narrow column with a wide bar is legal: the extent is simply bigger than the
/// content, and the strip's horizontal scroll carries it.
#[test]
fn a_narrow_column_with_a_wide_bar_is_legal_and_scrolls() {
    let mut harness = harness_with(
        ColumnDefaultMode::Stack,
        ColumnTabsPreferences {
            bar_position: TabsBarPosition::Right,
            bar_width: 72.0,
            icon_size: 16.0,
        },
    );
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, first);
    let id = harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .column_state(0)
        .expect("column")
        .id;
    harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(60.0))
        .expect("column identity");
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);

    let content = rendered(&mut harness, first);
    assert_eq!(
        content.width(),
        60,
        "the window keeps its narrow content width"
    );
    let (extent, bar_width) = extent_of(&mut harness, strip, 0);
    assert_eq!(
        (extent, bar_width),
        (132, 72),
        "60pt of content plus a 72pt bar"
    );

    // The extent is what the strip's scroll range measures, so a strip whose
    // extents overflow the viewport still has a real range.
    let viewport = IRect::new(0, 0, 100, 768);
    let columns = [ColumnSlot::new(0, 60, 132), ColumnSlot::new(132, 60, 132)];
    let (low, high) = scroll_range(PositionMode::Visible, &columns, viewport);
    assert!(
        low < 0,
        "a strip wider than its viewport may rest left of the viewport"
    );
    assert_eq!(high, 0, "the strip's right edge stops at the viewport edge");
}

/// The reveal target is the window content, never the bar.
#[test]
fn a_reveal_targets_the_content_width_not_the_column_extent() {
    // 400pt of content in a column that reserves another 28pt: a reveal fits the
    // content into the viewport, and the bar is allowed to leave it.
    let viewport = IRect::new(0, 0, 300, 768);
    let columns = [ColumnSlot::new(0, 400, 428)];
    let (low, high) = scroll_range(PositionMode::Right, &columns, viewport);
    assert_eq!(
        (low, high),
        (300 - 428, 0),
        "the range measures the extent: content plus the bar it reserves"
    );
    let offset = crate::position::placement_offset(PositionMode::Right, &columns, 0, viewport, 0);
    assert_eq!(
        offset,
        Some(300 - 400),
        "the reveal presses the content's right edge to the viewport, ignoring the bar"
    );
}

/// Two columns each reserving a bar: later columns accumulate both extents.
#[test]
fn every_columns_extent_accumulates_in_the_strip() {
    let mut harness = harness_with(ColumnDefaultMode::Stack, side(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let strip = strip_of(&mut harness, first);
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    pin(&mut harness, strip, 1, Some(ColumnMode::Tabs));
    harness.pump_frames(10);
    let (extent0, bar0) = extent_of(&mut harness, strip, 0);
    let (extent1, bar1) = extent_of(&mut harness, strip, 1);
    let content0 = rendered(&mut harness, first);
    let content1 = rendered(&mut harness, second);
    assert_eq!((bar0, bar1), (28, 28), "both columns reserve a bar");
    assert_eq!(extent0, content0.width() + 28);
    assert_eq!(extent1, content1.width() + 28);
    assert_eq!(
        content1.min.x,
        content0.min.x + extent0,
        "the second column starts after the first column's extent"
    );
}

/// A one-item column can present Tabs, and then it reserves the bar too: the bar
/// width does not depend on the item count.
#[test]
fn a_one_item_tabs_column_reserves_the_bar_like_any_other() {
    let mut harness = harness_with(ColumnDefaultMode::Stack, side(TabsBarPosition::Right));
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let strip = strip_of(&mut harness, first);
    assert_eq!(
        harness
            .world()
            .get::<LayoutStrip>(strip)
            .expect("strip")
            .columns()
            .next()
            .map(crate::ecs::layout::Column::len),
        Some(1),
        "fixture: the column holds exactly one item"
    );
    pin(&mut harness, strip, 0, Some(ColumnMode::Tabs));
    harness.pump_frames(10);
    assert_eq!(
        extent_of(&mut harness, strip, 0).1,
        28,
        "a single-item Tabs column still shows its bar"
    );
}
