//! Ticket 05: the selected tab has one authority — the coordinator's confirmed
//! focus — and legacy tab groups carry a remembered selection (`tabs[0]`) that
//! the projection keeps in sync.
//!
//! The shared prerequisite below puts the two stores in deliberate disagreement
//! that survives: the coordinator confirms `b`, the marker is on `b`, but the
//! group's memory is `[a, b]` (the observation order). Every representative
//! reader must answer `b`. On the old `top()` family it answered `a`, so these
//! tests are discriminating.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use super::*;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{ConfirmedFocus, Windows};
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::{
    DesiredWindowFrame, FocusedMarker, PresentedWindowFrame, WindowFrameCommitSuspended,
    WindowFrameMotion,
};

pub(crate) struct Divergence {
    pub(crate) harness: TestHarness,
    pub(crate) a: Entity,
    pub(crate) b: Entity,
}

fn confirmed(harness: &mut TestHarness) -> Option<Entity> {
    harness
        .world()
        .resource::<FocusCoordinator>()
        .snapshot()
        .confirmed_entity()
}

fn focus_read(harness: &mut TestHarness) -> Option<Entity> {
    harness
        .world()
        .run_system_once(|windows: Windows| windows.focused().map(|(_, entity)| entity))
        .unwrap()
}

/// The primary strip's first column as tab members, or the raw members of
/// whatever column holds `probe` (used only where a `NativeTabs` column is expected).
fn native_tabs_of(world: &mut World) -> Vec<Entity> {
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    let column = strip.get(0).unwrap();
    assert_eq!(
        column.items().len(),
        1,
        "expected one logical item, got {column:?}"
    );
    column.items()[0].members().to_vec()
}

fn revision(world: &mut World) -> u64 {
    world
        .query::<&LayoutStrip>()
        .single(world)
        .unwrap()
        .structure_revision()
}

/// Confirm A via the trigger, then confirm B, then regroup `[a, b]` after the
/// fact so the memory stays at the observation order while the confirmed focus
/// is `b`. The projection gate (coordinator unchanged) and the singleton's
/// early return let this mismatch survive; pumping two more frames confirms it
/// does not self-heal.
pub(crate) fn divergent_harness() -> Divergence {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let a = find_window_entity(0, harness.world());
    let b = find_window_entity(1, harness.world());
    assert_eq!(
        confirmed(&mut harness),
        Some(a),
        "precondition: A confirmed"
    );

    harness.mock_state.focus_window(1);
    harness.pump_frames(10);
    assert_eq!(
        confirmed(&mut harness),
        Some(b),
        "precondition: B confirmed"
    );
    assert!(harness.world().get::<FocusedMarker>(b).is_some());

    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        strip.append_tab_group(&[a, b]);
    }
    harness.pump_frames(2);
    assert_eq!(
        native_tabs_of(harness.world()),
        vec![a, b],
        "the mismatch must survive the projection gate"
    );
    Divergence { harness, a, b }
}

/// AC-2: every representative reader answers the confirmed member on the
/// divergent strip.
#[test]
fn representative_readers_answer_the_confirmed_member() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();

    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            let strip = strips.iter().next().unwrap();
            (
                strip.all_columns(focused),
                strip.get(0).unwrap().representative(focused),
                strip.get(0).unwrap().representative_at_or_last(0, focused),
            )
        })
        .unwrap();
    assert_eq!(answers.0, vec![b]);
    assert_eq!(answers.1, Some(b));
    assert_eq!(answers.2, Some(b));
    assert_ne!(answers.1, Some(a));
}

/// AC-9(e): the numeric-focus branch inside `command_move_focus` addresses the
/// target column's representative. When the confirmed focus sits in another
/// column, the entry answers the remembered member — the same address as before
/// the focus-aware resolver, bit for bit.
#[test]
fn numeric_focus_outside_the_target_column_answers_the_memory() {
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(30);
    let a = find_window_entity(0, harness.world());
    let b = find_window_entity(1, harness.world());
    let c = find_window_entity(2, harness.world());
    assert_eq!(confirmed(&mut harness), Some(a));

    // `[Single(a), NativeTabs([b, c])]`: the confirmed focus `a` is outside the tab
    // column, so its representative is the remembered member `b`.
    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        strip.append_tab_group(&[b, c]);
    }
    harness.pump_frames(2);
    {
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        assert_eq!(
            strip.get(0).unwrap().member_groups(),
            vec![vec![a]],
            "column 0 must stay the single window `a`"
        );
        assert_eq!(
            strip.get(1).unwrap().member_groups(),
            vec![vec![b, c]],
            "column 1 must hold the tab group `[b, c]`"
        );
    }

    harness
        .world()
        .write_message(crate::events::Event::action_requested(
            crate::commands::Action::Window(crate::commands::Operation::Focus(
                crate::commands::Direction::Nth(1),
            )),
        ));
    harness.pump_frames(10);

    assert!(
        harness.world().get::<FocusedMarker>(b).is_some(),
        "Nth(1) with focus outside the tab column must focus the remembered member"
    );
    assert!(harness.world().get::<FocusedMarker>(c).is_none());
}

/// AC-3 (end-to-end): the write gate suspends the inactive tab and lets the
/// representative commit.
#[test]
fn commit_gate_suspends_the_inactive_tab() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();

    for entity in [a, b] {
        let frame = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .unwrap()
            .0;
        let target = IRect::from_corners(frame.min, frame.max + IVec2::new(300, 0));
        harness
            .world()
            .entity_mut(entity)
            .insert((DesiredWindowFrame(target), WindowFrameMotion));
    }

    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .get::<WindowFrameCommitSuspended>(a)
            .is_some(),
        "the inactive tab must be suspended by the commit gate"
    );
    assert!(
        harness
            .world()
            .get::<WindowFrameCommitSuspended>(b)
            .is_none(),
        "the representative tab must be allowed to commit"
    );
}

/// AC-3 (structural, persistent): the four focus-aware write gates declare the
/// minimal confirmed-focus reader and pass it as `is_inactive_tab`'s second
/// argument.
///
/// The compiler already forces *an* argument now that the signature gained a
/// parameter, but it cannot stop a caller from passing `None` — which silently
/// restores the old "unconditional first" rule — nor keep the four systems from
/// dropping their `ConfirmedFocus` source. This grep-based lock covers both, so
/// a later refactor that re-splits the read path cannot pass review unnoticed.
#[test]
fn r4_write_gates_declare_and_pass_the_confirmed_focus_reader() {
    let systems = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ecs/systems.rs"));
    let geometry = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/ecs/window_geometry.rs"
    ));
    let reconcile = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ecs/reconcile.rs"));

    assert!(
        systems.contains("focused: super::params::ConfirmedFocus<'w, 's>"),
        "systems.rs `WindowFrameCommitCtx` must declare a ConfirmedFocus field"
    );
    assert_eq!(
        systems
            .matches("strip.is_inactive_tab(entity, focused)")
            .count(),
        1,
        "systems.rs must pass the confirmed focus to the commit gate"
    );

    assert_eq!(
        geometry
            .matches("focused: super::params::ConfirmedFocus")
            .count(),
        2,
        "both window-geometry systems must declare a ConfirmedFocus parameter"
    );
    assert_eq!(
        geometry
            .matches("strip.is_inactive_tab(entity, focused.focused())")
            .count(),
        2,
        "both window-geometry gates must pass the confirmed focus"
    );

    assert!(
        reconcile.contains("focused: super::params::ConfirmedFocus<'w, 's>"),
        "reconcile.rs `ReconcileState` must declare a ConfirmedFocus field"
    );
    assert_eq!(
        reconcile
            .matches("strip.is_inactive_tab(entity, focused)")
            .count(),
        1,
        "reconcile.rs must pass the confirmed focus to the inactivity gate"
    );
}

/// Risk 9 (behavior lock): `project_confirmed_focus` writes `&mut LayoutStrip`
/// and the commit gate reads `&LayoutStrip` in the same `PostUpdate`, with no
/// declared order between them (the focus chain only orders the projection
/// relative to its chain siblings, and its `reconcile_tiled_stacking.after`
/// edge pins only that link). The gate's answers are invariant under the
/// projection's write **whenever the gate's focus read names a group member**:
/// `is_inactive_tab` then prefers the confirmed member and the projection only
/// reorders the group's own memory, so both directions are acceptable.
///
/// Known exception (not locked here): when the focus read is `None` (marker
/// stranded on an unavailable window) or names an entity outside the group,
/// The representative resolver falls back to the item's first member, so the answer *does*
/// depend on the memory order the projection wrote. That leg is rare in an
/// AC-3 frame (a confirmed member holds the marker) and self-heals on the next
/// confirmed-target change; it is recorded rather than asserted.
#[test]
fn commit_gate_answers_are_invariant_under_the_projection_write() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();

    let before = {
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        (
            strip.is_inactive_tab(a, Some(b)),
            strip.is_inactive_tab(b, Some(b)),
        )
    };
    assert_eq!(
        before,
        (true, false),
        "the inactive member is suspended, the representative is not"
    );

    harness
        .world()
        .run_system_once(crate::ecs::focus::project_confirmed_focus)
        .unwrap();
    assert_eq!(native_tabs_of(harness.world()), vec![b, a]);

    let after = {
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        (
            strip.is_inactive_tab(a, Some(b)),
            strip.is_inactive_tab(b, Some(b)),
        )
    };
    assert_eq!(
        after, before,
        "the commit gate answer must not depend on which memory order the projection wrote"
    );
}

/// AC-5: the Lua window set's selected index follows the confirmed member.
#[test]
fn window_set_selected_follows_the_confirmed_member() {
    use crate::ecs::state::QueryStateParams;

    let Divergence { mut harness, .. } = divergent_harness();
    let set = harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract_window_set())
        .unwrap();
    let workspace = set.workspace(TEST_WORKSPACE_ID).unwrap();
    let column = workspace
        .columns
        .iter()
        .find(|column| column.windows().count() == 2)
        .expect("the tab column is present");
    assert_eq!(column.selected, 1, "selected must point at B");
    assert_eq!(column.windows().nth(column.selected).unwrap().id, 1);
    assert_eq!(column.top().unwrap().id, 1, "top() follows selected");
}

/// AC-6: the projection writes the memory in `PostUpdate`, so the observation
/// frame's pre-projection probe still sees the old memory and revision, and the
/// next frame sees the moved memory and a bumped revision.
#[derive(Resource, Default)]
struct ProbeLog(Vec<(u64, bool, Vec<Entity>)>);

fn probe_strip(mut log: ResMut<ProbeLog>, strips: Query<(Entity, Ref<LayoutStrip>)>) {
    for (_, strip) in &strips {
        let tabs = strip.get(0).ok().map_or_else(Vec::new, |column| {
            column
                .items()
                .first()
                .map(|item| item.members().to_vec())
                .unwrap_or_default()
        });
        log.0
            .push((strip.structure_revision(), strip.is_changed(), tabs));
    }
}

#[test]
fn selection_memory_syncs_on_the_projection_frame() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let a = find_window_entity(0, harness.world());
    let b = find_window_entity(1, harness.world());
    assert_eq!(confirmed(&mut harness), Some(a));

    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        strip.append_tab_group(&[a, b]);
    }
    harness.pump_frames(2);
    assert_eq!(native_tabs_of(harness.world()), vec![a, b]);

    harness.world().init_resource::<ProbeLog>();
    harness.app.add_systems(
        PostUpdate,
        probe_strip.before(crate::ecs::focus::project_confirmed_focus),
    );
    let r0 = revision(harness.world());
    harness.world().resource_mut::<ProbeLog>().0.clear();

    harness.mock_state.focus_window(1);
    for _ in 0..6 {
        harness.pump_frames(1);
        if harness
            .world()
            .resource::<ProbeLog>()
            .0
            .iter()
            .any(|(revision, ..)| *revision == r0 + 1)
        {
            break;
        }
    }

    let log = harness.world().resource::<ProbeLog>().0.clone();
    let synced = log
        .iter()
        .position(|(revision, ..)| *revision == r0 + 1)
        .expect("the projection must bump the revision once");
    let observation = synced - 1;
    assert_eq!(
        log[observation].0, r0,
        "the observation frame is pre-projection"
    );
    assert!(
        !log[observation].1,
        "no writer may have changed the strip before the projection on the observation frame"
    );
    assert_eq!(
        log[observation].2,
        vec![a, b],
        "the memory is still the old order"
    );
    assert_eq!(log[synced].0, r0 + 1);
    assert_eq!(
        log[synced].2,
        vec![b, a],
        "the memory moved to the confirmed member"
    );

    // Non-discriminating end-state lock.
    harness.pump_frames(2);
    assert_eq!(confirmed(&mut harness), Some(b));
    assert_eq!(native_tabs_of(harness.world()), vec![b, a]);
    assert!(harness.world().get::<FocusedMarker>(b).is_some());
}

/// AC-7: the projection is the writer that closes the loop, bumping the
/// revision exactly once and leaving the marker alone.
#[test]
fn projection_closes_the_loop_and_bumps_once() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();
    let before = revision(harness.world());

    harness
        .world()
        .run_system_once(crate::ecs::focus::project_confirmed_focus)
        .unwrap();

    assert_eq!(native_tabs_of(harness.world()), vec![b, a]);
    assert_eq!(
        revision(harness.world()),
        before + 1,
        "sync must bump the structure revision exactly once"
    );
    assert!(harness.world().get::<FocusedMarker>(b).is_some());
    assert!(harness.world().get::<FocusedMarker>(a).is_none());
}

/// AC-8: an unconfirmed request does not advance the representative, does not
/// rewrite the selection memory, and does not bump the structure revision; a
/// confirmed one moves the representative to the front.
#[test]
fn unconfirmed_request_does_not_advance_the_representative() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();
    let before = revision(harness.world());

    // A focus request whose native submission fails stays in flight and
    // unconfirmed: the coordinator changes, but its confirmed focus does not,
    // so the projection must leave the memory and its revision alone.
    harness.mock_state.fail_focus_requests(true);
    harness
        .world()
        .write_message(crate::events::Event::action_requested(
            crate::commands::Action::FocusWindow { window_id: 0 },
        ));
    harness.pump_frames(5);

    assert_eq!(
        focus_read(&mut harness),
        Some(b),
        "an unconfirmed request must not move the marker's confirmed read"
    );
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(answers, vec![b], "the request does not advance selection");
    assert_eq!(
        native_tabs_of(harness.world()),
        vec![a, b],
        "an unconfirmed request must not rewrite the selection memory"
    );
    assert_eq!(
        revision(harness.world()),
        before,
        "an unconfirmed request must not bump the structure revision"
    );

    // Now confirm A for real: the representative moves to A, which already sits
    // at the front of the memory, so the order stays `[a, b]` with A at index 0.
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    assert_eq!(confirmed(&mut harness), Some(a));
    assert_eq!(focus_read(&mut harness), Some(a));
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(answers, vec![a]);
    assert_eq!(native_tabs_of(harness.world()), vec![a, b]);

    // The memory follows a confirmation that actually moves it: confirming B
    // rewrites `[a, b]` to `[b, a]` and every read answers B.
    harness.mock_state.focus_window(1);
    harness.pump_frames(5);
    assert_eq!(confirmed(&mut harness), Some(b));
    assert_eq!(focus_read(&mut harness), Some(b));
    assert_eq!(
        native_tabs_of(harness.world()),
        vec![b, a],
        "a confirmed move must rewrite the selection memory"
    );
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(answers, vec![b]);
}

/// AC-11: an unavailable representative falls back to the memory without
/// rewriting the store, and a synced group keeps answering its confirmed member.
#[test]
fn unavailable_focus_falls_back_to_memory_and_does_not_rewrite_the_store() {
    let Divergence {
        mut harness, a, b, ..
    } = divergent_harness();

    harness
        .world()
        .entity_mut(b)
        .insert(WindowUnavailable::suspended(None, false, Duration::ZERO));
    harness.pump_frames(1);

    assert_eq!(
        focus_read(&mut harness),
        None,
        "an unavailable window is not a focus read"
    );
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(
        answers,
        vec![a],
        "readers fall back to the remembered member"
    );
    assert_eq!(
        native_tabs_of(harness.world()),
        vec![a, b],
        "the store is not rewritten"
    );

    harness.world().entity_mut(b).remove::<WindowUnavailable>();
    harness.pump_frames(2);
    assert_eq!(focus_read(&mut harness), Some(b));
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(answers, vec![b]);

    // Control: sync the memory to B first, then make B unavailable. The readers
    // still answer B because the memory now holds it.
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    harness.mock_state.focus_window(1);
    harness.pump_frames(5);
    assert_eq!(native_tabs_of(harness.world()), vec![b, a]);
    harness
        .world()
        .entity_mut(b)
        .insert(WindowUnavailable::suspended(None, false, Duration::ZERO));
    harness.pump_frames(1);
    let answers = harness
        .world()
        .run_system_once(move |windows: Windows, strips: Query<&LayoutStrip>| {
            let focused = windows.focused().map(|(_, entity)| entity);
            strips.iter().next().unwrap().all_columns(focused)
        })
        .unwrap();
    assert_eq!(
        answers,
        vec![b],
        "a synced group keeps answering the confirmed member"
    );
}

/// AC-15: `Windows::focused()` and `ConfirmedFocus::focused()` are the same
/// read across the four marker x availability states.
fn both_reads(harness: &mut TestHarness) -> (Option<Entity>, Option<Entity>) {
    harness
        .world()
        .run_system_once(|windows: Windows, confirmed: ConfirmedFocus| {
            (
                windows.focused().map(|(_, entity)| entity),
                confirmed.focused(),
            )
        })
        .unwrap()
}

#[test]
fn the_two_focus_readers_agree_in_every_state() {
    // No marker.
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);
    let a = find_window_entity(0, harness.world());
    let b = find_window_entity(1, harness.world());
    let (windows, confirmed) = both_reads(&mut harness);
    assert_eq!(windows, None);
    assert_eq!(confirmed, None);

    // Marker and available.
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    assert!(harness.world().get::<FocusedMarker>(a).is_some());
    let (windows, confirmed) = both_reads(&mut harness);
    assert_eq!(windows, Some(a));
    assert_eq!(confirmed, Some(a));

    // Marker but unavailable.
    harness
        .world()
        .entity_mut(a)
        .insert(WindowUnavailable::suspended(None, false, Duration::ZERO));
    let (windows, confirmed) = both_reads(&mut harness);
    assert_eq!(windows, None);
    assert_eq!(confirmed, None);

    // Two holders: both read `None` through `single()`.
    harness.world().entity_mut(a).remove::<WindowUnavailable>();
    harness.world().entity_mut(b).insert(FocusedMarker);
    let (windows, confirmed) = both_reads(&mut harness);
    assert_eq!(windows, None);
    assert_eq!(confirmed, None);
}

/// AC-5 (transform leg): after extracting the window set, a stack/unstack round
/// trip leaves the tab column answering B by id — the value carrier's selection
/// is anchored to the window id, not to a position that a transform could shift.
#[test]
fn window_set_selection_survives_a_stack_unstack_round_trip() {
    use crate::ecs::state::QueryStateParams;
    use spool_shared_types::windowset::ColumnKind;

    // A third, separate window gives a real stack/unstack partner.
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(30);
    let a = find_window_entity(0, harness.world());
    let b = find_window_entity(1, harness.world());
    assert_eq!(confirmed(&mut harness), Some(a));
    harness.mock_state.focus_window(1);
    harness.pump_frames(10);
    assert_eq!(confirmed(&mut harness), Some(b));
    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        strip.append_tab_group(&[a, b]);
    }
    harness.pump_frames(2);

    let set = harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract_window_set())
        .unwrap();
    let column = set
        .workspace(TEST_WORKSPACE_ID)
        .unwrap()
        .columns
        .iter()
        .find(|column| column.windows().count() == 2)
        .expect("the tab column is present");
    assert_eq!(
        column.top().map(|window| window.id),
        Some(1),
        "the extracted tab column answers B"
    );
    assert_eq!(column.selected, 1);

    // Stack the spare window onto B's column, then split it back out.
    let stacked = set.stack(2, 1);
    let column = stacked
        .workspace(TEST_WORKSPACE_ID)
        .unwrap()
        .columns
        .iter()
        .find(|column| column.windows().any(|window| window.id == 1))
        .expect("the merged column holds B");
    assert_eq!(column.kind, ColumnKind::Stack);
    assert_eq!(
        column.top().map(|window| window.id),
        Some(1),
        "stacking another window onto the column keeps B on top"
    );

    let split = stacked.unstack(2);
    let column = split
        .workspace(TEST_WORKSPACE_ID)
        .unwrap()
        .columns
        .iter()
        .find(|column| column.windows().count() == 2)
        .expect("the tab column is back");
    assert_eq!(
        column.top().map(|window| window.id),
        Some(1),
        "unstacking keeps B on top"
    );
    assert_eq!(
        column.windows().map(|window| window.id).collect::<Vec<_>>(),
        vec![0, 1],
        "the group's id order is preserved across the transform"
    );
}
