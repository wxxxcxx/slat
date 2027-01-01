use super::facts::KnownSpaces;
use super::types::{EngineCommand, EngineCommandResult, PauseReason};
use crate::legacy::{
    FocusCommand, FocusDirection, FocusOwner, LogicalWindowId, Rect, SpaceId, WindowClass,
};
use slat_core::LayoutConfig;

fn spaces() -> KnownSpaces {
    let mut spaces = KnownSpaces::new(LayoutConfig::default());
    spaces.ensure_space(SpaceId(1));
    spaces.switch_space(SpaceId(1));
    spaces.retile(
        &[LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)],
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    spaces
}

#[test]
fn toggle_is_one_unified_command_and_starts_enabled() {
    let mut facts = crate::legacy::EngineFacts::new();
    let mut spaces = spaces();
    assert!(facts.tiling_enabled());
    assert_eq!(
        facts.execute(&mut spaces, EngineCommand::Toggle, FocusOwner::None),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert_eq!(
        facts.execute(&mut spaces, EngineCommand::Toggle, FocusOwner::None),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
}

#[test]
fn stage_manager_pauses_effective_tiling_without_changing_user_layout_facts() {
    let mut facts = crate::legacy::EngineFacts::new();
    let spaces = spaces();
    let window_ids = spaces.current_view().unwrap().window_ids();
    let profile = spaces.current_view().unwrap().slot_profile().clone();
    let focus = FocusOwner::Tiling(LogicalWindowId(3));

    assert!(facts.set_stage_manager_enabled(true));
    assert!(facts.tiling_enabled());
    assert!(!facts.effective_tiling_enabled());
    assert_eq!(facts.pause_reason(), Some(PauseReason::StageManager));

    let view = spaces.current_view().unwrap();
    assert_eq!(view.window_ids(), window_ids);
    assert_eq!(view.slot_profile(), &profile);
    assert_eq!(spaces.focus_owner(focus.tiling_window_id()), focus);

    assert!(!facts.set_stage_manager_enabled(true));
    assert!(!facts.effective_tiling_enabled());
    assert!(facts.set_stage_manager_enabled(false));
    assert!(facts.effective_tiling_enabled());
    assert_eq!(facts.pause_reason(), None);
}

#[test]
fn paused_engine_rejects_layout_commands_but_still_accepts_user_toggle() {
    let mut facts = crate::legacy::EngineFacts::new();
    let mut spaces = spaces();
    facts.set_stage_manager_enabled(true);

    assert_eq!(
        facts.execute(
            &mut spaces,
            EngineCommand::Swap(FocusDirection::Right),
            FocusOwner::None
        ),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        facts.execute(&mut spaces, EngineCommand::ToggleFloating, FocusOwner::None),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        facts.execute(
            &mut spaces,
            EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            },
            FocusOwner::None,
        ),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        facts.execute(&mut spaces, EngineCommand::Toggle, FocusOwner::None),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert!(!facts.effective_tiling_enabled());
    assert_eq!(facts.pause_reason(), Some(PauseReason::StageManager));
}

#[test]
fn window_chain_has_a_fixed_orientation_and_slot_profile() {
    let spaces = spaces();
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.spine_tree().root().unwrap().orientation(),
        Some(crate::legacy::SplitOrientation::Horizontal)
    );
    assert_eq!(
        view.slot_profile().ratio(0),
        crate::legacy::DEFAULT_SLOT_RATIO
    );
}

#[test]
fn a_command_that_runs_without_focus_still_works_and_a_focus_command_returns_its_target() {
    let mut facts = crate::legacy::EngineFacts::new();
    let mut spaces = spaces();
    // Directional focus resolves from the Focus Owner the caller read
    // live; the engine stores none, so the outcome names the target.
    assert!(matches!(
        facts.execute(
            &mut spaces,
            EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            },
            FocusOwner::Tiling(LogicalWindowId(1)),
        ),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(2)),
            focused_window: Some(LogicalWindowId(2)),
            ..
        }
    ));
    assert!(matches!(
        facts.execute(
            &mut spaces,
            EngineCommand::Focus {
                command: FocusCommand::Down,
                floating_entry: None,
            },
            FocusOwner::Tiling(LogicalWindowId(2)),
        ),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(3)),
            focused_window: Some(LogicalWindowId(3)),
            ..
        }
    ));
    assert_eq!(
        spaces.focus_owner(Some(LogicalWindowId(1))),
        FocusOwner::Tiling(LogicalWindowId(1))
    );
}

#[test]
fn toggling_floating_removes_the_window_from_the_chain_and_keeps_its_slot_profile() {
    let mut facts = crate::legacy::EngineFacts::new();
    let mut spaces = spaces();
    assert!(matches!(
        facts.execute(
            &mut spaces,
            EngineCommand::ToggleFloating,
            FocusOwner::Tiling(LogicalWindowId(2)),
        ),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(3)]
    );
    assert!(view.floating_layer().contains(LogicalWindowId(2)));
    assert_eq!(
        view.slot_profile().ratios(),
        &[
            crate::legacy::DEFAULT_SLOT_RATIO,
            crate::legacy::DEFAULT_SLOT_RATIO
        ]
    );
}

#[test]
fn switching_spaces_preserves_each_chain_and_profile() {
    let mut spaces = spaces();
    let profile = crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), profile.clone());
    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    spaces.retile(&[LogicalWindowId(8)], Rect::new(0.0, 0.0, 1000.0, 800.0));
    spaces.switch_space(SpaceId(1));
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
    assert_eq!(view.slot_profile(), &profile);
    spaces.switch_space(SpaceId(2));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(8)]
    );
}

#[test]
fn fullscreen_outcome_strings_and_domain_fallback_are_stable() {
    use super::types::FullscreenOutcome;
    assert_eq!(FullscreenOutcome::Entered.as_str(), "entered");
    assert_eq!(FullscreenOutcome::Exited.as_str(), "exited");
    assert_eq!(
        FullscreenOutcome::AlreadyFullscreen.as_str(),
        "alreadyFullscreen"
    );
    assert_eq!(FullscreenOutcome::NotFullscreen.as_str(), "notFullscreen");
    assert_eq!(
        FullscreenOutcome::NoFocusedWindow.as_str(),
        "noFocusedWindow"
    );
    assert_eq!(FullscreenOutcome::Unsupported.as_str(), "unsupported");

    let mut facts = crate::legacy::EngineFacts::new();
    let mut spaces = spaces();
    facts.set_stage_manager_enabled(true);
    for command in [
        EngineCommand::EnterFullscreen,
        EngineCommand::ExitFullscreen,
        EngineCommand::ToggleFullscreen,
    ] {
        assert_eq!(
            facts.execute(&mut spaces, command, FocusOwner::None),
            EngineCommandResult::Fullscreen {
                outcome: FullscreenOutcome::Unsupported
            },
            "the domain fallback reports unsupported even while paused"
        );
    }
}
