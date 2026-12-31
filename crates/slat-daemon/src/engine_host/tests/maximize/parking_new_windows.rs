//! Parking windows that appear or change focus while Maximize is active.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;

#[test]
fn new_standard_window_exits_maximize_but_sheets_and_file_panels_keep_their_frames() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    let standard_id = WindowId(31);
    let sheet_id = WindowId(32);
    let panel_id = WindowId(33);
    let dialog_id = WindowId(34);
    let standard_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let sheet_frame = Rect::new(260.0, 300.0, 420.0, 220.0);
    let panel_frame = Rect::new(300.0, 240.0, 480.0, 300.0);
    let dialog_frame = Rect::new(280.0, 220.0, 440.0, 260.0);
    for (id, frame) in [
        (sheet_id, sheet_frame),
        (panel_id, panel_frame),
        (dialog_id, dialog_frame),
    ] {
        let mut live = live_window(id);
        live.frame = Some(frame);
        world.borrow_mut().windows.push(live);
        world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
        world.borrow_mut().frames.insert(id, frame);
    }
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == sheet_id)
        .unwrap()
        .subrole = Some(["AX", "Sheet"].concat());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == panel_id)
        .unwrap()
        .identifier = Some("save-panel".into());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == dialog_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().focused_window = Some(sheet_id);

    // Non-standard windows stay visible and never end Maximize on their own.
    host.on_window_fact(WindowFactChange::Appeared(sheet_id));
    host.on_window_fact(WindowFactChange::Appeared(panel_id));
    host.on_window_fact(WindowFactChange::Appeared(dialog_id));
    host.on_tick();
    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "sheets, panels and dialogs never end Maximize"
    );
    assert_eq!(world.borrow().frames[&sheet_id], sheet_frame);
    assert_eq!(world.borrow().frames[&panel_id], panel_frame);
    assert_eq!(world.borrow().frames[&dialog_id], dialog_frame);

    // A new standard window joining the maximizing Space ends Maximize and is
    // laid out in the restored ordinary layout.
    let mut standard = live_window(standard_id);
    standard.frame = Some(standard_frame);
    world.borrow_mut().windows.push(standard);
    world
        .borrow_mut()
        .spaces
        .insert(standard_id, vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(standard_id, standard_frame);
    host.on_window_fact(WindowFactChange::Appeared(standard_id));
    host.on_tick();
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(7), legacy_surface_to_logical(standard_id)),
        "a new standard window still joins the managed Space"
    );
    assert_eq!(host.spaces.maximize_target(), None);
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&standard_id],
            &[display]
        ),
        "the new window is laid out in the restored ordinary layout: {:?}",
        world.borrow().frames[&standard_id]
    );
}
#[test]
fn maximize_does_not_park_a_new_window_that_belongs_to_an_invisible_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    let hidden_space_window = WindowId(35);
    let hidden_space_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(hidden_space_window);
    live.frame = Some(hidden_space_frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(hidden_space_window, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .frames
        .insert(hidden_space_window, hidden_space_frame);
    let interactive_before = world.borrow().interactive_writes;
    let settled_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(hidden_space_window));
    host.on_tick();

    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(8), legacy_surface_to_logical(hidden_space_window)),
        "the new window joins its initialized, non-visible Known Space"
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(7), legacy_surface_to_logical(hidden_space_window)),
        "the new window is not adopted into the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden_space_window],
        hidden_space_frame,
        "an invisible Space's new window keeps its frame until that Space is visible"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before,
        "Maximize does not park a window outside its visible Space"
    );
    assert_eq!(
        world.borrow().writes,
        settled_before,
        "the invisible Space defers layout instead of using the settled path"
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "a hidden-Space window never replaces the maximized target"
    );
}

/// Maximize reads the same live fact as the event path. A press inside the
/// window where the snapshot still names the previous owner must park the
/// window the user just clicked.
/// Maximize reads the live focus fact, not the stale event trace: a press
/// naming the window the system reports focused maximizes that window.
#[test]
fn maximize_target_uses_the_live_focus_read_not_the_event_trace() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().focused_window = Some(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(2))),
        "the press maximizes the live focused window"
    );
}
/// A failed live read during a press refuses the command instead of acting on
/// a remembered window: there is no fallback focus to fall back to.
#[test]
fn maximize_refuses_rather_than_falls_back_when_the_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().fail_focused_now = true;

    assert_eq!(
        host.system_focused_managed_window(),
        None,
        "an unreadable live read is not evidence of a managed focus"
    );
    assert!(
        !host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::Maximize),
        "the press is never silently applied to a remembered window"
    );
}

#[test]
fn background_focus_adoption_respects_maximize_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    ));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a transient auxiliary window must not steal the Maximize target's focus"
    );
}
