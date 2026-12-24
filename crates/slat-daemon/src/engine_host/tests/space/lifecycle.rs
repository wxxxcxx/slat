//! Space lifecycle host primitives: guards, target resolution and outcomes.

use super::super::*;

fn desktop(id: u64) -> SpaceInfo {
    SpaceInfo {
        id: SpaceId(id),
        kind: SpaceType::UserDesktop,
    }
}

fn fullscreen(id: u64) -> SpaceInfo {
    SpaceInfo {
        id: SpaceId(id),
        kind: SpaceType::FullscreenApp,
    }
}

fn display_with(spaces: Vec<SpaceInfo>, current: u64) -> DisplayInfo {
    let mut display = single_display_with_spaces(current, current);
    display.spaces = Some(spaces);
    display.current_space = Some(SpaceId(current));
    display
}

#[test]
fn create_space_forwards_to_the_focused_display() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![display_with(vec![desktop(7), desktop(8)], 7)];
    world.borrow_mut().create_space_outcome = Some(CreateSpaceOutcome::Created(SpaceId(9)));
    host.start();

    assert_eq!(host.create_space(), CreateSpaceOutcome::Created(SpaceId(9)));
    assert_eq!(
        world.borrow().space_lifecycle_requests,
        vec![SpaceLifecycleRequest::Create(DisplayId("main".into()))]
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("Space lifecycle"))
    );
}

#[test]
fn create_space_is_unsupported_without_desktop_io() {
    let (mut host, world, _) = host_with_state();
    host.desktop_io_enabled = false;
    assert_eq!(host.create_space(), CreateSpaceOutcome::Unsupported);
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn create_space_reports_failure_and_unsupported_bounded_once() {
    for outcome in [CreateSpaceOutcome::Unsupported, CreateSpaceOutcome::Failed] {
        let (mut host, world, diagnostics) = host_with_state();
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        world.borrow_mut().create_space_outcome = Some(outcome);
        host.start();
        assert_eq!(host.create_space(), outcome);
        let events = diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "Space lifecycle command did not complete")
            .count();
        assert_eq!(events, 1, "{outcome:?}");
    }
}

#[test]
fn destroy_space_resolves_current_and_forwards_index() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        vec![display_with(vec![desktop(7), desktop(8), fullscreen(9)], 8)];
    world.borrow_mut().destroy_space_outcome = Some(DestroySpaceOutcome::Destroyed(SpaceId(8)));
    host.start();

    assert_eq!(
        host.destroy_space(DestroySpaceTarget::Current),
        DestroySpaceOutcome::Destroyed(SpaceId(8))
    );
    assert_eq!(
        world.borrow().space_lifecycle_requests,
        vec![SpaceLifecycleRequest::Destroy(
            DisplayId("main".into()),
            SpaceId(8),
            1
        )]
    );
}

#[test]
fn destroy_space_guards_refuse_before_calling_the_platform() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![display_with(vec![desktop(7), fullscreen(8)], 7)];
    host.start();

    assert_eq!(
        host.destroy_space(DestroySpaceTarget::Current),
        DestroySpaceOutcome::Refused
    );
    assert_eq!(
        host.destroy_space(DestroySpaceTarget::SpaceId(SpaceId(8))),
        DestroySpaceOutcome::Refused
    );
    assert_eq!(
        host.destroy_space(DestroySpaceTarget::Index(3)),
        DestroySpaceOutcome::NotFound
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn destroy_space_is_unsupported_without_desktop_io() {
    let (mut host, world, _) = host_with_state();
    host.desktop_io_enabled = false;
    assert_eq!(
        host.destroy_space(DestroySpaceTarget::Current),
        DestroySpaceOutcome::Unsupported
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn move_space_forwards_prev_next_and_index() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![display_with(vec![desktop(7), desktop(8), desktop(9)], 8)];
    world.borrow_mut().move_space_outcome = Some(MoveSpaceOutcome::Moved {
        space_id: SpaceId(8),
        index: 1,
    });
    host.start();

    assert_eq!(
        host.move_space(MoveSpaceTarget::Prev),
        MoveSpaceOutcome::Moved {
            space_id: SpaceId(8),
            index: 1
        }
    );
    assert_eq!(
        host.move_space(MoveSpaceTarget::Next),
        MoveSpaceOutcome::Moved {
            space_id: SpaceId(8),
            index: 1
        }
    );
    assert_eq!(
        host.move_space(MoveSpaceTarget::Index(3)),
        MoveSpaceOutcome::Moved {
            space_id: SpaceId(8),
            index: 1
        }
    );
    assert_eq!(
        world.borrow().space_lifecycle_requests,
        vec![
            SpaceLifecycleRequest::Move(DisplayId("main".into()), SpaceId(8), 0),
            SpaceLifecycleRequest::Move(DisplayId("main".into()), SpaceId(8), 2),
            SpaceLifecycleRequest::Move(DisplayId("main".into()), SpaceId(8), 2),
        ]
    );
}

#[test]
fn move_space_guards_cover_no_change_out_of_range_and_fullscreen() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        vec![display_with(vec![desktop(7), desktop(8), fullscreen(9)], 8)];
    host.start();

    assert_eq!(
        host.move_space(MoveSpaceTarget::Index(2)),
        MoveSpaceOutcome::NoChange(SpaceId(8))
    );
    assert_eq!(
        host.move_space(MoveSpaceTarget::Index(4)),
        MoveSpaceOutcome::OutOfRange
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn move_space_refuses_a_fullscreen_current_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![display_with(vec![desktop(7), fullscreen(8)], 8)];
    host.start();

    assert_eq!(
        host.move_space(MoveSpaceTarget::Prev),
        MoveSpaceOutcome::Refused
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn move_space_is_unsupported_without_desktop_io() {
    let (mut host, world, _) = host_with_state();
    host.desktop_io_enabled = false;
    assert_eq!(
        host.move_space(MoveSpaceTarget::Next),
        MoveSpaceOutcome::Unsupported
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}

#[test]
fn unreadable_displays_fail_every_lifecycle_command() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().fail_displays = true;
    assert_eq!(host.create_space(), CreateSpaceOutcome::Failed);
    assert_eq!(
        host.destroy_space(DestroySpaceTarget::Current),
        DestroySpaceOutcome::Failed
    );
    assert_eq!(
        host.move_space(MoveSpaceTarget::Next),
        MoveSpaceOutcome::Failed
    );
    assert!(world.borrow().space_lifecycle_requests.is_empty());
}
