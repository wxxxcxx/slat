use super::*;

#[test]
fn rescue_skips_the_engines_own_parked_window_and_moves_a_genuine_orphan() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));

    let orphan = live_window(WindowId(9));
    world.borrow_mut().windows.push(orphan);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    // The orphan is on the visible Space: rescue may move it.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        Rect::new(999.0, 774.0, 2000.0, 1_493.927_125_506_073)
    );
    assert!(world.borrow().frames[&WindowId(9)].origin.x < 1000.0);
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn startup_runs_orphan_rescue_before_the_initial_layout() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    host.start();
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn rescue_reports_an_unreadable_frame_instead_of_claiming_nothing_to_do() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    let outcome = host.rescue();
    assert_eq!(outcome.scanned, 3);
    assert_eq!(outcome.unreadable(), 1);
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"9".to_string())
    }));
}

#[test]
fn graceful_restore_counts_each_refused_window_exactly_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
        world.reject_writes_for = Some(WindowId(2));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 1);
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .filter(|event| {
                event.level == spool_domain::DiagnosticLevel::Error
                    && event.fields.get("window") == Some(&"2".to_string())
            })
            .count(),
        1
    );
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn graceful_restore_observes_the_writes_it_made_through_a_pinned_snapshot() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
    }
    // Model the shutdown path pinning a generation before it restores: the
    // writes still land, but a readback through the pinned generation reports
    // the parked frames and every restored window is counted as unrestored.
    let pinned = world.borrow().frames.clone();
    world.borrow_mut().pinned_frames = Some(pinned);
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    for window_id in [WindowId(1), WindowId(2)] {
        let frame = world.borrow().frames[&window_id];
        assert!(
            frame_is_visible(frame, &[display]),
            "{window_id:?} is back on screen even though a generation was pinned first: {frame:?}"
        );
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// Accessibility can fail to describe a window the WindowServer still knows
/// about while the window is on the visible Space (the snapshot is scoped to
/// what it enumerated, the generation may be stale, or permission is partial).
/// Landing must come from the WindowServer: waiting for an AX snapshot that
/// never describes the window would report every restored window as unrestored.
#[test]
fn graceful_restore_lands_a_parked_window_without_a_readable_ax_frame() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    // The WindowServer still reports the frame while Accessibility describes
    // nothing, even though restore's Space scope admits the window.
    world.borrow_mut().ax_facts_missing.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(frame, &[display]),
        "the parked window is back on screen: {frame:?}"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// An application can accept a geometry write without updating its
/// Accessibility frame — a native full-screen transition owns the window while
/// the WindowServer already shows it on screen. Restore must judge the
/// user-visible WindowServer frame, not only the application's claim.
#[test]
fn graceful_restore_accepts_a_window_server_frame_the_application_did_not_report() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let on_screen = Rect::new(100.0, 100.0, 700.0, 500.0);
    {
        let mut world = world.borrow_mut();
        let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        world.ignore_writes = true;
        world.window_server_frames.insert(WindowId(1), on_screen);
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a window the WindowServer shows on screen must not be reported as unrestored"
    );
}

/// Accessibility can report no frame and an immovable window while the
/// WindowServer still knows it exists, even for a window restore's Space scope
/// admits. Restore must attempt it and report the failure instead of dropping
/// it silently and exiting with a clean status.
#[test]
fn graceful_restore_reports_a_parked_window_accessibility_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    {
        let mut world = world.borrow_mut();
        let parked = world.frames[&WindowId(1)];
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a parked window Accessibility cannot describe must be reported, not skipped"
    );
}

/// A managed window can be offscreen without this engine having parked it:
/// the user or another process moved it there before the daemon adopted it.
/// `plan` selects it from the WindowServer inventory, and restore must attempt
/// the write even when Accessibility cannot describe the window. Reading the
/// adapter's default `is_movable == false` as an application refusal skipped
/// the window and reported `unrestored: 0` while it stayed offscreen
/// (ADR-0032: a skipped write is not a success). RM-RESTORE-001 reproduces
/// this on the real machine: the probe parks the helper before the daemon
/// starts, `AXWindows` cannot enumerate the offscreen window, and `quit`
/// printed a clean exit with the window still at the parked frame.
#[test]
fn graceful_restore_restores_a_managed_offscreen_window_without_ax_facts() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        // `AXWindows` cannot enumerate an offscreen window either: only the
        // bounded off-Space locator can write it.
        world.unlisted_windows.insert(WindowId(1));
    }
    assert!(
        host.engine.parked_window_ids().is_empty(),
        "the window is offscreen without this engine having parked it"
    );
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let restored = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(restored, &[display]),
        "the managed offscreen window is back on screen: {restored:?}"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "restore used the locator that can write an unenumerated window"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// The same window with a write that is accepted but never lands. Restore must
/// count it and report it, never exit cleanly as if the window came back.
#[test]
fn graceful_restore_counts_a_managed_offscreen_window_whose_write_does_not_land() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.unlisted_windows.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window did not come back on screen"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a managed window that did not come back must be reported, not skipped"
    );
}

/// A minimized window is not restore's to move, but the shared snapshot can
/// stop describing it: `AXWindows` is scoped to the displayed Space's
/// on-screen windows, and a minimized window is not on-screen. Its AX fields
/// then sit at their defaults, so `is_minimized` reads false. Restore must ask
/// the window's owner directly before rewriting the frame — RM-RESTORE-001
/// caught this when the minimized boundary helper was moved to the centered
/// restore frame instead of being left alone. Leaving it alone is still not a
/// silent success: the skipped candidate is diagnosed and counted, so `quit`
/// cannot report a clean exit while a candidate window stays where it was
/// (ADR-0032 — a skipped write is not a success).
#[test]
fn graceful_restore_leaves_a_minimized_window_the_snapshot_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        // The application reports the window minimized; the snapshot cannot
        // enumerate it, so its AX defaults say otherwise.
        window.is_minimized = true;
        world.ax_facts_missing.insert(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "the skipped candidate is counted: the window stays where the application put it"
    );

    assert_eq!(
        world.borrow().writes,
        writes,
        "a minimized window must not be written"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a minimized window must keep the frame its application owns"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "the skip is diagnosed, not silent"
    );
}
