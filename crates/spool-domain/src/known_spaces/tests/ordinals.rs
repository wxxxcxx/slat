use super::support::state;
use crate::{KnownSpaces, LayoutConfig, SpaceId};

fn spaces() -> KnownSpaces {
    KnownSpaces::new(LayoutConfig::default())
}

#[test]
fn the_toast_ordinal_counts_the_known_spaces_in_id_order() {
    let mut spaces = spaces();
    for id in [4_u64, 7, 9, 12] {
        spaces.ensure_space(SpaceId(id));
    }
    assert_eq!(spaces.known_space_ordinal(SpaceId(4)), Some((1, 4)));
    assert_eq!(spaces.known_space_ordinal(SpaceId(9)), Some((3, 4)));
    assert_eq!(spaces.known_space_ordinal(SpaceId(12)), Some((4, 4)));
    assert_eq!(
        spaces.known_space_ordinal(SpaceId(5)),
        None,
        "a Space this engine never created has no ordinal"
    );
}

#[test]
fn a_single_known_space_reports_a_total_of_one() {
    let spaces = state(SpaceId(2));
    assert_eq!(spaces.known_space_ordinal(SpaceId(2)), Some((1, 1)));
}
