//! Ticket 09: the e2e fixtures answer the live focus read themselves.
//!
//! `status` still reads one live focus fact and never a remembered one; under
//! `SLAT_E2E_FOCUS_TREE` / `SLAT_E2E_FLOATING_TREE` that fact is the fixture's
//! own answer, because desktop IO is disabled and no focus command can reach
//! the real desktop to make it report anything.
#![cfg(debug_assertions)]

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn a_fixture_focus_answer_replaces_the_real_live_read() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert_eq!(world.borrow().live_focus_reads, 1);

    host.install_e2e_focus_answer_for_test(Some(WindowId(3)));
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(3)),
        "the fixture's answer is the live fact status reports"
    );
    assert_eq!(
        world.borrow().live_focus_reads,
        1,
        "a fixture answer makes no real desktop read"
    );

    host.install_e2e_focus_answer_for_test(None);
    assert_eq!(
        host.focused_window_id(),
        None,
        "the fixture may report no focused window; status does not fall back"
    );
}

#[test]
fn a_focus_command_updates_the_fixture_answer_it_resolved_from() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    // The real desktop reports nothing; without the fixture answer every
    // command below would refuse.
    world.borrow_mut().focused_now = None;
    host.install_e2e_focus_answer_for_test(Some(WindowId(1)));

    let right = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(
        matches!(
            right,
            EngineCommandResult::Focused {
                focused_window: Some(LogicalWindowId(2)),
                ..
            }
        ),
        "the command resolved its focus from the fixture: {right:?}"
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the activated target is the fixture's new live fact"
    );

    let left = host.execute(EngineCommand::Focus {
        command: FocusCommand::Left,
        floating_entry: None,
    });
    assert!(
        matches!(
            left,
            EngineCommandResult::Focused {
                focused_window: Some(LogicalWindowId(1)),
                ..
            }
        ),
        "the next command resolves from the updated answer: {left:?}"
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
}
