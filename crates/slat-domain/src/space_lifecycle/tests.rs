use super::*;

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

#[test]
fn outcome_strings_match_the_rpc_contract() {
    assert_eq!(CreateSpaceOutcome::Created(SpaceId(1)).as_str(), "created");
    assert_eq!(CreateSpaceOutcome::Unsupported.as_str(), "unsupported");
    assert_eq!(CreateSpaceOutcome::Failed.as_str(), "failed");
    assert_eq!(
        DestroySpaceOutcome::Destroyed(SpaceId(1)).as_str(),
        "destroyed"
    );
    assert_eq!(DestroySpaceOutcome::Refused.as_str(), "refused");
    assert_eq!(DestroySpaceOutcome::NotFound.as_str(), "notFound");
    assert_eq!(DestroySpaceOutcome::Unsupported.as_str(), "unsupported");
    assert_eq!(DestroySpaceOutcome::Failed.as_str(), "failed");
    assert_eq!(
        MoveSpaceOutcome::Moved {
            space_id: SpaceId(1),
            index: 2
        }
        .as_str(),
        "moved"
    );
    assert_eq!(MoveSpaceOutcome::NoChange(SpaceId(1)).as_str(), "noChange");
    assert_eq!(MoveSpaceOutcome::Refused.as_str(), "refused");
    assert_eq!(MoveSpaceOutcome::OutOfRange.as_str(), "outOfRange");
    assert_eq!(MoveSpaceOutcome::Unsupported.as_str(), "unsupported");
    assert_eq!(MoveSpaceOutcome::Failed.as_str(), "failed");
}

#[test]
fn destroy_current_resolves_the_current_desktop() {
    let spaces = [desktop(1), desktop(2), fullscreen(3)];
    assert_eq!(
        plan_destroy_space(&spaces, Some(SpaceId(2)), DestroySpaceTarget::Current),
        Ok((SpaceId(2), 1))
    );
}

#[test]
fn destroy_current_without_a_current_space_is_not_found() {
    let spaces = [desktop(1), desktop(2)];
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::Current),
        Err(DestroySpaceOutcome::NotFound)
    );
    assert_eq!(
        plan_destroy_space(&spaces, Some(SpaceId(9)), DestroySpaceTarget::Current),
        Err(DestroySpaceOutcome::NotFound)
    );
}

#[test]
fn destroy_by_id_and_one_based_index_resolve_the_same_space() {
    let spaces = [desktop(10), desktop(20)];
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::SpaceId(SpaceId(20))),
        Ok((SpaceId(20), 1))
    );
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::Index(2)),
        Ok((SpaceId(20), 1))
    );
}

#[test]
fn destroy_missing_id_or_out_of_range_index_is_not_found() {
    let spaces = [desktop(10), desktop(20)];
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::SpaceId(SpaceId(99))),
        Err(DestroySpaceOutcome::NotFound)
    );
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::Index(0)),
        Err(DestroySpaceOutcome::NotFound)
    );
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::Index(3)),
        Err(DestroySpaceOutcome::NotFound)
    );
}

#[test]
fn destroy_refuses_a_non_desktop_space() {
    let spaces = [desktop(1), desktop(2), fullscreen(3)];
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::SpaceId(SpaceId(3))),
        Err(DestroySpaceOutcome::Refused)
    );
    assert_eq!(
        plan_destroy_space(&spaces, None, DestroySpaceTarget::Index(3)),
        Err(DestroySpaceOutcome::Refused)
    );
}

#[test]
fn destroy_refuses_the_last_desktop_even_when_fullscreen_spaces_exist() {
    let spaces = [desktop(1), fullscreen(2), fullscreen(3)];
    assert_eq!(
        plan_destroy_space(&spaces, Some(SpaceId(1)), DestroySpaceTarget::Current),
        Err(DestroySpaceOutcome::Refused)
    );
}

#[test]
fn move_prev_and_next_shift_one_position() {
    let spaces = [desktop(1), desktop(2), desktop(3)];
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Prev),
        Ok((SpaceId(2), 0))
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Next),
        Ok((SpaceId(2), 2))
    );
}

#[test]
fn move_index_is_one_based_and_same_position_is_no_change() {
    let spaces = [desktop(1), desktop(2), desktop(3)];
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Index(3)),
        Ok((SpaceId(2), 2))
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Index(2)),
        Err(MoveSpaceOutcome::NoChange(SpaceId(2)))
    );
}

#[test]
fn move_out_of_range_covers_zero_too_large_and_strip_edges() {
    let spaces = [desktop(1), desktop(2)];
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(1)), MoveSpaceTarget::Prev),
        Err(MoveSpaceOutcome::OutOfRange)
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Next),
        Err(MoveSpaceOutcome::OutOfRange)
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(1)), MoveSpaceTarget::Index(0)),
        Err(MoveSpaceOutcome::OutOfRange)
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(1)), MoveSpaceTarget::Index(3)),
        Err(MoveSpaceOutcome::OutOfRange)
    );
}

#[test]
fn move_refuses_fullscreen_and_missing_current() {
    let spaces = [desktop(1), fullscreen(2)];
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(2)), MoveSpaceTarget::Prev),
        Err(MoveSpaceOutcome::Refused)
    );
    assert_eq!(
        plan_move_space(&spaces, None, MoveSpaceTarget::Next),
        Err(MoveSpaceOutcome::Failed)
    );
    assert_eq!(
        plan_move_space(&spaces, Some(SpaceId(9)), MoveSpaceTarget::Next),
        Err(MoveSpaceOutcome::Failed)
    );
}
