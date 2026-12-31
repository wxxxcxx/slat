use super::super::parse_bindings;
use super::support::parse;
use slat_platform_api::legacy::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusDirection, HotkeyCommand, KeyModifiers,
    LayoutConfig, MoveSpaceTarget, SpaceId, SpaceStep, SpaceTarget,
};

#[test]
fn simple_actions_parse_into_typed_hotkey_commands() {
    let bindings =
        parse_bindings(r#"keys = [ { chord = "cmd+alt+h", action = "focusLeft" } ]"#).unwrap();
    assert_eq!(
        bindings[0].command,
        slat_platform_api::legacy::HotkeyCommand::Focus(
            slat_platform_api::legacy::FocusCommand::Left
        )
    );
}

#[test]
fn keys_table_preserves_order_and_disallows_duplicate_normalized_chords() {
    let bindings = parse_bindings(
        r#"
        keys = [
          { chord = "cmd+alt+h", action = "focusLeft" },
          { chord = "ctrl+shift+left", action = "focusUp" },
        ]
        "#,
    )
    .unwrap();
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].chord.key_code, 4);
    assert_eq!(
        bindings[0].chord.modifiers,
        KeyModifiers::COMMAND | KeyModifiers::OPTION
    );
    assert_eq!(bindings[1].chord.to_string(), "ctrl+shift+left");

    let duplicate = parse(
        r#"
        keys = [
          { chord = "cmd+alt+h", action = "focusLeft" },
          { chord = "option+command+h", action = "focusRight" },
        ]
        "#,
    )
    .unwrap_err();
    assert!(
        duplicate.to_string().contains("keys[2].chord"),
        "{duplicate}"
    );
    assert!(duplicate.to_string().contains("keys[1]"), "{duplicate}");
}

#[test]
fn parameterized_container_actions_keep_id_direction_and_follow_distinct() {
    let bindings = parse_bindings(
        r#"
        keys = [
          { chord = "alt+1", action = "switchSpace", spaceId = "368" },
          { chord = "alt+2", action = "moveContainerToSpace", direction = "next", follow = true },
          { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" },
          { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", displayId = "display-uuid" },
          { chord = "alt+shift+h", action = "swap", direction = "left" },
          { chord = "alt+shift+j", action = "swap", direction = "down" },
        ]
        "#,
    )
    .unwrap();
    assert_eq!(
        bindings[0].command,
        HotkeyCommand::SwitchSpace(SpaceTarget::Id(SpaceId(368)))
    );
    assert_eq!(
        bindings[1].command,
        HotkeyCommand::MoveContainerToSpace {
            target: SpaceTarget::Step(SpaceStep::Next),
            follow: true,
        }
    );
    assert_eq!(
        bindings[2].command,
        HotkeyCommand::FocusDisplay(DisplayTarget::Direction(FocusDirection::Left))
    );
    assert_eq!(
        bindings[3].command,
        HotkeyCommand::MoveContainerToDisplay {
            target: DisplayTarget::Id(DisplayId("display-uuid".into())),
            follow: false,
        }
    );
    assert_eq!(
        bindings[4].command,
        HotkeyCommand::Swap(FocusDirection::Left)
    );
    assert_eq!(
        bindings[5].command,
        HotkeyCommand::Swap(FocusDirection::Down)
    );
}

#[test]
fn space_index_bindings_accept_a_positive_integer_and_reject_mixing_or_zero() {
    let bindings = parse_bindings(
        r#"
        keys = [
          { chord = "alt+2", action = "switchSpace", index = 2 },
          { chord = "alt+shift+3", action = "moveContainerToSpace", index = 3, follow = true },
        ]
        "#,
    )
    .unwrap();
    assert_eq!(
        bindings[0].command,
        HotkeyCommand::SwitchSpace(SpaceTarget::Index(2))
    );
    assert_eq!(
        bindings[1].command,
        HotkeyCommand::MoveContainerToSpace {
            target: SpaceTarget::Index(3),
            follow: true,
        }
    );

    for source in [
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = 0 } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = -1 } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = 2.5 } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = "2" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = true } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = 2, spaceId = "368" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", index = 2, direction = "next" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "focusLeft", index = 2 } ]"#,
        r#"keys = [ { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left", index = 2 } ]"#,
    ] {
        assert!(parse_bindings(source).is_err(), "accepted {source}");
    }
}

#[test]
fn parameterized_actions_reject_mixed_ids_directions_and_unexpected_fields() {
    for source in [
        r#"keys = [ { chord = "alt+1", action = "switchSpace", direction = "next", spaceId = "368" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace", direction = "right" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "switchSpace" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "focusDisplay", direction = "left", displayId = "x" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "moveContainerToSpace", spaceId = "368", follow = "yes" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "focusLeft", direction = "left" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "swap" } ]"#,
        r#"keys = [ { chord = "alt+1", action = "swapWindow" } ]"#,
    ] {
        assert!(parse_bindings(source).is_err(), "accepted {source}");
    }
}

#[test]
fn empty_or_absent_keys_mean_no_hotkeys() {
    assert!(parse("keys = []").unwrap().key_bindings.is_empty());
    assert!(parse("").unwrap().key_bindings.is_empty());
}

#[test]
fn any_invalid_field_or_binding_rejects_the_whole_chunk() {
    for source in [
        "spacePadding = 12",
        "containerPadding = -1",
        "offscreenCorner = \"nowhere\"",
        "focusWrapping = \"sometimes\"",
        "floatingMoveStep = 0",
        "snapshotRefreshIntervalMs = 1.5",
        "keys = [ { chord = \"cmd+nosuchkey\", action = \"reconcile\" } ]",
        "keys = [ { chord = \"cmd+alt+h\", action = \"retile\" } ]",
        "keys = [ { chord = \"cmd+alt+h\" } ]",
        "keys = [ { action = \"reconcile\" } ]",
    ] {
        assert!(parse(source).is_err(), "accepted {source}");
    }
}

#[test]
fn a_leftover_icon_only_threshold_is_ignored_without_reverting_the_config() {
    let config = parse(
        "containerPadding = 8\nsnapshotRefreshIntervalMs = 250\n\
         iconOnlyThreshold = { width = 200 }",
    )
    .expect("an unknown top-level field must not reject the document");
    assert_eq!(config.container_padding, 8.0);
    assert_eq!(config.snapshot_refresh_interval_ms, 250);
    assert_ne!(
        config.container_padding,
        LayoutConfig::default().container_padding
    );
}

#[test]
fn space_lifecycle_bindings_parse_direction_index_and_default_current() {
    let bindings = parse_bindings(
        r#"
        keys = [
          { chord = "ctrl+alt+n", action = "createSpace" },
          { chord = "ctrl+alt+backspace", action = "destroySpace" },
          { chord = "ctrl+alt+d", action = "destroySpace", spaceId = "368" },
          { chord = "ctrl+alt+3", action = "destroySpace", index = 3 },
          { chord = "ctrl+alt+[", action = "moveSpace", direction = "prev" },
          { chord = "ctrl+alt+]", action = "moveSpace", direction = "next" },
          { chord = "alt+4", action = "moveSpace", index = 4 },
        ]
        "#,
    )
    .unwrap();
    assert_eq!(bindings[0].command, HotkeyCommand::CreateSpace);
    assert_eq!(
        bindings[1].command,
        HotkeyCommand::DestroySpace(DestroySpaceTarget::Current)
    );
    assert_eq!(
        bindings[2].command,
        HotkeyCommand::DestroySpace(DestroySpaceTarget::SpaceId(SpaceId(368)))
    );
    assert_eq!(
        bindings[3].command,
        HotkeyCommand::DestroySpace(DestroySpaceTarget::Index(3))
    );
    assert_eq!(
        bindings[4].command,
        HotkeyCommand::MoveSpace(MoveSpaceTarget::Prev)
    );
    assert_eq!(
        bindings[5].command,
        HotkeyCommand::MoveSpace(MoveSpaceTarget::Next)
    );
    assert_eq!(
        bindings[6].command,
        HotkeyCommand::MoveSpace(MoveSpaceTarget::Index(4))
    );
    for source in [
        r#"keys = [ { chord = "ctrl+alt+n", action = "createSpace", direction = "next" } ]"#,
        r#"keys = [ { chord = "ctrl+alt+b", action = "destroySpace", direction = "next" } ]"#,
        r#"keys = [ { chord = "ctrl+alt+b", action = "destroySpace", spaceId = "368", index = 2 } ]"#,
        r#"keys = [ { chord = "ctrl+alt+[", action = "moveSpace", direction = "left" } ]"#,
        r#"keys = [ { chord = "ctrl+alt+[", action = "moveSpace", spaceId = "368" } ]"#,
        r#"keys = [ { chord = "ctrl+alt+[", action = "moveSpace", direction = "prev", follow = true } ]"#,
        r#"keys = [ { chord = "ctrl+alt+[", action = "moveSpace", index = 0 } ]"#,
    ] {
        assert!(parse_bindings(source).is_err(), "accepted {source}");
    }
}
