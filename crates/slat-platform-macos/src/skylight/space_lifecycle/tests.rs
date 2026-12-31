use super::readback::{destroy_landed, move_landed, new_space_id, order_by_x};
use super::{NotifyGuard, move_from_api_error};
use slat_platform_api::legacy::MoveSpaceOutcome;
use slat_platform_api::legacy::SpaceId;
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn guard_closes_on_success_and_early_exit() {
    for fail in [false, true] {
        let closes = Rc::new(Cell::new(0));
        let observed = closes.clone();
        let result = (|| {
            let _guard = NotifyGuard::new(move || observed.set(observed.get() + 1));
            if fail {
                return Err("early exit");
            }
            Ok(())
        })();
        assert_eq!(result.is_err(), fail);
        assert_eq!(closes.get(), 1);
    }
}

#[test]
fn new_space_id_finds_the_added_space_only() {
    let before = [SpaceId(1), SpaceId(2)];
    let after = [SpaceId(1), SpaceId(2), SpaceId(3)];
    assert_eq!(new_space_id(&before, &after), Some(SpaceId(3)));
    assert_eq!(new_space_id(&before, &before), None);
}

#[test]
fn move_landed_checks_the_exact_target_position() {
    let strip = [SpaceId(1), SpaceId(2), SpaceId(3)];
    assert!(move_landed(&strip, SpaceId(1), 0));
    assert!(!move_landed(&strip, SpaceId(1), 1));
    assert!(!move_landed(&strip, SpaceId(9), 0));
}

#[test]
fn destroy_landed_requires_absence() {
    let strip = [SpaceId(1), SpaceId(2)];
    assert!(destroy_landed(&strip, SpaceId(3)));
    assert!(!destroy_landed(&strip, SpaceId(2)));
}

#[test]
fn order_by_x_sorts_button_positions_and_keeps_input_indices() {
    assert_eq!(order_by_x(&[300.0, 100.0, 200.0]), vec![1, 2, 0]);
    assert_eq!(order_by_x(&[50.0, 10.0]), vec![1, 0]);
    assert_eq!(order_by_x(&[]), Vec::<usize>::new());
}

#[test]
fn api_errors_map_to_unsupported_and_failed_outcomes() {
    assert_eq!(
        move_from_api_error(super::api::ApiError::Unsupported),
        MoveSpaceOutcome::Unsupported
    );
    assert_eq!(
        move_from_api_error(super::api::ApiError::Failed),
        MoveSpaceOutcome::Failed
    );
}
