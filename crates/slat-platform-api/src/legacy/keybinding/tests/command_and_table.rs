use super::super::{
    HotkeyAction, HotkeyCommand, KeyBinding, KeyBindingTable, KeyChord, KeyModifiers,
};
use crate::legacy::{DestroySpaceTarget, FocusCommand, MoveSpaceTarget, SpaceStep, SpaceTarget};

#[test]
fn ratio_shortcuts_parse_without_target_fields_and_accept_symbol_aliases() {
    for (name, action) in [
        ("layoutRatioCycle", HotkeyAction::LayoutRatioCycle),
        ("layoutRatioGrow", HotkeyAction::LayoutRatioGrow),
        ("layoutRatioShrink", HotkeyAction::LayoutRatioShrink),
    ] {
        assert_eq!(HotkeyAction::parse(name), Some(action));
        let command = HotkeyCommand::from_parts(action, None, None, None, None, None).unwrap();
        assert_eq!(command.action(), action);
        assert!(
            HotkeyCommand::from_parts(action, Some("left"), None, None, None, None).is_err(),
            "{name} rejects target fields"
        );
    }
    assert_eq!(
        KeyChord::parse("alt+=").unwrap(),
        KeyChord::parse("alt+equal").unwrap()
    );
    assert_eq!(
        KeyChord::parse("alt+-").unwrap(),
        KeyChord::parse("alt+minus").unwrap()
    );
}

#[test]
fn fullscreen_actions_parse_and_reject_target_fields() {
    for (name, action) in [
        ("enterFullscreen", HotkeyAction::EnterFullscreen),
        ("exitFullscreen", HotkeyAction::ExitFullscreen),
        ("toggleFullscreen", HotkeyAction::ToggleFullscreen),
    ] {
        assert_eq!(HotkeyAction::parse(name), Some(action));
        let command = HotkeyCommand::from_parts(action, None, None, None, None, None).unwrap();
        assert_eq!(command.action(), action);
        assert_eq!(command.summary(), name);
        assert!(
            HotkeyCommand::from_parts(action, Some("left"), None, None, None, None).is_err(),
            "{name} rejects target fields"
        );
    }
}

#[test]
fn close_and_quit_actions_parse_and_reject_target_fields() {
    for (name, action) in [
        ("closeWindow", HotkeyAction::CloseWindow),
        ("quitApp", HotkeyAction::QuitApp),
    ] {
        assert_eq!(HotkeyAction::parse(name), Some(action));
        let command = HotkeyCommand::from_parts(action, None, None, None, None, None).unwrap();
        assert_eq!(command.action(), action);
        assert_eq!(command.summary(), name);
        assert!(
            HotkeyCommand::from_parts(action, Some("left"), None, None, None, None).is_err(),
            "{name} rejects target fields"
        );
    }
}

#[test]
fn every_action_round_trips() {
    for action in HotkeyAction::ALL {
        assert_eq!(HotkeyAction::parse(action.as_str()), Some(action));
    }
}

#[test]
fn chain_edge_actions_parse_without_legacy_target_fields() {
    assert_eq!(
        HotkeyCommand::from_parts(
            HotkeyAction::parse("insertFirst").unwrap(),
            None,
            None,
            None,
            None,
            None,
        ),
        Ok(HotkeyCommand::InsertFirst)
    );
    assert_eq!(
        HotkeyCommand::from_parts(
            HotkeyAction::parse("insertLast").unwrap(),
            None,
            None,
            None,
            None,
            None,
        ),
        Ok(HotkeyCommand::InsertLast)
    );
    assert!(
        HotkeyCommand::from_parts(
            HotkeyAction::parse("insertFirst").unwrap(),
            Some("left"),
            None,
            None,
            None,
            None,
        )
        .is_err()
    );
}

#[test]
fn space_index_is_an_ordinal_and_stays_exclusive_with_the_other_targets() {
    assert_eq!(
        HotkeyCommand::from_parts(HotkeyAction::SwitchSpace, None, None, Some(2), None, None),
        Ok(HotkeyCommand::SwitchSpace(SpaceTarget::Index(2)))
    );
    assert_eq!(
        HotkeyCommand::from_parts(
            HotkeyAction::MoveContainerToSpace,
            None,
            None,
            Some(3),
            None,
            Some(true),
        ),
        Ok(HotkeyCommand::MoveContainerToSpace {
            target: SpaceTarget::Index(3),
            follow: true,
        })
    );
    assert_eq!(
        HotkeyCommand::SwitchSpace(SpaceTarget::Index(2)).summary(),
        "switchSpace index=2"
    );

    for (direction, space_id, index) in [
        (Some("next"), None, Some(2)),
        (None, Some("368"), Some(2)),
        (Some("next"), Some("368"), None),
        (None, None, Some(0)),
        (None, None, None),
    ] {
        assert!(
            HotkeyCommand::from_parts(
                HotkeyAction::SwitchSpace,
                direction,
                space_id,
                index,
                None,
                None
            )
            .is_err(),
            "accepted direction={direction:?} spaceId={space_id:?} index={index:?}"
        );
    }

    // `index` belongs to Space targets only.
    for (action, direction) in [
        (HotkeyAction::FocusLeft, None),
        (HotkeyAction::Swap, Some("left")),
        (HotkeyAction::FocusDisplay, Some("left")),
    ] {
        assert!(
            HotkeyCommand::from_parts(action, direction, None, Some(2), None, None).is_err(),
            "{} accepted index",
            action.as_str()
        );
    }
}

#[test]
fn removed_tree_and_toggle_floating_actions_are_not_parseable() {
    for action in ["focusParent", "focusChild", "toggleFloating"] {
        assert_eq!(HotkeyAction::parse(action), None, "{action}");
    }
}

#[test]
fn event_matching_requires_the_exact_modifiers_and_key_code() {
    let chord = KeyChord::parse("cmd+alt+h").unwrap();
    let table = KeyBindingTable::new([KeyBinding {
        chord,
        command: HotkeyCommand::Focus(FocusCommand::Left),
    }]);

    assert_eq!(
        table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
        Some(HotkeyAction::FocusLeft)
    );
    assert_eq!(
        table.action(
            KeyModifiers::COMMAND | KeyModifiers::OPTION | KeyModifiers::SHIFT,
            chord.key_code
        ),
        None
    );
    assert_eq!(table.action(KeyModifiers::COMMAND, chord.key_code), None);
    assert_eq!(
        table.action(
            KeyModifiers::COMMAND | KeyModifiers::OPTION,
            chord.key_code + 1
        ),
        None
    );
}

#[test]
fn option_chords_match_symbol_keys_by_physical_key_code() {
    // On a US layout macOS rewrites the *characters* produced by Option+[
    // and Option+] to “ and ‘. Matching must use the physical key code, so
    // both symbol keys still resolve their bindings with Option held.
    let table = KeyBindingTable::new([
        KeyBinding {
            chord: KeyChord::parse("alt+[").unwrap(),
            command: HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Prev)),
        },
        KeyBinding {
            chord: KeyChord::parse("alt+]").unwrap(),
            command: HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Next)),
        },
    ]);

    assert_eq!(
        table
            .command(KeyModifiers::OPTION, 33)
            .map(|binding| binding.command),
        Some(HotkeyCommand::SwitchSpace(SpaceTarget::Step(
            SpaceStep::Prev
        )))
    );
    assert_eq!(
        table
            .command(KeyModifiers::OPTION, 30)
            .map(|binding| binding.command),
        Some(HotkeyCommand::SwitchSpace(SpaceTarget::Step(
            SpaceStep::Next
        )))
    );
    // The symbol keys are Space switches only with Option held.
    assert_eq!(table.command(KeyModifiers::empty(), 33), None);
    assert_eq!(table.command(KeyModifiers::empty(), 30), None);
    // A neighbouring key code does not stand in for the bracket.
    assert_eq!(table.command(KeyModifiers::OPTION, 34), None);
}

#[test]
fn programmatic_duplicate_chords_keep_the_first_binding() {
    let chord = KeyChord::parse("cmd+alt+h").unwrap();
    let table = KeyBindingTable::new([
        KeyBinding {
            chord,
            command: HotkeyCommand::Focus(FocusCommand::Left),
        },
        KeyBinding {
            chord,
            command: HotkeyCommand::Focus(FocusCommand::Right),
        },
    ]);

    assert_eq!(table.bindings().len(), 2);
    assert_eq!(table.distinct_chord_count(), 1);
    assert_eq!(
        table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
        Some(HotkeyAction::FocusLeft)
    );
}

#[test]
fn empty_binding_tables_match_nothing_and_summarize_explicitly() {
    let table = KeyBindingTable::new([]);
    assert!(table.is_empty());
    assert_eq!(table.action(KeyModifiers::empty(), 0), None);
    assert_eq!(table.summary(), "(none)");
}

#[test]
fn space_lifecycle_actions_parse_and_reject_unexpected_fields() {
    assert_eq!(
        HotkeyCommand::from_parts(HotkeyAction::CreateSpace, None, None, None, None, None),
        Ok(HotkeyCommand::CreateSpace)
    );
    for (space_id, index, expected) in [
        (None, None, DestroySpaceTarget::Current),
        (
            Some("368"),
            None,
            DestroySpaceTarget::SpaceId(crate::legacy::SpaceId(368)),
        ),
        (None, Some(2), DestroySpaceTarget::Index(2)),
    ] {
        assert_eq!(
            HotkeyCommand::from_parts(
                HotkeyAction::DestroySpace,
                None,
                space_id,
                index,
                None,
                None
            ),
            Ok(HotkeyCommand::DestroySpace(expected))
        );
    }
    for (direction, index, expected) in [
        (Some("prev"), None, MoveSpaceTarget::Prev),
        (Some("next"), None, MoveSpaceTarget::Next),
        (None, Some(3), MoveSpaceTarget::Index(3)),
    ] {
        assert_eq!(
            HotkeyCommand::from_parts(HotkeyAction::MoveSpace, direction, None, index, None, None),
            Ok(HotkeyCommand::MoveSpace(expected))
        );
    }
    assert_eq!(
        HotkeyCommand::DestroySpace(DestroySpaceTarget::Current).summary(),
        "destroySpace current"
    );
    assert_eq!(
        HotkeyCommand::MoveSpace(MoveSpaceTarget::Prev).summary(),
        "moveSpace direction=prev"
    );
    for (action, direction, space_id, index, display_id, follow) in [
        (
            HotkeyAction::CreateSpace,
            Some("left"),
            None,
            None,
            None,
            None,
        ),
        (
            HotkeyAction::DestroySpace,
            Some("left"),
            None,
            None,
            None,
            None,
        ),
        (
            HotkeyAction::DestroySpace,
            None,
            Some("368"),
            Some(2),
            None,
            None,
        ),
        (
            HotkeyAction::DestroySpace,
            None,
            Some("x"),
            None,
            None,
            None,
        ),
        (HotkeyAction::DestroySpace, None, None, Some(0), None, None),
        (
            HotkeyAction::MoveSpace,
            Some("right"),
            None,
            None,
            None,
            None,
        ),
        (
            HotkeyAction::MoveSpace,
            Some("prev"),
            Some("368"),
            None,
            None,
            None,
        ),
        (
            HotkeyAction::MoveSpace,
            Some("prev"),
            None,
            None,
            Some("d"),
            None,
        ),
        (
            HotkeyAction::MoveSpace,
            Some("prev"),
            None,
            None,
            None,
            Some(false),
        ),
        (HotkeyAction::MoveSpace, None, None, Some(0), None, None),
        (HotkeyAction::MoveSpace, None, None, None, None, None),
    ] {
        assert!(
            HotkeyCommand::from_parts(action, direction, space_id, index, display_id, follow)
                .is_err(),
            "{} accepted unexpected fields",
            action.as_str()
        );
    }
    assert_eq!(KeyChord::parse("ctrl+alt+backspace").unwrap().key_code, 51);
}
