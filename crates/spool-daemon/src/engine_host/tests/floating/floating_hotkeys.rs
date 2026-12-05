//! Directional hotkeys that step a floating window.

use super::super::*;

#[test]
fn directional_hotkey_moves_a_floating_window_by_the_configured_step_in_all_four_directions() {
    let (mut host, world, _, id) = host_with_dialog();
    host.spaces
        .update_layout_config(|config| config.floating_move_step = 13.5);
    let start = Rect::new(300.0, 200.0, 400.0, 300.0);

    for (direction, expected) in [
        (FocusDirection::Left, Rect::new(286.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Right, Rect::new(313.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Up, Rect::new(300.0, 186.5, 400.0, 300.0)),
        (FocusDirection::Down, Rect::new(300.0, 213.5, 400.0, 300.0)),
    ] {
        world.borrow_mut().frames.insert(id, start);
        world.borrow_mut().writes = 0;

        assert_eq!(
            host.execute_directional_hotkey(direction),
            DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "{direction:?}"
        );
        assert_eq!(world.borrow().writes, 1, "{direction:?}");
        assert_eq!(world.borrow().frames[&id], expected, "{direction:?}");
    }
}

#[test]
fn a_floating_directional_hotkey_does_not_inherit_a_previous_layout_deferral() {
    let (mut host, _world, _, _) = host_with_dialog();
    host.layout_deferred = true;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert!(
        !host.layout_deferred(),
        "a command that runs no layout must not report the previous deferral"
    );
}

#[test]
fn repeated_keydowns_submit_one_independent_configured_floating_step_each() {
    let (mut host, world, _, id) = host_with_dialog();
    host.spaces
        .update_layout_config(|config| config.floating_move_step = 17.0);
    let truth = layout_truth_snapshot(&host);
    let start = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    let _ = host.scheduler.take_for_tick();

    for keydown in 1..=3 {
        assert_eq!(
            host.execute_directional_hotkey(FocusDirection::Right),
            DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "keydown {keydown}"
        );
        assert_eq!(
            world.borrow().frames[&id],
            Rect::new(
                start.origin.x + 17.0 * keydown as f64,
                start.origin.y,
                start.size.width,
                start.size.height,
            ),
            "keydown {keydown}"
        );
        assert_eq!(layout_truth_snapshot(&host), truth, "keydown {keydown}");
    }

    assert_eq!(world.borrow().writes, 3);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "fixed-step hotkey moves must not dirty layout truth"
    );
}
