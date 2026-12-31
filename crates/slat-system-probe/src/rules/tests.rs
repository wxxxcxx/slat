use super::space_prep::{canonical_user_space, user_space_ids};
use slat_platform_api::legacy::{SpaceId, SpaceInfo, SpaceType};

fn space(id: u64, kind: SpaceType) -> SpaceInfo {
    SpaceInfo {
        id: SpaceId(id),
        kind,
    }
}

#[test]
fn user_spaces_keep_managed_order_and_skip_fullscreen_spaces() {
    let spaces = [
        space(6627, SpaceType::FullscreenApp),
        space(3987, SpaceType::UserDesktop),
        space(1, SpaceType::UserDesktop),
    ];
    assert_eq!(user_space_ids(&spaces), vec![SpaceId(3987), SpaceId(1)]);
}

/// The canonical Space is the first user Space in the display's own order,
/// not the lowest id: otherwise a Space-installation order change would
/// silently move the fixture to a different desktop.
#[test]
fn the_canonical_space_is_the_first_user_space_not_the_lowest_id() {
    let spaces = [
        space(3987, SpaceType::UserDesktop),
        space(1, SpaceType::UserDesktop),
    ];
    assert_eq!(canonical_user_space(&spaces, 1), Ok(SpaceId(3987)));
}

#[test]
fn the_canonical_space_requires_enough_user_spaces() {
    let spaces = [
        space(1, SpaceType::UserDesktop),
        space(2, SpaceType::FullscreenApp),
    ];
    assert_eq!(canonical_user_space(&spaces, 1), Ok(SpaceId(1)));
    let reason = canonical_user_space(&spaces, 2).unwrap_err();
    assert!(reason.contains("1 user Space(s); 2 required"), "{reason}");
}

#[test]
fn the_canonical_space_needs_at_least_one_user_space() {
    let spaces = [space(2, SpaceType::FullscreenApp)];
    let reason = canonical_user_space(&spaces, 1).unwrap_err();
    assert!(reason.contains("0 user Space(s)"), "{reason}");
}
