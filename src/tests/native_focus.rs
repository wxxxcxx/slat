use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;

use super::*;
use crate::commands::{Action, MoveFocus};
use crate::config::{Config, MainOptions};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::native_space::{self, VisibleNativeSpaceMarker};
use crate::ecs::{Floating, SpawnCommandsExt, WindowVisibility};
use crate::events::Event;
use crate::platform::WinID;

const TARGET: WorkspaceId = TEST_WORKSPACE_ID + 1;

fn focus_harness() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET],
        )
        .with_windows(1)
        .with_workspace_window(1, TARGET, |_| {});
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    harness
}

fn run_commands(harness: &mut TestHarness, actions: impl IntoIterator<Item = Action>) {
    for action in actions {
        harness
            .world()
            .write_message(Event::action_requested(action));
    }
    harness
        .world()
        .run_system_once(crate::commands::dispatch_actions)
        .unwrap();
    harness.world().resource_mut::<Messages<Event>>().clear();
}

fn focus(harness: &mut TestHarness, window_id: WinID) {
    run_commands(harness, [Action::FocusWindow { window_id }]);
}

/// The same request through the internal path, which — unlike the CLI's
/// `FocusWindow` action — reaches the activation coordinator's own membership
/// check instead of being refused by command admission first.
fn focus_entity(harness: &mut TestHarness, window_id: WinID) {
    let entity = find_window_entity(window_id, harness.world());
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(entity, true);
        })
        .unwrap();
    harness.pump_frames(5);
}

fn enable_space_control(harness: &mut TestHarness) {
    let config: Config = (
        MainOptions {
            experimental_space_control: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    harness.world().insert_resource(config);
    harness.mock_state.enable_native_space_control();
}

/// A native read that keeps failing, in both answers a focus command may ask
/// for.
///
/// A Space the retained layout places the window in is read once to confirm
/// that claim, and once more by the full observation the command falls back to
/// when the claim is not confirmed. A read that must refuse therefore has to
/// answer the same way both times.
fn always_unavailable<T>() -> [std::result::Result<T, ()>; 2] {
    [Err(()), Err(())]
}

fn multi_display_harness() -> TestHarness {
    let mut harness = focus_harness()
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
        .with_workspace_window(2, EXT_WORKSPACE_ID, |_| {});
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();
    harness
}

fn source_strip(harness: &mut TestHarness) -> Entity {
    let world = harness.world();
    world
        .query::<(Entity, &LayoutStrip)>()
        .iter(world)
        .find(|(_, strip)| strip.id() == TEST_WORKSPACE_ID)
        .unwrap()
        .0
}

#[test]
fn native_focus_refreshes_visibility_instead_of_trusting_a_retained_marker() {
    for read_fails in [false, true] {
        let mut harness = focus_harness();
        let source = source_strip(&mut harness);
        assert!(
            harness
                .world()
                .get::<VisibleNativeSpaceMarker>(source)
                .is_some()
        );
        if read_fails {
            harness
                .mock_state
                .script_active_space_queries(TEST_DISPLAY_ID, always_unavailable());
        } else {
            harness
                .mock_state
                .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
        }
        focus(&mut harness, 0);
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "an old visible marker cannot authorize a new focus request"
        );
        harness
            .mock_state
            .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
        focus(&mut harness, 0);
        assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    }
}

#[derive(Clone, Copy, Debug)]
enum DetachedKind {
    Floating,
    Hidden,
    Minimized,
    Unplaced,
}

fn detach(harness: &mut TestHarness, kind: DetachedKind) {
    let entity = find_window_entity(0, harness.world());
    match kind {
        DetachedKind::Floating => {
            harness.world().entity_mut(entity).insert(Floating);
        }
        DetachedKind::Hidden => {
            harness
                .world()
                .entity_mut(entity)
                .insert(WindowVisibility::Hidden);
        }
        DetachedKind::Minimized => {
            harness
                .world()
                .entity_mut(entity)
                .insert(WindowVisibility::Minimized);
        }
        DetachedKind::Unplaced => {
            let source = source_strip(harness);
            harness
                .world()
                .get_mut::<LayoutStrip>(source)
                .unwrap()
                .remove(entity);
        }
    }
}

#[test]
fn native_focus_cannot_bypass_space_visibility_when_a_window_is_outside_layout() {
    for kind in [
        DetachedKind::Floating,
        DetachedKind::Hidden,
        DetachedKind::Minimized,
        DetachedKind::Unplaced,
    ] {
        let mut harness = focus_harness();
        detach(&mut harness, kind);
        harness
            .mock_state
            .update_window(0, |window| window.workspace_id = TARGET);
        focus(&mut harness, 0);
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "{kind:?}"
        );
        assert!(
            harness.mock_state.native_space_intents().is_empty(),
            "ordinary named focus must not implicitly submit a Space switch"
        );
    }
}

#[test]
fn native_focus_rejects_missing_or_failed_membership() {
    // A membership read that keeps failing.
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, always_unavailable());
    focus(&mut harness, 0);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "layout placement is not proof of current native membership"
    );

    // The window is not in the Space that placement claims, and no other Space
    // holds it either.
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, [Ok(vec![]), Ok(vec![])]);
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, [Ok(vec![1]), Ok(vec![1])]);
    focus(&mut harness, 0);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "layout placement is not proof of current native membership"
    );

    // Recovery: with the reads answering again, the same command focuses.
    harness
        .world()
        .run_system_once(crate::ecs::topology::gather_initial_topology)
        .unwrap();
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
}

/// A caller that names the Space it drew the window in resolves the one
/// ambiguity the unclaimed path refuses: a window macOS lists in two Spaces is
/// focusable when the named Space is confirmed to be visible and to hold it.
#[test]
fn native_focus_accepts_a_named_space_for_a_multiply_listed_window() {
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, [Ok(vec![0])]);
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, [Ok(vec![0, 1])]);
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
}

/// Confirming the caller's Space must not read the other Spaces: that scan is
/// what this path exists to skip, so a Space that cannot be read cannot refuse
/// a focus whose own Space is confirmed.
#[test]
fn native_focus_confirmed_claim_does_not_scan_other_spaces() {
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, always_unavailable());
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
}

/// The three ways a "this window is in the Space the display is showing" claim
/// can come back unanswered are three different situations with three different
/// remedies, so the diagnostic has to say which one it was.
///
/// * `space_not_displayed` — the display is showing another Space. The remedy is
///   the user going to that Space.
/// * `window_not_in_displayed_space` — the displayed Space was read, and the read
///   does not list this window. The remedy is a native move that has not settled
///   yet.
/// * `visible_membership_unconfirmed` — the read itself failed. Nothing is known;
///   the remedy is the next read succeeding.
///
/// All three used to report the last name, including the two that are *answers*
/// rather than failed reads, so a request parked because the user is looking at
/// another Space read exactly like one parked on an unreadable private API.
#[test]
fn a_membership_deferral_names_which_question_went_unanswered() {
    use crate::ecs::topology::SpaceClaim;

    let blocker = |harness: &mut TestHarness| -> String {
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()["activation"]["blocker"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let claim = |harness: &mut TestHarness| -> SpaceClaim {
        harness
            .world()
            .run_system_once(
                move |manager: Res<crate::manager::WindowManager>,
                      mut topology: ResMut<crate::ecs::topology::NativeTopology>| {
                    topology.confirm_visible_window_space(&manager, 1, TARGET)
                },
            )
            .unwrap()
    };

    // (a) `TARGET` is listed by the display, which is showing `TEST_WORKSPACE_ID`.
    let mut harness = focus_harness();
    assert_eq!(claim(&mut harness), SpaceClaim::NotVisible);
    focus_entity(&mut harness, 1);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "a Space that is not the displayed one must not be attempted"
    );
    assert_eq!(blocker(&mut harness), "space_not_displayed");

    // (b) `TARGET` is displayed and its membership was read without this window.
    let mut harness = focus_harness();
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, std::iter::repeat_n(Ok(vec![]), 1000));
    assert_eq!(claim(&mut harness), SpaceClaim::NotMember);
    focus_entity(&mut harness, 1);
    assert_eq!(blocker(&mut harness), "window_not_in_displayed_space");

    // (c) The same question, with the read failing.
    let mut harness = focus_harness();
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, std::iter::repeat_n(Err(()), 1000));
    assert_eq!(claim(&mut harness), SpaceClaim::Unavailable);
    focus_entity(&mut harness, 1);
    assert_eq!(blocker(&mut harness), "visible_membership_unconfirmed");
}

/// A `NotVisible`/`NotMember` answer is an answer, not a verdict, so the request
/// still has to park — and the park is load-bearing in two directions at once.
///
/// Naming the answer is a diagnostics split only. Settling it instead would (i)
/// let a targeted command in the same batch fall back to the previously
/// confirmed window (`Admission::focused_target_in` asks `requested_entity()`
/// first, and `src/commands.rs` refuses exactly that redirect), and (ii) leave
/// the gatekeeper a terminal record that permanently refuses this window's
/// automatic restoration.
#[test]
fn a_refused_membership_claim_still_parks_and_still_lands_once_the_space_is_shown() {
    let mut harness = focus_harness();
    let target = find_window_entity(1, harness.world());
    focus_entity(&mut harness, 1);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(outcome(&mut harness), "blocked");
    assert_eq!(
        awaited(&mut harness),
        Some(target),
        "the request must stay awaited: while it does, a targeted command is \
         refused rather than redirected to the previously confirmed window"
    );

    // The user switches to the Space the window's layout placed it in.
    harness.mock_state.take_focus_requests();
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(30);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "a deferral on a negative membership answer must still land its one \
         attempt once that answer changes"
    );
    assert_eq!(outcome(&mut harness), "confirmed");
}

/// The failed-read case behaves the same way, for the same reason: the read
/// recovering is the remedy, and the request has to still be there to use it.
#[test]
fn an_unreadable_membership_claim_still_parks_and_still_lands_once_the_read_recovers() {
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, std::iter::repeat_n(Err(()), 1000));
    focus_entity(&mut harness, 1);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(outcome(&mut harness), "blocked");
    assert_eq!(
        awaited(&mut harness),
        Some(find_window_entity(1, harness.world()))
    );
    harness.mock_state.take_focus_requests();

    // The remedy for a failed read is the read succeeding, and the Space being
    // shown. Both arrive here; the parked request is what uses them.
    harness
        .mock_state
        .script_workspace_membership_queries(TARGET, std::iter::repeat_n(Ok(vec![1]), 1000));
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(30);

    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(outcome(&mut harness), "confirmed");
}

#[test]
fn native_focus_accepts_current_visibility_before_layout_projection_catches_up() {
    for moved in [false, true] {
        let mut harness = focus_harness();
        let source = source_strip(&mut harness);
        harness
            .world()
            .entity_mut(source)
            .remove::<VisibleNativeSpaceMarker>();
        if moved {
            harness
                .mock_state
                .update_window(0, |window| window.workspace_id = TARGET);
            harness
                .mock_state
                .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
        }
        focus(&mut harness, 0);
        assert_eq!(
            harness.mock_state.take_focus_requests(),
            vec![0],
            "current native ownership outranks a retained source strip"
        );
    }
}

#[test]
fn native_focus_observes_a_space_selection_earlier_in_the_same_command_batch() {
    let mut harness = focus_harness();
    enable_space_control(&mut harness);
    run_commands(
        &mut harness,
        [
            Action::FocusSpace { space_id: TARGET },
            Action::FocusWindow { window_id: 1 },
        ],
    );
    assert_eq!(harness.mock_state.native_space_intents().len(), 1);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
}

/// A floating or unplaced window is still visible, so an explicit request for
/// it is attempted at once even though it occupies no strip column.
#[test]
fn native_focus_visible_detached_windows_keep_explicit_focus_without_space_control() {
    for kind in [DetachedKind::Floating, DetachedKind::Unplaced] {
        let mut harness = focus_harness();
        detach(&mut harness, kind);
        focus(&mut harness, 0);
        assert_eq!(
            harness.mock_state.take_focus_requests(),
            vec![0],
            "{kind:?}"
        );
        assert!(harness.mock_state.native_space_intents().is_empty());
    }
}

/// A minimized or hidden window is tracked but not visible. Qualification and
/// restoration answer the same question about the same window, so an explicit
/// request for a withdrawn target is blocked instead of attempted — and that
/// blockage is not the same as having spent the one attempt
/// (`issues/15-focus-retry.md`): when the window is visible again the same
/// request submits exactly once.
#[test]
fn native_focus_defers_a_withdrawn_target_without_spending_its_attempt() {
    for kind in [DetachedKind::Minimized, DetachedKind::Hidden] {
        let mut harness = focus_harness();
        detach(&mut harness, kind);
        focus(&mut harness, 0);
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "{kind:?}: a withdrawn target must not be attempted"
        );
        assert_eq!(
            outcome(&mut harness),
            "blocked",
            "{kind:?}: a withdrawn target is blocked, not terminal"
        );
        assert_eq!(
            harness
                .world()
                .resource::<crate::ecs::focus::FocusCoordinator>()
                .activation_diagnostics()["activation"]["blocker"],
            "window_withdrawn",
            "{kind:?}"
        );
        assert!(
            harness
                .world()
                .resource::<crate::ecs::focus::FocusCoordinator>()
                .activation_diagnostics()["activation"]["attempted"]
                .as_bool()
                .is_some_and(|attempted| !attempted),
            "{kind:?}: a block before the first attempt must not count as one"
        );

        // The window becomes visible again: the deferred request lands once.
        let window = find_window_entity(0, harness.world());
        harness
            .world()
            .entity_mut(window)
            .remove::<WindowVisibility>();
        harness.pump_frames(15);
        assert_eq!(
            harness.mock_state.take_focus_requests(),
            vec![0],
            "{kind:?}: the deferred request must submit exactly once"
        );
        harness.pump_frames(20);
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "{kind:?}: and only once"
        );
    }
}

/// A pre-attempt qualification block is a *wait*, not a verdict, and it is not
/// on a clock. It has no readback to take, so the only things that end it are
/// the condition ending, the target's identity being lost, or a new explicit
/// request — never the passage of time. The first of those is what this test
/// pins: the wait survives far past the readback budget and then lands its one
/// attempt when the window becomes visible again.
#[test]
fn a_qualification_block_waits_for_its_target_instead_of_expiring() {
    let mut harness = two_window_harness();
    harness.mock_state.fail_focus_requests(true);
    let window = find_window_entity(0, harness.world());
    // A withdrawn window: tracked, but not in the visible set, so the one
    // attempt must not be spent on it.
    harness
        .world()
        .entity_mut(window)
        .insert(WindowVisibility::Minimized);
    harness.pump_frames(3);
    focus(&mut harness, 0);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(outcome(&mut harness), "blocked");
    assert_eq!(awaited(&mut harness), Some(window));

    // Far beyond the readback budget the record is still a live wait: no
    // deadline retires it, because the platform was never written and the
    // user's answer has simply not come yet.
    settle(&mut harness, 60_000);
    assert_eq!(outcome(&mut harness), "blocked");
    assert_eq!(
        awaited(&mut harness),
        Some(window),
        "a wait the user has not ended must not be retired by a timer"
    );
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "waiting must not write to the platform"
    );

    // The condition ending is what ends the wait, and the one attempt follows.
    harness
        .world()
        .entity_mut(window)
        .remove::<WindowVisibility>();
    harness.pump_frames(20);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "the wait must land exactly one attempt once its target is visible"
    );
}

/// The control for the test above: a block that becomes realizable still lands
/// its one attempt. Waiting must defer a request, never cancel it.
#[test]
fn a_block_lifted_before_any_write_still_lands_one_attempt() {
    let mut harness = two_window_harness();
    let window = find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(window)
        .insert(WindowVisibility::Minimized);
    harness.pump_frames(3);
    focus(&mut harness, 0);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(outcome(&mut harness), "blocked");

    settle(&mut harness, 100);
    harness
        .world()
        .entity_mut(window)
        .remove::<WindowVisibility>();
    harness.pump_frames(15);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "a deferred request must still submit once it becomes realizable"
    );
    assert_eq!(outcome(&mut harness), "confirmed");
}

/// A parked request outranks the confirmed focus when commands resolve their
/// target (`Admission::focused_target_in` asks `requested_entity()` first).
/// While a request for an unreachable window is parked, that window is not
/// visible, so every targeted command is refused even though a genuinely
/// focused, visible window exists. That refusal is a consequence of the wait
/// being *live*, and since the wait has no deadline it holds until the wait
/// itself ends — which this test pins, because a timer retiring the wait would
/// also silently change where targeted commands land.
#[test]
fn a_parked_block_keeps_refusing_targeted_commands_until_its_wait_ends() {
    let mut harness = two_window_harness();
    harness.mock_state.focus_window(1);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();
    let target = harness
        .world()
        .run_system_once(
            |windows: crate::ecs::params::Windows,
             focus: Res<crate::ecs::focus::FocusCoordinator>| {
                crate::commands::admission::Admission::focused_target_in(&windows, &focus).ok()
            },
        )
        .unwrap();
    let focused = find_window_entity(1, harness.world());
    assert_eq!(target, Some(focused));

    // Park a request for the other window, which is withdrawn.
    let withdrawn = find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(withdrawn)
        .insert(WindowVisibility::Minimized);
    harness.pump_frames(3);
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.restore_focus_entity(withdrawn, true);
        })
        .unwrap();
    harness.pump_frames(3);
    assert_eq!(outcome(&mut harness), "blocked");
    harness.mock_state.take_focus_requests();

    let refuse = |harness: &mut TestHarness| {
        harness
            .world()
            .run_system_once(
                |windows: crate::ecs::params::Windows,
                 focus: Res<crate::ecs::focus::FocusCoordinator>| {
                    crate::commands::admission::Admission::focused_target_in(&windows, &focus).ok()
                },
            )
            .unwrap()
    };
    assert_eq!(
        refuse(&mut harness),
        None,
        "the parked request speaks for the withdrawn window, so the command is refused"
    );

    // The refusal is tied to the wait, not to a deadline: it still holds far
    // past the readback budget, because the wait is still live.
    settle(&mut harness, 60_000);
    assert_eq!(outcome(&mut harness), "blocked");
    assert_eq!(
        refuse(&mut harness),
        None,
        "a live wait must keep speaking for its window; only the wait ending releases the command"
    );

    // Ending the wait is what releases the refusal. The deferred request for
    // the parked window is admitted and confirmed, so the ordinary answer stops
    // naming the previously confirmed window and names that one instead.
    harness
        .world()
        .entity_mut(withdrawn)
        .remove::<WindowVisibility>();
    harness.pump_frames(20);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "the released wait lands its one attempt on the window it spoke for"
    );
    assert_eq!(
        refuse(&mut harness),
        Some(withdrawn),
        "once the wait ends the command is no longer refused and follows the confirmed focus"
    );
}

#[test]
fn native_focus_visible_secondary_display_does_not_require_active_display_identity() {
    let mut harness = multi_display_harness();
    harness.mock_state.script_active_display_queries([Err(())]);
    focus(&mut harness, 2);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![2]);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::topology::NativeTopology>()
            .active_display()
            .is_none()
    );
    assert!(harness.mock_state.native_space_intents().is_empty());
}

#[test]
fn native_focus_distinguishes_unrelated_visibility_failure_from_incomplete_topology() {
    let mut harness = multi_display_harness();
    harness
        .mock_state
        .script_active_space_queries(EXT_DISPLAY_ID, [Err(())]);
    focus(&mut harness, 0);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "only the target display's visibility is required"
    );
    harness
        .mock_state
        .script_active_space_queries(EXT_DISPLAY_ID, always_unavailable());
    focus(&mut harness, 2);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    harness
        .mock_state
        .script_present_display_topology_queries(EXT_DISPLAY_ID, [Err(())]);
    focus(&mut harness, 0);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "incomplete topology cannot prove globally unique membership"
    );
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
}

#[test]
fn native_focus_rejects_ambiguous_display_ownership_and_recovers_after_removal() {
    let mut harness = focus_harness();
    harness.mock_state.add_display(
        EXT_DISPLAY_ID,
        IRect::new(
            TEST_DISPLAY_WIDTH,
            0,
            TEST_DISPLAY_WIDTH + EXT_DISPLAY_WIDTH,
            EXT_DISPLAY_HEIGHT,
        ),
        vec![TEST_WORKSPACE_ID],
    );
    focus(&mut harness, 0);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "do not pick the first display for a multiply owned Space"
    );
    harness.mock_state.remove_display(EXT_DISPLAY_ID);
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    harness.mock_state.remove_display(TEST_DISPLAY_ID);
    focus(&mut harness, 0);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "retained layout cannot authorize focus after its physical display is gone"
    );
}

#[test]
fn native_focus_accepts_a_visible_fullscreen_space_and_duplicate_native_entries() {
    let mut harness = focus_harness();
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, [Ok(vec![0, 0])]);
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, true);
    harness
        .mock_state
        .update_window(1, |window| window.is_full_screen = true);
    focus(&mut harness, 1);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "fullscreen movement restrictions do not prohibit focusing a visible window"
    );
}

#[test]
fn native_focus_rejection_waits_for_observation_recovery_without_canceling_follow() {
    let mut harness = focus_harness();
    enable_space_control(&mut harness);
    run_commands(
        &mut harness,
        [Action::MoveWindowToSpace {
            window_id: 0,
            space_id: TARGET,
            move_focus: MoveFocus::Follow,
        }],
    );
    harness
        .world()
        .run_system_once(native_space::reconcile_native_space_transactions)
        .unwrap();
    assert_eq!(harness.mock_state.native_space_intents().len(), 2);
    harness.mock_state.take_focus_requests();
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, always_unavailable());
    focus(&mut harness, 1);
    harness
        .world()
        .run_system_once(native_space::reconcile_native_space_transactions)
        .unwrap();
    assert!(harness.mock_state.take_focus_requests().is_empty());
    harness
        .world()
        .run_system_once(crate::ecs::topology::gather_initial_topology)
        .unwrap();
    harness
        .world()
        .run_system_once(native_space::reconcile_native_space_transactions)
        .unwrap();
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "a rejected focus request cannot supersede the valid pending follow"
    );
}

#[test]
fn native_focus_script_keeps_explicit_space_activation_policy_and_identity_binding() {
    let mut harness = focus_harness();
    let plan = harness
        .world()
        .run_system_once(|state: crate::ecs::state::QueryStateParams| {
            state.extract_window_set().focus(1).plan()
        })
        .unwrap();
    for op in plan.ops {
        harness.world().write_message(Event::LayoutSpaceRequested {
            op,
            snapshot: plan.snapshot.clone(),
        });
    }
    harness
        .world()
        .run_system_once(crate::commands::dispatch_actions)
        .unwrap();
    harness.world().resource_mut::<Messages<Event>>().clear();
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "bound script focus explicitly allows native Space activation"
    );
    assert!(harness.mock_state.native_space_intents().is_empty());
}

#[test]
fn activation_attempt_is_not_repeated_by_coordinator_or_automatic_restore() {
    let mut harness = focus_harness();
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    let target = find_window_entity(0, harness.world());
    for _ in 0..3 {
        harness
            .world()
            .run_system_once(crate::ecs::focus::reconcile_activation)
            .unwrap();
        harness
            .world()
            .run_system_once(move |mut commands: Commands| {
                commands.restore_focus_entity(target, true);
            })
            .unwrap();
    }
    assert!(harness.mock_state.take_focus_requests().is_empty());
    focus(&mut harness, 0);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "new explicit input gets one attempt"
    );
}

#[test]
fn activation_blocked_by_mission_control_only_executes_latest_intent() {
    let mut harness = focus_harness();
    harness
        .world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = true;
    focus(&mut harness, 0);
    focus(&mut harness, 0);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    harness
        .world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = false;
    harness
        .world()
        .run_system_once(crate::ecs::focus::reconcile_activation)
        .unwrap();
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    harness
        .world()
        .run_system_once(crate::ecs::focus::reconcile_activation)
        .unwrap();
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

/// Mission Control is a state with an end, and the user decides when it ends.
/// Unlike every other block, this one must not expire: a grace period here would
/// abandon a request the moment the user happened to leave the overview open a
/// little longer than the readback budget, and the abandonment is observable —
/// the request stops speaking for its window and the next targeted command
/// redirects to the previously confirmed one.
#[test]
fn a_mission_control_block_waits_for_the_user_not_a_clock() {
    let mut harness = two_window_harness();
    harness
        .world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = true;
    focus(&mut harness, 0);
    assert_eq!(outcome(&mut harness), "blocked");
    assert!(harness.mock_state.take_focus_requests().is_empty());

    // Far beyond the readback budget the wait is untouched: no block is on a
    // clock, and this one is explicitly the user's to end.
    settle(&mut harness, 60_000);
    assert_eq!(
        outcome(&mut harness),
        "blocked",
        "the user owns when Mission Control ends, so this wait has no deadline"
    );
    assert_eq!(
        awaited(&mut harness),
        Some(find_window_entity(0, harness.world())),
        "and the request must still speak for its window"
    );

    // Closing the overview is what ends the wait, and the one attempt follows.
    harness
        .world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = false;
    harness
        .world()
        .run_system_once(crate::ecs::focus::reconcile_activation)
        .unwrap();
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "closing Mission Control must let the deferred attempt land"
    );
}

#[test]
fn activation_background_preference_is_state_only_and_space_local() {
    let mut harness = focus_harness();
    let before = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .snapshot();
    run_commands(
        &mut harness,
        [Action::SetSpaceFocusPreference {
            space_id: TARGET,
            window_id: 1,
        }],
    );
    let target = find_window_entity(1, harness.world());
    let focus = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>();
    assert_eq!(focus.preference_entity(TARGET), Some(target));
    assert_eq!(focus.navigation_entity(TARGET), Some(target));
    assert_eq!(focus.snapshot(), before);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.native_space_intents().is_empty());
}

/// `set_space_preference` is state-only, but it is still a new authored choice,
/// so it must clear a restoration veto along with naming the new preference.
#[test]
fn a_space_preference_clears_the_restoration_veto_without_activating() {
    let mut harness = two_window_harness();
    let target = find_window_entity(0, harness.world());

    // Veto window 0 for this Space.
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = Some(1);
    });
    settle(&mut harness, 250);
    settle(&mut harness, 800);
    assert_eq!(outcome(&mut harness), "yielded");
    harness.mock_state.fail_focus_requests(false);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .restoration_entity(TEST_WORKSPACE_ID, |entity| entity == target),
        None
    );
    harness.mock_state.take_focus_requests();
    let before = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .snapshot();

    run_commands(
        &mut harness,
        [Action::SetSpaceFocusPreference {
            space_id: TEST_WORKSPACE_ID,
            window_id: 0,
        }],
    );

    let focus = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>();
    let restoration = focus.restoration_entity(TEST_WORKSPACE_ID, |entity| entity == target);
    let after = focus.snapshot();
    assert_eq!(
        restoration,
        Some(target),
        "a fresh authored preference must clear the veto"
    );
    assert_eq!(
        after, before,
        "naming a preference must not create an activation"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.native_space_intents().is_empty());
}

#[test]
fn activation_failed_submission_yields_only_after_stable_native_readback() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 1);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    // Native focus stays on 0 even though Spool requested 1.
    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.focused_window_id = Some(0));
    let diagnostics = |harness: &mut TestHarness| {
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()
    };
    assert_eq!(
        diagnostics(&mut harness)["activation"]["submission_failed"],
        true
    );
    harness
        .world()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(250));
    harness
        .world()
        .run_system_once(crate::ecs::focus::activation::verify_activation)
        .unwrap();
    assert_eq!(
        diagnostics(&mut harness)["activation"]["outcome"],
        "unconfirmed"
    );
    harness
        .world()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(750));
    harness
        .world()
        .run_system_once(crate::ecs::focus::activation::verify_activation)
        .unwrap();
    assert_eq!(
        diagnostics(&mut harness)["activation"]["outcome"],
        "yielded"
    );
    harness.mock_state.fail_focus_requests(false);
    harness
        .world()
        .run_system_once(crate::ecs::focus::reconcile_activation)
        .unwrap();
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn activation_unknown_exhausts_readback_budget_without_new_writes() {
    let mut harness = focus_harness();
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.focused_window_id = None);
    harness.mock_state.take_focus_requests();
    for _ in 0..5 {
        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(5));
        harness
            .world()
            .run_system_once(crate::ecs::focus::activation::verify_activation)
            .unwrap();
        harness
            .world()
            .run_system_once(crate::ecs::focus::reconcile_activation)
            .unwrap();
    }
    let snapshot = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .activation_diagnostics();
    assert_eq!(snapshot["activation"]["outcome"], "exhausted");
    assert_eq!(snapshot["activation"]["readbacks"], 3);
    assert_eq!(snapshot["activation"]["readback_budget_exhausted"], true);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity()
            .is_none(),
        "an exhausted request has no polling left and must stop being awaited"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

/// Two windows in the source Space, plus one in the sibling Space whose focus
/// can be settled outside the source Space without being a request of Spool's.
fn two_window_harness() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, TARGET],
        )
        .with_windows(2)
        .with_workspace_window(9, TARGET, |_| {});
    harness.pump_frames(20);
    harness.mock_state.take_focus_requests();
    harness
}

fn settle(harness: &mut TestHarness, millis: u64) {
    harness
        .world()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(millis));
    harness
        .world()
        .run_system_once(crate::ecs::focus::activation::verify_activation)
        .unwrap();
}

fn outcome(harness: &mut TestHarness) -> String {
    harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .activation_diagnostics()["activation"]["outcome"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Whether the coordinator still counts a request as awaited.
fn awaited(harness: &mut TestHarness) -> Option<Entity> {
    harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .snapshot()
        .requested_entity()
}

/// Leaves the source Space for the sibling, then comes back with native focus
/// definitively somewhere else. That is the user-visible loop the issue is
/// about: switch Space away and back, and focus should return to the window
/// the source Space remembered.
fn leave_and_return(harness: &mut TestHarness) {
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = Some(9);
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();

    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TEST_WORKSPACE_ID, false);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = Some(9);
    });
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);
}

/// The core regression: a confirmed window that temporarily leaves the visible
/// set (minimized or hidden) must still be restorable when the user comes back
/// to its Space. Treating the withdrawal as the loss of the window's identity
/// closed that restoration for the rest of the session.
#[test]
fn a_withdrawn_window_is_restored_once_when_its_space_returns() {
    for minimized in [true, false] {
        let mut harness = two_window_harness();
        focus(&mut harness, 0);
        assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
        settle(&mut harness, 6000);
        assert_eq!(outcome(&mut harness), "confirmed");

        let window = find_window_entity(0, harness.world());
        harness.world().entity_mut(window).insert(if minimized {
            WindowVisibility::Minimized
        } else {
            WindowVisibility::Hidden
        });
        harness.pump_frames(5);
        assert_eq!(
            outcome(&mut harness),
            "confirmed",
            "a minimize or hide is not the loss of the window's identity"
        );
        harness
            .world()
            .entity_mut(window)
            .remove::<WindowVisibility>();
        harness.pump_frames(5);

        leave_and_return(&mut harness);

        assert_eq!(
            harness.mock_state.take_focus_requests(),
            vec![0],
            "minimized={minimized}: the Space's remembered focus must be restored exactly once"
        );
        assert_eq!(outcome(&mut harness), "confirmed");
    }
}

/// Edge parking is the same kind of withdrawal as a minimize, reached through
/// a different trigger. Its observable consequence is that an automatic
/// restoration of the parked window is *deferred*, not refused: the request is
/// recorded and blocked, and lands exactly once when the window is visible
/// again. Being blocked before the first attempt is not spending it.
#[test]
fn a_parked_tile_defers_its_automatic_restoration_until_it_is_visible() {
    let mut harness = two_window_harness();
    focus(&mut harness, 0);
    harness.mock_state.take_focus_requests();
    settle(&mut harness, 6000);
    assert_eq!(outcome(&mut harness), "confirmed");

    run_commands(
        &mut harness,
        [Action::Window(
            crate::commands::Operation::ToggleTiledVisibility,
        )],
    );
    harness.pump_frames(30);
    let window = find_window_entity(0, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::tiled_visibility::ParkedTile>(window)
            .is_some(),
        "the toggle must have parked the window"
    );
    assert_eq!(
        outcome(&mut harness),
        "confirmed",
        "parking is a withdrawal, not the loss of the window's identity"
    );
    harness.mock_state.take_focus_requests();

    // The same call `restore_focus_on_space_activation` makes for a Space's
    // remembered focus, while the tile is still parked.
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.restore_focus_entity(window, true);
        })
        .unwrap();
    harness.pump_frames(5);

    let focus = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>();
    let diagnostics = focus.activation_diagnostics();
    let attempted = diagnostics["activation"]["attempted"]
        .as_bool()
        .unwrap_or(true);
    let blocker = diagnostics["activation"]["blocker"].clone();
    assert!(!attempted, "a parked target must not be attempted");
    assert_eq!(blocker, "window_withdrawn");
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "a parked tile is not attempted while it is invisible"
    );

    // Un-park: the deferred restoration lands exactly once, not repeatedly.
    run_commands(
        &mut harness,
        [Action::Window(
            crate::commands::Operation::ToggleTiledVisibility,
        )],
    );
    harness.pump_frames(30);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "un-parking must let the deferred restoration submit"
    );
    harness.pump_frames(25);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "and it must submit only once"
    );
}

/// A yield is a restoration veto for that one target, not a navigation or
/// presentation fact. Coming back to the Space must not re-send a native write
/// for the target that yielded, and must fall to the next newest eligible
/// window instead of restoring nothing at all.
#[test]
fn a_yielded_target_is_not_re_activated_and_its_space_falls_to_next_history() {
    let mut harness = two_window_harness();
    let yielded = find_window_entity(0, harness.world());
    let fallback = find_window_entity(1, harness.world());

    // A real user history: click 1, then click 0.
    harness.mock_state.focus_window(1);
    harness.pump_frames(5);
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();

    // An explicit request for 0 whose submission the platform refuses while
    // native focus settles on window 1: a stable external winner.
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = Some(1);
    });
    settle(&mut harness, 250);
    settle(&mut harness, 800);
    assert_eq!(outcome(&mut harness), "yielded");
    harness.mock_state.fail_focus_requests(false);

    {
        let focus = harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>();
        assert_eq!(
            focus.preference_entity(TEST_WORKSPACE_ID),
            Some(yielded),
            "a decline must not rewrite the authored preference"
        );
        assert_eq!(
            focus.space_selection(TEST_WORKSPACE_ID),
            Some(yielded),
            "a decline must not touch presentation"
        );
        assert_eq!(
            focus.restoration_entity(TEST_WORKSPACE_ID, |_| true),
            Some(fallback),
            "restoration falls to the next newest confirmed history"
        );
        assert_eq!(
            focus.restoration_entity(TEST_WORKSPACE_ID, |entity| entity == yielded),
            None,
            "the vetoed target stays ineligible even as the only candidate"
        );
    }
    harness.mock_state.take_focus_requests();

    leave_and_return(&mut harness);

    let writes = harness.mock_state.take_focus_requests();
    assert!(
        !writes.contains(&0),
        "the yielded target must not be re-activated by a Space return: {writes:?}"
    );
    assert_eq!(
        writes,
        vec![1],
        "the Space restores its next newest eligible window instead of nothing"
    );
}

/// A new explicit request re-earns restoration eligibility, so a single click
/// cannot turn the veto into a permanent lockout.
#[test]
fn an_explicit_request_lifts_the_restoration_veto() {
    let mut harness = two_window_harness();
    let target = find_window_entity(0, harness.world());
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();

    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = Some(1);
    });
    settle(&mut harness, 250);
    settle(&mut harness, 800);
    assert_eq!(outcome(&mut harness), "yielded");
    harness.mock_state.fail_focus_requests(false);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .restoration_entity(TEST_WORKSPACE_ID, |entity| entity == target),
        None
    );

    // The user clicks the window itself again; that is new explicit input.
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    focus(&mut harness, 0);
    settle(&mut harness, 6000);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .restoration_entity(TEST_WORKSPACE_ID, |entity| entity == target),
        Some(target),
        "a new explicit request must re-earn restoration eligibility"
    );
    harness.mock_state.take_focus_requests();

    leave_and_return(&mut harness);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "a new explicit request must re-earn restoration eligibility"
    );
}

/// The "one attempt" policy: a request that already wrote to the platform stays
/// at exactly one write while its window flickers in and out of the visible
/// set. A withdrawal must not rewrite the record of an in-flight attempt in a
/// way that hands it a second chance.
///
/// The write count is read from a cumulative counter rather than drained
/// buffers, so a second write during the jitter cannot be missed by a `take_*`
/// that happened to run before it.
#[test]
fn a_submitted_attempt_survives_visibility_jitter_with_exactly_one_write() {
    let mut harness = two_window_harness();
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![0]);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    let writes_after_submission = harness.mock_state.focus_write_attempts();

    let window = find_window_entity(0, harness.world());
    for round in 0..3 {
        harness
            .world()
            .entity_mut(window)
            .insert(WindowVisibility::Minimized);
        harness.pump_frames(3);
        assert_eq!(
            outcome(&mut harness),
            "unconfirmed",
            "a withdrawal must not overwrite an in-flight attempt (round {round})"
        );
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            writes_after_submission,
            "minimizing must not write to the platform (round {round})"
        );
        harness
            .world()
            .entity_mut(window)
            .remove::<WindowVisibility>();
        harness.pump_frames(3);
        assert_eq!(outcome(&mut harness), "unconfirmed");
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            writes_after_submission,
            "un-minimizing must not write to the platform (round {round})"
        );
    }
    for _ in 0..5 {
        settle(&mut harness, 6000);
    }

    assert_eq!(
        outcome(&mut harness),
        "exhausted",
        "the attempt must end when its readback budget is spent, not stay in flight"
    );
    assert_eq!(
        harness.mock_state.focus_write_attempts(),
        writes_after_submission,
        "the platform must be written exactly once for one request, jitter included"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(awaited(&mut harness), None);
}

/// An exhausted request stopped being awaited, so it must not keep suppressing
/// the rest of the session — here, the derivation of tiled z-order.
#[test]
fn an_exhausted_attempt_stops_suppressing_tiled_stacking() {
    let mut harness = two_window_harness();
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    harness.mock_state.take_focus_requests();
    for _ in 0..5 {
        settle(&mut harness, 6000);
    }
    assert_eq!(outcome(&mut harness), "exhausted");
    assert_eq!(awaited(&mut harness), None);

    harness.mock_state.take_raise_requests();
    let window = find_window_entity(0, harness.world());
    harness.world().trigger(crate::ecs::RaiseWindow {
        entity: window,
        with_strip: true,
    });
    harness.pump_frames(20);
    assert_eq!(
        harness.mock_state.take_raise_requests(),
        vec![1, 0],
        "an exhausted request must not keep holding back z-order"
    );
}

/// An exhausted request stopped being polled, but a passive observation of its
/// target is still legitimate evidence. Confirming it matters: were the record
/// left at `Exhausted`, the gatekeeper would refuse this window's automatic
/// restoration for the rest of the session.
#[test]
fn a_passive_observation_still_confirms_an_exhausted_attempt() {
    let mut harness = two_window_harness();
    let window = find_window_entity(0, harness.world());
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    harness.mock_state.take_focus_requests();
    for _ in 0..5 {
        settle(&mut harness, 6000);
    }
    assert_eq!(outcome(&mut harness), "exhausted");

    // macOS focuses the window on its own, without anything Spool asked for.
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);

    assert_eq!(
        outcome(&mut harness),
        "confirmed",
        "a passive observation of the target is evidence the attempt succeeded"
    );
    harness.mock_state.take_focus_requests();
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.restore_focus_entity(window, true);
        })
        .unwrap();
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "a passively confirmed window must stay restorable"
    );
}

/// A dropped automatic restoration must be visible. The caller announces the
/// restoration before the gatekeeper refuses it, so silence here sends anyone
/// following the documented focus-bounce signature after an event that did not
/// happen.
#[test]
fn a_dropped_automatic_restoration_is_logged() {
    use std::sync::Arc;
    use tracing_subscriber::{Layer, layer::Context, prelude::*};

    #[derive(Clone, Default)]
    struct Messages(Arc<std::sync::Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> Layer<S> for Messages {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            struct Visitor(String);
            impl tracing::field::Visit for Visitor {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if field.name() == "message" {
                        self.0 = format!("{value:?}");
                    }
                }
            }
            let mut visitor = Visitor(String::new());
            event.record(&mut visitor);
            self.0.lock().unwrap().push(visitor.0);
        }
    }

    let mut harness = two_window_harness();
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    harness.mock_state.take_focus_requests();
    for _ in 0..5 {
        settle(&mut harness, 6000);
    }
    assert_eq!(outcome(&mut harness), "exhausted");

    let window = find_window_entity(0, harness.world());
    let logs = Messages::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(logs.clone()), || {
        harness
            .world()
            .run_system_once(move |mut commands: Commands| {
                commands.restore_focus_entity(window, true);
            })
            .unwrap();
    });

    assert!(
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|message| message.contains("dropped an automatic focus restoration")),
        "a refused automatic restoration must say so"
    );
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "logging the refusal must not change the gatekeeper's decision"
    );
}

/// A request parked in one Space must speak only for that Space. Before this
/// was scoped, an awaited request in the source Space suppressed every other
/// Space's restoration, so switching to a Space that had its own remembered
/// focus restored nothing at all.
#[test]
fn a_blocked_request_in_one_space_does_not_suppress_another_spaces_restoration() {
    let mut harness = two_window_harness();

    // The sibling Space learns a remembered focus from a real click.
    harness.mock_state.focus_window(9);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .restoration_entity(TARGET, |_| true),
        Some(find_window_entity(9, harness.world()))
    );

    // A source-Space window loses its AX surface and holds a Blocked request.
    let blocked = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.pump_frames(20);
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(blocked, true);
        })
        .unwrap();
    harness.pump_frames(5);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()["activation"]["blocker"],
        "window_unavailable",
        "the source Space must be holding an awaited, blocked request"
    );
    assert_eq!(awaited(&mut harness), Some(blocked));

    // Native focus stays on a source-Space window, then the sibling Space is
    // activated. Its own remembered focus must still be restored.
    harness.mock_state.focus_window(1);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![9],
        "another Space's awaited request must not suppress this Space's restoration"
    );
}

/// The same scoping on the gatekeeper: a settled record for one window in one
/// Space must not refuse that window's automatic restoration in a different
/// Space, which is a different destination.
#[test]
fn a_settled_request_in_one_space_does_not_block_restoration_in_another() {
    let mut harness = two_window_harness();
    let window = find_window_entity(0, harness.world());

    // A terminal request for window 0, recorded in the source Space.
    harness.mock_state.fail_focus_requests(true);
    focus(&mut harness, 0);
    harness.mock_state.update_app(TEST_PROCESS_ID, |app| {
        app.focused_window_id = None;
    });
    for _ in 0..5 {
        settle(&mut harness, 6000);
    }
    assert_eq!(outcome(&mut harness), "exhausted");
    harness.mock_state.take_focus_requests();
    harness.mock_state.fail_focus_requests(false);

    // Window 0 now belongs to the sibling Space, which becomes the visible one.
    {
        let world = harness.world();
        for (_, mut strip) in world.query::<(Entity, &mut LayoutStrip)>().iter_mut(world) {
            strip.remove(window);
        }
    }
    harness
        .mock_state
        .update_window(0, |window| window.workspace_id = TARGET);
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, TARGET, false);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();

    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.restore_focus_entity(window, true);
        })
        .unwrap();
    harness.pump_frames(5);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![0],
        "the settled record named the other Space, so it must not refuse this one"
    );
}
