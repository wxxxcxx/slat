//! Where a window that enters a Space's strip lands.
//!
//! The rule: an arriving window opens a brand-new column directly after the
//! whole column that held focus before it arrived, and appends to the last column
//! when nothing anchors it. The arriving window is never its own anchor, even
//! though macOS usually focuses it before Spool places it.

use bevy::math::IRect;
use bevy::prelude::*;
use std::collections::HashMap;

use crate::assert_focused;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{Floating, FocusedMarker, Initializing, RetileWindow, SpawnWindowTrigger};
use crate::manager::Window;
use crate::platform::{WinID, WorkspaceId};

use super::*;

/// The window ids of one Space's strip, one inner vector per column, in column
/// order. A Stack or a Native Tab group is one inner vector with several ids.
fn columns(harness: &mut TestHarness, workspace: WorkspaceId) -> Vec<Vec<WinID>> {
    let world = harness.world();
    let members = {
        let mut strips = world.query::<&LayoutStrip>();
        strips
            .iter(world)
            .find(|strip| strip.id() == workspace)
            .map(|strip| {
                strip
                    .columns()
                    .map(|column| column.window_iter().collect::<Vec<Entity>>())
                    .collect::<Vec<_>>()
            })
            .expect("the Space has a strip")
    };
    let mut windows = world.query::<(&Window, Entity)>();
    let ids = windows
        .iter(world)
        .map(|(window, entity)| (entity, window.id()))
        .collect::<HashMap<_, _>>();
    members
        .into_iter()
        .map(|column| column.into_iter().map(|entity| ids[&entity]).collect())
        .collect()
}

/// Startup windows, pumped until `finish_setup` has published them and removed
/// `Initializing` — which is when the live placement rule starts to apply.
fn started(count: i32) -> TestHarness {
    let mut harness = TestHarness::new().with_windows(count);
    harness.pump_frames(10);
    assert!(
        !harness.world().contains_resource::<Initializing>(),
        "precondition: startup finished"
    );
    harness
}

fn focus(harness: &mut TestHarness, id: WinID) {
    harness.mock_state.focus_window(id);
    harness.pump_frames(5);
}

/// One window arrives on the test Space and macOS focuses it — what a `⌘N` in
/// the front application looks like to Spool.
fn arrive_focused(harness: &mut TestHarness, id: WinID) -> Entity {
    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        id,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness.mock_state.focus_window(id);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(5);
    find_window_entity(id, harness.world())
}

/// One window arrives while focus stays where it was.
fn arrive(harness: &mut TestHarness, id: WinID) -> Entity {
    let window = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        id,
        IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
    );
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![window]));
    harness.pump_frames(5);
    find_window_entity(id, harness.world())
}

/// A window that floats: out of the strip, marked `Floating`.
fn float(harness: &mut TestHarness, id: WinID) -> Entity {
    let entity = find_window_entity(id, harness.world());
    let world = harness.world();
    for mut strip in world.query::<&mut LayoutStrip>().iter_mut(world) {
        strip.remove(entity);
    }
    world.entity_mut(entity).insert(Floating);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    entity
}

fn edit_strip(harness: &mut TestHarness, edit: impl FnOnce(&mut LayoutStrip)) {
    let world = harness.world();
    let mut edit = Some(edit);
    let mut strips = world.query::<&mut LayoutStrip>();
    for mut strip in strips.iter_mut(world) {
        if strip.id() == TEST_WORKSPACE_ID
            && let Some(edit) = edit.take()
        {
            edit(&mut strip);
        }
    }
    assert!(edit.is_none(), "the test Space has a strip to edit");
}

// ---------------------------------------------------------------------------
// Placement behind the focused column
// ---------------------------------------------------------------------------

/// Focus on the first column: the arrival takes the second column and the rest
/// shift right by one.
#[test]
fn an_arrival_lands_second_when_the_first_column_is_focused() {
    let mut harness = started(3);
    focus(&mut harness, 0);
    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2]],
        "precondition"
    );

    let arriving = arrive_focused(&mut harness, 3);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![3], vec![1], vec![2]],
        "the arrival opens a column directly after the focused column, and the \
         column that was second moves right"
    );
    assert_focused!(harness.world(), 3);
    assert!(
        harness.world().get::<Floating>(arriving).is_none(),
        "an anchored arrival is still a tiled window"
    );
}

/// Focus in the middle: the arrival follows it and only the neighbour right of it
/// moves.
#[test]
fn an_arrival_lands_behind_the_focused_middle_column() {
    let mut harness = started(3);
    focus(&mut harness, 1);

    arrive_focused(&mut harness, 3);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![3], vec![2]],
        "the neighbour right of the focused column moves right"
    );
}

/// Focus on the last column: the arrival is still last, so this case is unchanged
/// from the previous rule.
#[test]
fn an_arrival_lands_last_when_the_last_column_is_focused() {
    let mut harness = started(3);
    focus(&mut harness, 2);

    arrive_focused(&mut harness, 3);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2], vec![3]],
        "nothing follows the last column"
    );
}

/// An arrival that is not yet focused anchors on the window that is, which is the
/// same column either way.
#[test]
fn an_arrival_anchors_on_the_current_focus_before_macos_moves_it() {
    let mut harness = started(3);
    focus(&mut harness, 0);

    arrive(&mut harness, 3);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![3], vec![1], vec![2]],
        "the arrival anchors on the focused column, not on itself and not last"
    );
}

// ---------------------------------------------------------------------------
// Stacks and Native Tabs: the anchor is the whole column
// ---------------------------------------------------------------------------

/// Focus on a Stack's middle item anchors the whole column: the arrival opens a
/// new column after every member, and the Stack keeps its members and order.
#[test]
fn an_arrival_lands_after_the_whole_stacked_column() {
    let mut harness = started(3);
    let stacked = find_window_entity(1, harness.world());
    edit_strip(&mut harness, |strip| {
        assert!(strip.stack(stacked).expect("stack the neighbours"));
    });
    harness.pump_frames(5);
    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0, 1], vec![2]],
        "precondition: the first column is a Stack of two items"
    );
    let revision = {
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        strips
            .iter(world)
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .map(LayoutStrip::structure_revision)
            .expect("strip")
    };

    focus(&mut harness, 1);
    arrive_focused(&mut harness, 3);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0, 1], vec![3], vec![2]],
        "a focused stack item anchors the whole column, not the item's slot"
    );
    let world = harness.world();
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .expect("strip");
    let stacked_column = strip.columns().next().expect("the stacked column");
    assert_eq!(
        stacked_column.items().len(),
        2,
        "the stacked column keeps both stack items"
    );
    assert_eq!(
        stacked_column.window_iter().count(),
        2,
        "the stacked column keeps both window members"
    );
    assert!(
        strip.structure_revision() > revision,
        "the insertion is a structure change and moves the revision"
    );
}

/// Focus on a Native Tab backing member anchors the whole column: the arrival
/// follows the tab group, and the group keeps both backing windows.
#[test]
fn an_arrival_lands_after_the_whole_native_tab_column() {
    let mut harness = started(3);
    let members = [
        find_window_entity(1, harness.world()),
        find_window_entity(2, harness.world()),
    ];
    edit_strip(&mut harness, |strip| strip.append_tab_group(&members));
    harness.pump_frames(5);
    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1, 2]],
        "precondition: one column backed by both tab members"
    );

    focus(&mut harness, 2);
    arrive_focused(&mut harness, 3);

    let after = columns(&mut harness, TEST_WORKSPACE_ID);
    assert_eq!(
        after.len(),
        3,
        "the arrival opens one more column: {after:?}"
    );
    assert_eq!(
        after[0],
        vec![0],
        "the column left of the group is untouched"
    );
    assert_eq!(
        after[2],
        vec![3],
        "the arrival sits after the whole tab column"
    );
    let mut group = after[1].clone();
    group.sort_unstable();
    assert_eq!(
        group,
        vec![1, 2],
        "the tab column keeps both backing windows (selection order may follow \
         the focused member)"
    );
}

// ---------------------------------------------------------------------------
// No usable anchor: append to the last column
// ---------------------------------------------------------------------------

/// No focused window at all appends.
#[test]
fn an_arrival_appends_without_any_focused_window() {
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);

    arrive(&mut harness, 2);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2]],
        "with no focus there is nothing to anchor on"
    );
}

/// A focused floating window holds no column, so it cannot anchor an insertion.
#[test]
fn an_arrival_appends_when_the_focused_window_floats() {
    let mut harness = started(2);
    float(&mut harness, 1);
    focus(&mut harness, 1);
    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0]],
        "precondition: the floating window holds no column"
    );

    arrive_focused(&mut harness, 2);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![2]],
        "a floating focus holds no column to sit behind, so the arrival appends"
    );
}

/// A focused window that belongs to another Space is not a column of this strip.
#[test]
fn an_arrival_appends_when_the_focused_window_is_in_another_space() {
    let mut harness = TestHarness::new()
        .with_display(
            EXT_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH * 2,
                TEST_DISPLAY_HEIGHT,
            ),
            vec![EXT_WORKSPACE_ID],
        )
        .with_windows(2)
        .with_workspace_window(9, EXT_WORKSPACE_ID, |_| {});
    harness.pump_frames(20);

    focus(&mut harness, 9);
    arrive_focused(&mut harness, 2);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2]],
        "an anchor in another Space is not a column of this strip"
    );
}

// ---------------------------------------------------------------------------
// Batches
// ---------------------------------------------------------------------------

/// Startup restores a whole batch: those windows keep discovery order even though
/// the live focus moves while they are placed.
#[test]
fn a_startup_batch_keeps_its_discovery_order() {
    let mut harness = TestHarness::new().with_windows(4);
    harness.pump_frames(10);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2], vec![3]],
        "startup windows append in discovery order"
    );
}

/// A batch placed while the app is still initializing ignores the live focus.
#[test]
fn an_initializing_batch_appends_in_batch_order() {
    let mut harness = started(2);
    focus(&mut harness, 1);
    harness.world().insert_resource(Initializing);

    let windows = [2, 3]
        .map(|id| {
            harness.mock_state.spawn_window(
                TEST_PROCESS_ID,
                TEST_WORKSPACE_ID,
                id,
                IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
            )
        })
        .into_iter()
        .collect::<Vec<_>>();
    harness.world().trigger(SpawnWindowTrigger::new(windows));
    harness.pump_frames(5);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1], vec![2], vec![3]],
        "an initializing batch appends instead of following the focus"
    );
}

/// A batch placed after startup keeps the batch's own order: the first arrival
/// sits behind the focused column and the second follows the first, never in front
/// of it.
#[test]
fn a_batch_of_arrivals_keeps_the_order_the_system_created_them_in() {
    let mut harness = started(2);
    focus(&mut harness, 0);

    let windows = [2, 3]
        .map(|id| {
            harness.mock_state.spawn_window(
                TEST_PROCESS_ID,
                TEST_WORKSPACE_ID,
                id,
                IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
            )
        })
        .into_iter()
        .collect::<Vec<_>>();
    harness.world().trigger(SpawnWindowTrigger::new(windows));
    harness.pump_frames(5);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![2], vec![3], vec![1]],
        "the earlier arrival stays in front of the later one"
    );
}

/// A retiled window is already the focus when it re-enters the strip, so it has
/// no displaced window to sit behind: it appends.
#[test]
fn a_retiled_focused_window_appends() {
    let mut harness = started(2);
    float(&mut harness, 1);
    focus(&mut harness, 1);

    let entity = find_window_entity(1, harness.world());
    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(10);

    assert_eq!(
        columns(&mut harness, TEST_WORKSPACE_ID),
        vec![vec![0], vec![1]],
        "the retiled window is the focus, so nothing was displaced: it appends"
    );
}

// ---------------------------------------------------------------------------
// A fresh column keeps the intent and reveal behaviour of the old placement
// ---------------------------------------------------------------------------

/// The anchored column is a brand-new column: fresh identity, the default width
/// intent, and the focused-and-revealed arrival.
#[test]
fn an_anchored_arrival_opens_a_fresh_column_with_default_intent() {
    let mut harness = started(2);
    focus(&mut harness, 0);
    let first_column = {
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        let strip = strips
            .iter(world)
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .expect("strip");
        strip.column_state(0).expect("column").clone()
    };

    arrive_focused(&mut harness, 2);

    let world = harness.world();
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .expect("strip");
    let anchored = strip.column_state(1).expect("the anchored column");
    assert_ne!(
        anchored.id, first_column.id,
        "the arrival opens a new column identity instead of joining one"
    );
    assert_eq!(
        anchored.width, first_column.width,
        "the anchored column starts from the same default width intent an appended \
         column starts from"
    );
    assert_focused!(world, 2);
}

/// The arrival is revealed: the strip scrolls so the new column is on screen,
/// exactly as an appended arrival was. There is no second focus: the arrival is
/// the focused window and the reveal follows from that.
#[test]
fn an_anchored_arrival_is_scrolled_into_view_once() {
    let mut harness = started(4);
    focus(&mut harness, 0);

    let arriving = arrive_focused(&mut harness, 4);

    let frame = harness
        .world()
        .get::<Window>(arriving)
        .expect("the arrival is a window")
        .cached_frame();
    assert!(
        frame.max.x > 0 && frame.min.x < TEST_DISPLAY_WIDTH,
        "the arrival must be on screen after the strip scrolls, got {frame:?}"
    );
    assert_focused!(harness.world(), 4);
    let focused = {
        let world = harness.world();
        let mut query = world.query_filtered::<Entity, With<FocusedMarker>>();
        query.iter(world).count()
    };
    assert_eq!(
        focused, 1,
        "exactly one focused window: the reveal adds no second focus"
    );
}
