//! Presentation continuity across an unresolved native departure.
//!
//! These drive the shared lifecycle decision that the layout projection, the
//! Bar and the overlay border all consume: an unresolved departure keeps its
//! slot, icon and last confirmed border for the existing bounded intake
//! window, while native operations stay prohibited. Only a paired Space
//! handover rebinds; expiry, a true close and a fullscreen Space all remove
//! the projection.

use std::time::Duration;

use bevy::ecs::change_detection::Ref;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use super::*;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::Windows;
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::{ObservedWindowFrame, WindowVisibility};

/// A 16 ms frame keeps the bounded intake window measurable in few frames.
fn fast_frames(harness: &mut TestHarness) {
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(16),
        ));
}

fn reconcile(harness: &mut TestHarness) {
    harness
        .world()
        .write_message(crate::events::Event::ReconcileWindows {
            scope: crate::events::ReconcileScope::Application(TEST_PROCESS_ID),
        });
}

fn unavailable(harness: &mut TestHarness, entity: Entity) -> Option<&WindowUnavailable> {
    harness.world().get::<WindowUnavailable>(entity)
}

fn in_layout(harness: &mut TestHarness, entity: Entity) -> bool {
    harness
        .world()
        .query::<&LayoutStrip>()
        .iter(harness.world())
        .any(|strip| strip.contains(entity))
}

fn is_native_target(harness: &mut TestHarness, id: i32) -> bool {
    harness
        .world()
        .run_system_once(move |windows: Windows| windows.find(id).is_some())
        .unwrap()
}

/// The outgoing surface is gone from the space's presentation list while its
/// process still reports the window. Until the paired edge arrives — measured
/// at 28 ms on Finder — the entity keeps its slot, its icon and its border.
#[test]
fn withdrawal_before_the_paired_edge_keeps_slot_border_and_identity() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    harness.pump_frames(2);

    let held = unavailable(&mut harness, original).expect("the departure is unresolved");
    assert!(
        !held.excludes_from_layout_projection(),
        "an unresolved departure must not be projected as removed"
    );
    assert!(
        held.retained_presentation().is_some(),
        "the last confirmed frame is what the border is held at"
    );
    assert!(in_layout(&mut harness, original), "the slot is retained");
    assert!(
        harness
            .world()
            .get::<ObservedWindowFrame>(original)
            .is_none(),
        "no stale native observation is published as current truth"
    );
    assert!(
        !is_native_target(&mut harness, 0),
        "native operations stay prohibited while the departure is unresolved"
    );

    // The successor's edge arrives inside the same bound.
    let frame = harness
        .mock_state
        .actual_window_frame(0)
        .unwrap_or_default();
    let _ = frame;
    let successor = harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        1,
        IRect::new(100, 100, 500, 400),
    );
    harness
        .world()
        .trigger(crate::ecs::SpawnWindowTrigger::new(vec![successor]));
    harness
        .world()
        .write_message(crate::events::Event::SpaceHandover {
            left: 0,
            joined: 1,
            space_id: TEST_WORKSPACE_ID,
        });
    harness.pump_frames(10);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the paired edge continues the same entity"
    );
    assert!(
        unavailable(&mut harness, original).is_none(),
        "a rebound window is available again"
    );
    assert!(in_layout(&mut harness, original), "its slot never moved");
}

/// Without the paired edge the hold ends on its own bound: the projection is
/// removed by the ordinary rule, not kept alive indefinitely.
#[test]
fn an_unresolved_departure_expires_into_a_confirmed_absence() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    harness.pump_frames(2);
    assert!(in_layout(&mut harness, original));

    // Past the intake bound with no edge and no successor.
    harness.pump_frames(10);
    assert!(
        unavailable(&mut harness, original)
            .is_some_and(WindowUnavailable::excludes_from_layout_projection),
        "an expired hold is a confirmed absence"
    );
    assert!(
        unavailable(&mut harness, original)
            .is_some_and(|held| held.retained_presentation().is_none()),
        "a confirmed absence offers no frame to draw a border at"
    );
}

/// The bound is measured from the first departure. A later observation that
/// finally sees the surface gone ends the hold instead of restarting it.
#[test]
fn a_later_absence_observation_does_not_renew_the_hold() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    // The AX root is withdrawn while the CoreGraphics surface still exists:
    // live evidence, so the hold has no deadline yet.
    harness.mock_state.os_withdraw_window(0);
    reconcile(&mut harness);
    harness.pump_frames(2);
    assert!(
        unavailable(&mut harness, original)
            .is_some_and(|held| !held.excludes_from_layout_projection()),
        "a surface the window server still reports keeps its presentation"
    );

    // The surface now really disappears. The hold must end rather than renew.
    harness.mock_state.os_settle_withdrawn_surface(0);
    harness.pump_frames(12);
    assert!(
        unavailable(&mut harness, original)
            .is_none_or(WindowUnavailable::excludes_from_layout_projection),
        "the hold must end once its live evidence is gone"
    );
}

/// A window the window server still reports keeps its slot, but its border is
/// still bounded: live surface evidence is not a reason to decorate
/// indefinitely at a frame no current native surface describes.
#[test]
fn a_live_handle_keeps_the_slot_but_not_an_unbounded_border() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    reconcile(&mut harness);
    harness.pump_frames(2);

    let held = unavailable(&mut harness, entity).expect("the withdrawal is unresolved");
    assert!(
        !held.excludes_from_layout_projection(),
        "a reported surface keeps the slot"
    );
    assert!(
        held.retained_presentation().is_some(),
        "the border is drawn while the hold is fresh"
    );

    // Past the bound, with the surface still reported and no handover.
    harness.pump_frames(12);
    let held = unavailable(&mut harness, entity).expect("still tracked");
    assert!(
        held.retained_presentation().is_none(),
        "the border must not outlive the bounded hold"
    );
}

/// A paired handover that owns this entity's own incarnation extends the hold;
/// the successor's ID alone never does.
#[test]
fn only_the_departing_windows_own_edge_extends_the_hold() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    // An edge naming a *different* space must not keep this hold alive.
    harness
        .world()
        .write_message(crate::events::Event::SpaceHandover {
            left: 0,
            joined: 1,
            space_id: TEST_WORKSPACE_ID + 99,
        });
    reconcile(&mut harness);
    harness.pump_frames(12);

    assert!(
        unavailable(&mut harness, entity).is_none_or(|held| held.retained_presentation().is_none()),
        "an unrelated edge cannot extend an entity's border hold"
    );
}

/// A minimized window is not a pending departure: it stays tracked, and a
/// suspension of it is never classified as a confirmed absence. Its own
/// visibility state is what withdraws the border target.
#[test]
fn minimized_window_is_not_a_confirmed_absence() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_minimize_window(0, true);
    harness.pump_frames(5);

    assert!(
        harness.world().get::<Window>(entity).is_some(),
        "a minimized window stays tracked"
    );
    assert!(
        harness.world().get::<WindowVisibility>(entity).is_some(),
        "the minimized state is what excludes the border target"
    );
    if let Some(held) = unavailable(&mut harness, entity) {
        assert!(
            !held.excludes_from_layout_projection(),
            "minimizing must not be classified as a confirmed absence"
        );
    }
}

/// A retained border must draw a frame the window was actually confirmed at,
/// never a synthesized one. Where the observation is withdrawn without a
/// suspension, nothing is invented either.
#[test]
fn a_hold_draws_only_a_frame_the_window_was_confirmed_at() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    let before = harness
        .world()
        .get::<ObservedWindowFrame>(entity)
        .expect("the harness starts with a confirmed observation")
        .0;
    harness.mock_state.update_window(0, |window| {
        window.role_error = Some(accessibility_sys::kAXErrorInvalidUIElement);
    });
    harness.mock_state.os_withdraw_window(0);
    harness.pump_frames(3);

    if let Some(held) = unavailable(&mut harness, entity) {
        assert_eq!(
            held.retained_presentation(),
            Some(before),
            "a retained border draws the last confirmed frame, never an invented one"
        );
    }
}

/// One departure, one clock. The disposal is driven by an explicit AX-destroy
/// stimulus so only the retirement grace is measured: the event names a
/// concrete incarnation, which is exactly the evidence path that can be
/// deferred. A retirement decided after the suspension must reuse the
/// suspension's instant, not start a second grace period for the same
/// departure.
#[test]
fn an_explicit_retirement_reuses_the_suspension_clock() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    let incarnation = harness.world().get::<Window>(entity).unwrap().incarnation();

    // t0: the surface leaves the Space's presentation list. The audit records a
    // bounded suspension; nothing is removed yet.
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    harness.pump_frames(1);
    assert!(
        unavailable(&mut harness, entity)
            .is_some_and(|held| !held.excludes_from_layout_projection()),
        "t0: the departure is suspended, not yet removed"
    );

    // t+80 ms: still held. Then CoreGraphics catches up and AX reports the
    // teardown of the exact incarnation that was suspended.
    harness.pump_frames(5);
    harness.mock_state.os_settle_withdrawn_surface(0);
    harness
        .world()
        .write_message(crate::events::Event::WindowDestroyed {
            window_id: 0,
            source: crate::events::DestroySource::Accessibility,
            incarnation: Some(incarnation),
        });
    harness.pump_frames(1);
    assert!(
        harness.world().get::<Window>(entity).is_some(),
        "t+96ms: a retirement that reuses the suspension clock is still inside it"
    );

    // t+112 ms: the t0 bound (100 ms) has passed, so disposal proceeds. A
    // retirement that restarted the clock would keep this entity alive.
    harness.pump_frames(1);
    assert!(
        harness.world().get::<Window>(entity).is_none(),
        "t+112ms: disposal follows the suspension clock, not the retirement instant"
    );
}

/// The same explicit AX-destroy stimulus arriving after the hold already
/// expired is an ordinary removal: it must not resurrect a slot or a border.
#[test]
fn an_explicit_retirement_after_expiry_stays_absent() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    let incarnation = harness.world().get::<Window>(entity).unwrap().incarnation();

    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    // Past the bound: the hold has already become a confirmed absence.
    harness.pump_frames(10);
    assert!(
        unavailable(&mut harness, entity)
            .is_some_and(WindowUnavailable::excludes_from_layout_projection),
        "the hold expired into a confirmed absence"
    );

    harness.mock_state.os_settle_withdrawn_surface(0);
    harness
        .world()
        .write_message(crate::events::Event::WindowDestroyed {
            window_id: 0,
            source: crate::events::DestroySource::Accessibility,
            incarnation: Some(incarnation),
        });
    harness.pump_frames(4);

    assert!(
        harness.world().get::<Window>(entity).is_none()
            || unavailable(&mut harness, entity)
                .is_some_and(|held| held.retained_presentation().is_none()),
        "a late retirement cannot restore a border over a confirmed absence"
    );
}

/// A genuine close removes the projection. Disposal itself is deferred by the
/// same bounded intake window as everything else here (ADR 0013: disposal
/// timing, not identity), so the removal is asserted after that bound.
#[test]
fn a_true_close_removes_the_projection() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_close_window(0);
    harness.pump_frames(20);

    assert!(
        harness.world().get::<Window>(entity).is_none(),
        "a closed window is retired once its bounded intake window elapses"
    );
    assert!(!in_layout(&mut harness, entity));
}

/// Focus and native writes are never issued through a window whose departure
/// is unresolved, even though its slot is still drawn.
#[test]
fn a_held_window_issues_no_native_command() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    harness.pump_frames(2);
    harness.mock_state.take_focus_requests();
    let writes = harness.mock_state.frame_write_attempts(0);

    harness
        .world()
        .write_message(crate::events::Event::action_requested(
            crate::commands::Action::FocusWindow { window_id: 0 },
        ));
    harness.pump_frames(5);

    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "a held window is not a native focus target"
    );
    assert_eq!(
        harness.mock_state.frame_write_attempts(0),
        writes,
        "no geometry is written through a held target"
    );
}

/// The overlay's change gate watches `WindowUnavailable`. Neither a hold that
/// is still running nor an absence it has already decided may re-mark that
/// component: doing so would make the overlay re-render on every frame for a
/// window that is not changing.
///
/// The observation is made by a registered system that takes `Ref<..>`, so it
/// reports Bevy's own change ticks across real frames instead of a one-off read.
#[test]
fn a_running_then_expired_hold_marks_the_component_only_when_it_decides() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let entity = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.mock_state.os_order_out_withdrawn_surface(0);
    reconcile(&mut harness);
    harness.pump_frames(2);
    assert!(
        unavailable(&mut harness, entity).is_some(),
        "the withdrawal is suspended"
    );

    // A persistent system registered once, then run once per frame. Its first
    // run sees everything that already existed as changed, so only later frames
    // are evidence.
    let marked = harness
        .world()
        .register_system(|windows: Query<Ref<WindowUnavailable>>| {
            windows.iter().any(|held| held.is_changed())
        });
    let _ = harness.world().run_system(marked).unwrap();

    // Inside the bound the hold is simply still running: 2 frames plus this one
    // is well short of the 100 ms hold, and nothing has been decided.
    harness.pump_frames(1);
    assert!(
        unavailable(&mut harness, entity)
            .is_some_and(|held| !held.excludes_from_layout_projection()),
        "the hold is still running inside its bound"
    );
    assert!(
        !harness.world().run_system(marked).unwrap(),
        "a running hold must not re-mark its component while nothing changed"
    );

    // Run past the bound, so the frame that decides the absence has happened.
    harness.pump_frames(10);
    assert!(
        unavailable(&mut harness, entity)
            .is_some_and(WindowUnavailable::excludes_from_layout_projection),
        "the hold has ended by now"
    );
    // That single decision is allowed to mark the component; settle it.
    let _ = harness.world().run_system(marked).unwrap();

    // Every frame from here is an unchanged, already-decided absence.
    for _ in 0..3 {
        harness.pump_frames(1);
        assert!(
            !harness.world().run_system(marked).unwrap(),
            "an already-decided absence must not re-mark its component every frame"
        );
    }
}
