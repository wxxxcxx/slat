//! Layout ratio shortcuts and the window minimum.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn layout_ratio_shortcuts_edit_the_focused_split_and_apply_one_layout() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-ratio-shortcut-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();
    // The system focus starts on the last window; `First` then moves it.
    scripted_focus(&desktop, Some(WindowId(3)));
    host.note_focus_event(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::First,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::First,
            owner: FocusOwner::Tiling(LogicalWindowId(1)),
            focused_window: Some(LogicalWindowId(1)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            slat_platform_api::legacy::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(
        writer.writes().borrow().len() > writes_before,
        "a ratio shortcut must write the layout it changed"
    );
    let first = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!(
        (first - slat_platform_api::legacy::DEFAULT_RATIO_PRESETS[1]).abs() < 1e-12,
        "0.2 cycles to 1/3, got {first}"
    );

    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Last,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::Last,
            owner: FocusOwner::Tiling(LogicalWindowId(3)),
            focused_window: Some(LogicalWindowId(3)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            slat_platform_api::legacy::LayoutRatioAction::Grow
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let inverted = store.load().profiles[&SpaceId(1)].ratio(1);
    assert!(
        (inverted - (slat_platform_api::legacy::DEFAULT_SLOT_RATIO - 0.05)).abs() < 1e-12,
        "growing the last window's share must store the complement, got {inverted}"
    );

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_ratio_shortcut_without_a_neighbour_is_a_diagnosed_no_op() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-ratio-noop-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store(scenario, store);
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            slat_platform_api::legacy::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoRatioNeighbour,
        }
    );
    assert_eq!(writer.writes().borrow().len(), writes_before);
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.message == "layout ratio shortcut has no target"
            && event.level == slat_platform_api::legacy::DiagnosticLevel::Notice
            && event.fields.get("reason").map(String::as_str) == Some("noRatioNeighbour")
            && event.fields.get("action").map(String::as_str) == Some("cycle")
    }));

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_window_minimum_only_constrains_the_frame_and_never_writes_back_profile() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-minimum-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    scenario.desktop.state().borrow_mut().limits.insert(
        WindowId(1),
        slat_platform_api::legacy::WindowLimits::from_sizes(
            Some(slat_platform_api::legacy::Size::new(350.0, 100.0)),
            None,
        ),
    );
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.25,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let constrained_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .and_then(|write| write.frame)
        .expect("minimum-constrained layout places the real window");
    assert!((constrained_frame.size.width - 350.0).abs() < 1e-9);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, slat_platform_api::legacy::DEFAULT_SLOT_RATIO]
    );

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("three windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    let edited = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!((edited - (0.25 + 50.0 / visible.size.width)).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
