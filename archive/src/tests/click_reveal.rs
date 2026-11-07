//! A click owns reveal (ADR 0034).
//!
//! The user pointing at a column is reveal intent in its own right. It must not
//! wait for `FocusedMarker`, because a save sheet holds `AXFocusedWindow` for as
//! long as it is open and the focus request for the window underneath can never
//! be confirmed while it does. These tests drive the mouse input path directly
//! and assert what moved — and, for every refusal, that nothing moved.
//!
//! Two fixtures carry the whole file:
//!
//! * **Three tiled columns.** The harness tiles three 400pt columns on a 1024pt
//!   display, so the third column's slot is 800..1200: 224pt of it is on screen
//!   as a sliver and its slot is past the right edge. Clicking that sliver must
//!   close exactly that shortfall.
//! * **A native-only sheet.** A sheet is a real `WindowServer` surface with a
//!   window number and an owning process, but the application does not list it
//!   in `AXWindows` and the `WindowServer` does not count it as one of the Space's
//!   windows (`window_server_window = false`, unpublished, role `AXSheet`), so
//!   it is clickable while no Spool entity or layout member exists for it.

use bevy::prelude::*;

use super::*;
use crate::assert_focused;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{Bounds, Floating, FocusedMarker, StripOffset};
use crate::manager::{Origin, Size, Window};
use crate::platform::{Pid, WinID};

const SHEET_ID: WinID = 90;
const B_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

/// A point on screen that no tracked window covers with the two-column fixture:
/// it is past the second column's right edge and inside the sheet's frame.
fn sheet_click_point() -> Origin {
    Origin::new(900, 150)
}

/// A sheet frame that covers [`sheet_click_point`] and no tracked window.
fn sheet_frame() -> IRect {
    IRect::from_corners(IVec2::new(820, 20), IVec2::new(1220, 300))
}

/// Takes the test application out of the frontmost slot.
///
/// A sheet click observes an untracked focus anchor, and the application then
/// re-reports its own focused window; that re-confirmation legitimately runs the
/// focus-driven reveal (`ensure_focused_column_visible`). These tests ask what
/// the *click* did, so the focus path is removed from the experiment rather than
/// credited to, or blamed on, the click path.
fn background_app(harness: &mut TestHarness) {
    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.is_frontmost = false);
}

fn settled(count: i32) -> TestHarness {
    let mut harness = TestHarness::new().with_windows(count);
    harness.pump_frames(15);
    harness
}

fn strip_entity_for(harness: &mut TestHarness, workspace: WorkspaceId) -> Entity {
    harness
        .world()
        .query::<(Entity, &LayoutStrip)>()
        .iter(harness.world())
        .find(|(_, strip)| strip.id() == workspace)
        .map(|(entity, _)| entity)
        .expect("the Space has a strip")
}

fn strip_offset(harness: &mut TestHarness, workspace: WorkspaceId) -> Origin {
    let strip_entity = strip_entity_for(harness, workspace);
    harness
        .world()
        .get::<StripOffset>(strip_entity)
        .expect("the strip retains an offset")
        .0
}

/// Hides `width` points of the first column past the left edge, which is the
/// shortfall a reveal of that column has to close.
fn hide_first_column(harness: &mut TestHarness, width: i32) {
    let strip_entity = strip_entity_for(harness, TEST_WORKSPACE_ID);
    harness
        .world()
        .entity_mut(strip_entity)
        .insert(StripOffset(Origin::new(-width, TEST_MENUBAR_HEIGHT)));
}

/// The offset that puts a `width`-wide column at layout `layout_x` fully inside
/// the viewport, moving it only by the shortfall against the nearest edge.
fn revealed_offset(layout_x: i32, width: i32, current: Origin) -> Origin {
    let candidate = layout_x + current.x;
    let clamped = candidate.clamp(0, TEST_DISPLAY_WIDTH - width);
    Origin::new(clamped - layout_x, current.y)
}

/// Clicks `point` and lets the input path settle.
fn click_at(harness: &mut TestHarness, point: Origin) {
    harness.mock_state.simulate_click(point);
    harness.pump_frames(3);
}

fn column_size(harness: &mut TestHarness, id: WinID) -> Size {
    let entity = find_window_entity(id, harness.world());
    harness
        .world()
        .get::<Bounds>(entity)
        .expect("a tiled window has a desired size")
        .0
}

/// Every tracked window id, in a stable order.
fn tracked_ids(harness: &mut TestHarness) -> Vec<WinID> {
    let mut ids = harness
        .world()
        .query::<&Window>()
        .iter(harness.world())
        .map(|window| window.id())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

/// The entity carrying window `id`, if one exists.
fn entity_of(harness: &mut TestHarness, id: WinID) -> Option<Entity> {
    harness
        .world()
        .query::<(Entity, &Window)>()
        .iter(harness.world())
        .find(|(_, window)| window.id() == id)
        .map(|(entity, _)| entity)
}

/// Spawns a native-only sheet surface owned by `pid` and associated with
/// `parents`, the windows whose association lists name it.
fn sheet(harness: &mut TestHarness, pid: Pid, parents: &[WinID]) {
    drop(
        harness
            .mock_state
            .spawn_window(pid, TEST_WORKSPACE_ID, SHEET_ID, sheet_frame()),
    );
    harness.mock_state.update_window(SHEET_ID, |window| {
        window.role = "AXSheet".to_string();
        window.subrole = "AXSheet".to_string();
        window.published = false;
        window.window_server_window = false;
    });
    for parent in parents {
        harness
            .mock_state
            .set_associated_windows(*parent, vec![SHEET_ID]);
    }
}

/// The fix: clicking a tiled window's sliver reveals its column even though the
/// focus request for that window can never be confirmed.
#[test]
fn clicking_a_tiled_sliver_reveals_its_column_without_confirmed_focus() {
    let mut harness = settled(3);
    assert_focused!(harness.world(), 0);
    // Stands in for the sheet holding `AXFocusedWindow`: the focus write fails,
    // so no confirmation can follow this click.
    harness.mock_state.fail_focus_requests(true);
    let width = column_size(&mut harness, 2).x;
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);
    assert_eq!(
        before,
        Origin::new(0, TEST_MENUBAR_HEIGHT),
        "fixture: the third column's slot is past the right edge"
    );

    click_at(&mut harness, Origin::new(900, 100));

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        revealed_offset(800, width, before),
        "the clicked column comes fully into view without a confirmed focus"
    );
    assert_focused!(harness.world(), 0);
    assert_eq!(
        harness
            .world()
            .resource::<FocusCoordinator>()
            .snapshot()
            .confirmed_window_id(),
        Some(0),
        "revealing a window must not forge a focus confirmation"
    );
}

/// The click's own focus request is unchanged and stays exactly one.
#[test]
fn clicking_a_tiled_window_keeps_exactly_one_focus_request() {
    let mut harness = settled(3);
    harness.mock_state.take_focus_requests();

    click_at(&mut harness, Origin::new(900, 100));

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![2],
        "the reveal must not introduce a second focus request"
    );
}

/// A click never moves a window that is already fully visible.
#[test]
fn clicking_a_fully_visible_tiled_window_does_not_move_the_strip() {
    let mut harness = settled(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, Origin::new(100, 100));

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "a fully visible column has no shortfall to close"
    );
}

/// Clicking a floating window is not reveal intent for any tiled column.
#[test]
fn clicking_a_floating_window_does_not_reveal_a_tiled_column() {
    let mut harness = settled(3);
    let floating = find_window_entity(2, harness.world());
    let strip_entity = strip_entity_for(&mut harness, TEST_WORKSPACE_ID);
    {
        let mut strip = harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .expect("the Space has a strip");
        strip.remove(floating);
    }
    harness.world().entity_mut(floating).insert(Floating);
    harness.pump_frames(5);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, Origin::new(900, 100));

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "a floating window has no column to reveal"
    );
}

/// A sheet click is reveal intent for the tracked window that owns the sheet.
#[test]
fn a_sheet_click_reveals_its_tracked_parent() {
    let mut harness = settled(2);
    background_app(&mut harness);
    let width = column_size(&mut harness, 0).x;
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID, &[0]);
    harness.pump_frames(3);
    let windows_before = tracked_ids(&mut harness);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        revealed_offset(0, width, before),
        "the parent column is what comes into view"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        windows_before,
        "the sheet must never become a tracked window"
    );
    assert!(
        entity_of(&mut harness, SHEET_ID).is_none(),
        "and no entity is created for the sheet, so it can hold no layout slot"
    );
}

/// The click still reaches the coordinator as an untracked observation: a sheet
/// really is not a tracked window, and the reveal does not claim it is one.
#[test]
fn a_sheet_click_is_still_an_untracked_focus_observation() {
    let mut harness = settled(2);
    background_app(&mut harness);
    sheet(&mut harness, TEST_PROCESS_ID, &[0]);
    harness.pump_frames(3);

    click_at(&mut harness, sheet_click_point());

    let parent = find_window_entity(0, harness.world());
    assert!(
        harness.world().get::<FocusedMarker>(parent).is_none(),
        "the sheet's click is not the parent window's confirmation"
    );
    assert!(
        harness
            .world()
            .resource::<FocusCoordinator>()
            .snapshot()
            .confirmed_window_id()
            .is_none(),
        "a click on a surface that is not a window leaves the confirmed focus empty"
    );
}

/// A surface owned by another process is never attributed to this one's window.
#[test]
fn a_sheet_in_another_process_does_not_reveal() {
    let mut harness = settled(2);
    background_app(&mut harness);
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID + 1, &[0]);
    harness.pump_frames(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "an association across processes is not evidence of ownership"
    );
}

/// A sheet whose parent is floating has no column to reveal.
#[test]
fn a_sheet_with_a_floating_parent_does_not_reveal() {
    let mut harness = settled(2);
    background_app(&mut harness);
    let floating = find_window_entity(0, harness.world());
    let strip_entity = strip_entity_for(&mut harness, TEST_WORKSPACE_ID);
    {
        let mut strip = harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .expect("the Space has a strip");
        strip.remove(floating);
    }
    harness.world().entity_mut(floating).insert(Floating);
    harness.pump_frames(5);
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID, &[0]);
    harness.pump_frames(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "only a tiled parent has a column to reveal"
    );
}

/// A parent in a Space the user is not looking at must not move that Space.
#[test]
fn a_sheet_with_a_parent_in_another_space_does_not_reveal() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, B_WORKSPACE_ID],
        )
        .with_windows(2)
        .with_workspace_window(20, B_WORKSPACE_ID, |_| {});
    harness.pump_frames(15);
    background_app(&mut harness);
    let b_strip = strip_entity_for(&mut harness, B_WORKSPACE_ID);
    harness
        .world()
        .entity_mut(b_strip)
        .insert(StripOffset(Origin::new(-200, TEST_MENUBAR_HEIGHT)));
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID, &[20]);
    harness.pump_frames(3);
    let active_before = strip_offset(&mut harness, TEST_WORKSPACE_ID);
    let other_before = strip_offset(&mut harness, B_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, B_WORKSPACE_ID),
        other_before,
        "a hidden Space's strip must not move"
    );
    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        active_before,
        "and the active Space must not move on its behalf"
    );
}

/// Two tracked windows claiming one surface is ambiguous, so nothing moves.
#[test]
fn a_sheet_claimed_by_two_windows_does_not_reveal() {
    let mut harness = settled(2);
    background_app(&mut harness);
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID, &[0, 1]);
    harness.pump_frames(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "an ambiguous owner is not evidence for either column"
    );
}

/// Without an owning process the surface cannot be attributed at all.
#[test]
fn a_sheet_with_an_unreadable_owner_does_not_reveal() {
    let mut harness = settled(2);
    background_app(&mut harness);
    hide_first_column(&mut harness, 200);
    sheet(&mut harness, TEST_PROCESS_ID, &[0]);
    harness
        .mock_state
        .set_window_server_inventory_available(false);
    harness.pump_frames(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "an unreadable owner is unknown evidence, not a guess"
    );
}

/// An untracked surface that no window claims leaves the click as it is today.
#[test]
fn an_unclaimed_surface_click_changes_nothing() {
    let mut harness = settled(2);
    background_app(&mut harness);
    hide_first_column(&mut harness, 200);
    drop(harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        SHEET_ID,
        sheet_frame(),
    ));
    harness.mock_state.update_window(SHEET_ID, |window| {
        window.published = false;
        window.window_server_window = false;
    });
    harness.pump_frames(3);
    let before = strip_offset(&mut harness, TEST_WORKSPACE_ID);

    click_at(&mut harness, sheet_click_point());

    assert_eq!(
        strip_offset(&mut harness, TEST_WORKSPACE_ID),
        before,
        "nothing is evidenced, so nothing moves"
    );
    assert!(
        entity_of(&mut harness, SHEET_ID).is_none(),
        "and no entity is created for it"
    );
}
