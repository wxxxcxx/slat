//! The participation read, against the readers it replaced.
//!
//! Each fixture is one window state. For every fixture the three retired
//! expressions are evaluated straight off the components — that is what
//! `layout::render_snapshot`'s `tiling_eligible` flag,
//! `column_tabs_presentation::item_is_tabs_participant` / `command_window_is_switchable`,
//! and `params::TrackedWindowState` used to do — and compared with
//! [`crate::ecs::participation::Participation`]. The projection is allowed to be
//! the only implementation; it is not allowed to answer differently.
//!
//! Fixtures reuse the harness and the existing parking command rather than
//! restating a world: `TestHarness::new().with_windows(..)` for tracked windows,
//! and `ToggleTiledVisibility` for a parked tile, whose components are private
//! to its own module.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use super::harness::{TestHarness, find_window_entity};
use crate::commands::{Action, Operation};
use crate::ecs::layout::{Column, LayoutStrip, StackItemId, WindowItem};
use crate::ecs::params::Windows;
use crate::ecs::participation::{ParticipationClass, ParticipationExclusion, SizeEvidence};
use crate::ecs::tiled_visibility::ParkedTile;
use crate::ecs::tiling_state::{Tiling, TilingDiagnostic};
use crate::ecs::{
    ActiveWorkspaceMarker, Floating, NativeFullscreen, NativeWindowSizeRange, RetilePending,
    WindowVisibility,
};
use crate::events::Event;
use crate::manager::WindowSizeRange;
use crate::tiling_core::{FloatingReason, TilingState, TooLargeAxes};

/// The render reader this slice replaced: `layout::render_snapshot` wrote
/// `tiling_eligible: !has_sticky_demotion` and `render::item_is_eligible` read
/// that flag.
fn retired_tiling_eligible(world: &World, entity: Entity) -> bool {
    world.get::<Tiling>(entity).is_none()
}

/// The `TrackedWindowState::is_tiled` reader: `!floating`.
fn retired_is_tiled(world: &World, entity: Entity) -> bool {
    world.get::<Floating>(entity).is_none()
}

/// The `TrackedWindowState::is_visible` reader.
fn retired_is_visible(world: &World, entity: Entity) -> bool {
    world.get::<WindowVisibility>(entity).is_none() && world.get::<ParkedTile>(entity).is_none()
}

/// The `item_is_tabs_participant` / `command_window_is_switchable` gate, without
/// the axis-fit half (which the Tabs runtime still owns and which this slice did
/// not touch).
fn retired_is_tabs_participant(world: &World, entity: Entity) -> bool {
    world.get::<WindowVisibility>(entity).is_none()
        && world.get::<Floating>(entity).is_none()
        && world.get::<NativeFullscreen>(entity).is_none()
        && world.get::<ParkedTile>(entity).is_none()
        && world.get::<Tiling>(entity).is_none()
}

/// The projection's answers, owned so the world borrow ends with the read.
#[derive(Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one field per retired reader, so a disagreement names the reader that drifted"
)]
struct Answers {
    is_tiled: bool,
    is_visible: bool,
    tiling_eligible: bool,
    is_tabs_participant: bool,
    class: ParticipationClass,
    size_evidence: SizeEvidence,
}

fn answers(world: &mut World, entity: Entity) -> Answers {
    world
        .run_system_once(move |windows: Windows| {
            let participation = windows
                .participation(entity)
                .expect("fixture window is tracked");
            Answers {
                is_tiled: participation.is_tiled(),
                is_visible: participation.is_visible(),
                tiling_eligible: participation.tiling_eligible(),
                is_tabs_participant: participation.is_tabs_participant(),
                class: participation.class(),
                size_evidence: participation.size_evidence(),
            }
        })
        .expect("the participation read runs")
}

/// Compares every answer the retired readers produced for `entity` with the one
/// projection, and pins the class this fixture is meant to report.
fn assert_answers(
    world: &mut World,
    entity: Entity,
    expected_class: ParticipationClass,
) -> Answers {
    let read = answers(world, entity);
    assert_eq!(
        read.is_tiled,
        retired_is_tiled(world, entity),
        "is_tiled disagreed with the retired `!floating` read"
    );
    assert_eq!(
        read.is_visible,
        retired_is_visible(world, entity),
        "is_visible disagreed with the retired visibility/parked read"
    );
    assert_eq!(
        read.tiling_eligible,
        retired_tiling_eligible(world, entity),
        "tiling_eligible disagreed with the retired render flag"
    );
    assert_eq!(
        read.is_tabs_participant,
        retired_is_tabs_participant(world, entity),
        "is_tabs_participant disagreed with the retired five-boolean gate"
    );
    assert_eq!(read.class, expected_class, "unexpected participation class");
    read
}

fn tiled_harness(count: i32) -> TestHarness {
    let mut harness = TestHarness::new().with_windows(count);
    harness.pump_frames(30);
    harness
}

fn entity(harness: &mut TestHarness, id: crate::platform::WinID) -> Entity {
    find_window_entity(id, harness.world())
}

/// The sticky record one demotion leaves behind, built the way the Tiling
/// writer builds it.
fn sticky_record(world: &mut World, window: Entity, state: TilingState) {
    let strip = world
        .query_filtered::<Entity, With<ActiveWorkspaceMarker>>()
        .single(world)
        .expect("one active strip");
    let item = world
        .get::<LayoutStrip>(strip)
        .and_then(|strip| {
            strip
                .columns()
                .flat_map(Column::items)
                .find(|item| item.contains(window))
                .map(WindowItem::id)
        })
        .unwrap_or(StackItemId(1));
    let tiling = Tiling::sticky(strip, item, state).expect("fixture state is sticky floating");
    world.entity_mut(window).insert(tiling);
}

fn too_large_horizontal() -> TooLargeAxes {
    TooLargeAxes {
        horizontal: true,
        vertical: false,
    }
}

#[test]
fn a_tiled_window_is_tiled_eligible_and_a_participant() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    let read = assert_answers(harness.world(), window, ParticipationClass::Tiled);
    assert!(read.is_tiled && read.is_visible && read.tiling_eligible);
    assert!(read.is_tabs_participant);
    assert!(
        read.size_evidence.is_usable(),
        "the harness records a native size answer"
    );
}

#[test]
fn a_plain_floating_window_keeps_the_floating_placement() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness.world().entity_mut(window).insert(Floating);

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Floating {
            reason: None,
            diagnostic: None,
        },
    );
    assert!(!read.is_tiled && read.is_visible && !read.is_tabs_participant);
    assert!(
        read.tiling_eligible,
        "a plain floating choice carries no sticky demotion"
    );
}

#[test]
fn a_too_large_sticky_float_keeps_its_reason_and_blocks_participation() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    let axes = too_large_horizontal();
    harness.world().entity_mut(window).insert(Floating);
    sticky_record(harness.world(), window, TilingState::FloatingTooLarge(axes));

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Floating {
            reason: Some(FloatingReason::TooLarge(axes)),
            diagnostic: Some(TilingDiagnostic::Unfit),
        },
    );
    assert!(!read.tiling_eligible && !read.is_tabs_participant);
}

#[test]
fn a_constraint_conflict_sticky_float_keeps_its_reason() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness.world().entity_mut(window).insert(Floating);
    sticky_record(
        harness.world(),
        window,
        TilingState::FloatingConstraintConflict,
    );

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Floating {
            reason: Some(FloatingReason::ConstraintConflict),
            diagnostic: Some(TilingDiagnostic::Unfit),
        },
    );
    assert!(!read.tiling_eligible && !read.is_tabs_participant);
}

#[test]
fn a_fit_recovered_float_stays_out_until_an_explicit_retile() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    let reason = FloatingReason::TooLarge(too_large_horizontal());
    harness.world().entity_mut(window).insert(Floating);
    sticky_record(
        harness.world(),
        window,
        TilingState::FloatingFitRecovered(reason),
    );

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Floating {
            reason: Some(reason),
            diagnostic: Some(TilingDiagnostic::FitRecovered),
        },
    );
    assert!(
        !read.is_tiled && !read.tiling_eligible && !read.is_tabs_participant,
        "recovery alone is not re-admission (ADR 0024)"
    );
}

#[test]
fn an_unknown_native_size_answer_is_pending_and_never_unbounded() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness
        .world()
        .entity_mut(window)
        .insert(NativeWindowSizeRange::Unknown);

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Pending { retile: false },
    );
    assert_eq!(read.size_evidence, SizeEvidence::Unknown);
    assert!(!read.size_evidence.is_usable(), "Unknown is not a bound");
    assert!(
        read.is_tiled && read.tiling_eligible,
        "pending evidence changes no gate, it only reports what is known"
    );
}

#[test]
fn an_undeclared_native_size_answer_is_an_answer_without_a_bound() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness
        .world()
        .entity_mut(window)
        .insert(NativeWindowSizeRange::Undeclared);

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Pending { retile: false },
    );
    assert_eq!(
        read.size_evidence,
        SizeEvidence::Undeclared,
        "the WindowServer's all-zero record is its own answer, not unknown"
    );
    assert!(
        !read.size_evidence.is_usable(),
        "declaring no constraints states no bound, so it is not usable evidence"
    );
    assert!(
        read.is_tiled && read.tiling_eligible,
        "an undeclared answer changes no gate, it only reports what is known"
    );
}

#[test]
fn a_window_with_no_native_size_record_is_pending_too() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness
        .world()
        .entity_mut(window)
        .remove::<NativeWindowSizeRange>();

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Pending { retile: false },
    );
    assert_eq!(read.size_evidence, SizeEvidence::Unrecorded);
    assert!(!read.size_evidence.is_usable());
}

#[test]
fn a_waiting_retile_is_reported_as_pending() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness
        .world()
        .entity_mut(window)
        .insert(RetilePending(std::time::Duration::from_secs(1)));

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Pending { retile: true },
    );
    assert!(read.is_tiled && read.tiling_eligible);
}

#[test]
fn minimized_and_hidden_windows_are_excluded_from_the_tiling_view() {
    let mut harness = tiled_harness(2);
    let minimized = entity(&mut harness, 0);
    let hidden = entity(&mut harness, 1);
    harness
        .world()
        .entity_mut(minimized)
        .insert(WindowVisibility::Minimized);
    harness
        .world()
        .entity_mut(hidden)
        .insert(WindowVisibility::Hidden);

    for window in [minimized, hidden] {
        let read = assert_answers(
            harness.world(),
            window,
            ParticipationClass::Excluded(ParticipationExclusion::NotVisible),
        );
        assert!(
            read.is_tiled && !read.is_visible && !read.is_tabs_participant,
            "visibility is independent of the tiled placement it excludes"
        );
    }
}

#[test]
fn a_native_fullscreen_window_is_excluded_and_keeps_its_placement() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness.world().entity_mut(window).insert(NativeFullscreen);

    let read = assert_answers(
        harness.world(),
        window,
        ParticipationClass::Excluded(ParticipationExclusion::NativeFullscreen),
    );
    assert!(read.tiling_eligible && !read.is_tabs_participant);
}

#[test]
fn a_parked_tile_keeps_its_membership_and_loses_its_participation() {
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(0);
    harness.pump_frames(30);
    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::ToggleTiledVisibility),
    });
    harness.pump_frames(30);

    let windows = (0..3)
        .map(|id| entity(&mut harness, id))
        .collect::<Vec<_>>();
    let parked = windows
        .iter()
        .filter(|window| harness.world().get::<ParkedTile>(**window).is_some())
        .count();
    assert_eq!(parked, windows.len(), "every tile parks at an edge");
    for window in windows {
        let read = assert_answers(
            harness.world(),
            window,
            ParticipationClass::Excluded(ParticipationExclusion::Parked),
        );
        assert!(
            read.is_tiled && read.tiling_eligible && !read.is_visible,
            "parking retains membership; it removes the window from the view"
        );
        assert!(!read.is_tabs_participant);
    }
}

#[test]
fn both_members_of_a_native_tab_item_answer_alike() {
    let mut harness = tiled_harness(2);
    let first = entity(&mut harness, 0);
    let second = entity(&mut harness, 1);
    let strip_entity = harness
        .world()
        .query_filtered::<Entity, With<ActiveWorkspaceMarker>>()
        .single(harness.world())
        .expect("one active strip");
    {
        let mut strip = harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .expect("active strip");
        strip.remove(first);
        strip.remove(second);
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[first, second]).expect("one native tab group"),
        ]));
    }

    let representative = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .and_then(|strip| strip.item_representative(first, None))
        .expect("the item has a representative");
    let sibling = if representative == first {
        second
    } else {
        first
    };
    assert_ne!(
        representative, sibling,
        "the fixture has one representative and one dormant member"
    );

    let representative_read =
        assert_answers(harness.world(), representative, ParticipationClass::Tiled);
    let sibling_read = assert_answers(harness.world(), sibling, ParticipationClass::Tiled);
    assert_eq!(
        representative_read, sibling_read,
        "the item's render eligibility and its per-member Tabs participation read the same answer"
    );
    assert!(representative_read.is_tabs_participant && sibling_read.is_tabs_participant);
}

#[test]
fn one_demoted_member_removes_the_whole_item_from_participation() {
    let mut harness = tiled_harness(2);
    let first = entity(&mut harness, 0);
    let second = entity(&mut harness, 1);
    let strip_entity = harness
        .world()
        .query_filtered::<Entity, With<ActiveWorkspaceMarker>>()
        .single(harness.world())
        .expect("one active strip");
    {
        let mut strip = harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .expect("active strip");
        strip.remove(first);
        strip.remove(second);
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[first, second]).expect("one native tab group"),
        ]));
    }

    let axes = too_large_horizontal();
    harness.world().entity_mut(second).insert(Floating);
    sticky_record(harness.world(), second, TilingState::FloatingTooLarge(axes));

    let demoted = assert_answers(
        harness.world(),
        second,
        ParticipationClass::Floating {
            reason: Some(FloatingReason::TooLarge(axes)),
            diagnostic: Some(TilingDiagnostic::Unfit),
        },
    );
    let intact = assert_answers(harness.world(), first, ParticipationClass::Tiled);
    assert!(intact.is_tabs_participant);
    assert!(
        !demoted.is_tabs_participant,
        "the Tabs gate asks every member, so one demotion refuses the item"
    );
}

#[test]
fn an_unknown_window_has_no_participation_answer() {
    let mut harness = tiled_harness(1);
    let stray = harness.world().spawn_empty().id();
    let answer = harness
        .world()
        .run_system_once(move |windows: Windows| windows.participation(stray).is_some())
        .expect("the participation read runs");
    assert!(!answer, "an untracked entity is not a tracked window");
}

#[test]
fn a_known_bounded_native_range_is_usable_evidence() {
    let mut harness = tiled_harness(1);
    let window = entity(&mut harness, 0);
    harness
        .world()
        .entity_mut(window)
        .insert(NativeWindowSizeRange::Known(WindowSizeRange {
            min: crate::manager::Size::new(100, 100),
            max: crate::manager::Size::new(900, 900),
        }));
    let read = assert_answers(harness.world(), window, ParticipationClass::Tiled);
    assert_eq!(read.size_evidence, SizeEvidence::Bounded);
    assert!(read.size_evidence.is_usable());
}
