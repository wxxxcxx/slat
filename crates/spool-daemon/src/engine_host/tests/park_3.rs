use super::*;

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
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
        })
        .count();
    assert_eq!(skipped, 2, "each skip is diagnosed, not silent");
}

/// Leaves the active display on a Known Space that owns no window, so every
/// parked window of the engine belongs to a background Known Space.
///
/// The engine switch and the desktop's visible Space move together: restore
/// scopes its candidates to the Spaces the fake display currently shows, so a
/// test that only changed the engine would leave the display reporting the old
/// Space.
pub(crate) fn switch_to_an_empty_background_space(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    let mut world = world.borrow_mut();
    world.space = SpaceId(8);
    for display in &mut world.displays {
        display.current_space = Some(SpaceId(8));
    }
}

#[test]
fn rescue_skips_a_parked_window_that_belongs_to_a_background_known_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert!(host.spaces.parks_real_window(WindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.spaces.parked_window_ids(),
        vec![WindowId(1)],
        "a window parked by another Known Space is still this engine's own"
    );

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(1, 1, 0, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked_frame,
        "rescue must not move a window the engine parked in another Known Space"
    );
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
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
        vec![WindowId(1)],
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
        event.level == spool_domain::DiagnosticLevel::Error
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

    let expected = spool_domain::centered(spool_domain::RESTORE_SIZE, other);
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected,
        "the window is centred on the display that owns its Space"
    );
    assert!(!spool_domain::frame_is_visible(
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
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window Space unreadable during restore"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "an unreadable Space membership must leave a diagnostic"
    );
}

/// Orphan rescue handles a genuine orphan parked offscreen on a background
/// Space the same way restore does: the frame is put back on the display that
/// owns that Space, through the bounded off-Space locator, and the Space
/// membership is untouched.
#[test]
fn rescue_restores_an_orphan_parked_in_a_background_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(
        outcome,
        RescueOutcome::new(2, 2, 1, 1),
        "the background-Space orphan is readable and is written through the off-Space locator"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(9)],
        "the orphan is reached through the off-Space locator, not the ordinary one"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        !is_offscreen(world.borrow().frames[&WindowId(9)], &[display]),
        "the orphan is back inside the display"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(9)],
        vec![SpaceId(8)],
        "rescue must not change the orphan's Space membership"
    );
}

/// A background-Space orphan neither locator can find is not silently
/// dropped: it stays put, the write counts as attempted-and-refused, and the
/// diagnostic names the window and its Space.
#[test]
fn rescue_counts_an_orphan_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
        world.unlocatable_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(9)],
        orphan_frame,
        "a failed lookup must not move the orphan"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"9".to_string())
            && event.fields.get("spaces") == Some(&"8".to_string())
    }));
}

#[test]
fn shutdown_restores_once_and_reuses_the_same_result() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    let first = host.shutdown();
    assert!(first.restore_executed);
    assert_eq!(first.unrestored, 0);
    let writes = world.borrow().writes;
    let diagnostics_after_first = diagnostics.0.borrow().len();
    let second = host.shutdown();
    assert!(!second.restore_executed);
    assert_eq!(second.unrestored, first.unrestored);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
}

/// A quit with an unreadable window inventory cannot claim a clean restore,
/// even when the engine has no parked windows to fall back on: the pass never
/// learned which managed windows still need moving. The failure must reach
/// `ShutdownReport`, which is the value the quit RPC hands to the CLI.
#[test]
fn shutdown_reports_an_unreadable_restore_inventory_as_incomplete() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        // Snapshot waits cannot rescue this generation: the inventory stays
        // invalid for the whole pass, the way it did in the 0.77s quit run.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert!(
        report.unrestored > 0,
        "an unreadable inventory must not produce a clean quit: {report:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "restore window enumeration failed"
                || event.message == "graceful restore incomplete"
        }),
        "the failure is visible in diagnostics as well as the RPC payload"
    );
}
