//! Layout convergence while the owning Native Space is invisible.
//!
//! A window that macOS moves into its own fullscreen Space leaves the source
//! strip, so the survivors' derived frames change: the freed slot is closed and
//! the remaining columns shift left. That must reach the native surface while
//! the source Space is not the visible one on its display, without activating
//! the Space or focusing a window. The source Space keeps a retained AX
//! reference, which the native probe confirmed still accepts position and size
//! writes off-screen.
//!
//! Realizing a hidden layout still requires a positively known owner. The
//! negative tests below therefore drive a *genuine pending write* — a retained
//! column-width edit on the invisible Space — and prove it is withheld while
//! ownership is unknown or ambiguous, and that the same stimulus does land when
//! ownership is known. Without that stimulus a negative would pass vacuously on
//! state that had already converged.

use super::*;

use crate::commands::Action;
use crate::ecs::layout::{LayoutStrip, WidthIntent};
use crate::ecs::{DesiredWindowFrame, Floating};
use crate::events::Event;
use crate::platform::WinID;
use bevy::prelude::{Entity, IRect, PreUpdate};
use spool_shared_types::commands::{ColumnWidth, SpaceLayoutOperation};

const FULLSCREEN_WORKSPACE_ID: WorkspaceId = TEST_WORKSPACE_ID + 100;

/// Settles `count` windows into the visible test Space and returns their
/// entities in window-id order.
fn settled(harness: &mut TestHarness, count: i32) -> Vec<Entity> {
    harness.pump_frames(30);
    (0..count)
        .map(|id| find_window_entity(id as WinID, harness.world()))
        .collect()
}

fn desired(harness: &mut TestHarness, entity: Entity) -> IRect {
    harness
        .world()
        .get::<DesiredWindowFrame>(entity)
        .expect("window has a derived desired frame")
        .0
}

fn native(harness: &TestHarness, id: WinID) -> IRect {
    harness
        .mock_state
        .actual_window_frame(id)
        .expect("native frame of a live window")
}

fn source_strip(harness: &mut TestHarness) -> LayoutStrip {
    harness
        .world()
        .query::<&LayoutStrip>()
        .iter(harness.world())
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .cloned()
        .expect("the source Space keeps its retained strip")
}

/// The retained width intent of the source Space's first column.
fn source_column_width(harness: &mut TestHarness) -> WidthIntent {
    source_strip(harness)
        .column_state(0)
        .expect("the retained column keeps its state")
        .width
}

/// Moves window 0 into its own fullscreen Space the way macOS does, leaving the
/// source Space retained but no longer the visible one on its display.
fn enter_native_fullscreen(harness: &mut TestHarness) {
    harness.mock_state.update_window(0, |window| {
        window.workspace_id = FULLSCREEN_WORKSPACE_ID;
        window.is_full_screen = true;
    });
    harness
        .mock_state
        .activate_workspace(TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID, true);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(40);
}

/// A retained column-width edit on the invisible source Space. This is the
/// pending-write stimulus the negatives need: it changes the survivors' derived
/// frames, and its admission never depends on the Space being visible (ADR
/// 0006, retained column width intent).
fn widen_source_column(harness: &mut TestHarness) {
    harness
        .world()
        .write_message(Event::action_requested(Action::SpaceLayout {
            space_id: Some(TEST_WORKSPACE_ID),
            operation: SpaceLayoutOperation::SetWidth {
                column: 1,
                width: ColumnWidth::Points(900.0),
            },
        }));
    harness.world().run_schedule(PreUpdate);
}

/// Entering native fullscreen removes the window from the source strip. The
/// survivor must close the gap in retained state *and* on the native surface
/// even though the source Space is no longer the visible one on its display.
#[test]
fn hidden_source_space_still_commits_the_closed_gap() {
    let mut harness = TestHarness::new().with_windows(2);
    let windows = settled(&mut harness, 2);

    let side_by_side = desired(&mut harness, windows[1]);
    assert_eq!(
        (native(&harness, 0).min.x, native(&harness, 1).min.x),
        (0, side_by_side.min.x),
        "the fixture must start with two windows tiled side by side"
    );

    enter_native_fullscreen(&mut harness);

    let strip = source_strip(&mut harness);
    assert!(
        !strip.contains(windows[0]),
        "the fullscreen window must leave the source strip"
    );
    assert!(
        strip.contains(windows[1]),
        "the survivor keeps its retained slot"
    );
    assert!(
        harness.world().get::<Floating>(windows[1]).is_none(),
        "the survivor stays tiled; the gap is closed by layout, not by floating it"
    );
    assert_eq!(
        harness.mock_state.window_workspace(1),
        Some(TEST_WORKSPACE_ID),
        "the survivor was never moved to another Space"
    );

    // State layer: the survivor's derived frame claims the freed leftmost slot.
    let closed_gap = desired(&mut harness, windows[1]);
    assert_eq!(
        closed_gap,
        IRect::new(
            0,
            side_by_side.min.y,
            side_by_side.width(),
            side_by_side.max.y
        ),
        "retained layout state must close the gap left by the fullscreen window"
    );

    // Commit layer: that derived frame reached the native surface of a window
    // whose Space is not visible.
    assert_eq!(
        native(&harness, 1),
        closed_gap,
        "the closed-gap frame must be committed while the owning Space is invisible"
    );
}

/// The control for the negatives: the same pending stimulus, with ownership
/// known, really does produce a native write. Without this the withheld cases
/// below could pass simply because the edit never had anything to realize.
#[test]
fn pending_hidden_layout_write_lands_when_ownership_is_known() {
    let mut harness = TestHarness::new().with_windows(3);
    let _windows = settled(&mut harness, 3);
    enter_native_fullscreen(&mut harness);

    let attempts_before = harness.mock_state.frame_write_attempts(1);
    let survivor = find_window_entity(1, harness.world());
    let desired_before = desired(&mut harness, survivor);

    widen_source_column(&mut harness);
    assert!(
        source_column_width(&mut harness) == WidthIntent::Absolute(900.0),
        "the retained edit must be admitted onto the invisible Space"
    );
    harness.pump_frames(40);

    assert!(
        harness.mock_state.frame_write_attempts(1) > attempts_before,
        "with a known attached owner the retained edit must be realized"
    );
    assert_ne!(
        desired(&mut harness, survivor),
        desired_before,
        "the retained edit must change the derived frame, not just the intent"
    );
    assert_eq!(
        native(&harness, 1).width(),
        900,
        "the surviving window takes the edited column width"
    );
}

/// A window the commit could not even attempt — the owning Space's display was
/// unreadable, so ownership was unknown — must be written once ownership is
/// known again, even though the layout target did not change in between. The
/// suspension records "this frame is not confirmed", not "this window is done".
///
/// Nothing here tells Spool the display is back: `topology::refresh_topology`
/// re-samples on its own heartbeat, so a transiently unreadable inventory heals
/// without any display event.
#[test]
fn a_target_parked_by_unknown_ownership_is_written_once_ownership_returns() {
    let mut harness = TestHarness::new().with_windows(2);
    let windows = settled(&mut harness, 2);
    let survivor = windows[1];

    harness
        .mock_state
        .script_present_display_topology_queries(TEST_DISPLAY_ID, std::iter::repeat_n(Err(()), 40));
    widen_source_column(&mut harness);
    harness.pump_frames(40);

    let parked = desired(&mut harness, survivor);
    assert!(
        harness
            .world()
            .get::<crate::ecs::WindowFrameCommitSuspended>(survivor)
            .is_some(),
        "precondition: the unknown owner parked the window"
    );
    assert_ne!(
        native(&harness, 1),
        parked,
        "precondition: the parked target is not realized"
    );

    // The Space inventory reads again. No event is sent: the topology heartbeat
    // re-samples within a second and ownership is known again on its own.
    harness
        .mock_state
        .script_present_display_topology_queries(TEST_DISPLAY_ID, [Ok(())]);
    harness.pump_frames(80);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::topology::NativeTopology>()
            .attached_display_for_space(TEST_WORKSPACE_ID),
        Some(TEST_DISPLAY_ID),
        "precondition: ownership is known again"
    );
    assert_eq!(
        native(&harness, 1),
        parked,
        "the same target must be written once ownership is known again"
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::WindowFrameCommitSuspended>(survivor)
            .is_none(),
        "the suspension must end once the frame is confirmed"
    );
}

/// Ownership is unknown while the display's Space inventory cannot be read, so
/// even a genuine pending write must not reach the native surface.
#[test]
fn unreadable_display_ownership_does_not_commit_hidden_layout() {
    let mut harness = TestHarness::new().with_windows(3);
    let _windows = settled(&mut harness, 3);
    enter_native_fullscreen(&mut harness);

    let before = [native(&harness, 1), native(&harness, 2)];
    let attempts_before = [
        harness.mock_state.frame_write_attempts(1),
        harness.mock_state.frame_write_attempts(2),
    ];

    // Every later topology sample now fails to read the display's Spaces.
    harness.mock_state.script_present_display_topology_queries(
        TEST_DISPLAY_ID,
        std::iter::repeat_n(Err(()), 400),
    );
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(10);

    let survivor = find_window_entity(1, harness.world());
    let desired_before = desired(&mut harness, survivor);
    widen_source_column(&mut harness);
    assert_eq!(
        source_column_width(&mut harness),
        WidthIntent::Absolute(900.0),
        "the retained edit is still admitted while ownership is unknown"
    );
    harness.pump_frames(40);

    assert_ne!(
        desired(&mut harness, survivor),
        desired_before,
        "the withheld edit must be a real pending write, not a converged state"
    );
    assert_eq!(
        [native(&harness, 1), native(&harness, 2)],
        before,
        "unknown display ownership must not authorize a native layout write"
    );
    assert_eq!(
        [
            harness.mock_state.frame_write_attempts(1),
            harness.mock_state.frame_write_attempts(2),
        ],
        attempts_before,
        "an unknown observation must not admit a native frame attempt"
    );
}

/// The discriminating negative for the ownership guard: a second connected
/// display also lists the source Space, so no single display owns it and the
/// guard refuses. The gap close that entering fullscreen triggers must stay in
/// retained state and not reach the native surface. This isolates the
/// uniqueness half of the guard: the inventory is complete, the strip's own
/// display is present, and the strip survives.
#[test]
fn ambiguously_owned_space_does_not_commit_hidden_layout() {
    let mut harness = TestHarness::new().with_windows(3);
    let _windows = settled(&mut harness, 3);

    let before = [native(&harness, 1), native(&harness, 2)];
    let attempts_before = [
        harness.mock_state.frame_write_attempts(1),
        harness.mock_state.frame_write_attempts(2),
    ];

    // The source Space is now claimed by two displays, so neither is its owner.
    harness.mock_state.add_display(
        EXT_DISPLAY_ID,
        IRect::new(0, 0, EXT_DISPLAY_WIDTH, EXT_DISPLAY_HEIGHT),
        vec![TEST_WORKSPACE_ID],
    );
    harness.world().write_message(Event::DisplayAdded {
        display_id: EXT_DISPLAY_ID,
    });
    harness.pump_frames(10);

    // Entering fullscreen removes the member from the source strip, so the
    // survivors' derived frames change: a genuine pending write.
    enter_native_fullscreen(&mut harness);

    assert!(
        harness
            .world()
            .query::<&LayoutStrip>()
            .iter(harness.world())
            .any(|strip| strip.id() == TEST_WORKSPACE_ID),
        "the retained strip must survive, so the refusal is the ownership guard's"
    );
    let survivor = find_window_entity(1, harness.world());
    assert_eq!(
        desired(&mut harness, survivor),
        IRect::new(0, 20, 400, 768),
        "the gap close is a real pending change in retained state"
    );
    assert_eq!(
        [native(&harness, 1), native(&harness, 2)],
        before,
        "a Space with no unique owning display must not receive a native layout write"
    );
    assert_eq!(
        [
            harness.mock_state.frame_write_attempts(1),
            harness.mock_state.frame_write_attempts(2),
        ],
        attempts_before,
        "an ambiguously owned Space must not admit a native frame attempt"
    );
}

#[test]
fn hidden_ax_omission_still_writes() {
    let mut h = TestHarness::new().with_windows(2);
    let entities = settled(&mut h, 2);
    let before = native(&h, 1);
    let positions_before = h.mock_state.position_write_attempts(1);
    h.mock_state.take_focus_requests();
    // Observed live on Ghostty 2026-09-20: while the sibling's Space is hidden,
    // a *successful, complete* `AXWindows` read omits it entirely, while
    // CoreGraphics still lists its surface and the retained AX root still
    // answers position/size. `published = false` reproduces exactly that: the
    // window is dropped from `identities`/`candidates` while `complete` stays
    // true, and the CoreGraphics inventory is untouched.
    h.mock_state
        .update_window(1, |window| window.published = false);
    enter_native_fullscreen(&mut h);

    let target = desired(&mut h, entities[1]);
    assert_ne!(target, before, "the gap close is a real pending change");
    assert_eq!(
        native(&h, 1),
        target,
        "AX omission on proven hidden Space must not block native reflow"
    );
    assert!(
        h.mock_state.position_write_attempts(1) > positions_before,
        "the reflow must be an actual native write, not a converged state"
    );
    assert!(
        h.world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entities[1])
            .is_none(),
        "a WindowServer-backed window on an attached, hidden Space stays available"
    );
    assert!(
        h.mock_state.take_focus_requests().is_empty(),
        "qualifying a hidden Space must not focus anything"
    );
    assert!(
        h.mock_state.native_space_intents().is_empty(),
        "qualifying a hidden Space must not command a Space transition"
    );
}

/// The positive control's mirror: an *unknown* visible Space is not a hidden
/// one. The Space is hidden and the omission is real, but the display's active
/// Space can no longer be read, so nothing proves the Space is the *other* one.
/// The qualification must not reach the window: its suspension stands and the
/// pending write stays withheld. Were `None` read as "hidden", the suspension
/// would be released and the edit would land.
#[test]
fn unknown_space_visibility_does_not_qualify_ax_omission() {
    let mut h = TestHarness::new().with_windows(2);
    let _entities = settled(&mut h, 2);
    h.mock_state
        .update_window(1, |window| window.published = false);
    enter_native_fullscreen(&mut h);

    let survivor = find_window_entity(1, h.world());
    let before = native(&h, 1);
    let positions_before = h.mock_state.position_write_attempts(1);

    // Visibility becomes unknown *after* the Space is already hidden.
    h.mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, std::iter::repeat_n(Err(()), 400));
    h.world().write_message(Event::SpaceChanged);
    h.pump_frames(10);
    widen_source_column(&mut h);
    let desired_before = desired(&mut h, survivor);
    h.pump_frames(40);

    assert_ne!(
        desired(&mut h, survivor),
        desired_before,
        "the withheld edit must be a real pending write"
    );
    assert_eq!(
        native(&h, 1),
        before,
        "unknown Space visibility must not be read as a hidden Space"
    );
    assert_eq!(
        h.mock_state.position_write_attempts(1),
        positions_before,
        "an unknown visibility must not admit a native frame attempt"
    );
    assert!(
        h.world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(survivor)
            .is_some(),
        "the omission must stay suspended while visibility is unknown"
    );
}

/// Membership that no single display owns is not a hidden Space either: a
/// second connected display listing the same Space leaves the attached owner
/// unknown, so the qualification must not reach the window and its suspension
/// stands.
#[test]
fn ambiguous_space_membership_does_not_qualify_ax_omission() {
    let mut h = TestHarness::new().with_windows(2);
    let _entities = settled(&mut h, 2);
    h.mock_state.add_display(
        EXT_DISPLAY_ID,
        IRect::new(0, 0, EXT_DISPLAY_WIDTH, EXT_DISPLAY_HEIGHT),
        vec![TEST_WORKSPACE_ID],
    );
    h.world().write_message(Event::DisplayAdded {
        display_id: EXT_DISPLAY_ID,
    });
    h.pump_frames(10);
    h.mock_state
        .update_window(1, |window| window.published = false);
    enter_native_fullscreen(&mut h);

    let survivor = find_window_entity(1, h.world());
    let before = native(&h, 1);
    let positions_before = h.mock_state.position_write_attempts(1);
    widen_source_column(&mut h);
    let desired_before = desired(&mut h, survivor);
    h.pump_frames(40);

    assert_ne!(desired(&mut h, survivor), desired_before);
    assert_eq!(
        native(&h, 1),
        before,
        "a Space with no unique owning display is not proven hidden"
    );
    assert_eq!(
        h.mock_state.position_write_attempts(1),
        positions_before,
        "ambiguous membership must not admit a native frame attempt"
    );
    assert!(
        h.world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(survivor)
            .is_some(),
        "the omission must stay suspended while membership is ambiguous"
    );
}

/// The retained control target is the one thing that proves a native write
/// still reaches *this* window. When it names some other window, the omission
/// must not be qualified however plausible the Space evidence is.
#[test]
fn an_unsafe_control_target_does_not_qualify_ax_omission() {
    let mut h = TestHarness::new().with_windows(2);
    let _entities = settled(&mut h, 2);
    h.mock_state.update_window(1, |window| {
        window.published = false;
        window.represented_window_id = Some(0);
    });
    enter_native_fullscreen(&mut h);

    let survivor = find_window_entity(1, h.world());
    let before = native(&h, 1);
    let positions_before = h.mock_state.position_write_attempts(1);
    widen_source_column(&mut h);
    let desired_before = desired(&mut h, survivor);
    h.pump_frames(40);

    assert_ne!(desired(&mut h, survivor), desired_before);
    assert_eq!(
        native(&h, 1),
        before,
        "an unresolved control target must not receive a native write"
    );
    assert_eq!(
        h.mock_state.position_write_attempts(1),
        positions_before,
        "an unsafe retained target must not admit a native frame attempt"
    );
    assert!(
        h.world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(survivor)
            .is_some(),
        "an unsafe target leaves the omission suspended"
    );
}

/// A withdrawn tab lives in the Space the display is *showing*: the AX omission
/// and the presentation list agree it is gone from that Surface. The
/// qualification must not reach it, so the removal stands.
#[test]
fn visible_space_omission_stays_suspended() {
    let mut h = TestHarness::new().with_windows(2);
    let _entities = settled(&mut h, 2);
    let survivor = find_window_entity(1, h.world());
    let before = native(&h, 1);
    let positions_before = h.mock_state.position_write_attempts(1);
    // The Space stays visible; the window is genuinely gone from its surface.
    h.mock_state.update_window(1, |window| {
        window.published = false;
        window.visible = false;
        window.ordered_out = true;
    });
    h.pump_frames(40);

    assert_eq!(
        native(&h, 1),
        before,
        "a withdrawn surface on a visible Space must not be qualified"
    );
    assert_eq!(
        h.mock_state.position_write_attempts(1),
        positions_before,
        "the visible presentation-list rule must still withhold writes"
    );
    assert!(
        h.world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(survivor)
            .is_some(),
        "the visible omission stays suspended, never qualified"
    );
}

/// A target on a Space the display owns but is not showing must not be refused
/// a *targeted geometry edit*. The commit path already admits a coordinated
/// write by ownership rather than visibility (`commit_window_frames`'s
/// coordinated gate), so admission asking the visibility question made the two
/// disagree about the same window: the edit was refused before it could reach
/// the writer that would have realized it.
///
/// The floating/visible control and the unattached negative are the other two
/// halves of the same matrix.
mod targeted_edits_on_a_hidden_space {
    use super::*;
    use crate::commands::Operation;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::Messages;
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};

    const HIDDEN: WorkspaceId = TEST_WORKSPACE_ID + 7;

    /// A window in `HIDDEN`, which the display lists but is not showing, and a
    /// second sibling so the Space is an ordinary layout rather than a single
    /// column.
    fn hidden_space_harness(floating: bool) -> TestHarness {
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
                vec![TEST_WORKSPACE_ID, HIDDEN],
            )
            .with_windows(2)
            .with_workspace_window(9, HIDDEN, |_| {})
            .with_workspace_window(8, HIDDEN, |_| {});
        harness.pump_frames(30);
        if floating {
            let entity = find_window_entity(9, harness.world());
            harness
                .world()
                .entity_mut(entity)
                .insert(crate::ecs::Floating);
            harness.pump_frames(10);
        }
        harness.mock_state.take_focus_requests();
        harness
    }

    fn receipt(harness: &mut TestHarness, action: Action) -> (AdmissionStatus, Option<String>) {
        let (reply, received) = async_channel::bounded(1);
        harness
            .world()
            .write_message(Event::CheckedActionRequested {
                request: CheckedAction {
                    request_id: "hidden-space-edit".into(),
                    action,
                },
                respond_to: reply,
            });
        harness
            .world()
            .run_system_once(crate::commands::dispatch_actions)
            .unwrap();
        harness.world().resource_mut::<Messages<Event>>().clear();
        let Response::Admission(receipt) = received.try_recv().expect("admission receipt") else {
            panic!("admission response")
        };
        (receipt.status, receipt.code)
    }

    fn geometry_writes(harness: &TestHarness, id: WinID) -> u32 {
        harness.mock_state.frame_write_attempts(id)
            + harness.mock_state.position_write_attempts(id)
            + harness.mock_state.resize_write_attempts(id)
    }

    fn targeted(operation: Operation) -> Action {
        Action::TargetedWindow {
            window_id: 9,
            operation,
        }
    }

    /// The Space is hidden, but its display owns it: the edit is admitted and
    /// the native frame really changes.
    #[test]
    fn a_hidden_spaces_floating_window_accepts_move_and_resize() {
        for (label, operation) in [
            ("move", Operation::Move(crate::commands::Direction::East)),
            (
                "resize",
                Operation::Resize {
                    axis: crate::commands::ResizeAxis::Width,
                    direction: crate::commands::ResizeDirection::Grow,
                },
            ),
        ] {
            let mut harness = hidden_space_harness(true);
            let before = geometry_writes(&harness, 9);
            let (status, code) = receipt(&mut harness, targeted(operation));
            harness.pump_frames(30);

            assert_eq!(status, AdmissionStatus::Accepted, "{label}: {code:?}");
            assert!(
                geometry_writes(&harness, 9) > before,
                "{label}: the admitted edit must reach the native surface, not just pass admission"
            );
        }
    }

    /// The same Space, a tiled target: `Center` and `Snap` were reachable only
    /// through the path that asked the visibility question, so they were
    /// refused where the layout edits beside them were admitted.
    #[test]
    fn a_hidden_spaces_tiled_window_accepts_center() {
        let mut harness = hidden_space_harness(false);
        let before = geometry_writes(&harness, 9);
        let (status, code) = receipt(&mut harness, targeted(Operation::Center));
        harness.pump_frames(30);

        assert_eq!(status, AdmissionStatus::Accepted, "{code:?}");
        assert!(
            geometry_writes(&harness, 9) > before,
            "centering a hidden Space's window must reach the native surface"
        );
    }

    /// The control: ownership is still required. A window whose Space no
    /// connected display lists stays refused, so "hidden" and "unowned" are
    /// still told apart.
    #[test]
    fn an_unowned_spaces_window_is_still_refused() {
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
                vec![TEST_WORKSPACE_ID],
            )
            .with_windows(2)
            .with_workspace_window(9, HIDDEN, |_| {});
        harness.pump_frames(30);
        harness.mock_state.take_focus_requests();

        assert_eq!(
            harness
                .world()
                .resource::<crate::ecs::topology::NativeTopology>()
                .attached_display_for_space(HIDDEN),
            None,
            "the fixture must model an unowned Space"
        );
        let before = geometry_writes(&harness, 9);
        let (status, code) = receipt(
            &mut harness,
            targeted(Operation::Move(crate::commands::Direction::East)),
        );
        harness.pump_frames(20);

        assert_eq!(status, AdmissionStatus::Rejected, "{code:?}");
        assert_eq!(geometry_writes(&harness, 9), before);
    }

    /// The other control: a Space the display *is* showing behaves exactly as
    /// before, so the change widened ownership without loosening the visible
    /// case.
    #[test]
    fn a_visible_spaces_floating_window_is_unchanged() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(30);
        let entity = find_window_entity(0, harness.world());
        harness
            .world()
            .entity_mut(entity)
            .insert(crate::ecs::Floating);
        harness.pump_frames(10);
        harness.mock_state.take_focus_requests();
        let before = geometry_writes(&harness, 0);

        let (status, code) = receipt(
            &mut harness,
            Action::TargetedWindow {
                window_id: 0,
                operation: Operation::Move(crate::commands::Direction::East),
            },
        );
        harness.pump_frames(30);

        assert_eq!(status, AdmissionStatus::Accepted, "{code:?}");
        assert!(geometry_writes(&harness, 0) > before);
    }
}

/// A column's slot must never be narrower than the window it holds, even while
/// the owning Space is invisible (ADR 0006). A viewport change re-resolves the
/// same ratio intent to a narrower slot; when the window cannot shrink to it —
/// what a native minimum size looks like — the authored width must follow the
/// window instead of leaving a slot the next column overlaps.
#[test]
fn hidden_space_column_never_narrows_below_the_window_it_holds() {
    let mut harness = TestHarness::new().with_windows(2);
    let windows = settled(&mut harness, 2);
    let survivor = windows[1];
    {
        let mut strips = harness.world().query::<&mut LayoutStrip>();
        for mut strip in strips.iter_mut(harness.world()) {
            if let Some(id) = strip.column_id(survivor) {
                strip
                    .set_width_intent(id, WidthIntent::ViewportRatio(0.5))
                    .unwrap();
                break;
            }
        }
    }
    harness.pump_frames(30);
    assert_eq!(
        native(&harness, 1).width(),
        512,
        "precondition: the ratio column reached its slot while visible"
    );

    enter_native_fullscreen(&mut harness);
    // The display cannot shrink this window below the width it holds.
    harness.mock_state.constrain_frame_writes(1, true);
    let config: crate::config::Config = (
        crate::config::MainOptions {
            padding_left: Some(200),
            padding_right: Some(200),
            ..Default::default()
        },
        vec![],
    )
        .into();
    harness.world().insert_resource(config);
    harness.pump_frames(160);

    let slot = harness
        .world()
        .get::<crate::ecs::Bounds>(survivor)
        .expect("the retained column keeps a slot")
        .0;
    let window = native(&harness, 1);
    assert_eq!(
        slot.x,
        window.width(),
        "a hidden Space's column slot must be the width of the window it holds"
    );
    assert_eq!(
        desired(&mut harness, survivor).width(),
        window.width(),
        "the derived frame must not be narrower than the window it holds"
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::WindowFrameCommitSuspended>(survivor)
            .is_none(),
        "the window must not stay frozen after the slot follows it"
    );
}

/// A native window can report success while keeping an unachievable size. Its
/// column still needs the requested horizontal placement; refusing the size must
/// not leave newly laid-out windows at overlapping origins.
#[test]
fn constrained_native_sizes_do_not_leave_tiled_columns_overlapping() {
    let mut harness = TestHarness::new().with_windows(3);
    for id in 0..3 {
        harness.mock_state.constrain_frame_writes(id, true);
    }
    harness.pump_frames(40);

    for id in 0..2 {
        let left = native(&harness, id);
        let right = native(&harness, id + 1);
        assert!(
            left.max.x <= right.min.x,
            "columns {id} and {} overlap: {left:?}, {right:?}",
            id + 1
        );
    }
}
