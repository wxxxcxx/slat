//! Finding and restoring genuine orphan windows without touching parked ones.

use super::super::*;
use super::switch_to_an_empty_background_space;
use slat_platform_api::legacy::LogicalWindowId;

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
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));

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
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"9".to_string())
    }));
}

#[test]
fn rescue_skips_a_parked_window_that_belongs_to_a_background_known_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.spaces.parked_window_ids(),
        vec![LogicalWindowId(1)],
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
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"9".to_string())
            && event.fields.get("spaces") == Some(&"8".to_string())
    }));
}

/// Paused by Stage Manager the engine still rescues orphans: the pause only
/// stops the engine's own layout writes, so a genuine orphan is brought back
/// while the engine's parked window stays where the layout memory put it.
#[test]
fn rescue_runs_while_paused_by_stage_manager_and_skips_parked_windows() {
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
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));
    world.borrow_mut().writes = 0;

    let outcome = host.rescue_checked().unwrap();

    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
    assert!(
        !is_offscreen(
            world.borrow().frames[&WindowId(9)],
            &[host.target_display().unwrap().visible_frame]
        ),
        "the orphan is brought back while paused"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked_frame,
        "the parked window is not touched"
    );
    assert_eq!(
        world.borrow().writes,
        1,
        "only the orphan write happened: no layout pass follows"
    );
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

/// Tiling switched off is the other pause: rescue still answers.
#[test]
fn rescue_runs_while_tiling_is_switched_off() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    host.start();
    assert!(
        matches!(
            host.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        ),
        "the toggle switched tiling off"
    );
    assert!(!host.effective_tiling_enabled());
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);

    let outcome = host.rescue_checked().unwrap();

    assert_eq!(outcome.scanned, 2);
    assert_eq!(outcome.moved, 1);
}

/// Without Accessibility permission the read failure is answered as an error,
/// not as "nothing to rescue".
#[test]
fn rescue_reports_an_accessibility_denied_enumeration_as_an_error() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_windows = true;

    let error = host.rescue_checked().unwrap_err();

    assert_eq!(
        error,
        ReadError::Unavailable("synthetic window enumeration".into())
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "rescue window enumeration failed"
    }));
    // The legacy entry point keeps its empty-outcome shape.
    assert_eq!(host.rescue(), RescueOutcome::new(0, 0, 0, 0));
}
