use super::{EngineCommand, EngineCommandResult, EngineState, PauseReason};
use crate::{
    FocusCommand, FocusDirection, FocusOwner, LayoutConfig, Rect, SpaceId, WindowClass, WindowId,
};

fn engine() -> EngineState {
    let mut engine = EngineState::new(LayoutConfig::default());
    engine.ensure_space(SpaceId(1));
    engine.switch_space(SpaceId(1));
    engine.retile(
        &[WindowId(1), WindowId(2), WindowId(3)],
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    engine
}

#[test]
fn toggle_is_one_unified_command_and_starts_enabled() {
    let mut engine = EngineState::new(LayoutConfig::default());
    assert!(engine.tiling_enabled());
    assert_eq!(
        engine.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert_eq!(
        engine.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
}

#[test]
fn stage_manager_pauses_effective_tiling_without_changing_user_layout_facts() {
    let mut engine = engine();
    let window_ids = engine.current_space_view().unwrap().window_ids();
    let profile = engine.current_space_view().unwrap().slot_profile().clone();
    let focus = engine.focus_owner();

    assert!(engine.set_stage_manager_enabled(true));
    assert!(engine.tiling_enabled());
    assert!(!engine.effective_tiling_enabled());
    assert_eq!(engine.pause_reason(), Some(PauseReason::StageManager));

    let view = engine.current_space_view().unwrap();
    assert_eq!(view.window_ids(), window_ids);
    assert_eq!(view.slot_profile(), &profile);
    assert_eq!(engine.focus_owner(), focus);

    assert!(!engine.set_stage_manager_enabled(true));
    assert!(!engine.effective_tiling_enabled());
    assert!(engine.set_stage_manager_enabled(false));
    assert!(engine.effective_tiling_enabled());
    assert_eq!(engine.pause_reason(), None);
}

#[test]
fn paused_engine_rejects_layout_commands_but_still_accepts_user_toggle() {
    let mut engine = engine();
    engine.set_stage_manager_enabled(true);

    assert_eq!(
        engine.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        engine.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        engine.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Paused {
            reason: PauseReason::StageManager
        }
    );
    assert_eq!(
        engine.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert!(!engine.effective_tiling_enabled());
    assert_eq!(engine.pause_reason(), Some(PauseReason::StageManager));
}

#[test]
fn window_chain_has_a_fixed_orientation_and_slot_profile() {
    let engine = engine();
    let view = engine.current_space_view().unwrap();
    assert_eq!(
        view.spine_tree().root().unwrap().orientation(),
        Some(crate::SplitOrientation::Horizontal)
    );
    assert_eq!(view.slot_profile().ratio(0), crate::DEFAULT_SLOT_RATIO);
}

#[test]
fn focus_is_stored_by_window_identity_and_directional_focus_stays_in_the_chain() {
    let mut engine = engine();
    engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        engine.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(2)),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert!(matches!(
        engine.execute(EngineCommand::Focus {
            command: FocusCommand::Down,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(3)),
            focused_window: Some(WindowId(3)),
            ..
        }
    ));
    assert_eq!(engine.focus_owner(), FocusOwner::Tiling(WindowId(3)));
}

#[test]
fn toggling_floating_removes_the_window_from_the_chain_and_keeps_its_slot_profile() {
    let mut engine = engine();
    engine.set_focused_window(Some(WindowId(2)));
    assert!(matches!(
        engine.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    let view = engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(3)]
    );
    assert!(view.floating_layer().contains(WindowId(2)));
    assert_eq!(
        view.slot_profile().ratios(),
        &[crate::DEFAULT_SLOT_RATIO, crate::DEFAULT_SLOT_RATIO]
    );
    assert_eq!(engine.focus_owner(), FocusOwner::Floating(WindowId(2)));
}

#[test]
fn switching_spaces_preserves_each_chain_and_profile() {
    let mut engine = engine();
    let profile = crate::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    engine.set_slot_profile(SpaceId(1), profile.clone());
    engine.ensure_space(SpaceId(2));
    engine.switch_space(SpaceId(2));
    engine.retile(&[WindowId(8)], Rect::new(0.0, 0.0, 1000.0, 800.0));
    engine.switch_space(SpaceId(1));
    let view = engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    assert_eq!(view.slot_profile(), &profile);
    engine.switch_space(SpaceId(2));
    assert_eq!(
        engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![WindowId(8)]
    );
}
