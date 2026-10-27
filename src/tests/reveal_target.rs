//! One reveal, one target.
//!
//! A strip animation is driven by one state (`StripOffset`) that several passes
//! may write. The bug these tests pin is not "the same pass wrote twice" — a
//! repeated write of the same target is idempotent — but two passes deriving
//! **different** targets for one intent: the structural reveal on the frame a
//! Space becomes active (it reads the previous Space's focus), and a reveal that
//! aims at a column the render has not published yet (its x rests on an
//! observed-width fallback that the first ready width moves).
//!
//! So the assertions are about *how many targets* one settled layout produces,
//! not about animation timing: an activation frame writes nothing, a blocked
//! width writes nothing, and the pass that runs after the width and the focus
//! have both landed writes the final target exactly once.

use bevy::ecs::change_detection::DetectChangesMut as _;
use bevy::prelude::*;

use crate::ecs::layout::{LayoutStrip, WidthIntent, scroll_strip_after_layout_change};
use crate::ecs::{
    ActiveWorkspaceMarker, FocusedMarker, NativeWindowSizeRange, ObservedWindowFrame,
    RepositionMarker, StripOffset,
};
use crate::manager::Origin;
use crate::platform::WinID;
use crate::position::PositionMode;
use crate::tests::*;

/// A second Space on the test display, never the visible one in the fixtures
/// unless a test activates it.
const OTHER_SPACE: WorkspaceId = TEST_WORKSPACE_ID + 1;
/// A window that lives in [`OTHER_SPACE`], far from the ids the harness hands
/// out for the visible Space.
const OTHER_SPACE_WINDOW: WinID = 500;
/// Three of these columns overflow the test display, so the third one needs a
/// reveal rather than being visible where the strip already rests.
const COLUMN_WIDTH: f64 = 500.0;

fn display_bounds() -> IRect {
    IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT)
}

fn strip_entity(world: &mut World, space: WorkspaceId) -> Entity {
    world
        .query::<(Entity, &LayoutStrip)>()
        .iter(world)
        .find_map(|(entity, strip)| (strip.id() == space).then_some(entity))
        .unwrap_or_else(|| panic!("no strip for Space {space}"))
}

fn strip_offset(world: &mut World, strip: Entity) -> Origin {
    world.get::<StripOffset>(strip).expect("strip offset").0
}

/// Sets the strip's retained offset without publishing a reposition, so a test
/// can tell what a single pass of the system under test adds.
fn set_offset(world: &mut World, strip: Entity, offset: Origin) {
    world.entity_mut(strip).insert(StripOffset(offset));
    world.entity_mut(strip).remove::<RepositionMarker>();
}

/// Two Spaces on the test display, three windows in the visible one and one in
/// the other. Settled, so each Space has a retained strip and a real layout.
fn two_space_harness() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            display_bounds(),
            vec![TEST_WORKSPACE_ID, OTHER_SPACE],
        )
        .with_windows(3)
        .with_workspace_window(OTHER_SPACE_WINDOW, OTHER_SPACE, |_| {});
    harness.pump_frames(30);
    harness
}

/// Marks `strip` as both structurally changed and newly active in this tick,
/// which is the state `reconcile_native_spaces` leaves behind when a Space comes
/// back to the display.
fn stage_space_activation(world: &mut World, strip: Entity) {
    world.entity_mut(strip).remove::<ActiveWorkspaceMarker>();
    world.entity_mut(strip).insert(ActiveWorkspaceMarker);
    // The arrival also carries a structural change of its own: a retained
    // column releasing its hold is enough to make the strip dirty.
    world
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_changed();
}

/// Locks every column to a real point width so the projection is ready without
/// consulting a viewport ratio. Column `excluded` is given a ratio intent
/// instead, which only resolves while the strip's viewport is known — that is
/// how [`block_column_width_intent`] withholds exactly one column.
fn pin_column_widths(world: &mut World, strip: Entity, excluded: Option<usize>) {
    let mut layout = world.get_mut::<LayoutStrip>(strip).expect("strip");
    let ids = (0..layout.len())
        .map(|index| layout.column_state(index).expect("column state").id)
        .collect::<Vec<_>>();
    let inherited = WidthIntent::Absolute(COLUMN_WIDTH);
    for (index, id) in ids.iter().enumerate() {
        let intent = if excluded == Some(index) {
            WidthIntent::ViewportRatio(0.33)
        } else {
            WidthIntent::Absolute(COLUMN_WIDTH)
        };
        layout.set_width_intent(*id, intent).expect("width intent");
    }
    layout.set_width_context(Some(TEST_DISPLAY_WIDTH), inherited);
}

/// Withholds one column's width by taking the strip's viewport away from it: an
/// unresolved ratio intent is exactly the `width_ready == false` state the
/// render refuses to publish.
fn block_column_width_intent(world: &mut World, strip: Entity, blocked: usize) {
    pin_column_widths(world, strip, Some(blocked));
    world
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_width_context(None, WidthIntent::Absolute(COLUMN_WIDTH));
}

#[test]
fn an_activation_frame_writes_no_offset_and_queues_no_reposition() {
    let mut harness = two_space_harness();
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let world = harness.world();
    let system = world.register_system(scroll_strip_after_layout_change);
    // Prime the system so `is_added()` has a run to measure against: a freshly
    // registered system is skipped by its `Populated` parameters until a strip
    // actually changes, and a first run would treat the pre-existing marker as
    // newly added.
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    world.entity_mut(a).remove::<RepositionMarker>();

    // An offset a clamp would certainly move: the structural reveal's clamp
    // branch is the one a stale focus reaches, and it must not run here either.
    let out_of_range = Origin::new(-5000, 20);
    set_offset(world, a, out_of_range);
    stage_space_activation(world, a);
    world.run_system(system).expect("the system runs");

    assert_eq!(
        strip_offset(world, a),
        out_of_range,
        "the frame a Space becomes active may not write an offset"
    );
    assert!(
        world.get::<RepositionMarker>(a).is_none(),
        "no reveal may be queued on the activation frame"
    );

    // Control: the very same strip and structure, one frame later, is a normal
    // structural change and does write. The guard is about the activation
    // frame, not about the structural pass being silent.
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    assert_ne!(
        strip_offset(world, a),
        out_of_range,
        "a structural change on a settled Space must re-derive the offset"
    );
}

/// Marks the strip structurally changed without claiming it is newly active.
fn stage_structural_change(world: &mut World, strip: Entity) {
    world.entity_mut(strip).remove::<RepositionMarker>();
    world
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_changed();
}

#[test]
fn a_focus_still_naming_another_space_writes_no_offset_on_the_activation_frame() {
    let mut harness = two_space_harness();
    // Hand the confirmed focus to the Space that is not the visible one: this is
    // the stale focus an arrival's structural pass would otherwise project.
    harness.mock_state.focus_window(OTHER_SPACE_WINDOW);
    harness.pump_frames(30);
    let other = find_window_entity(OTHER_SPACE_WINDOW, harness.world());
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let world = harness.world();
    assert!(
        world.get::<FocusedMarker>(other).is_some(),
        "precondition: the old Space's window holds the confirmed focus"
    );
    assert!(
        !world.get::<LayoutStrip>(a).expect("strip").contains(other),
        "precondition: the stale focus is not a member of the returning strip"
    );

    let system = world.register_system(scroll_strip_after_layout_change);
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    let out_of_range = Origin::new(-5000, 20);
    set_offset(world, a, out_of_range);
    world.entity_mut(a).remove::<RepositionMarker>();

    stage_space_activation(world, a);
    world.run_system(system).expect("the system runs");
    assert_eq!(
        strip_offset(world, a),
        out_of_range,
        "a stale focus may not clamp the strip on the activation frame"
    );
    assert!(
        world.get::<RepositionMarker>(a).is_none(),
        "a stale focus may not queue a reposition on the activation frame"
    );
}

#[test]
fn a_blocked_focused_column_leaves_the_offset_alone_until_its_width_lands() {
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(30);
    harness.mock_state.focus_window(2);
    harness.pump_frames(30);

    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let focused = find_window_entity(2, harness.world());
    let world = harness.world();
    let system = world.register_system(scroll_strip_after_layout_change);
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");

    // The third column's width intent no longer resolves, while the two before
    // it still do. Its window keeps an observed frame, which is exactly the
    // fallback the old reveal used to aim at.
    block_column_width_intent(world, a, 2);
    world
        .entity_mut(focused)
        .insert(ObservedWindowFrame(IRect::new(
            400,
            20,
            1024,
            TEST_DISPLAY_HEIGHT,
        )));
    assert!(
        world
            .get::<LayoutStrip>(a)
            .expect("strip")
            .effective_column_width(2)
            .is_err(),
        "precondition: the focused column's width intent is blocked"
    );
    let authored = IRect::new(0, 20, 960, TEST_DISPLAY_HEIGHT);
    let observed = IRect::new(400, 20, 1024, TEST_DISPLAY_HEIGHT);
    let published = world
        .get::<LayoutStrip>(a)
        .expect("strip")
        .column_positions_with_observed(&|_| Some(authored), &|_| Some(observed))
        .count();
    assert_eq!(
        published, 3,
        "precondition: the observed-width fallback still projects all three columns"
    );

    let start = Origin::new(0, 20);
    set_offset(world, a, start);
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    assert_eq!(
        strip_offset(world, a),
        start,
        "an unpublished column may not become a reveal target"
    );
    assert!(
        world.get::<RepositionMarker>(a).is_none(),
        "no provisional target may be queued while the width is unresolved"
    );

    // The width lands: the strip changes and the same pass now derives one
    // final target, aimed at the column the render publishes.
    pin_column_widths(world, a, None);
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    let revealed = strip_offset(world, a);
    assert_ne!(
        revealed, start,
        "the ready width must reveal the focused third column"
    );
    assert_eq!(
        revealed.y, start.y,
        "a horizontal reveal keeps the strip's vertical offset"
    );
    let marker = world
        .get::<RepositionMarker>(a)
        .expect("the final target is animated");
    assert_eq!(
        marker.0, revealed,
        "state and animation agree on one target"
    );

    // Running again on unchanged inputs writes nothing: one target, one start.
    world.entity_mut(a).remove::<RepositionMarker>();
    stage_structural_change(world, a);
    world.run_system(system).expect("the system runs");
    assert_eq!(
        strip_offset(world, a),
        revealed,
        "the same published layout may not rewrite the offset"
    );
    assert!(
        world.get::<RepositionMarker>(a).is_none(),
        "an unchanged target may not start a second animation"
    );
}

/// Records every distinct value `StripOffset` takes while `frames` frames run.
fn offset_log(harness: &mut TestHarness, strip: Entity, frames: usize) -> Vec<Origin> {
    let mut log = Vec::new();
    let mut last = strip_offset(harness.world(), strip);
    for _ in 0..frames {
        harness.pump_frames(1);
        let now = strip_offset(harness.world(), strip);
        if now != last {
            log.push(now);
            last = now;
        }
    }
    log
}

#[test]
fn returning_to_a_space_reveals_the_third_column_once() {
    let mut harness = two_space_harness();
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let third = find_window_entity(2, harness.world());
    let mode = harness
        .world()
        .resource::<crate::config::Config>()
        .position_mode();
    assert_eq!(
        mode,
        PositionMode::Visible,
        "fixture: the default mode makes the smallest move"
    );
    // Three columns wider than the display, so revealing the third one is a real
    // move and not a no-op.
    pin_column_widths(harness.world(), a, None);
    harness.pump_frames(10);

    // Leave Space A for the other Space, so returning is a real activation.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, OTHER_SPACE, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    harness.pump_frames(30);
    let other_strip = strip_entity(harness.world(), OTHER_SPACE);
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(other_strip)
            .is_some(),
        "precondition: the other Space is now the visible one"
    );
    let before_return = strip_offset(harness.world(), a);

    // The second column's native size record has not come back yet, so its width
    // is unresolved on the frames of the arrival. Failed refreshes keep the
    // observation exactly as staged, which is what makes this deterministic
    // rather than a race against the 2s refresh.
    harness.mock_state.fail_window_size_range_reads(u32::MAX);
    let second = find_window_entity(1, harness.world());
    harness
        .world()
        .entity_mut(second)
        .insert(NativeWindowSizeRange::Unknown);

    // Return, and let the focus land on the third column.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    harness.mock_state.focus_window(2);

    // While one column's width is unpublished the strip may not move at all: a
    // target that leans on the observed-width fallback is the provisional offset
    // the published layout then corrects, and that correction is the second
    // animation.
    let blocked = offset_log(&mut harness, a, 20);
    assert!(
        blocked.is_empty(),
        "no target may be written while the returning layout is unpublished, got {blocked:?}"
    );

    // The declaration lands. One published layout, one target.
    harness
        .world()
        .entity_mut(second)
        .insert(NativeWindowSizeRange::KnownUnbounded);
    let log = offset_log(&mut harness, a, 10);
    assert_eq!(
        log.len(),
        1,
        "the published layout must reveal the third column exactly once, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), a);
    assert_ne!(
        revealed, before_return,
        "the reveal must actually move the strip for this fixture"
    );

    harness.pump_frames(20);
    assert_eq!(
        harness.world().get::<LayoutStrip>(a).expect("strip").len(),
        3,
        "the returning Space kept its three columns"
    );
    let strip_position = harness
        .world()
        .get::<crate::ecs::Position>(a)
        .expect("strip position")
        .0;
    let layout_position = harness
        .world()
        .get::<crate::ecs::LayoutPosition>(third)
        .expect("the third column's published position")
        .0;
    let width = harness
        .world()
        .get::<crate::ecs::Bounds>(third)
        .expect("the third column's published width")
        .0
        .x;
    let left = strip_position.x + layout_position.x;
    let right = left + width;
    assert!(
        left >= 0 && right <= TEST_DISPLAY_WIDTH,
        "the focused third column {left}..{right} must be fully published inside the viewport"
    );
    let follow_up = offset_log(&mut harness, a, 20);
    assert!(
        follow_up.is_empty(),
        "a settled strip may not move again, got {follow_up:?}"
    );
}

#[test]
fn returning_to_a_space_with_the_same_focus_and_layout_moves_nothing() {
    let mut harness = two_space_harness();
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let before = strip_offset(harness.world(), a);

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, OTHER_SPACE, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    harness.pump_frames(30);
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    let log = offset_log(&mut harness, a, 30);
    assert!(
        log.is_empty(),
        "coming back to an unchanged Space with unchanged focus must not move the strip, got {log:?}"
    );
    assert_eq!(strip_offset(harness.world(), a), before);
}
