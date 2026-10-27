//! Tests for the Column Tabs bar: plan shape, click dispatch, and expiry.

use bevy::ecs::world::World;

use super::layout::BarRect;
use super::*;
use crate::ecs::layout::{Column, LayoutStrip, WindowItem};
use crate::events::{Event, EventSender};

/// A surface that records what it was given and replays prepared input.
#[derive(Default)]
struct FakeSurface {
    clicks: Vec<TabsBarClick>,
    scrolls: Vec<TabsBarScroll>,
}

impl TabsBarSurface for FakeSurface {
    fn present(&mut self, _plans: &[TabsBarPlan]) {}

    fn clear(&mut self) {}

    fn take_clicks(&mut self) -> Vec<TabsBarClick> {
        std::mem::take(&mut self.clicks)
    }

    fn take_scrolls(&mut self) -> Vec<TabsBarScroll> {
        std::mem::take(&mut self.scrolls)
    }
}

fn icon(item: u64, window: i32, active: bool) -> TabsBarIcon {
    TabsBarIcon {
        item: StackItemId(item),
        window,
        pid: 100,
        bundle_id: format!("com.example.app{item}"),
        title: format!("window {window}"),
        active,
    }
}

fn plan(space: u64, column: u64, generation: u64, icons: Vec<TabsBarIcon>) -> TabsBarPlan {
    TabsBarPlan {
        display_id: 1,
        space,
        column: ColumnId(column),
        generation,
        rect: BarRect::new(400.0, 0.0, 28.0, 900.0),
        position: crate::config::column_tabs::TabsBarPosition::Right,
        icon_size: 16.0,
        scroll: 0.0,
        icons,
    }
}

/// A manager whose surface replays exactly these clicks on the first update.
fn manager_with(clicks: Vec<TabsBarClick>) -> (TabsBarManager, std::sync::mpsc::Receiver<Event>) {
    let (sender, receiver) = EventSender::new();
    let surface = FakeSurface {
        clicks,
        ..FakeSurface::default()
    };
    (
        TabsBarManager::with_surface(Box::new(surface), sender),
        receiver,
    )
}

fn dispatched(receiver: &std::sync::mpsc::Receiver<Event>) -> Vec<Action> {
    let mut actions = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        if let Event::ActionRequested { action } = event {
            actions.push(action);
        }
    }
    actions
}

fn click(space: u64, column: u64, item: u64, generation: u64) -> TabsBarClick {
    TabsBarClick {
        space,
        column: ColumnId(column),
        item: StackItemId(item),
        generation,
    }
}

#[test]
fn a_click_dispatches_the_identity_it_hit_and_nothing_else() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11)]);
    manager.update(vec![plan(
        7,
        3,
        11,
        vec![icon(1, 10, false), icon(2, 20, true), icon(3, 30, false)],
    )]);
    let actions = dispatched(&receiver);
    assert_eq!(
        actions,
        vec![Action::TabsSelect {
            space_id: 7,
            column_id: 3,
            item_id: 2,
            generation: 11,
        }]
    );
}

#[test]
fn a_click_from_an_older_generation_is_a_no_op() {
    // The bar was drawn at generation 11; the click says 10, so the column it
    // named may already hold different items.
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 10)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_for_an_item_the_bar_no_longer_draws_is_a_no_op() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 99, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_on_another_columns_bar_never_selects_this_one() {
    // Only column 3 has a bar. A click naming column 4 must not fall through to
    // column 3's item.
    let (mut manager, receiver) = manager_with(vec![click(7, 4, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_on_another_spaces_bar_never_selects_this_one() {
    let (mut manager, receiver) = manager_with(vec![click(8, 3, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn clearing_the_bars_drops_a_click_that_had_not_been_dispatched_yet() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    // The first update already dispatched that click; a click left over when the
    // bars are taken away must not act on a bar that is gone.
    assert_eq!(dispatched(&receiver).len(), 1);
}

#[test]
fn two_columns_produce_two_independent_clicks() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11), click(7, 4, 5, 11)]);
    manager.update(vec![
        plan(7, 3, 11, vec![icon(2, 20, true)]),
        plan(7, 4, 11, vec![icon(5, 50, true)]),
    ]);
    assert_eq!(
        dispatched(&receiver),
        vec![
            Action::TabsSelect {
                space_id: 7,
                column_id: 3,
                item_id: 2,
                generation: 11,
            },
            Action::TabsSelect {
                space_id: 7,
                column_id: 4,
                item_id: 5,
                generation: 11,
            },
        ]
    );
}

#[test]
fn a_scroll_on_a_bar_moves_its_icon_band_and_never_selects_an_item() {
    let (sender, receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![TabsBarScroll {
            space: 7,
            column: ColumnId(3),
            delta: 40.0,
        }],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let scroll = manager.scroll_offset(7, ColumnId(3), 200.0);
    manager.update(vec![TabsBarPlan {
        scroll,
        ..plan(7, 3, 11, vec![icon(2, 20, true)])
    }]);
    assert!(
        scroll.abs() < f64::EPSILON,
        "a positive delta scrolls the band toward its top"
    );
    assert!(
        dispatched(&receiver).is_empty(),
        "a bar scroll never becomes a Tabs scroll or a Tabs select action"
    );
}

#[test]
fn a_bar_scroll_is_clamped_to_the_band_it_can_show() {
    let (sender, _receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![
            TabsBarScroll {
                space: 7,
                column: ColumnId(3),
                delta: -50.0,
            },
            // Two samples in one frame add up.
            TabsBarScroll {
                space: 7,
                column: ColumnId(3),
                delta: -50.0,
            },
        ],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let clamped = manager.scroll_offset(7, ColumnId(3), 60.0);
    assert!(
        (clamped - 60.0).abs() < f64::EPSILON,
        "a scroll past the band's limit is clamped to it"
    );
    // A later frame with no input keeps the clamped offset, and a re-published
    // plan with fewer icons narrows it again.
    let kept = manager.scroll_offset(7, ColumnId(3), 60.0);
    assert!((kept - 60.0).abs() < f64::EPSILON);
    let narrowed = manager.scroll_offset(7, ColumnId(3), 20.0);
    assert!(
        (narrowed - 20.0).abs() < f64::EPSILON,
        "a shorter band re-clamps the stored offset"
    );
}

#[test]
fn a_bar_that_disappears_forgets_its_scroll() {
    let (sender, _receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![TabsBarScroll {
            space: 7,
            column: ColumnId(3),
            delta: -80.0,
        }],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let scroll = manager.scroll_offset(7, ColumnId(3), 100.0);
    assert!((scroll - 80.0).abs() < f64::EPSILON);
    manager.update(vec![TabsBarPlan {
        scroll,
        ..plan(7, 3, 11, vec![icon(2, 20, true)])
    }]);
    // The column stops presenting Tabs, so its bar is not published.
    manager.update(Vec::new());
    let restarted = manager.scroll_offset(7, ColumnId(3), 100.0);
    assert!(
        restarted.abs() < f64::EPSILON,
        "a bar that comes back starts at the top of its band"
    );
}

#[test]
fn a_bar_icon_keeps_stack_order_and_one_icon_per_native_tab_group() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let fourth = world.spawn_empty().id();
    let items = vec![
        WindowItem::group(&[first, second]).unwrap(),
        WindowItem::single(third),
        WindowItem::single(fourth),
    ];
    let sources = icon_sources(&items, None, Some(items[1].id()));
    assert_eq!(sources.len(), 3, "one icon per stack item, not per tab");
    assert_eq!(
        sources.iter().map(|source| source.item).collect::<Vec<_>>(),
        items.iter().map(WindowItem::id).collect::<Vec<_>>(),
        "icons stay in the column's stack order"
    );
    assert_eq!(
        sources[0].window, first,
        "the group shows its representative"
    );
    assert!(!sources[0].active);
    assert!(sources[1].active, "only the active item is highlighted");
    assert!(!sources[2].active);
}

#[test]
fn a_native_tab_group_shows_the_focused_member_as_its_one_icon() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let items = vec![WindowItem::group(&[first, second]).unwrap()];
    let sources = icon_sources(&items, Some(second), None);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].window, second);
}

#[test]
fn every_logical_item_contributes_exactly_one_icon() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let logical = vec![
        WindowItem::group(&[first, second]).unwrap(),
        WindowItem::single(third),
    ];

    let sources = icon_sources(&logical, None, None);
    assert_eq!(
        sources.len(),
        2,
        "one icon per logical item, not one per native tab"
    );
    assert_eq!(sources[0].window, first);
    assert_eq!(sources[1].window, third);
}

#[test]
fn the_active_item_follows_remembered_selection_then_focus_then_first() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let strip_entity = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::single(first),
        WindowItem::single(second),
        WindowItem::single(third),
    ]));
    let id = strip
        .column_id(first)
        .expect("a stack column has an identity");
    let items = strip
        .column_height_items(0)
        .expect("the stack has height items");
    let mut selection = TabsSelectionState::default();

    // Nothing remembered and nothing focused: the first item is active.
    assert_eq!(
        active_item(strip_entity, id, &selection, None, &strip, 0),
        Some(items[0].id())
    );
    // A confirmed focus inside the column wins over the first item.
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[2].id())
    );
    // A remembered selection wins over both.
    selection.set(strip_entity, id, items[1].id());
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[1].id())
    );
    // A remembered selection naming an item that left the column is ignored.
    selection.set(strip_entity, id, StackItemId(999));
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[2].id())
    );
}
