//! Split Handle drag: cursor tracking, ratio clamping, cancel and release.

use super::super::*;
use spool_domain::LogicalWindowId;

pub(crate) fn host_with_scripted_store_standins_and_interaction(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let diagnostics = scenario.diagnostics.clone();
    EngineHost::new(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            // Existing assertions describe the instant layout baseline; the
            // transition timeline has its own dedicated tests (ticket 02).
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: scenario.desktop,
            writer: scenario.writer,
            diagnostics: scenario.diagnostics.clone(),
            desktop_diagnostics: diagnostics,
            standin_diagnostics: scenario.diagnostics.clone(),
            observer: Box::new(scenario.observer),
            events: Box::new(scenario.events),
            pointer: Box::new(scenario.pointer),
            stage_manager: Box::new(scenario.stage_manager),
            ui: EngineUiPorts::new(stand_ins, Box::new(NullBackdrop), interaction),
            profile_store,
        },
    )
}

#[test]
fn scripted_split_handle_release_persists_the_slot_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-drag-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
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
    let loaded = store.load();
    let profile = loaded
        .profiles
        .get(&SpaceId(1))
        .expect("successful handle release writes the profile");
    assert!(profile.ratio(0) > spool_domain::DEFAULT_SLOT_RATIO);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        },
        "a successful handle drag invalidates the reset snapshot"
    );
    let persisted = profile.clone();
    drop(host);

    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[1, 2]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    assert_eq!(
        restarted.spaces.current_view().unwrap().slot_profile(),
        &persisted,
        "a handle-edited profile must survive daemon restart"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// 票 06: the handle pill tracks the cursor tick for tick — including the
/// sub-threshold ticks the per-tick delta floor used to discard, so a slow
/// drag never leaves the handle behind. A merged batch (the engine loop
/// coalesces contiguous motion to its last point) lands on the same geometry
/// as the equivalent series of single-event ticks.
#[test]
fn split_handle_drag_tracks_the_cursor_through_sub_threshold_and_merged_ticks() {
    let scenario = scripted_scenario(&[1, 2]);
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let mut host = host_with_scripted_store_standins_and_interaction(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(TestStandIns::default()),
        Box::new(interaction),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    placements.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    fn pill_center_x(placements: &[(SpaceId, Vec<spool_domain::SplitHandlePlacement>)]) -> f64 {
        let (space, set) = placements
            .last()
            .expect("the tick published handle geometry");
        assert_eq!(*space, SpaceId(1));
        let handle = set
            .first()
            .expect("the scripted Space exposes the dragged split handle");
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0
    }

    // The scripted visible frame is 1440pt wide, so 1pt per tick sits far
    // below the old `0.001 × 1440 = 1.44pt` per-tick floor.
    for tick in 1..=30u32 {
        let point = Point::new(start.x + f64::from(tick), start.y);
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
        let center_x = pill_center_x(&placements.borrow());
        assert!(
            (center_x - point.x).abs() < 1e-6,
            "tick {tick}: the pill center tracks the cursor, {center_x} vs {}",
            point.x
        );
    }

    let merged = Point::new(start.x + 40.0, start.y);
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: merged,
    });
    let center_x = pill_center_x(&placements.borrow());
    assert!(
        (center_x - merged.x).abs() < 1e-6,
        "a merged batch lands the pill on the same projection: {center_x} vs {}",
        merged.x
    );
}

#[test]
fn clamped_handle_drag_does_not_rewrite_an_unchanged_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-clamped-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store);
    host.start();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.999,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let sentinel = br#"{ "spaces": { "1": [0.999] } }"#;
    std::fs::write(&path, sentinel).unwrap();

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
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

    assert_eq!(std::fs::read(&path).unwrap(), sentinel);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn canceled_handle_gesture_persists_the_ratio_it_already_changed() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-cancel-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    host.cancel_all_pointer_interactions();

    let persisted = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!(persisted > spool_domain::DEFAULT_SLOT_RATIO);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn focus_change_within_a_visible_space_does_not_cancel_its_split_handle_drag() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let handle = current_split_handles(&host)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert!(
        host.split_handle_drag.is_active(),
        "Focus Owner is not a Split Handle visibility gate"
    );
}

#[test]
fn split_handle_drag_presents_one_resize_surface_until_release() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.apply_current_layout();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two tiled windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    let surfaces = last_backdrop_surfaces(&world);
    let resize = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::SplitResize)
        .expect("starting a Split Handle drag presents the resize surface");
    assert_eq!(resize.key, BackdropSurfaceKey::SplitResize);
    assert_eq!(resize.rect, handle.parent_rect);
    assert_eq!(
        surfaces
            .iter()
            .filter(|surface| surface.state == BackdropState::SplitResize)
            .count(),
        1,
        "the resized region owns exactly one surface"
    );
    assert_eq!(surfaces.len(), 1, "the resize region owns the only surface");

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });

    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "releasing the handle clears the resize surface"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "an invisible Space cancels the gesture and clears its resize surface"
    );
}

#[test]
fn a_split_handle_drag_reads_placements_and_ratios_of_the_current_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A second Known Space whose split sits at a quarter of the visible frame:
    // the same pointer is over its handle and over the background Space's first
    // window, so only a projection read of the current Space can find it.
    let first = spool_domain::ContainerNode::leaf(spool_domain::NodeId(21), LogicalWindowId(3));
    let second = spool_domain::ContainerNode::leaf(spool_domain::NodeId(22), LogicalWindowId(4));
    let current_root = spool_domain::ContainerNode::split(
        spool_domain::NodeId(23),
        SplitOrientation::Horizontal,
        vec![first, second],
        Some(vec![0.25, 0.75]),
    );
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::in_space(SpaceId(8)).tiled(current_root),
    );

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(370.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert!(
        !host.split_handle_drag.is_active(),
        "mouse-up ends the split-handle interaction"
    );
    let current_ratio = host
        .spaces
        .slot_profile_for_space(SpaceId(8))
        .unwrap()
        .ratio(0);
    assert!(
        current_ratio > 0.25,
        "the ratio change lands in the current Known Space: {current_ratio}"
    );
    assert!(
        (host
            .spaces
            .slot_profile_for_space(SpaceId(7))
            .unwrap()
            .ratio(0)
            - 0.5)
            .abs()
            < 1e-12,
        "a handle drag never adjusts a background Known Space's ratio"
    );
}
