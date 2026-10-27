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
use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use crate::ecs::layout::{LayoutStrip, WidthIntent, scroll_strip_after_layout_change};
use crate::ecs::{
    ActiveWorkspaceMarker, FocusedMarker, NativeWindowSizeRange, ObservedWindowFrame, Position,
    RepositionMarker, SpawnCommandsExt, StripOffset,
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
        .column_positions_with_observed(&|_| Some(authored), &|_| Some(observed), None)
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

/// Like [`offset_log`], but starting from a value the caller sampled earlier, so
/// a write that landed before the first frame is counted too.
fn offset_log_after(
    harness: &mut TestHarness,
    strip: Entity,
    previous: Origin,
    frames: usize,
) -> Vec<Origin> {
    let mut log = Vec::new();
    let mut last = previous;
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

/// A cross-Space follow places its target *before* the slide, and the arrival's
/// own reveal must not move the strip again. Both ask for the same column under
/// the same published layout, so the second write is gated away: one intent, one
/// target, however many passes look at it.
#[test]
fn a_cross_space_follow_and_its_arrival_write_one_target() {
    use crate::commands::Action;
    use crate::config::{Config, MainOptions};

    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_display(
            TEST_DISPLAY_ID,
            display_bounds(),
            vec![TEST_WORKSPACE_ID, OTHER_SPACE],
        )
        .with_windows(3)
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[0], OTHER_SPACE, |_| {})
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[1], OTHER_SPACE, |_| {})
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[2], OTHER_SPACE, |_| {});
    harness.mock_state.enable_native_space_control();
    harness.pump_frames(30);
    // Three wider-than-a-third columns in each Space, so the followed window's
    // column is a real reveal on the strip it is arriving on.
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);

    let target = strip_entity(harness.world(), OTHER_SPACE);
    let before = strip_offset(harness.world(), target);
    harness
        .world()
        .write_message(crate::events::Event::ActionRequested {
            action: Action::FocusWindowInSpace {
                window_id: HIDDEN_SPACE_WINDOWS[2],
                space_id: OTHER_SPACE,
            },
        });
    harness
        .world()
        .run_system_once(crate::commands::dispatch_actions)
        .unwrap();
    harness
        .world()
        .resource_mut::<Messages<crate::events::Event>>()
        .clear();
    let mut log = offset_log_after(&mut harness, target, before, 5);

    // The platform switches the display and confirms the window the request
    // named: the arrival reveals the focus it came with.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, OTHER_SPACE, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    let rejected_at = log.last().copied().unwrap_or(before);
    log.extend(offset_log_after(&mut harness, target, rejected_at, 40));

    assert_eq!(
        log.len(),
        1,
        "the follow's prescroll and the arrival's reveal must share one target, got {log:?}"
    );
    assert_ne!(
        strip_offset(harness.world(), target),
        before,
        "fixture: the followed column is off screen on its arriving strip"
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

// ---------------------------------------------------------------------------
// Which Space a reveal may animate, and which intent may ask for one
// ---------------------------------------------------------------------------
//
// ADR 0035 removed two *structural* targets. The third one came from focus: a
// confirmed focus change on a Space nobody can see ran the same
// `autocenter_window_on_focus` pass the visible Space runs, and it scrolled that
// hidden Space's own strip. The sequence captured on the real machine was
//
//   08:00:21.004  strip 72v0 offset 4 -> -1087   (hidden Space 1)
//   08:00:21.589  offset -1087 -> 4              (still switching)
//   08:00:21.602  visible_space_id=1
//   08:00:21.732  Chrome confirmed on Space 1's third column
//   08:00:21.765  offset 4 -> -1087              (a third target)
//
// so the strip animated -1087 -> 4 -> -1087 for a switch the user made on the
// Bar. The tests below pin the two rules that remove it (ADR 0036): the reached
// Space's own offset is the only one a reveal may write, and only an explicit
// reveal intent — a click, a keyboard change, a command — may ask for one. The
// focus a Space *arrives* with is state, not a request.

/// Windows of the hidden Space. Three of them, the same shape as the visible
/// one, so a reveal into the hidden Space is a real move of a real strip and
/// not a coincidence of two strips resting at the same place.
const HIDDEN_SPACE_WINDOWS: [WinID; 3] = [
    OTHER_SPACE_WINDOW,
    OTHER_SPACE_WINDOW + 1,
    OTHER_SPACE_WINDOW + 2,
];

/// Three windows in the visible Space and three more in a hidden one.
fn hidden_space_harness() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            display_bounds(),
            vec![TEST_WORKSPACE_ID, OTHER_SPACE],
        )
        .with_windows(3)
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[0], OTHER_SPACE, |_| {})
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[1], OTHER_SPACE, |_| {})
        .with_workspace_window(HIDDEN_SPACE_WINDOWS[2], OTHER_SPACE, |_| {});
    harness.pump_frames(30);
    harness
}

/// Locks every column of `strip` to `width` points. A display narrower than
/// three of these makes its third column a real reveal.
fn pin_column_points(world: &mut World, strip: Entity, width: f64) {
    let mut layout = world.get_mut::<LayoutStrip>(strip).expect("strip");
    let ids = (0..layout.len())
        .map(|index| layout.column_state(index).expect("column state").id)
        .collect::<Vec<_>>();
    let inherited = WidthIntent::Absolute(width);
    for id in ids {
        layout
            .set_width_intent(id, inherited)
            .expect("width intent");
    }
    layout.set_width_context(Some(TEST_DISPLAY_WIDTH), inherited);
}

/// Pins (Space, column width) pairs and lets the settled layout publish, so a
/// reveal that runs afterwards has a ready target to derive.
fn pin_columns(harness: &mut TestHarness, pins: &[(WorkspaceId, f64)]) {
    for (space, width) in pins {
        let strip = strip_entity(harness.world(), *space);
        pin_column_points(harness.world(), strip, *width);
    }
    harness.pump_frames(30);
}

fn strip_position(world: &mut World, strip: Entity) -> Origin {
    world.get::<Position>(strip).expect("strip position").0
}

fn focused_window_id(harness: &mut TestHarness) -> Option<WinID> {
    let mut query = harness
        .world()
        .query_filtered::<&crate::manager::Window, With<FocusedMarker>>();
    query.iter(harness.world()).next().map(|window| window.id())
}

/// Switches the visible Space the way the OS reports it.
fn switch_to(harness: &mut TestHarness, space: WorkspaceId) {
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, space, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    harness.pump_frames(20);
}

/// Asserts that the strip's presented position followed the one target it
/// retained, which is what "one write, one animation" looks like here: this
/// fixture snaps `Position` to the target in the frame of the write, so a
/// surviving `RepositionMarker` is not observable at frame granularity.
fn assert_one_presentation(harness: &mut TestHarness, strip: Entity, target: Origin) {
    harness.pump_frames(10);
    let world = harness.world();
    assert_eq!(
        world.get::<Position>(strip).expect("strip position").0,
        target,
        "the presented strip position must be the one target that was written"
    );
    assert!(
        world.get::<RepositionMarker>(strip).is_none(),
        "the one animation must have finished, not be restarted"
    );
}

/// A frame in the menu-bar band, above every laid-out column, so a click there
/// resolves to exactly one window. The OS moves it silently: this is where the
/// window is, not a geometry intent Spool has to adopt.
const CLICK_POINT: Origin = Origin::new(100, 7);
const CLICK_FRAME: IRect = IRect {
    min: IVec2::new(0, 0),
    max: IVec2::new(200, 15),
};

fn make_clickable(harness: &mut TestHarness, id: WinID) {
    harness
        .mock_state
        .os_set_window_frame_silently(id, CLICK_FRAME);
    harness.pump_frames(2);
}

#[test]
fn a_focus_change_on_a_hidden_space_writes_no_offset_and_no_reposition() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );

    let active = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let hidden = strip_entity(harness.world(), OTHER_SPACE);
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(active)
            .is_some(),
        "precondition: the first Space is the one the user can see"
    );
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(hidden)
            .is_none(),
        "precondition: the second Space is hidden"
    );
    assert!(
        harness.world().get::<RepositionMarker>(hidden).is_none(),
        "precondition: the hidden strip has settled where it rests"
    );
    let before_offset = strip_offset(harness.world(), hidden);
    let before_position = strip_position(harness.world(), hidden);
    let target = find_window_entity(HIDDEN_SPACE_WINDOWS[2], harness.world());

    // macOS hands the hidden Space's window the keyboard focus. That is a real
    // focus confirmation for a Space the user cannot see.
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    harness.pump_frames(30);

    let world = harness.world();
    assert!(
        world.get::<FocusedMarker>(target).is_some(),
        "precondition: the hidden Space's window really holds the confirmed focus, \
         so the state change did happen and only the reveal is on trial"
    );
    assert_eq!(
        strip_offset(world, hidden),
        before_offset,
        "a focus change on a hidden Space may not write its strip's offset"
    );
    assert_eq!(
        strip_position(world, hidden),
        before_position,
        "a focus change on a hidden Space may not move its strip"
    );
    assert!(
        world.get::<RepositionMarker>(hidden).is_none(),
        "a focus change on a hidden Space may not start an animation"
    );
}

#[test]
fn a_pure_space_switch_leaves_the_returning_strip_where_it_was() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);

    // The user is in A with its first column focused, and scrolls the strip by
    // hand: that is the offset A must come back to, not the column's.
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    set_offset(harness.world(), a, Origin::new(-700, 20));
    harness.pump_frames(5);
    let left_at = strip_offset(harness.world(), a);

    // Off to B, where the user works for a while.
    switch_to(&mut harness, OTHER_SPACE);
    harness.mock_state.focus_window(OTHER_SPACE_WINDOW);
    harness.pump_frames(20);

    // Back to A by the keyboard or the gesture — no window was clicked, so
    // nothing asked to see a column. macOS restores A's remembered focus.
    switch_to(&mut harness, TEST_WORKSPACE_ID);
    harness.mock_state.focus_window(0);
    let log = offset_log(&mut harness, a, 40);

    assert!(
        log.is_empty(),
        "a pure Space switch asks for no reveal, got {log:?}"
    );
    assert_eq!(
        strip_offset(harness.world(), a),
        left_at,
        "the returning strip keeps the offset the user left it at"
    );
    assert_eq!(
        focused_window_id(&mut harness),
        Some(0),
        "precondition: the arrival's focus really was confirmed on A's first column"
    );
}

#[test]
fn the_logged_bar_switch_writes_no_offset_at_all() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    let hidden = strip_entity(harness.world(), OTHER_SPACE);
    let before = strip_offset(harness.world(), hidden);
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(hidden)
            .is_none(),
        "precondition: the Space about to be switched to is hidden"
    );

    // The recorded 08:00:21-22 sequence, step for step. The switch was a Bar
    // click — the user pointed at the *Space*, not at a window — so the
    // intermediate focus on the first column and the arrival's focus on the
    // third one are both state, and neither may scroll the strip.
    let mut log = Vec::new();
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    log.extend(offset_log(&mut harness, hidden, 15));
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[0]);
    log.extend(offset_log(&mut harness, hidden, 15));
    assert!(
        log.is_empty(),
        "no focus on a hidden Space may move it, got {log:?}"
    );

    // macOS confirms the arrival's focus before the slide finishes (0035 relies
    // on that), so the Space comes back already holding the focus it will arrive
    // with. Nothing about that is a request to see a column.
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    log.extend(offset_log(&mut harness, hidden, 5));
    switch_to(&mut harness, OTHER_SPACE);
    log.extend(offset_log(&mut harness, hidden, 30));
    // A duplicate confirmation of the window that already holds focus is not a
    // focus change either, so it re-derives nothing.
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    log.extend(offset_log(&mut harness, hidden, 30));

    assert!(
        log.is_empty(),
        "a Bar switch asks for no reveal on arrival either, got {log:?}"
    );
    assert_eq!(
        strip_offset(harness.world(), hidden),
        before,
        "the Space comes back at the offset it was left at"
    );
    assert_eq!(
        focused_window_id(&mut harness),
        Some(HIDDEN_SPACE_WINDOWS[2]),
        "precondition: the arrival's focus really was confirmed on that window"
    );
}

#[test]
fn a_click_into_a_hidden_space_reveals_its_column_once_after_activation() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    let b = strip_entity(harness.world(), OTHER_SPACE);

    // The user is in A on its first column.
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    let left_at = strip_offset(harness.world(), b);

    // The captured log's intermediate focus: macOS lights a window of the
    // arriving Space before the Space's own focus settles. The Space is still
    // off screen, so that confirmation changes state and nothing else.
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[0]);
    let mut log = offset_log(&mut harness, b, 10);
    assert!(
        log.is_empty(),
        "a focus change on a hidden Space may not move it, got {log:?}"
    );

    // The click that returns to B lands on B's third column. It is reveal intent
    // for the Space that owns the window, and that Space is not the active one
    // yet, so the intent waits on the window (ADR 0034's marker) instead of
    // scrolling a surface nobody can see.
    make_clickable(&mut harness, HIDDEN_SPACE_WINDOWS[2]);
    harness.mock_state.simulate_click(CLICK_POINT);
    log.extend(offset_log(&mut harness, b, 10));
    assert!(
        log.is_empty(),
        "the click may not move a Space the user cannot see yet, got {log:?}"
    );

    // The Space arrives with the clicked window already confirmed: the arrival
    // reveals exactly that window, once.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, OTHER_SPACE, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    log.extend(offset_log(&mut harness, b, 30));

    assert_eq!(
        log.len(),
        1,
        "the click's reveal is the only write, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), b);
    assert_eq!(
        log,
        vec![revealed],
        "the strip must not take an intermediate target on the way"
    );
    assert_ne!(
        revealed, left_at,
        "fixture: the clicked third column is a real move for this strip"
    );
    assert_one_presentation(&mut harness, b, revealed);
    assert_visible_column(&mut harness, HIDDEN_SPACE_WINDOWS[2], b);
}

#[test]
fn a_click_after_the_space_is_active_reveals_once() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    let b = strip_entity(harness.world(), OTHER_SPACE);

    switch_to(&mut harness, OTHER_SPACE);
    let before = strip_offset(harness.world(), b);

    make_clickable(&mut harness, HIDDEN_SPACE_WINDOWS[2]);
    harness.mock_state.simulate_click(CLICK_POINT);
    let log = offset_log(&mut harness, b, 40);

    assert_eq!(
        log.len(),
        1,
        "a click on the active strip reveals exactly once, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), b);
    assert_ne!(revealed, before, "fixture: the third column is a real move");
    assert_one_presentation(&mut harness, b, revealed);
    assert_visible_column(&mut harness, HIDDEN_SPACE_WINDOWS[2], b);
}

#[test]
fn a_cross_space_explicit_focus_that_confirms_after_the_arrival_reveals_once() {
    let mut harness = hidden_space_harness();
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (OTHER_SPACE, COLUMN_WIDTH),
        ],
    );
    let b = strip_entity(harness.world(), OTHER_SPACE);
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    let left_at = strip_offset(harness.world(), b);

    // The platform cannot carry a focus write out yet — a save sheet holds
    // `AXFocusedWindow`, an AX transition is in flight — so the intent the click
    // admitted stays awaited while the Space is still off screen.
    harness.mock_state.fail_focus_requests(true);
    make_clickable(&mut harness, HIDDEN_SPACE_WINDOWS[2]);
    harness.mock_state.simulate_click(CLICK_POINT);
    let mut log = offset_log(&mut harness, b, 5);
    assert!(
        log.is_empty(),
        "the click may not move a Space the user cannot see yet, got {log:?}"
    );

    // The Space arrives before the confirmation does.
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, OTHER_SPACE, false);
    harness
        .world()
        .write_message(crate::events::Event::SpaceChanged);
    log.extend(offset_log(&mut harness, b, 20));

    // macOS confirms the window the click named. That is the intent's own target,
    // not a window the platform lit on the way there, so it reveals once.
    harness.mock_state.focus_window(HIDDEN_SPACE_WINDOWS[2]);
    log.extend(offset_log(&mut harness, b, 30));

    assert_eq!(
        log.len(),
        1,
        "the named target is the only write, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), b);
    assert_ne!(
        revealed, left_at,
        "fixture: the clicked third column is a real move for this strip"
    );
    assert_one_presentation(&mut harness, b, revealed);
    assert_visible_column(&mut harness, HIDDEN_SPACE_WINDOWS[2], b);
}

#[test]
fn a_same_space_explicit_focus_change_reveals_once() {
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(30);
    let a = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    pin_column_points(harness.world(), a, COLUMN_WIDTH);
    harness.pump_frames(30);
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    let before = strip_offset(harness.world(), a);

    // A keyboard change asks the coordinator explicitly and inserts no click
    // marker, so the reveal is the focus path's own.
    let third = find_window_entity(2, harness.world());
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(third, true);
        })
        .unwrap();
    let log = offset_log(&mut harness, a, 30);

    assert_eq!(
        log.len(),
        1,
        "an explicit focus change in the active Space reveals once, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), a);
    assert_ne!(revealed, before, "fixture: the third column is a real move");
    assert_one_presentation(&mut harness, a, revealed);
    assert_visible_column(&mut harness, 2, a);
}

#[test]
fn the_reveal_adds_no_arrival_state_of_its_own() {
    // The reveal is decided from the coordinator's request alone, so nothing
    // pins an arrival on a strip or a window
    // (ADR 0036). A reintroduced marker would have to change this test first.
    for source in [
        include_str!("../ecs/focus.rs"),
        include_str!("../ecs/layout.rs"),
        include_str!("../ecs/mouse.rs"),
        include_str!("../ecs/native_space.rs"),
        include_str!("../ecs/triggers.rs"),
    ] {
        assert!(!source.contains("ArrivalFocusSettling"));
        assert!(!source.contains("PendingReveal"));
    }
}

/// The window's column is fully inside the viewport at the strip's offset.
fn assert_visible_column(harness: &mut TestHarness, id: WinID, strip: Entity) {
    let world = harness.world();
    let entity = find_window_entity(id, world);
    let strip_position = world.get::<Position>(strip).expect("strip position").0;
    let layout_position = world
        .get::<crate::ecs::LayoutPosition>(entity)
        .expect("the column's published position")
        .0;
    let width = world
        .get::<crate::ecs::Bounds>(entity)
        .expect("the column's published width")
        .0
        .x;
    let left = strip_position.x + layout_position.x;
    let right = left + width;
    assert!(
        left >= 0 && right <= TEST_DISPLAY_WIDTH,
        "the revealed column {left}..{right} must be fully published inside the viewport"
    );
}

/// Windows of the Space the second display shows.
const SECOND_DISPLAY_WINDOWS: [WinID; 3] = [600, 601, 602];

/// Columns on the second display are wider than a third of it, so revealing
/// that display's third column is a real move and not already on screen.
const SECOND_DISPLAY_COLUMN_WIDTH: f64 = 800.0;

/// Two displays, each showing one Space of three columns. The first display is
/// the menu bar display, so it is the active one.
fn two_display_column_harness() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_display(
            EXT_DISPLAY_ID,
            IRect::new(
                TEST_DISPLAY_WIDTH,
                0,
                TEST_DISPLAY_WIDTH + EXT_DISPLAY_WIDTH,
                EXT_DISPLAY_HEIGHT,
            ),
            vec![EXT_WORKSPACE_ID],
        )
        .with_windows(3)
        .with_workspace_window(SECOND_DISPLAY_WINDOWS[0], EXT_WORKSPACE_ID, |_| {})
        .with_workspace_window(SECOND_DISPLAY_WINDOWS[1], EXT_WORKSPACE_ID, |_| {})
        .with_workspace_window(SECOND_DISPLAY_WINDOWS[2], EXT_WORKSPACE_ID, |_| {});
    harness.pump_frames(30);
    pin_columns(
        &mut harness,
        &[
            (TEST_WORKSPACE_ID, COLUMN_WIDTH),
            (EXT_WORKSPACE_ID, SECOND_DISPLAY_COLUMN_WIDTH),
        ],
    );
    harness
}

#[test]
fn a_focus_change_on_another_displays_visible_space_writes_no_offset() {
    let mut harness = two_display_column_harness();
    let first = strip_entity(harness.world(), TEST_WORKSPACE_ID);
    let second = strip_entity(harness.world(), EXT_WORKSPACE_ID);
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(first)
            .is_some(),
        "precondition: the first display is the active one"
    );
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(second)
            .is_none(),
        "precondition: the second display's Space is visible but not active"
    );
    let before_offset = strip_offset(harness.world(), second);
    let before_position = strip_position(harness.world(), second);
    let target = find_window_entity(SECOND_DISPLAY_WINDOWS[2], harness.world());

    // A focus change in the visible Space of a display the menu bar is not on.
    harness.mock_state.focus_window(SECOND_DISPLAY_WINDOWS[2]);
    harness.pump_frames(30);

    let world = harness.world();
    assert!(
        world.get::<FocusedMarker>(target).is_some(),
        "precondition: the focus really landed on the other display's window"
    );
    assert_eq!(
        strip_offset(world, second),
        before_offset,
        "only the active display's active strip may receive a reveal"
    );
    assert_eq!(
        strip_position(world, second),
        before_position,
        "a non-active display's strip may not move for a focus change"
    );
    assert!(
        world.get::<RepositionMarker>(second).is_none(),
        "a non-active display's strip may not start an animation"
    );
}

#[test]
fn the_active_display_strip_still_reveals_an_explicit_focus_change() {
    let mut harness = two_display_column_harness();
    let second = strip_entity(harness.world(), EXT_WORKSPACE_ID);

    // macOS moves the menu bar to the display that owns the key window. The gate
    // follows the active display, not a display's identity.
    harness.mock_state.set_active_display(EXT_DISPLAY_ID);
    harness
        .world()
        .write_message(crate::events::Event::DisplayChanged);
    harness.pump_frames(20);
    assert!(
        harness
            .world()
            .get::<ActiveWorkspaceMarker>(second)
            .is_some(),
        "precondition: the second display is the active one now"
    );

    // A click is an explicit reveal intent, and it reveals: the marker the
    // click inserts is what ends the Space's arrival state.
    make_clickable(&mut harness, SECOND_DISPLAY_WINDOWS[2]);
    harness.mock_state.simulate_click(CLICK_POINT);
    let log = offset_log(&mut harness, second, 40);

    assert_eq!(
        log.len(),
        1,
        "the active display's active strip reveals an explicit intent once, got {log:?}"
    );
    let revealed = strip_offset(harness.world(), second);
    assert_ne!(
        revealed,
        Origin::new(1024, 20),
        "fixture: the third column is a real move"
    );
    assert_one_presentation(&mut harness, second, revealed);
}
