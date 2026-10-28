//! A Column Tabs bar click is Spool chrome, not the covered window.
//!
//! The HID event tap sees every click, including one `AppKit` delivers to Spool's
//! own non-activating `NSPanel`. The window-hit seam therefore classifies the
//! surface first. `SpoolChrome` stops at the input boundary; only the Bar's
//! validated `TabsSelect` action may focus and reveal the selected target. These
//! tests exercise that contract through the production systems, not a copied
//! classification helper.

use bevy::prelude::*;

use super::*;
use crate::column_tabs::{ColumnDefaultMode, ColumnMode};
use crate::config::{Config, MainOptions};
use crate::ecs::StripOffset;
use crate::ecs::layout::{Column, LayoutStrip, WidthIntent, WindowItem};
use crate::events::Event;
use crate::manager::{HitSurface, Origin, WindowManager};
use crate::platform::Modifiers;
use crate::position::PositionMode;

fn settled() -> TestHarness {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(15);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    harness
}

fn point_over_window(id: i32, harness: &mut TestHarness) -> Origin {
    harness
        .mock_state
        .actual_window_frame(id)
        .expect("the fixture window has a native frame")
        .center()
}

fn offset(harness: &mut TestHarness) -> Origin {
    let world = harness.world();
    world
        .query::<&StripOffset>()
        .iter(world)
        .next()
        .expect("the fixture strip retains an offset")
        .0
}

/// Clicking Spool chrome must stop before the window focus coordinator, scroll
/// ownership, or the ADR 0034 reveal path sees it. The foreign window underneath
/// remains untouched.
#[test]
fn a_spool_chrome_press_does_not_focus_or_reveal_the_window_below() {
    let mut harness = settled();
    let point = point_over_window(1, &mut harness);
    harness
        .mock_state
        .set_spool_chrome_hit_region(IRect::from_corners(
            point - IVec2::splat(8),
            point + IVec2::splat(8),
        ));
    let focus_before = harness.mock_state.focus_write_attempts();
    let strip_entity = {
        let world = harness.world();
        world
            .query::<(Entity, &crate::ecs::layout::LayoutStrip)>()
            .iter(world)
            .next()
            .expect("the fixture strip")
            .0
    };
    harness
        .world()
        .entity_mut(strip_entity)
        .insert(StripOffset(Origin::new(
            -200,
            crate::tests::TEST_MENUBAR_HEIGHT,
        )));
    harness.pump_frames(2);
    let offset_before = offset(&mut harness);
    assert_eq!(
        offset_before.x, -200,
        "fixture: the clicked column is off screen"
    );

    harness
        .world()
        .write_message(crate::events::InputEvent(Event::MouseDown {
            point: crate::manager::origin_to(point),
            modifiers: Modifiers::empty(),
        }));
    harness.pump_frames(3);

    assert_eq!(
        harness.mock_state.focus_write_attempts(),
        focus_before,
        "chrome must not request focus for either the panel or the covered window"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(offset(&mut harness), offset_before);
}

/// A top Bar is classified by the same hit seam as a Column Tabs bar, so its
/// press cannot fall through to the window behind it.
#[test]
fn a_top_bar_press_is_owned_by_spool_chrome() {
    let mut harness = settled();
    let point = harness.mock_state.actual_window_frame(1).unwrap().center();
    harness
        .mock_state
        .set_spool_chrome_hit_region(IRect::from_center_size(point, IVec2::splat(16)));
    let focus_before = harness.mock_state.focus_write_attempts();

    harness
        .world()
        .write_message(crate::events::InputEvent(Event::MouseDown {
            point: crate::manager::origin_to(point),
            modifiers: Modifiers::empty(),
        }));
    harness.pump_frames(3);

    assert_eq!(harness.mock_state.focus_write_attempts(), focus_before);
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

/// A click-through helper has no `AppKit` target and therefore no Spool owner.
/// Its click must not become a synthetic focus/reveal for whatever it overlays.
#[test]
fn a_click_through_none_target_does_not_focus_or_reveal() {
    let mut harness = settled();
    let point = harness.mock_state.actual_window_frame(1).unwrap().center();
    harness
        .mock_state
        .set_no_target_hit_region(IRect::from_center_size(point, IVec2::splat(16)));
    let focus_before = harness.mock_state.focus_write_attempts();

    harness
        .world()
        .write_message(crate::events::InputEvent(Event::MouseDown {
            point: crate::manager::origin_to(point),
            modifiers: Modifiers::empty(),
        }));
    harness.pump_frames(3);

    assert_eq!(harness.mock_state.focus_write_attempts(), focus_before);
}

/// The same point with a foreign-window classification keeps the one-request,
/// one-reveal click contract from ADR 0034. A tall stack item needs a vertical
/// reveal, which proves the ordinary pointer-click path reached the normal
/// reveal path rather than being swallowed by the chrome branch.
#[test]
fn a_foreign_window_press_still_requests_and_reveals_once() {
    let mut harness = settled();
    let point = point_over_window(1, &mut harness);
    let focus_before = harness.mock_state.focus_write_attempts();
    let strip_entity = {
        let world = harness.world();
        world
            .query::<(Entity, &crate::ecs::layout::LayoutStrip)>()
            .iter(world)
            .next()
            .expect("the fixture strip")
            .0
    };
    let clicked = find_window_entity(1, harness.world());
    let clicked_index = harness
        .world()
        .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
        .expect("the fixture strip")
        .index_of(clicked)
        .expect("the clicked window belongs to a column");
    harness
        .world()
        .get_mut::<crate::ecs::layout::LayoutStrip>(strip_entity)
        .expect("the fixture strip")
        .set_scroll_offset_y(clicked_index, 100)
        .expect("the fixture column accepts a vertical offset");
    harness.pump_frames(1);

    harness
        .world()
        .write_message(crate::events::InputEvent(Event::MouseDown {
            point: crate::manager::origin_to(point),
            modifiers: Modifiers::empty(),
        }));
    harness.pump_frames(12);

    assert_eq!(harness.mock_state.focus_write_attempts(), focus_before + 1);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    let strip = harness
        .world()
        .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
        .expect("the fixture strip");
    assert_eq!(
        strip.scroll_offset_y(clicked_index),
        Some(0),
        "the ordinary click's ADR 0034 reveal returned the clicked item to view"
    );
}

/// The classification wrapper itself keeps the two ownership cases distinct.
#[test]
fn spool_chrome_and_foreign_window_are_distinct_at_the_hit_seam() {
    let mut manager = crate::manager::MockWindowManagerApi::new();
    manager
        .expect_find_window_at_point()
        .returning(|_| Ok(HitSurface::SpoolChrome(77)));
    let manager = WindowManager(Box::new(manager));
    let hit = manager
        .find_window_at_point(&crate::manager::origin_to(Origin::new(10, 10)))
        .expect("the hit is classified");
    assert_eq!(hit, HitSurface::SpoolChrome(77));
    assert_eq!(hit.foreign_window(), None);

    let mut manager = crate::manager::MockWindowManagerApi::new();
    manager
        .expect_find_window_at_point()
        .returning(|_| Ok(HitSurface::ForeignWindow(42)));
    let manager = WindowManager(Box::new(manager));
    let hit = manager
        .find_window_at_point(&crate::manager::origin_to(Origin::new(10, 10)))
        .expect("the hit is classified");
    assert_eq!(hit, HitSurface::ForeignWindow(42));
    assert_eq!(hit.foreign_window(), Some(42));

    let mut manager = crate::manager::MockWindowManagerApi::new();
    manager
        .expect_find_window_at_point()
        .returning(|_| Ok(HitSurface::NoTarget));
    let manager = WindowManager(Box::new(manager));
    let hit = manager
        .find_window_at_point(&crate::manager::origin_to(Origin::new(10, 10)))
        .expect("the hit is classified");
    assert_eq!(hit, HitSurface::NoTarget);
    assert_eq!(hit.foreign_window(), None);
}

/// The validated action produced by the bar's `mouseUp` becomes the only focus
/// and reveal intent for the gesture. A covered foreign column identified by the
/// earlier press stays untouched; the selected Tabs item is the sole final target.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one fixture builds the Tabs column, covered column, chrome hit, and final action together"
)]
fn a_tabs_select_after_a_chrome_press_reveals_only_its_selected_target() {
    let config = Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(ColumnDefaultMode::Stack),
            position_mode: Some(PositionMode::Left),
            ..Default::default()
        },
        crate::config::column_tabs::ColumnTabsPreferences::default(),
    );
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(3)
        .with_focused_window(1);
    harness.pump_frames(25);
    let windows = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    let strip_entity = {
        let world = harness.world();
        let (entity, mut strip) = world
            .query::<(Entity, &mut LayoutStrip)>()
            .iter_mut(world)
            .find(|(_, strip)| strip.contains(windows[0]))
            .expect("the fixture windows belong to a strip");
        for entity in &windows {
            strip.remove(*entity);
        }
        strip.append_column(Column::of_items(vec![
            WindowItem::single(windows[0]),
            WindowItem::single(windows[1]),
        ]));
        strip.append_column(Column::single(windows[2]));
        let tabs = strip.column_id(windows[0]).expect("Tabs column id");
        strip
            .set_mode_override(tabs, Some(ColumnMode::Tabs))
            .expect("Tabs column identity");
        for entity in &windows {
            let column = strip.column_id(*entity).expect("column id");
            strip
                .set_width_intent(column, WidthIntent::Absolute(700.0))
                .expect("column identity");
        }
        entity
    };
    harness.mock_state.focus_window(1);
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    let (column, item) = {
        let strip = harness
            .world()
            .get::<LayoutStrip>(strip_entity)
            .expect("the fixture strip");
        let column = strip.column_id(windows[0]).expect("Tabs column id");
        let item = strip
            .column_height_items(0)
            .expect("the Tabs column items")
            .first()
            .expect("the Tabs target item")
            .id();
        (column, item)
    };
    let covered_point = point_over_window(2, &mut harness);
    harness
        .mock_state
        .set_spool_chrome_hit_region(IRect::from_center_size(covered_point, IVec2::splat(16)));
    harness
        .world()
        .entity_mut(strip_entity)
        .insert(StripOffset(Origin::new(
            -200,
            crate::tests::TEST_MENUBAR_HEIGHT,
        )));
    harness.pump_frames(2);
    let focus_before = harness.mock_state.focus_write_attempts();

    // The covered window's press is chrome, so it makes no request or reveal.
    harness
        .world()
        .write_message(crate::events::InputEvent(Event::MouseDown {
            point: crate::manager::origin_to(covered_point),
            modifiers: Modifiers::empty(),
        }));
    harness.pump_frames(2);
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_before);
    assert_eq!(offset(&mut harness).x, -200);

    let generation = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("the fixture strip")
        .structure_revision();
    // This is exactly the action the bar's mouseUp emits after validation.
    harness.world().write_message(Event::action_requested(
        crate::commands::Action::TabsSelect {
            space_id: TEST_WORKSPACE_ID,
            column_id: column.0,
            item_id: item.0,
            generation,
        },
    ));
    harness.pump_frames(12);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "only the selected Tabs representative receives focus"
    );
    let focused = {
        let world = harness.world();
        let mut query =
            world.query_filtered::<(&Window, Entity), With<crate::ecs::FocusedMarker>>();
        query
            .iter(world)
            .map(|(window, _)| window.id())
            .collect::<Vec<_>>()
    };
    assert_eq!(focused, vec![0]);
    assert_eq!(
        offset(&mut harness).x,
        0,
        "the only reveal target is the selected Tabs column"
    );
}
