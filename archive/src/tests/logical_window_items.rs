//! The upper layout model sees ordered logical window items only.
//!
//! One native window and one App-owned native tab group are the same kind of
//! entry: a single item. These tests pin that equivalence, and pin the rule that
//! switching a native tab changes only the item's current facts.

use bevy::prelude::*;
use spool_shared_types::windowset::ColumnKind;

use crate::ecs::column_tabs_presentation::TabsSelectionState;
use crate::ecs::layout::{Column, LayoutStrip, WidthIntent, WindowItem, representative_member};
use bevy::math::IRect;

const VIEWPORT: i32 = 800;

fn strip_of(columns: Vec<Column>) -> LayoutStrip {
    let mut strip = LayoutStrip::new(1);
    strip.set_width_context(Some(1200), WidthIntent::ViewportRatio(0.5));
    for column in columns {
        strip.append_column(column);
    }
    strip
}

fn structure(strip: &LayoutStrip) -> Vec<Vec<Vec<Entity>>> {
    strip.columns().map(Column::member_groups).collect()
}

/// Backing membership per item as order-insensitive sets: selecting a different
/// native tab may reorder the item's members, but never its membership.
fn member_sets(strip: &LayoutStrip) -> Vec<Vec<u64>> {
    strip
        .columns()
        .flat_map(Column::items)
        .map(|item| {
            let mut bits = item
                .members()
                .iter()
                .map(|entity| entity.to_bits())
                .collect::<Vec<_>>();
            bits.sort_unstable();
            bits
        })
        .collect()
}

fn item_ids(strip: &LayoutStrip) -> Vec<u64> {
    strip
        .columns()
        .flat_map(|column| column.items().iter().map(|item| item.id().0))
        .collect()
}

#[test]
fn a_single_window_and_a_one_member_item_behave_identically() {
    let mut world = World::new();
    let window = world.spawn_empty().id();
    let plain = strip_of(vec![Column::single(window)]);
    let item = strip_of(vec![Column::of_items(vec![
        WindowItem::group(&[window]).expect("one member is an item"),
    ])]);

    assert_eq!(structure(&plain), structure(&item));
    assert_eq!(plain.len(), 1);
    assert_eq!(item.len(), 1);
    assert_eq!(plain.get(0).unwrap().len(), 1);
    assert_eq!(item.get(0).unwrap().len(), 1);
    assert_eq!(
        plain.get(0).unwrap().representative(None),
        item.get(0).unwrap().representative(None)
    );
    assert!(!plain.tabbed(window));
    assert!(!item.tabbed(window));
    assert!(!plain.is_inactive_tab(window, None));
    assert!(!item.is_inactive_tab(window, None));
    assert_eq!(plain.get(0).unwrap().kind(), item.get(0).unwrap().kind());
    assert_eq!(plain.get(0).unwrap().kind(), ColumnKind::Single);
    assert_eq!(plain.all_windows(), item.all_windows());
    assert_eq!(
        plain.all_columns(None),
        item.all_columns(None),
        "focus/raise resolves the same representative"
    );
}

#[test]
fn switching_the_native_tab_changes_facts_only() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let other = world.spawn_empty().id();
    let mut strip = strip_of(vec![
        Column::of_items(vec![
            WindowItem::group(&[a, b]).expect("two members are one item"),
            WindowItem::single(other),
        ]),
        Column::single(world.spawn_empty().id()),
    ]);
    let column = strip.column_id(a).expect("tab item has a column");
    strip
        .set_width_intent(column, WidthIntent::Absolute(900.0))
        .expect("fixture width intent");
    let mut selection = TabsSelectionState::default();
    let item = strip.column_height_items(0).unwrap()[0].id();
    assert!(selection.set(Entity::PLACEHOLDER, column, item));

    let before = member_sets(&strip);
    let ids_before = item_ids(&strip);
    let width_before = strip.column_state(0).unwrap().width;
    let representative_before = strip.get(0).unwrap().items()[0].representative(None);
    assert_eq!(representative_before, Some(a));
    assert_eq!(strip.get(0).unwrap().items()[0].members(), [a, b]);

    // The confirmed native tab switches to B.
    assert!(strip.sync_selection_memory(Some(b)));

    assert_eq!(member_sets(&strip), before, "item membership holds");
    assert_eq!(item_ids(&strip), ids_before, "item identity holds");
    assert_eq!(strip.len(), 2, "no new column");
    assert_eq!(strip.get(0).unwrap().items().len(), 2, "no new item");
    assert_eq!(
        strip.column_state(0).unwrap().width,
        width_before,
        "width intent holds"
    );
    assert_eq!(
        strip.get(0).unwrap().items()[0].representative(None),
        Some(b)
    );
    assert_eq!(
        strip.get(0).unwrap().items()[0].id().0,
        ids_before[0],
        "the item keeps its identity across the switch"
    );
    assert_eq!(
        selection.get(Entity::PLACEHOLDER, column),
        Some(item),
        "Column Tabs selection holds"
    );
    assert!(strip.tabbed(b));
    assert!(strip.is_inactive_tab(a, None));
    assert!(!strip.is_inactive_tab(b, None));
}

#[test]
fn a_dormant_tab_never_represents_the_item() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let strip = strip_of(vec![Column::of_items(vec![
        WindowItem::group(&[a, b]).expect("tab group"),
    ])]);

    assert_eq!(strip.get(0).unwrap().representative(None), Some(a));
    assert_eq!(
        strip.get(0).unwrap().items()[0].representative(Some(b)),
        Some(b),
        "a confirmed member is the visible surface"
    );
    assert_eq!(representative_member(&[a, b], Some(b)), Some(b));
    assert_eq!(representative_member(&[a, b], None), Some(a));
    assert_eq!(representative_member(&[], None), None);
    assert_eq!(strip.all_columns(None), vec![a]);
}

#[test]
fn a_native_tab_group_is_one_item_not_a_column_mode() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let single = Column::single(a);
    let group = Column::of_items(vec![WindowItem::group(&[a, b]).expect("tab group")]);

    assert_eq!(single.kind(), ColumnKind::Single);
    assert_eq!(
        group.kind(),
        ColumnKind::Single,
        "one item is a one-item column however it is backed"
    );
    assert_eq!(group.window_iter().count(), 2);
    assert_eq!(group.position_of(a), Some(0));
    assert_eq!(group.position_of(b), Some(0));
}

#[test]
fn relative_positions_treat_single_windows_and_items_alike() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let base = strip_of(vec![Column::single(first)]);
    let mut as_items = strip_of(vec![Column::of_items(vec![
        WindowItem::group(&[first]).expect("one member"),
        WindowItem::group(&[second]).expect("one member"),
    ])]);
    let column = as_items.column_id(first).expect("column");
    as_items
        .set_width_intent(column, WidthIntent::Absolute(600.0))
        .expect("fixture width");
    let frame = |_entity| Some(IRect::new(0, 0, 600, VIEWPORT));

    let single_column = base
        .fixture_relative_positions(VIEWPORT, &frame)
        .collect::<Vec<_>>();
    let two_items = as_items
        .fixture_relative_positions(VIEWPORT, &frame)
        .collect::<Vec<_>>();
    assert_eq!(single_column.len(), 1);
    assert_eq!(two_items.len(), 2);
    assert_eq!(two_items[0].1.min.x, single_column[0].1.min.x);
    assert_eq!(two_items[0].1.width(), single_column[0].1.width());
}
