//! One entry answers "does this member reserve projected height?" (ADR 0040).
//!
//! A column's content height decides its `max_scroll`, which decides every
//! vertical reveal target. While eight call sites each carried their own
//! eligibility expression — six copies of `participants.contains(e) &&
//! target_frame(e).is_some()`, and two wider `windows.get(e).is_some()` reads —
//! one column could report two content heights depending on which caller asked.
//! `LayoutPlacement::height_eligible` is now the only entry, and the one caller
//! that must stay wider names its reason: `HeightMembership::Retained` for the
//! clamp of a stored offset.
//!
//! The file pins, in order:
//!
//! * the verdict for each fixture (frozen membership, withheld target frame,
//!   ordinary member, vanished window);
//! * that one column reports one content height across the direct projection,
//!   `clamp_column_scroll_offsets`, `ensure_focused_column_visible`, and
//!   `scroll_column_into_view`;
//! * that a retained offset survives a frozen membership instead of being
//!   clamped away by a projection that cannot see its members;
//! * that a published layout still produces exactly one reveal target;
//! * that no file carries the old expressions again.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use super::*;
use crate::commands::{Action, Operation};
use crate::config::Config;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{HeightMembership, LayoutPlacement};
use crate::ecs::scroll::reveal_focused_window;
use crate::ecs::workspace::WindowSpaceReassignmentPending;
use crate::ecs::{Bounds, DesiredWindowFrame, FocusedMarker};
use crate::events::Event;
use crate::manager::{Size, WindowSizeRange, WindowSizeRangeObservation};
use crate::position::PositionMode;

/// A native floor tall enough that four stacked items overflow the test
/// display's 748pt usable height: 4x300 = 1200, while only three participants
/// project as 900. Both exceed 748, so both sizes have a real `max_scroll` and
/// the two memberships cannot be confused with "fits".
const FLOOR_HEIGHT: i32 = 300;
const ITEMS: i32 = 4;

fn bounded_floor() -> WindowSizeRangeObservation {
    WindowSizeRangeObservation::Bounded(WindowSizeRange {
        min: Size::new(FLOOR_HEIGHT, FLOOR_HEIGHT),
        max: Size::new(i32::MAX, i32::MAX),
    })
}

fn stack_action(window_id: i32) -> Event {
    Event::action_requested(Action::TargetedWindow {
        window_id,
        operation: Operation::ToggleStack,
    })
}

fn stack(harness: &mut TestHarness, window_id: i32) {
    harness.world().write_message(stack_action(window_id));
    harness.world().run_schedule(PreUpdate);
}

fn settled(count: i32) -> TestHarness {
    let mut harness = TestHarness::new().with_windows(count);
    harness.pump_frames(15);
    harness
}

/// Takes the window's slot out of the height projection without removing it
/// from the strip: this is the state a Space handover leaves behind
/// (`freeze_window_for_space_reassignment`).
fn freeze(harness: &mut TestHarness, entity: Entity) {
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            crate::ecs::workspace::freeze_window_for_space_reassignment(entity, 0, &mut commands);
        })
        .expect("freezing a window's native membership");
    assert!(
        harness
            .world()
            .get::<WindowSpaceReassignmentPending>(entity)
            .is_some(),
        "fixture: the window is pending Space reassignment"
    );
}

/// Withholds the member's locatable frame while leaving the entity, its window
/// row and its strip slot in place. A zero-extent target is the one way
/// `target_frame` answers `None` while every other fact still holds.
fn withhold_target_frame(harness: &mut TestHarness, entity: Entity) {
    let origin = harness
        .world()
        .get::<crate::ecs::Position>(entity)
        .expect("the window keeps its authored position")
        .0;
    harness
        .world()
        .entity_mut(entity)
        .insert(DesiredWindowFrame(IRect::new(
            origin.x,
            0,
            origin.x + 400,
            0,
        )));
    assert!(
        harness.world().get::<DesiredWindowFrame>(entity).is_some(),
        "fixture: the member still declares a target"
    );
}

/// The two answers the one entry gives, read from the live world: published
/// membership (`height_eligible`) and the retained bound (`height_member`).
fn memberships(harness: &mut TestHarness, entity: Entity) -> (bool, bool) {
    harness
        .world()
        .run_system_once(move |placement: LayoutPlacement| {
            (
                placement.height_eligible(entity),
                placement.height_member(entity, HeightMembership::Retained),
            )
        })
        .expect("the membership entry is readable")
}

/// The column's content height under each membership, straight from the
/// projection the runtime reads.
fn content_heights(harness: &mut TestHarness, strip: Entity, index: usize) -> (i32, i32) {
    harness
        .world()
        .run_system_once(
            move |placement: LayoutPlacement, strips: Query<&LayoutStrip>| {
                let strip = strips.get(strip).expect("the strip exists");
                let published = strip
                    .effective_stack_heights_for(index, strip.height_viewport(), &|candidate| {
                        placement.height_eligible(candidate)
                    })
                    .expect("the published projection is available")
                    .content_height;
                let retained = strip
                    .effective_stack_heights_for(index, strip.height_viewport(), &|candidate| {
                        placement.height_member(candidate, HeightMembership::Retained)
                    })
                    .expect("the retained projection is available")
                    .content_height;
                (published, retained)
            },
        )
        .expect("the projection is readable")
}

/// What one snapshot of a column says under each membership. Both memberships
/// are read in one system run, so no frame can change the facts between the two
/// answers — the frozen fixture is single-frame evidence, and pumping the app
/// clears the freeze as soon as the Space membership already agrees.
#[derive(Debug, PartialEq, Eq)]
struct MembershipSplit {
    published_content: i32,
    retained_content: i32,
    published_target: Option<i32>,
    retained_target: Option<i32>,
    published_clamp: Option<i32>,
    retained_clamp: Option<i32>,
}

fn membership_split(harness: &mut TestHarness, strip: Entity, focused: Entity) -> MembershipSplit {
    harness
        .world()
        .run_system_once(
            move |placement: LayoutPlacement, strips: Query<&LayoutStrip>| {
                let strip = strips.get(strip).expect("the strip exists");
                let viewport = strip.height_viewport();
                let content = |membership: HeightMembership| {
                    strip
                        .effective_stack_heights_for(0, viewport, &|candidate| {
                            placement.height_member(candidate, membership)
                        })
                        .expect("the projection is available")
                        .content_height
                };
                let target = |membership: HeightMembership| {
                    strip
                        .column_scroll_target(
                            focused,
                            viewport,
                            &|candidate| placement.height_member(candidate, membership),
                            false,
                        )
                        .ok()
                        .flatten()
                };
                let clamp = |membership: HeightMembership| {
                    strip
                        .clamped_scroll_offset(0, viewport, &|candidate| {
                            placement.height_member(candidate, membership)
                        })
                        .ok()
                        .flatten()
                };
                MembershipSplit {
                    published_content: content(HeightMembership::Published),
                    retained_content: content(HeightMembership::Retained),
                    published_target: target(HeightMembership::Published),
                    retained_target: target(HeightMembership::Retained),
                    published_clamp: clamp(HeightMembership::Published),
                    retained_clamp: clamp(HeightMembership::Retained),
                }
            },
        )
        .expect("the membership split is readable")
}

fn strip_of(harness: &mut TestHarness, window_id: i32) -> (Entity, Entity) {
    let window = find_window_entity(window_id, harness.world());
    let world = harness.world();
    let strip = world
        .query::<(Entity, &LayoutStrip)>()
        .iter(world)
        .find(|(_, strip)| strip.contains(window))
        .map(|(entity, _)| entity)
        .expect("the window has a strip");
    (strip, window)
}

fn viewport(harness: &mut TestHarness, strip: Entity) -> i32 {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .height_viewport()
        .expect("the strip knows its viewport")
}

fn column_offset(harness: &mut TestHarness, strip: Entity) -> Option<i32> {
    harness
        .world()
        .get::<LayoutStrip>(strip)
        .expect("strip")
        .scroll_offset_y(0)
}

fn set_column_offset(harness: &mut TestHarness, strip: Entity, offset: i32) {
    harness
        .world()
        .get_mut::<LayoutStrip>(strip)
        .expect("strip")
        .set_scroll_offset_y(0, offset)
        .expect("the column exists");
}

/// A four-item column that overflows the test display, so `max_scroll` is a
/// real number under both memberships.
fn overflowing_column() -> (TestHarness, Entity, Vec<Entity>) {
    let config: Config = (
        crate::config::MainOptions {
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, |window| {
            window.native_size_range = Some(bounded_floor());
        })
        .with_window(1, |window| {
            window.native_size_range = Some(bounded_floor());
        })
        .with_window(2, |window| {
            window.native_size_range = Some(bounded_floor());
        })
        .with_window(3, |window| {
            window.native_size_range = Some(bounded_floor());
        });
    harness.pump_frames(15);
    harness.mock_state.take_focus_requests();
    for window_id in 1..ITEMS {
        stack(&mut harness, window_id);
    }
    harness.pump_frames(20);
    let (strip, _) = strip_of(&mut harness, 0);
    let entities = (0..ITEMS)
        .map(|window_id| find_window_entity(window_id, harness.world()))
        .collect::<Vec<_>>();
    {
        let world = harness.world();
        let strip_row = world.get::<LayoutStrip>(strip).expect("strip");
        assert_eq!(strip_row.len(), 1, "fixture: one column holds every item");
        assert_eq!(
            strip_row
                .column_height_items(0)
                .map(<[crate::ecs::layout::WindowItem]>::len),
            Some(entities.len()),
            "fixture: every window is a stack item"
        );
    }
    assert!(
        viewport(&mut harness, strip) < columns_content(&mut harness, strip),
        "fixture: the column overflows its viewport"
    );
    (harness, strip, entities)
}

fn columns_content(harness: &mut TestHarness, strip: Entity) -> i32 {
    content_heights(harness, strip, 0).1
}

/// The four fixtures of the membership question, side by side.
#[test]
fn the_membership_entry_separates_missing_evidence_from_a_vanished_member() {
    let mut harness = settled(2);
    let ordinary = find_window_entity(0, harness.world());
    let other = find_window_entity(1, harness.world());

    assert_eq!(
        memberships(&mut harness, ordinary),
        (true, true),
        "an ordinary member reserves height under both memberships"
    );

    freeze(&mut harness, ordinary);
    assert_eq!(
        memberships(&mut harness, ordinary),
        (false, true),
        "a member pending Space reassignment reserves no projected height, but \
         it is still tracked and still bounds a stored offset"
    );

    // Undo the freeze, then withhold the frame instead: the member is a
    // participant, so the strip slot and the window row both survive.
    harness
        .world()
        .entity_mut(ordinary)
        .remove::<WindowSpaceReassignmentPending>();
    withhold_target_frame(&mut harness, ordinary);
    assert!(
        harness.world().get::<Bounds>(ordinary).is_some(),
        "fixture: the member keeps its authored bounds"
    );
    assert_eq!(
        memberships(&mut harness, ordinary),
        (false, true),
        "a participant with no locatable target frame reserves no projected \
         height, but it is still tracked"
    );

    // A window that no longer exists is neither.
    let strip = strip_of(&mut harness, 0).0;
    {
        let world = harness.world();
        let strip_row = world.get::<LayoutStrip>(strip).expect("strip");
        assert!(
            strip_row.contains(ordinary),
            "fixture: withholding a frame does not remove the strip slot"
        );
    }
    assert_eq!(
        memberships(&mut harness, other),
        (true, true),
        "fixture: the second window is still an ordinary member"
    );
    harness.world().entity_mut(other).despawn();
    assert_eq!(
        memberships(&mut harness, other),
        (false, false),
        "a vanished window is neither a projected member nor a retained bound"
    );
}

/// One column reports one content height, so its `max_scroll` is one number,
/// whichever caller asked: the direct projection, the clamp, the focus reveal,
/// and the command reveal.
#[test]
fn one_column_reports_one_content_height_across_every_path() {
    let (mut harness, strip, entities) = overflowing_column();
    let usable = viewport(&mut harness, strip);
    let (published_content, retained_content) = content_heights(&mut harness, strip, 0);
    assert_eq!(
        (published_content, retained_content),
        (ITEMS * FLOOR_HEIGHT, ITEMS * FLOOR_HEIGHT),
        "fixture: with every member published the two memberships coincide"
    );
    let max_scroll = published_content - usable;
    assert!(max_scroll > 0, "fixture: the column really overflows");

    // 1. The clamp bounds the stored offset to that projection.
    set_column_offset(&mut harness, strip, published_content);
    harness.pump_frames(1);
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(max_scroll),
        "clamp_column_scroll_offsets must use the shared projection"
    );

    // 2. A focus change reveals the last item to the same bound.
    let last = *entities.get(3).expect("the fourth item");
    set_column_offset(&mut harness, strip, 0);
    harness.mock_state.focus_window(3);
    harness.pump_frames(10);
    assert!(
        harness.world().get::<FocusedMarker>(last).is_some(),
        "fixture: the fourth item holds focus"
    );
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(max_scroll),
        "ensure_focused_column_visible must use the shared projection"
    );

    // 3. The command reveal scrolls the column to the same bound.
    set_column_offset(&mut harness, strip, 0);
    let outcome = harness
        .world()
        .run_system_once_with(reveal_focused_window, None::<PositionMode>);
    assert!(
        outcome.expect("the system runs").is_ok(),
        "an explicit reveal of a member agrees"
    );
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(max_scroll),
        "scroll_column_into_view must use the shared projection"
    );

    // 4. And the offset the runtime settles on after the write is that same
    // value, so the clamp does not pull it back.
    harness.pump_frames(10);
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(max_scroll),
        "the settled column offset is the shared projection's own bound"
    );
}

/// The one clause that separates the memberships, stated as behaviour: with a
/// member's evidence missing, what a target may *aim* at narrows, and what the
/// clamp may *bound* does not.
#[test]
fn a_frozen_member_narrows_only_what_a_target_may_aim_at() {
    let (mut harness, strip, entities) = overflowing_column();
    let usable = viewport(&mut harness, strip);
    let last = *entities.get(3).expect("the fourth item");
    freeze(&mut harness, entities[1]);

    // Store an offset at the retained bound, then read one snapshot.
    let (published_content, retained_content) = content_heights(&mut harness, strip, 0);
    assert_eq!(
        (published_content, retained_content),
        (3 * FLOOR_HEIGHT, ITEMS * FLOOR_HEIGHT),
        "fixture: freezing one of four 300pt items separates the memberships"
    );
    let published_max = published_content - usable;
    let retained_max = retained_content - usable;
    assert!(
        published_max > 0 && retained_max > published_max,
        "fixture: both memberships have a real, different max_scroll"
    );
    // One snapshot with the column unscrolled: what each membership may aim at.
    set_column_offset(&mut harness, strip, 0);
    let aiming = membership_split(&mut harness, strip, last);
    assert_eq!(
        (aiming.published_content, aiming.retained_content),
        (published_content, retained_content),
        "one column, two memberships, both measured from the same facts"
    );
    assert_eq!(
        aiming.published_target,
        Some(published_max),
        "a target may only aim at the published projection"
    );
    assert_eq!(
        aiming.retained_target,
        Some(retained_max),
        "fixture: the retained bound really is the wider one"
    );

    // A second snapshot with the offset stored at the retained bound: the
    // published bound would pull it down, the retained bound leaves it alone.
    set_column_offset(&mut harness, strip, retained_max);
    let bounding = membership_split(&mut harness, strip, last);
    assert_eq!(
        (bounding.published_content, bounding.retained_content),
        (published_content, retained_content),
        "storing an offset changes no membership"
    );
    assert_eq!(
        bounding.published_clamp,
        Some(published_max),
        "the published bound would pull the stored offset down"
    );
    assert_eq!(
        bounding.retained_clamp, None,
        "the clamp leaves a stored offset inside the retained bound alone"
    );
}

/// The clamp is a bound, not a target: a stored offset that the published
/// projection cannot see must not be destroyed, because nothing re-derives it.
#[test]
fn a_frozen_member_keeps_a_stored_offset_instead_of_clamping_it_away() {
    let (mut harness, strip, entities) = overflowing_column();
    let usable = viewport(&mut harness, strip);
    let (published_content, retained_content) = content_heights(&mut harness, strip, 0);
    let retained_max = retained_content - usable;
    assert!(published_content > usable);

    // One frozen item: the offset fits both bounds and survives.
    freeze(&mut harness, entities[1]);
    let kept = published_content - usable - 7;
    set_column_offset(&mut harness, strip, kept);
    harness.pump_frames(5);
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(kept),
        "a retained offset inside the published bound stays where it is"
    );

    // Every item frozen, which is what a Space handover looks like: the
    // published projection is empty, and clamping to it would zero the offset
    // for good.
    for entity in &entities {
        freeze(&mut harness, *entity);
    }
    assert_eq!(
        content_heights(&mut harness, strip, 0).0,
        0,
        "fixture: the published projection sees no member at all"
    );
    let stored = retained_max - 11;
    set_column_offset(&mut harness, strip, stored);
    harness.pump_frames(5);
    assert_eq!(
        column_offset(&mut harness, strip),
        Some(stored),
        "a handover must not turn a retained offset into 0"
    );
}

/// Column-offset writes per frame, so a test can count targets instead of
/// trusting the last value. Starts from a value the caller sampled earlier, so a
/// write that landed before the first frame is counted too.
fn column_offset_log_from(
    harness: &mut TestHarness,
    strip: Entity,
    previous: Option<i32>,
    frames: usize,
) -> Vec<i32> {
    let mut log = Vec::new();
    let mut last = previous;
    for _ in 0..frames {
        harness.pump_frames(1);
        let now = column_offset(harness, strip);
        if now != last {
            log.extend(now);
            last = now;
        }
    }
    log
}

/// A published layout still produces exactly one vertical target: the shared
/// projection does not introduce a second derivation.
#[test]
fn a_published_layout_produces_one_column_target() {
    let (mut harness, strip, _) = overflowing_column();
    let usable = viewport(&mut harness, strip);
    let (published_content, retained_content) = content_heights(&mut harness, strip, 0);
    assert_eq!(
        published_content, retained_content,
        "fixture: every member is published, so both memberships agree"
    );
    let max_scroll = published_content - usable;
    harness.mock_state.focus_window(3);
    harness.pump_frames(10);
    set_column_offset(&mut harness, strip, 0);
    harness.mock_state.take_focus_requests();

    let before = column_offset(&mut harness, strip);
    assert_eq!(before, Some(0), "fixture: the column starts unscrolled");
    let outcome = harness
        .world()
        .run_system_once_with(reveal_focused_window, None::<PositionMode>);
    assert!(outcome.expect("the system runs").is_ok());
    let log = column_offset_log_from(&mut harness, strip, before, 30);

    assert_eq!(
        log,
        vec![max_scroll],
        "one reveal writes one column target, got {log:?}"
    );

    // A second identical reveal is idempotent: nothing moves.
    let outcome = harness
        .world()
        .run_system_once_with(reveal_focused_window, None::<PositionMode>);
    assert!(outcome.expect("the system runs").is_ok());
    assert_eq!(
        column_offset_log_from(&mut harness, strip, Some(max_scroll), 10),
        Vec::<i32>::new(),
        "a settled reveal writes nothing"
    );
}

/// The one entry stays the only place these expressions exist.
#[test]
fn the_membership_expressions_have_one_home() {
    let mut definitions = 0;
    for (name, source) in [
        ("scroll.rs", include_str!("../ecs/scroll.rs")),
        ("layout.rs", include_str!("../ecs/layout.rs")),
        ("params.rs", include_str!("../ecs/params.rs")),
    ] {
        for (number, line) in source.lines().enumerate() {
            let repeats_predicate =
                line.contains("participants.contains(") && line.contains("target_frame(");
            let wider_semantic = line.contains("windows.get(candidate)")
                || line.contains("windows.get(member)")
                || line.contains("windows.get(entity).is_some() &&");
            if name == "params.rs" {
                if repeats_predicate {
                    definitions += 1;
                }
                continue;
            }
            assert!(
                !repeats_predicate,
                "{name}:{} repeats the membership predicate instead of calling \
                 LayoutPlacement::height_eligible",
                number + 1
            );
            assert!(
                !wider_semantic,
                "{name}:{} reads window availability as height membership",
                number + 1
            );
        }
    }
    assert_eq!(
        definitions, 1,
        "the predicate is stated exactly once, in LayoutPlacement::height_member"
    );

    let scroll = include_str!("../ecs/scroll.rs");
    let layout = include_str!("../ecs/layout.rs");
    assert_eq!(
        scroll.matches("placement.height_eligible(").count(),
        4,
        "every target path in scroll.rs goes through the one entry: command \
         reveal, wheel gesture, scroll timeout, and focus inheritance"
    );
    assert!(
        !scroll.contains("height_member("),
        "scroll.rs aims at targets only; it never needs the retained bound"
    );
    assert_eq!(
        layout.matches("placement.height_eligible(").count(),
        3,
        "layout.rs's three target paths go through the one entry: focus \
         reveal, structural reveal, and reshuffle"
    );
    assert_eq!(
        layout.matches("HeightMembership::Retained").count(),
        1,
        "the clamp names the retained bound once"
    );
}
