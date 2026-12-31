//! Graceful restore: landing every parked window and reporting each refusal.

use super::super::*;
use super::switch_to_an_empty_background_space;
use slat_platform_api::legacy::LogicalWindowId;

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
                event.level == slat_platform_api::legacy::DiagnosticLevel::Error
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
        host.spaces.parked_window_ids(),
        vec![LogicalWindowId(1)],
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
        host.spaces.parked_window_ids(),
        vec![LogicalWindowId(1)],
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
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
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
        host.spaces.parked_window_ids().is_empty(),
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
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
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
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "the skip is diagnosed, not silent"
    );
}

#[test]
fn hidden_and_minimized_managed_windows_are_not_restored() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        let hidden = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        hidden.is_hidden = true;
        hidden.frame = Some(Rect::new(2_000.0, 100.0, 500.0, 400.0));
        hidden.window.cg_bounds = hidden.frame;
        let minimized = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        minimized.is_minimized = true;
        minimized.frame = Some(Rect::new(2_100.0, 100.0, 500.0, 400.0));
        minimized.window.cg_bounds = minimized.frame;
        world
            .frames
            .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
        world
            .frames
            .insert(WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(
        host.graceful_restore(),
        2,
        "each skipped candidate is counted: the application keeps both windows out of the way"
    );
    let skipped = diagnostics.0.borrow()[before..]
        .iter()
        .filter(|event| {
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
        })
        .count();
    assert_eq!(skipped, 2, "each skip is diagnosed, not silent");
}

/// A parked window of a background Known Space is restored at quit, through
/// the adapter's off-Space locator. `AXWindows` cannot enumerate it (the window
/// is on a Space no display shows), so the ordinary write answers
/// `WindowNotFound`; the bounded locator finds the element and the frame write
/// is accepted without switching Spaces. Space membership is a read fact here:
/// the write must leave it exactly as it was.
#[test]
fn graceful_restore_restores_a_parked_window_of_a_background_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.spaces.parked_window_ids(),
        vec![LogicalWindowId(1)],
        "the parked window still belongs to the background Known Space"
    );
    // Model the production locators: AXWindows misses the window, the bounded
    // off-Space locator reaches it.
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        0,
        "a background-Space parked window is restored, not silently skipped"
    );

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the window was written through the off-Space locator"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        frame_is_visible(world.borrow().frames[&WindowId(1)], &[display]),
        "the parked window is back on screen"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(7)],
        "a frame write must not change the window's Space membership"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// `AXWindows` can miss a window that is on the visible Space too (a
/// multi-window application, a stale snapshot). The ordinary write answers
/// `WindowNotFound`; restore must ask the off-Space locator before counting the
/// window as unrestored.
#[test]
fn graceful_restore_uses_the_off_space_locator_when_axwindows_misses_a_visible_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let writes = world.borrow().writes;

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the locator must be the path that wrote the window"
    );
    assert!(
        world.borrow().writes > writes,
        "the ordinary attempt is made first and then falls back"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[display]
    ));
}

/// When neither locator can find the window, the restore is not a clean exit:
/// it counts as unrestored and the diagnostic names both the window and the
/// Space it belongs to. Reporting `WindowNotFound` here would claim the window
/// is gone, which the WindowServer frame contradicts.
#[test]
fn graceful_restore_counts_a_window_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    switch_to_an_empty_background_space(&mut host, &world);
    {
        let mut world = world.borrow_mut();
        world.unlisted_windows.insert(WindowId(1));
        world.unlocatable_windows.insert(WindowId(1));
    }
    let parked = world.borrow().frames[&WindowId(1)];
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window no locator can reach is unrestored, not a clean quit"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a failed lookup must not move the window"
    );
    let reported = diagnostics.0.borrow().iter().skip(before).any(|event| {
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"1".to_string())
            && event.fields.get("spaces") == Some(&"7".to_string())
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("off-Space AX token"))
    });
    assert!(
        reported,
        "the diagnostic must name the window, its Space and the failed locator"
    );
}

/// The restore target belongs to the display that owns the window's Space, not
/// to the active display. Centring a background-Space window on the wrong
/// display would leave it invisible the next time the user visits that Space.
#[test]
fn graceful_restore_centers_a_background_space_window_on_its_own_display() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let active = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let other = Rect::new(1000.0, 25.0, 800.0, 575.0);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![
            DisplayInfo {
                id: DisplayId("active".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: active,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(7)),
                name: "Active".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("other".into()),
                frame: Rect::new(1000.0, 0.0, 800.0, 600.0),
                visible_frame: other,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(9)),
                name: "Other".into(),
                is_active: false,
            },
        ];
        // The window lives on the other display's Space.
        world.spaces.insert(WindowId(1), vec![SpaceId(9)]);
        world.unlisted_windows.insert(WindowId(1));
    }

    assert_eq!(host.graceful_restore(), 0);

    let expected =
        slat_platform_api::legacy::centered(slat_platform_api::legacy::RESTORE_SIZE, other);
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected,
        "the window is centred on the display that owns its Space"
    );
    assert!(!slat_platform_api::legacy::frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[active]
    ));
}

/// ADR-0032: a failed Space read is a missing fact, not "the window belongs
/// nowhere". The window is left untouched, the failure is diagnosed, and the
/// skipped write is not reported as success.
#[test]
fn graceful_restore_leaves_a_window_alone_when_its_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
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
        world.fail_spaces_for = Some(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window that was not moved because its Space is unreadable is unrestored"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        offscreen,
        "an unreadable Space must not be written through"
    );
    assert_eq!(world.borrow().writes, writes);
    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
                && event.message == "window Space unreadable during restore"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "an unreadable Space membership must leave a diagnostic"
    );
}
