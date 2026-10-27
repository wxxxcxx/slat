//! The placement fact has one writer, and the strip membership follows it.
//!
//! [`crate::ecs::placement::apply_placement`] is the only production code that
//! states whether a tracked window occupies a position in its Space's strip
//! ([ADR 0041](../../docs/adr/0041-placement-is-one-fact-and-one-writer.md)). Each
//! test here drives one real entry — a command, a config rule, a capability
//! refusal, tabs policy, an explicit retile, a Space reassignment, a
//! minimize/restore cycle — and asserts the two halves of that decision together:
//! the `Floating` marker and the strip membership.
//!
//! The combinations that must never appear are stated once, in
//! [`assert_placement_is_consistent`], and every fixture below ends with it.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use super::harness::{TestHarness, find_window_entity};
use super::*;
use crate::commands::{Action, Operation};
use crate::ecs::layout::{LayoutStrip, StackItemId};
use crate::ecs::tiling_state::{Tiling, TilingDecision, write_decision};
use crate::ecs::workspace::WindowSpaceReassignmentPending;
use crate::ecs::{
    ActiveWorkspaceMarker, Floating, RetilePending, RetileWindow, WindowDefaultsApplied,
    WindowDefaultsPending, WindowVisibility,
};
use crate::events::Event;
use crate::manager::{Size, WindowSizeRange, WindowSizeRangeObservation};
use crate::tiling_core::{FloatingReason, TilingState, TooLargeAxes};

/// Every placement fact one window states, read in one pass so no frame can
/// change them between two answers.
#[derive(Debug, PartialEq, Eq)]
struct Placement {
    floating: bool,
    /// How many strips hold the window. A tracked window is in exactly one Space
    /// strip while tiled, and in none while floating.
    member_of: usize,
    retile_pending: bool,
    sticky: bool,
}

fn placement(harness: &mut TestHarness, entity: Entity) -> Placement {
    let world = harness.world();
    let floating = world.get::<Floating>(entity).is_some();
    let retile_pending = world.get::<RetilePending>(entity).is_some();
    let sticky = world.get::<Tiling>(entity).is_some();
    let mut strips = world.query::<&LayoutStrip>();
    let member_of = strips
        .iter(world)
        .filter(|strip| strip.contains(entity))
        .count();
    Placement {
        floating,
        member_of,
        retile_pending,
        sticky,
    }
}

/// The two combinations placement and policy must never form.
///
/// A floating window reserves no column, so it is in no strip; a sticky record
/// means tabs policy holds the item outside the layout, so it cannot be present
/// without the placement that goes with it (ADR 0024, ADR 0031). The third
/// answer — `RetilePending` — is legal only on a window that is outside the
/// layout, because it names an attempt to bring it back.
fn assert_placement_is_consistent(harness: &mut TestHarness, entity: Entity) -> Placement {
    let facts = placement(harness, entity);
    assert!(
        !facts.floating || facts.member_of == 0,
        "{entity} is floating and still a member of {} strip(s): {facts:?}",
        facts.member_of
    );
    assert!(
        !facts.sticky || facts.floating,
        "{entity} carries a sticky tiling record without the placement that goes with it: {facts:?}"
    );
    assert!(
        !facts.retile_pending || facts.floating,
        "{entity} is a layout member waiting for a retile: {facts:?}"
    );
    facts
}

fn assert_outside_layout(harness: &mut TestHarness, entity: Entity) -> Placement {
    let facts = assert_placement_is_consistent(harness, entity);
    assert!(
        facts.floating,
        "{entity} must be outside the layout: {facts:?}"
    );
    assert_eq!(
        facts.member_of, 0,
        "{entity} must hold no column: {facts:?}"
    );
    facts
}

/// A landed window owes nothing to the defaults transaction: the pending and
/// applied halves are both retired by the stage that placed it.
fn assert_finished_defaults(harness: &mut TestHarness, entity: Entity) {
    let world = harness.world();
    assert!(
        world.get::<WindowDefaultsPending>(entity).is_none(),
        "{entity} still owes a defaults retry"
    );
    assert!(
        world.get::<WindowDefaultsApplied>(entity).is_none(),
        "{entity} is placed, so its applied latch is retired too"
    );
}

fn assert_member(harness: &mut TestHarness, entity: Entity) -> Placement {
    let facts = assert_placement_is_consistent(harness, entity);
    assert!(
        !facts.floating,
        "{entity} must be a layout member: {facts:?}"
    );
    assert_eq!(
        facts.member_of, 1,
        "{entity} must be in exactly one strip: {facts:?}"
    );
    facts
}

fn dispatch(harness: &mut TestHarness, action: Action) {
    harness
        .world()
        .write_message(Event::action_requested(action));
    harness.world().run_schedule(PreUpdate);
}

fn too_large_both_axes() -> WindowSizeRange {
    WindowSizeRange {
        min: Size::new(TEST_DISPLAY_WIDTH + 400, TEST_DISPLAY_HEIGHT + 400),
        max: Size::new(i32::MAX, i32::MAX),
    }
}

fn too_large_horizontal() -> TooLargeAxes {
    TooLargeAxes {
        horizontal: true,
        vertical: false,
    }
}

fn sticky_record(strip: Entity) -> Tiling {
    Tiling::sticky(
        strip,
        StackItemId(999),
        TilingState::FloatingTooLarge(too_large_horizontal()),
    )
    .expect("a too-large state is sticky floating")
}

fn active_strip(harness: &mut TestHarness) -> Entity {
    let world = harness.world();
    world
        .query_filtered::<Entity, With<ActiveWorkspaceMarker>>()
        .single(world)
        .expect("one active strip")
}

fn config_rule_float() -> crate::config::Config {
    crate::config::Config::try_from(
        r#"{"windows":{"float":{"title":"^Floating$","floating":true}}}"#,
    )
    .expect("the float rule is valid")
}

fn harness() -> TestHarness {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(20);
    harness
}

/// Entry 1 — a user command: `ToggleFloating` floats the focused window, and the
/// value the writer states is the same placement the strip reflects.
#[test]
fn a_user_toggle_states_the_placement_and_the_membership_together() {
    let mut harness = harness();
    let entity = find_window_entity(0, harness.world());
    assert_member(&mut harness, entity);

    dispatch(&mut harness, Action::Window(Operation::ToggleFloating));
    harness.pump_frames(5);

    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        !facts.sticky,
        "a user float is not a sticky tabs policy decision"
    );
    assert!(
        !facts.retile_pending,
        "the writer retires a queued retile with the placement it contradicts"
    );
}

/// The same command twice: the second one asks to tile again, so the window is a
/// member of its Space's strip and carries no placement fact.
#[test]
fn a_second_toggle_re_enters_the_layout_through_the_retile_owner() {
    let mut harness = harness();
    let entity = find_window_entity(0, harness.world());
    dispatch(&mut harness, Action::Window(Operation::ToggleFloating));
    harness.pump_frames(5);
    assert_outside_layout(&mut harness, entity);

    dispatch(&mut harness, Action::Window(Operation::ToggleFloating));
    harness.pump_frames(20);

    let facts = assert_member(&mut harness, entity);
    assert!(
        !facts.retile_pending,
        "the accepted retile retires its latch"
    );
}

/// Entry 2 — a configuration rule. A rule that says "float" reaches the same
/// writer as a command, and the window holds no column from the moment its
/// defaults settle.
#[test]
fn a_config_rule_float_holds_no_column() {
    let mut harness = TestHarness::new()
        .with_config(config_rule_float())
        .with_window(1, |window| window.title = "Floating".into());
    harness.pump_frames(30);

    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);
    assert_finished_defaults(&mut harness, entity);
}

/// Entry 3 — a capability refusal: the window's subrole excludes it from tiling
/// without a rule and without a sticky policy record.
#[test]
fn a_capability_float_holds_no_column() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);

    let entity = find_window_entity(1, harness.world());
    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        !facts.sticky,
        "a capability refusal is not a size-policy demotion"
    );
    assert_finished_defaults(&mut harness, entity);
}

/// Entry 4 — spawn-time defaults: a window admitted as floating holds no column
/// from its first frame, before any rule, retile, or command could have run.
#[test]
fn a_spawn_time_float_is_outside_the_layout_from_the_start() {
    let mut harness = TestHarness::new().with_window(1, |window| window.default_floating = true);
    harness.pump_frames(2);

    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness.pump_frames(20);
    assert_outside_layout(&mut harness, entity);
}

/// Entry 5 — tabs policy: a window whose native minimum does not fit any
/// orientation of the viewport is demoted. The record and the placement appear
/// together, and the item leaves its column in the same transaction.
#[test]
fn a_sticky_demotion_states_the_record_and_the_placement_together() {
    let too_large = too_large_both_axes();
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(too_large));
    });
    harness.pump_frames(40);

    let entity = find_window_entity(1, harness.world());
    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        facts.sticky,
        "an item that cannot tile carries the sticky policy record"
    );
}

/// Entry 6 — the explicit retile of an ordinary float: the placement is
/// withdrawn, the latch goes with it, and the strip entry that follows is the one
/// structural owner's.
///
/// A *sticky* demotion is not accepted here: `prepare_retile` refuses a retile
/// while the record exists (ADR 0024), which is why the record's withdrawal is
/// tested through the sticky writer rather than through this entry.
#[test]
fn an_accepted_retile_withdraws_the_placement_and_enters_the_strip() {
    let mut harness = TestHarness::new()
        .with_config(config_rule_float())
        .with_window(1, |window| window.title = "Floating".into());
    harness.pump_frames(30);
    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness.world().trigger(RetileWindow(entity));
    harness.pump_frames(20);

    let facts = assert_member(&mut harness, entity);
    assert!(
        !facts.sticky,
        "an ordinary float carries no record to withdraw"
    );
    assert!(!facts.retile_pending);
}

/// A Space move re-runs the defaults for the moved surface. A demoted item must
/// come out of that transaction still outside the layout: tabs policy owns its
/// placement until an explicit retile withdraws the record, so the defaults may
/// not insert it into the new Space's strip.
#[test]
fn a_space_move_never_re_tiles_a_demoted_item() {
    let other = TEST_WORKSPACE_ID + 1;
    let too_large = too_large_both_axes();
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, other],
        )
        .with_window(1, |window| {
            window.native_size_range = Some(WindowSizeRangeObservation::Bounded(too_large));
        });
    harness.pump_frames(40);
    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness
        .mock_state
        .update_window(1, |window| window.workspace_id = other);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(40);

    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        facts.sticky,
        "the demotion survives the move: tabs policy still owns the placement"
    );
}

/// Entry 7 — a retile deferred by an unreadable capability keeps the placement
/// and arms the latch together, so the window is never "a member waiting to be
/// floated" or "floating with nothing to retry".
#[test]
fn a_deferred_retile_keeps_the_placement_and_arms_the_latch() {
    let config =
        crate::config::Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
    let mut harness = TestHarness::new().with_config(config).with_windows(1);
    harness.pump_frames(20);
    let entity = find_window_entity(0, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness
        .mock_state
        .update_window(0, |window| window.capabilities_available = false);
    harness.world().trigger(RetileWindow(entity));
    harness.world().flush();

    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        facts.retile_pending,
        "a deferred retile arms one retry beside the placement: {facts:?}"
    );
}

/// The other deferral: a native Space reassignment in flight holds the retile
/// without dropping the placement, so the window is never "a member waiting to be
/// floated" while its Space membership is frozen.
#[test]
fn a_space_reassignment_defers_the_retile_beside_the_placement() {
    let config =
        crate::config::Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#).unwrap();
    let mut harness = TestHarness::new().with_config(config).with_windows(1);
    harness.pump_frames(20);
    let entity = find_window_entity(0, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness
        .world()
        .entity_mut(entity)
        .insert(WindowSpaceReassignmentPending::for_test(0));
    harness.world().trigger(RetileWindow(entity));
    harness.world().flush();

    let facts = assert_outside_layout(&mut harness, entity);
    assert!(
        facts.retile_pending,
        "the reassignment deferral arms the retry beside the placement: {facts:?}"
    );
}

/// A minimize and a restore never turn a floating window into a strip member, and
/// they never leave a column reserved for it.
#[test]
fn a_visibility_cycle_leaves_a_floating_window_outside_the_layout() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.subrole = "Quick Look".into();
        window.default_floating = true;
    });
    harness.pump_frames(30);
    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);

    harness
        .world()
        .entity_mut(entity)
        .insert(WindowVisibility::Minimized);
    harness.pump_frames(10);
    assert_outside_layout(&mut harness, entity);

    harness
        .world()
        .entity_mut(entity)
        .remove::<WindowVisibility>();
    harness.pump_frames(20);
    assert_outside_layout(&mut harness, entity);
}

/// The negative fixture: nothing in the ordinary path states a placement fact.
/// A tiled window stays tiled for as long as no entry asks otherwise.
#[test]
fn an_ordinary_window_never_becomes_floating_without_an_entry() {
    let mut harness = harness();
    for id in 0..2 {
        let entity = find_window_entity(id, harness.world());
        for _ in 0..5 {
            harness.pump_frames(2);
            let facts = assert_member(&mut harness, entity);
            assert!(!facts.sticky);
            assert!(!facts.retile_pending);
        }
    }
}

/// A sticky record never outlives the placement it describes: the demotion and
/// the withdrawal each state both, and no fixture leaves the record behind alone.
#[test]
fn a_sticky_record_never_outlives_its_placement() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);
    let entity = find_window_entity(0, harness.world());
    let strip = active_strip(&mut harness);
    let demoted = sticky_record(strip);
    for decision in [
        TilingDecision::Demote(demoted),
        TilingDecision::Diagnose(demoted),
        TilingDecision::Refuse,
        TilingDecision::Retile,
    ] {
        let world = harness.world();
        world
            .run_system_once(move |mut commands: Commands| {
                write_decision(&mut commands, &[entity], decision);
            })
            .expect("the sticky policy writer runs");
        harness.pump_frames(3);
        let facts = assert_placement_is_consistent(&mut harness, entity);
        assert_eq!(
            facts.sticky, facts.floating,
            "{decision:?} must state the record and the placement together: {facts:?}"
        );
    }
}

/// Every placement the runtime can produce is one of the two shapes the writer
/// states; a floating window with no reason and a member with a reason are not
/// among them.
#[test]
fn the_runtime_only_produces_allowed_placement_combinations() {
    let mut harness = TestHarness::new()
        .with_config(config_rule_float())
        .with_window(1, |window| window.title = "Floating".into());
    harness = harness.with_window(2, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(too_large_both_axes()));
    });
    harness = harness.with_window(3, |_| {});
    harness.pump_frames(40);

    for id in 1..4 {
        let entity = find_window_entity(id, harness.world());
        assert_placement_is_consistent(&mut harness, entity);
    }
}

/// One production writer. The scan is a text check because the property is
/// structural: a new entry that writes the marker itself would pass every
/// behavioural test above until the frame it forgot the strip edit.
#[test]
fn the_placement_fact_has_one_production_writer() {
    const WRITES: [&str; 8] = [
        ".insert(Floating)",
        ".try_insert(Floating)",
        ".insert((Floating,",
        ".try_insert((Floating,",
        ".remove::<Floating>()",
        ".try_remove::<Floating>()",
        ".remove::<(Floating,",
        ".try_remove::<(Floating,",
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut scanned = 0usize;
    let mut offenders = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("the source tree is readable") {
            let path = entry.expect("a readable directory entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == "tests") {
                    continue;
                }
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            if path.file_name().is_some_and(|name| name == "placement.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a readable source file");
            scanned += 1;
            // A fixture may arrange the marker it is testing around; the claim is
            // about production code, so the file's test module is not scanned.
            let production = text.split("\nmod tests {").next().unwrap_or(&text);
            for (number, line) in production.lines().enumerate() {
                if WRITES.iter().any(|write| line.contains(write)) {
                    offenders.push(format!("{}:{} {}", path.display(), number + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        scanned > 50,
        "the scan must reach the tree, saw {scanned} files"
    );
    assert!(
        offenders.is_empty(),
        "the placement fact is written outside its one writer: {offenders:#?}"
    );
}

/// The sticky policy writer adapts the record to the placement writer instead of
/// stating the marker itself, which is why the scan above has exactly one
/// allowed file.
#[test]
fn the_sticky_policy_writer_delegates_the_placement_half() {
    let tiling_state = include_str!("../ecs/tiling_state.rs");
    assert!(
        tiling_state.contains("apply_placement("),
        "the sticky writer states the placement through the one writer"
    );
    assert!(
        !tiling_state.contains(".insert(Floating)"),
        "the sticky writer must not write the marker itself"
    );
}

/// Reason for the three records the demotion fixture builds: a `TooLarge` state
/// is sticky, and its reason is the one the wrapper reports.
#[test]
fn the_demotion_fixture_records_its_reason() {
    let mut world = World::new();
    let strip = world.spawn_empty().id();
    assert_eq!(
        sticky_record(strip).reason(),
        Some(FloatingReason::TooLarge(too_large_horizontal()))
    );
}

/// Entry 12 — a deferred decision is applied by both stages and is not a
/// placement in either: the window stays outside the layout, the defaults
/// transaction keeps retrying, and no frame write happens on its behalf.
#[test]
fn a_deferred_window_stays_pending_through_both_stages() {
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.capabilities_available = false;
    });
    harness.pump_frames(20);

    let entity = find_window_entity(1, harness.world());
    assert_outside_layout(&mut harness, entity);
    let world = harness.world();
    assert!(
        world.get::<WindowDefaultsPending>(entity).is_some(),
        "the defaults transaction still retries"
    );
    assert!(
        world.get::<WindowDefaultsApplied>(entity).is_none(),
        "a defer is never a landing"
    );
    assert_eq!(
        harness.mock_state.frame_write_attempts(1),
        0,
        "a deferred window gets no frame of its own"
    );

    harness
        .mock_state
        .update_window(1, |window| window.capabilities_available = true);
    harness.pump_frames(70);

    assert_member(&mut harness, entity);
    let world = harness.world();
    assert!(
        world.get::<WindowDefaultsPending>(entity).is_none(),
        "the settled arrival finishes the transaction"
    );
    assert!(
        world.get::<WindowDefaultsApplied>(entity).is_none(),
        "the final stage retires both halves of the latch"
    );
}

/// One landing per decision. The scan is textual because the property is
/// structural: a second copy of "what Tile / Float / Defer mean" would pass every
/// behavioural test above until the two copies drifted, which is what audit A13
/// found. `layout_decision` stays a queryable question; this pins how an answer
/// is *applied*.
#[test]
fn one_landing_applies_a_layout_decision() {
    fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
        let from = source
            .find(start)
            .unwrap_or_else(|| panic!("the source contains {start:?}"))
            + start.len();
        let to = source[from..]
            .find(end)
            .unwrap_or_else(|| panic!("{end:?} follows {start:?}"))
            + from;
        &source[from..to]
    }

    let placement = include_str!("../ecs/placement.rs");
    let triggers = include_str!("../ecs/triggers.rs");
    let defaults = between(
        triggers,
        "fn apply_window_defaults(",
        "fn apply_window_positions(",
    );
    let positions = between(
        triggers,
        "fn apply_window_positions(",
        "fn window_removal_trigger(",
    );

    for (name, body) in [
        ("apply_window_defaults", defaults),
        ("apply_window_positions", positions),
    ] {
        assert_eq!(
            body.matches("apply_layout_decision(").count(),
            1,
            "{name} must land its decision through the one entry"
        );
        assert!(
            !body.contains("apply_placement("),
            "{name} must not state the placement itself; the landing does"
        );
    }
    assert_eq!(
        triggers.matches("apply_layout_decision(").count(),
        2,
        "only the two stages may land a decision"
    );
    assert_eq!(
        placement
            .matches("pub(crate) fn apply_layout_decision(")
            .count(),
        1,
        "the landing itself has one implementation"
    );
}
