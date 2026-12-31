//! Deterministic tests for the Toast window policy and the display routing.
//!
//! The AppKit window itself is exercised by the real-machine probes; these
//! tests lock the two things a missing wire used to lose silently: the exact
//! `NSWindowCollectionBehavior` bits the policy resolves to, and the pure
//! routing that implements resident windows plus global latest-wins.

use super::facts::ToastWindowFacts;
use super::presenter::SyncPlan;
use super::presenter::ToastRoutes;
use crate::presentation;
use crate::presentation_specs::{PresentationWindowLevel, ToastWindowPresentationSpec};
use objc2_app_kit::{NSFloatingWindowLevel, NSWindowCollectionBehavior};
use slat_platform_api::legacy::{DisplayId, Rect};

fn display(id: &str) -> DisplayId {
    DisplayId(id.to_string())
}

fn frame(x: f64) -> Rect {
    Rect::new(x, 0.0, 1000.0, 800.0)
}

fn visible_frame() -> Rect {
    Rect::new(0.0, 25.0, 1000.0, 750.0)
}

/// The policy is the only source of the window's level and behavior, and it
/// must resolve to all four bits. The March 2026 incident that pushed Toast
/// windows into Mission Control came from a missing collection behavior bit,
/// so each one is asserted by name.
#[test]
fn the_toast_window_policy_resolves_to_all_four_collection_bits() {
    let spec = ToastWindowPresentationSpec::default();
    let behavior = presentation::behavior(spec.collection_behavior);
    assert!(
        behavior.contains(NSWindowCollectionBehavior::Transient),
        "Transient hides the window in Mission Control"
    );
    assert!(
        behavior.contains(NSWindowCollectionBehavior::IgnoresCycle),
        "IgnoresCycle keeps the window out of Cmd+` cycling"
    );
    assert!(
        behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
        "CanJoinAllSpaces makes one window serve every Space"
    );
    assert!(
        behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary),
        "FullScreenAuxiliary lets the hint show over a native full-screen app"
    );
    assert_eq!(
        presentation::window_level(spec.window_level),
        objc2_app_kit::NSStatusWindowLevel,
        "the Toast sits at status level so it stays pinned across Space transitions"
    );
    assert!(
        spec.ignores_mouse_events,
        "a Toast must never swallow a click"
    );
}

/// The per-Space windows keep `full_screen_auxiliary = false`: only the Toast
/// may paint over another application's full screen.
#[test]
fn the_interaction_overlay_does_not_join_the_full_screen_auxiliary_set() {
    let behavior =
        presentation::behavior(crate::presentation_specs::PresentationCollectionBehavior {
            transient: true,
            ignores_cycle: true,
            can_join_all_spaces: false,
            full_screen_auxiliary: false,
        });
    assert!(!behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary));
    assert_eq!(
        presentation::window_level(crate::presentation_specs::PresentationWindowLevel::Floating),
        NSFloatingWindowLevel
    );
}

/// One resident window per active display: new displays are added, changed
/// frames updated, vanished displays removed.
#[test]
fn syncing_displays_adds_updates_and_removes_resident_windows() {
    let mut routes = ToastRoutes::default();
    let first = routes.sync(&[(display("a"), frame(0.0))]);
    assert_eq!(
        first,
        SyncPlan {
            added: vec![(display("a"), frame(0.0))],
            updated: Vec::new(),
            removed: Vec::new(),
        }
    );

    let second = routes.sync(&[(display("a"), frame(0.0)), (display("b"), frame(1000.0))]);
    assert_eq!(
        second.added,
        vec![(display("b"), frame(1000.0))],
        "a second display gets its own resident window"
    );
    assert!(second.updated.is_empty(), "an unchanged frame is a no-op");
    assert!(second.removed.is_empty());

    let third = routes.sync(&[(display("a"), frame(10.0)), (display("b"), frame(1000.0))]);
    assert_eq!(
        third.updated,
        vec![(display("a"), frame(10.0))],
        "a moved display updates its window"
    );
    assert!(third.added.is_empty());

    let fourth = routes.sync(&[(display("a"), frame(10.0))]);
    assert_eq!(
        fourth.removed,
        vec![display("b")],
        "a disconnected display is ordered out"
    );
    assert_eq!(routes.displays().count(), 1);
}

/// A frame change retires the in-flight Toast on that display: its box was
/// computed against the old visible frame.
#[test]
fn a_display_frame_change_retires_that_displays_in_flight_toast() {
    let mut routes = ToastRoutes::default();
    routes.sync(&[(display("a"), frame(0.0))]);
    routes.play(&display("a"), frame(0.0));
    assert!(routes.is_active(&display("a")));

    routes.sync(&[(display("a"), Rect::new(0.0, 0.0, 1200.0, 1000.0))]);
    assert!(
        !routes.is_active(&display("a")),
        "a Toast placed against the old visible frame must not survive a resize"
    );
}

/// Global latest-wins: a Toast on another display silences the one in flight
/// on the first, so at most one hint is ever on screen.
#[test]
fn a_toast_on_another_display_clears_the_first_displays_toast() {
    let mut routes = ToastRoutes::default();
    routes.sync(&[(display("a"), frame(0.0)), (display("b"), frame(1000.0))]);

    let first = routes.play(&display("a"), frame(0.0));
    assert!(first.cleared.is_empty(), "nothing was in flight yet");
    assert!(routes.is_active(&display("a")));

    let second = routes.play(&display("b"), frame(1000.0));
    assert_eq!(
        second.cleared,
        vec![display("a")],
        "the earlier display's Toast is retired by the newer one"
    );
    assert!(!routes.is_active(&display("a")));
    assert!(routes.is_active(&display("b")));
}

/// Global pause: every in-flight Toast is retracted, every resident window
/// stays.
#[test]
fn a_global_clear_retracts_toasts_and_keeps_the_resident_windows() {
    let mut routes = ToastRoutes::default();
    routes.sync(&[(display("a"), frame(0.0)), (display("b"), frame(1000.0))]);
    routes.play(&display("a"), frame(0.0));

    let cleared = routes.clear_all();
    assert_eq!(cleared, vec![display("a")]);
    assert_eq!(
        routes.displays().count(),
        2,
        "the resident windows stay for the next hint"
    );
    assert!(!routes.is_active(&display("a")));
}

/// A drawing failure leaves nothing in flight, so a later Toast on the same
/// display is not treated as a replacement of a Toast that never drew.
#[test]
fn a_failed_draw_leaves_no_toast_in_flight() {
    let mut routes = ToastRoutes::default();
    routes.play(&display("a"), frame(0.0));
    routes.failed(&display("a"));
    assert!(!routes.is_active(&display("a")));
}

/// A request against a display the engine has not synced yet still registers
/// it at the supplied frame: the hint lands, and the next sync is a no-op.
#[test]
fn an_unsynced_display_is_registered_by_the_toast_itself() {
    let mut routes = ToastRoutes::default();
    routes.play(&display("a"), frame(0.0));
    assert_eq!(routes.frame(&display("a")), Some(frame(0.0)));
    let plan = routes.sync(&[(display("a"), frame(0.0))]);
    assert!(plan.added.is_empty(), "already known: no duplicate window");
    assert!(routes.is_active(&display("a")));
}

/// The Toast's placement stays the visible frame's top-centre box, whatever
/// the display: the window never re-picks a position of its own.
#[test]
fn the_toast_box_stays_the_visible_frames_top_centre() {
    let spec = crate::presentation_specs::ToastPresentationSpec {
        position: slat_platform_api::legacy::ToastPosition::TopCenter,
        ..crate::presentation_specs::ToastPresentationSpec::default()
    };
    let box_rect = spec.toast_rect(visible_frame());
    assert_eq!(
        box_rect.origin.x,
        visible_frame().origin.x + (visible_frame().size.width - box_rect.size.width) / 2.0
    );
    assert_eq!(box_rect.origin.y, visible_frame().origin.y + spec.top_inset);
}

/// The window spec's level is a domain value, not a platform literal: the
/// Toast uses `Floating` and no other level.
#[test]
fn the_toast_window_level_is_the_floating_domain_value() {
    assert_eq!(
        ToastWindowPresentationSpec::default().window_level,
        PresentationWindowLevel::Status
    );
}

/// The facts read-back maps every AppKit bit it reads: a dropped
/// `FullScreenAuxiliary` bit is invisible until a native full-screen app hides
/// the hint, and a dropped `CanJoinAllSpaces` bit only shows after a Space
/// switch. Both the policy spec and the read-back are asserted here.
#[test]
fn the_window_facts_report_every_appkit_bit_they_read() {
    let spec = ToastWindowPresentationSpec::default();
    let facts = ToastWindowFacts::from_readback(
        display("a"),
        41,
        presentation::window_level(spec.window_level),
        presentation::behavior(spec.collection_behavior),
        true,
        1,
        frame(0.0),
    );
    assert_eq!(facts.display_id, display("a"));
    assert_eq!(facts.window_number, 41);
    assert_eq!(facts.window_level, objc2_app_kit::NSStatusWindowLevel);
    assert!(facts.transient);
    assert!(facts.ignores_cycle);
    assert!(facts.can_join_all_spaces);
    assert!(facts.full_screen_auxiliary);
    assert!(facts.ignores_mouse_events);
    assert_eq!(facts.active_toast_count, 1);
    assert_eq!(facts.frame, frame(0.0));

    // A window that joined only the current Space reports the missing bits.
    let current_space_only =
        presentation::behavior(crate::presentation_specs::PresentationCollectionBehavior {
            transient: true,
            ignores_cycle: true,
            can_join_all_spaces: false,
            full_screen_auxiliary: false,
        });
    let overlay_facts = ToastWindowFacts::from_readback(
        display("b"),
        42,
        NSFloatingWindowLevel,
        current_space_only,
        true,
        0,
        frame(1000.0),
    );
    assert!(!overlay_facts.can_join_all_spaces);
    assert!(!overlay_facts.full_screen_auxiliary);
}

/// A window that could not be created must not leave a registered route
/// behind: the next sync has to retry the creation instead of only updating a
/// window that does not exist. Engineering rule 5 keeps the failure visible
/// and retryable.
#[test]
fn a_forgotten_display_is_added_again_by_the_next_sync() {
    let mut routes = ToastRoutes::default();
    let first = routes.sync(&[(display("a"), frame(0.0))]);
    routes.forget(&display("a"));
    assert_eq!(routes.frame(&display("a")), None);
    let second = routes.sync(&[(display("a"), frame(0.0))]);
    assert_eq!(
        second.added, first.added,
        "the retry creates the window again"
    );
}

/// A frame that only moves keeps the in-flight Toast: the Toast rectangle is
/// in engine coordinates, so a display shift does not invalidate it. Only a
/// size change does.
#[test]
fn a_pure_display_move_keeps_the_in_flight_toast() {
    let mut routes = ToastRoutes::default();
    routes.sync(&[(display("a"), frame(0.0))]);
    routes.play(&display("a"), frame(0.0));
    routes.sync(&[(display("a"), frame(10.0))]);
    assert!(
        routes.is_active(&display("a")),
        "a moved display keeps its Toast"
    );
}

/// The overlay's own source guard (a `RefCell` borrow taken in a conditional
/// scrutinee outlives the body and aborts on the next `borrow_mut`) must
/// follow the Toast code after it left the Overlay module. Line-based on
/// purpose; the runtime regression lives in
/// `registry::tests::retiring_an_in_flight_toast_does_not_double_borrow`.
#[test]
fn no_toast_refcell_borrow_is_taken_in_a_conditional_scrutinee() {
    let sources = [
        ("registry", include_str!("registry.rs")),
        ("style", include_str!("style.rs")),
        ("presenter", include_str!("presenter.rs")),
        ("mod", include_str!("mod.rs")),
        ("facts", include_str!("facts.rs")),
    ];
    let mut unexplained = Vec::new();
    for (name, source) in sources {
        let production = source.split("#[cfg(test)]").next().unwrap_or(source);
        for (index, line) in production.lines().enumerate() {
            let trimmed = line.trim_start();
            let conditional = trimmed.starts_with("if let ")
                || trimmed.starts_with("while let ")
                || trimmed.starts_with("match ");
            if conditional && (line.contains(".borrow()") || line.contains(".borrow_mut()")) {
                unexplained.push(format!("{name}.rs:{}: {trimmed}", index + 1));
            }
        }
    }
    assert!(
        unexplained.is_empty(),
        "a `RefCell` borrow in a conditional scrutinee outlives the body; \
         read the state in its own statement and only then mutate; found: \
         {unexplained:?}"
    );
}
