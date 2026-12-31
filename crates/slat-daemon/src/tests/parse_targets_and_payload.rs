use crate::rpc::{
    parse_destroy_space_target, parse_display_target, parse_floating_move, parse_follow,
    parse_move_space_target, parse_space_target, swap_outcome_payload,
};
use serde_json::json;
use std::collections::HashMap;

#[test]
fn swap_outcome_payload_reports_success_rejection_and_no_neighbour_truthfully() {
    assert_eq!(
        swap_outcome_payload(slat_platform_api::legacy::ContainerSwapOutcome::Swapped {
            container_a: slat_platform_api::legacy::NodeId(11),
            container_b: slat_platform_api::legacy::NodeId(12),
        }),
        json!({
            "status": "swapped",
            "containerA": "t:11",
            "containerB": "t:12",
        })
    );
    assert_eq!(
        swap_outcome_payload(slat_platform_api::legacy::ContainerSwapOutcome::Rejected(
            slat_platform_api::legacy::ContainerSwapRejection::OverlappingSubtrees,
        )),
        json!({"outcome": "overlappingSubtrees"})
    );
    assert_eq!(
        swap_outcome_payload(slat_platform_api::legacy::ContainerSwapOutcome::Rejected(
            slat_platform_api::legacy::ContainerSwapRejection::NoNeighbour,
        )),
        json!({"outcome": "noNeighbour"})
    );
}

#[test]
fn space_and_display_parameter_names_are_distinct_and_validated() {
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([("direction".into(), "next".into())])),
            false
        ),
        Some(slat_platform_api::legacy::SpaceTarget::Step(
            slat_platform_api::legacy::SpaceStep::Next
        ))
    );
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([("spaceId".into(), "368".into())])),
            false
        ),
        Some(slat_platform_api::legacy::SpaceTarget::Id(
            slat_platform_api::legacy::SpaceId(368)
        ))
    );
    assert_eq!(
        parse_space_target(Some(&HashMap::from([("index".into(), "2".into())])), false),
        Some(slat_platform_api::legacy::SpaceTarget::Index(2))
    );
    for invalid_index in ["0", "two", "-1", ""] {
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([("index".into(), invalid_index.into())])),
                false
            ),
            None,
            "index {invalid_index:?}"
        );
    }
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([
                ("index".into(), "2".into()),
                ("spaceId".into(), "368".into())
            ])),
            false
        ),
        None
    );
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([
                ("index".into(), "2".into()),
                ("direction".into(), "next".into())
            ])),
            false
        ),
        None
    );
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([
                ("direction".into(), "next".into()),
                ("spaceId".into(), "368".into())
            ])),
            false
        ),
        None
    );
    assert_eq!(
        parse_space_target(
            Some(&HashMap::from([
                ("direction".into(), "next".into()),
                ("displayId".into(), "display-uuid".into())
            ])),
            false
        ),
        None
    );
    assert_eq!(
        parse_display_target(
            Some(&HashMap::from([("direction".into(), "right".into())])),
            false
        ),
        Some(slat_platform_api::legacy::DisplayTarget::Direction(
            slat_platform_api::legacy::FocusDirection::Right
        ))
    );
    assert_eq!(
        parse_display_target(
            Some(&HashMap::from([(
                "displayId".into(),
                "display-uuid".into()
            )])),
            false
        ),
        Some(slat_platform_api::legacy::DisplayTarget::Id(
            slat_platform_api::legacy::DisplayId("display-uuid".into())
        ))
    );
    assert_eq!(
        parse_display_target(
            Some(&HashMap::from([("displayId".into(), String::new())])),
            false
        ),
        None
    );
    assert_eq!(
        parse_display_target(
            Some(&HashMap::from([
                ("direction".into(), "right".into()),
                ("spaceId".into(), "368".into())
            ])),
            false
        ),
        None
    );
}

#[test]
fn follow_accepts_only_boolean_strings_and_defaults_to_false() {
    assert_eq!(parse_follow(None), Some(false));
    assert_eq!(
        parse_follow(Some(&HashMap::from([("follow".into(), "true".into())]))),
        Some(true)
    );
    assert_eq!(
        parse_follow(Some(&HashMap::from([("follow".into(), "false".into())]))),
        Some(false)
    );
    assert_eq!(
        parse_follow(Some(&HashMap::from([("follow".into(), "yes".into())]))),
        None
    );
}

#[test]
fn floating_move_params_require_exactly_two_finite_numbers() {
    assert_eq!(
        parse_floating_move(Some(&HashMap::from([
            ("dx".into(), "-24.5".into()),
            ("dy".into(), "0".into()),
        ]))),
        Ok(slat_ipc::FloatingMove { dx: -24.5, dy: 0.0 })
    );
    assert_eq!(
        parse_floating_move(Some(&HashMap::from([
            ("dx".into(), "0".into()),
            ("dy".into(), "0".into()),
        ]))),
        Ok(slat_ipc::FloatingMove { dx: 0.0, dy: 0.0 })
    );
    for invalid in [
        None,
        Some(HashMap::from([("dx".into(), "1".into())])),
        Some(HashMap::from([
            ("dx".into(), "1".into()),
            ("dy".into(), "2".into()),
            ("extra".into(), "3".into()),
        ])),
        Some(HashMap::from([
            ("dx".into(), "NaN".into()),
            ("dy".into(), "0".into()),
        ])),
        Some(HashMap::from([
            ("dx".into(), "0".into()),
            ("dy".into(), "inf".into()),
        ])),
        Some(HashMap::from([
            ("dx".into(), "left".into()),
            ("dy".into(), "0".into()),
        ])),
    ] {
        assert!(parse_floating_move(invalid.as_ref()).is_err());
    }
}

#[test]
fn space_lifecycle_parameters_default_and_validate_their_targets() {
    use slat_platform_api::legacy::{DestroySpaceTarget, MoveSpaceTarget, SpaceId};
    assert_eq!(
        parse_destroy_space_target(None),
        Some(DestroySpaceTarget::Current)
    );
    assert_eq!(
        parse_destroy_space_target(Some(&HashMap::new())),
        Some(DestroySpaceTarget::Current)
    );
    assert_eq!(
        parse_destroy_space_target(Some(&HashMap::from([("spaceId".into(), "368".into())]))),
        Some(DestroySpaceTarget::SpaceId(SpaceId(368)))
    );
    assert_eq!(
        parse_destroy_space_target(Some(&HashMap::from([("index".into(), "2".into())]))),
        Some(DestroySpaceTarget::Index(2))
    );
    for invalid in [
        HashMap::from([("index".into(), "0".into())]),
        HashMap::from([("direction".into(), "prev".into())]),
        HashMap::from([("spaceId".into(), "1".into()), ("index".into(), "2".into())]),
    ] {
        assert_eq!(parse_destroy_space_target(Some(&invalid)), None);
    }

    assert_eq!(
        parse_move_space_target(Some(&HashMap::from([("direction".into(), "prev".into())]))),
        Some(MoveSpaceTarget::Prev)
    );
    assert_eq!(
        parse_move_space_target(Some(&HashMap::from([("direction".into(), "next".into())]))),
        Some(MoveSpaceTarget::Next)
    );
    assert_eq!(
        parse_move_space_target(Some(&HashMap::from([("index".into(), "3".into())]))),
        Some(MoveSpaceTarget::Index(3))
    );
    for invalid in [
        None,
        Some(HashMap::new()),
        Some(HashMap::from([("direction".into(), "left".into())])),
        Some(HashMap::from([("index".into(), "0".into())])),
        Some(HashMap::from([("spaceId".into(), "368".into())])),
        Some(HashMap::from([
            ("direction".into(), "prev".into()),
            ("index".into(), "2".into()),
        ])),
        Some(HashMap::from([
            ("direction".into(), "prev".into()),
            ("follow".into(), "true".into()),
        ])),
    ] {
        assert_eq!(parse_move_space_target(invalid.as_ref()), None);
    }
}
