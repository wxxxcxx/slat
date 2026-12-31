//! Split Handle drag: cursor tracking, ratio clamping, cancel and release.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

pub(crate) fn host_with_scripted_store_standins_and_interaction(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: StandInHost,
    interaction: Box<dyn InteractionPresenting>,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let diagnostics = scenario.diagnostics.clone();
    EngineHost::new(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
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
            observer: Box::new(scenario.observer),
            events: Box::new(scenario.events),
            pointer: Box::new(scenario.pointer),
            stage_manager: Box::new(scenario.stage_manager),
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(DualPresentation::new(Box::new(NullBackdrop), interaction)),
            ),
            profile_store,
        },
    )
}

#[test]
fn scripted_split_handle_release_persists_the_slot_profile() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-drag-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    settle_frame_animations(&mut host);
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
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
    let loaded = store.load();
    let profile = loaded
        .profiles
        .get(&SpaceId(1))
        .expect("successful handle release writes the profile");
    assert!(profile.ratio(0) > slat_platform_api::legacy::DEFAULT_SLOT_RATIO);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoResetSnapshot,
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
        TestStandIns::default().into(),
        Box::new(interaction),
    );
    host.start();
    settle_frame_animations(&mut host);
    let start = scripted_first_handle_point(&host);
    placements.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    fn pill_center_x(
        placements: &[(
            SpaceId,
            Vec<slat_platform_api::legacy::SplitHandlePlacement>,
        )],
    ) -> f64 {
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
        "slat-engine-profile-clamped-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store);
    host.start();
    settle_frame_animations(&mut host);
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.999,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let sentinel = br#"{ "spaces": { "1": [0.999] } }"#;
    std::fs::write(&path, sentinel).unwrap();

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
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

    assert_eq!(std::fs::read(&path).unwrap(), sentinel);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn canceled_handle_gesture_restores_the_pre_drag_ratio_without_persisting() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-cancel-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    settle_frame_animations(&mut host);
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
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

    host.cancel_all_pointer_interactions();

    assert_eq!(
        current_view(&host.spaces).slot_profile().ratio(0),
        slat_platform_api::legacy::DEFAULT_SLOT_RATIO,
        "cancel restores the pre-drag profile"
    );
    assert!(
        !store.load().profiles.contains_key(&SpaceId(1)),
        "a canceled drag never persists the previewed ratio"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn focus_change_within_a_visible_space_does_not_cancel_its_split_handle_drag() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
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
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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

/// split-handle-polish ticket 01: pressing and dragging a Split Handle draws
/// only the highlighted divider on the Overlay. No `SplitResize` surface is
/// ever presented, so pressing a root seam never outlines every window on the
/// Space with a blue border.
#[test]
fn split_handle_drag_presents_no_resize_surface_at_any_point() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.apply_current_layout();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two tiled windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert!(
        host.split_handle_drag.is_active(),
        "the press starts the drag"
    );
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "pressing the handle presents no resize surface: {:?}",
        last_backdrop_surfaces(&world)
    );

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "dragging the handle presents no resize surface: {:?}",
        last_backdrop_surfaces(&world)
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "releasing the handle presents no resize surface"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "an invisible Space cancels the gesture without a resize surface"
    );
}

#[test]
fn a_split_handle_drag_reads_placements_and_ratios_of_the_current_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A second Known Space whose split sits at a quarter of the visible frame:
    // the same pointer is over its handle and over the background Space's first
    // window, so only a projection read of the current Space can find it.
    let first = slat_platform_api::legacy::ContainerNode::leaf(
        slat_platform_api::legacy::NodeId(21),
        LogicalWindowId(3),
    );
    let second = slat_platform_api::legacy::ContainerNode::leaf(
        slat_platform_api::legacy::NodeId(22),
        LogicalWindowId(4),
    );
    let current_root = slat_platform_api::legacy::ContainerNode::split(
        slat_platform_api::legacy::NodeId(23),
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
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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

fn follow_host(
    limits: &[(u32, slat_platform_api::legacy::WindowLimits)],
) -> (
    EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    ScriptedWindowWriter,
    ScriptedDesktop,
    Rc<RefCell<ScriptedDesktopState>>,
    RecordingEngineStandIns,
    Point,
    bool,
) {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let desktop_state = desktop.state();
    for (window, window_limits) in limits {
        desktop_state
            .borrow_mut()
            .limits
            .insert(WindowId(*window), *window_limits);
    }
    let recording = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        recording.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placement = slat_platform_api::legacy::split_handle_placements(&tree, display)
        .into_iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the two-window tree exposes one root Split handle");
    let horizontal =
        placement.orientation == slat_platform_api::legacy::SplitOrientation::Horizontal;
    let handle_centre = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    (
        host,
        writer,
        desktop,
        desktop_state,
        recording,
        handle_centre,
        horizontal,
    )
}

pub(super) fn axis_point(handle: Point, horizontal: bool, offset: f64) -> Point {
    if horizontal {
        Point::new(handle.x + offset, handle.y)
    } else {
        Point::new(handle.x, handle.y + offset)
    }
}

/// Ticket 04 class 1: the drag start covers real cascade windows with
/// Transition stand-ins and parks them, while an existing resident proxy keeps
/// its Resident style and skips the park.
#[test]
fn split_handle_drag_start_covers_real_windows_and_skips_resident_park() {
    use slat_platform_api::legacy::{StandInContent, StandInMode};
    let resident_limits = slat_platform_api::legacy::WindowLimits::from_sizes(
        Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
        None,
    );
    let (mut host, writer, desktop, _state, recording, handle_centre, _horizontal) =
        follow_host(&[(2, resident_limits)]);
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(2)),
        "precondition: window 2 is a resident proxy"
    );
    writer.writes().borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();
    recording.registered.borrow_mut().clear();
    recording.events.borrow_mut().clear();
    let original_rect = desktop
        .state()
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == WindowId(1))
        .unwrap()
        .frame
        .unwrap();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_centre,
    });

    let writes = writer.writes().borrow().clone();
    assert_eq!(
        writes.iter().filter(|write| write.kind.is_park()).count(),
        1,
        "only the real window parks: {writes:?}"
    );
    assert_eq!(
        writes[0].window_id,
        WindowId(1),
        "the real window parks once: {writes:?}"
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Transition),
        "the real window's cover starts in Transition style"
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .all(|(id, mode)| *id != LogicalWindowId(2) || *mode == StandInMode::Resident),
        "the resident proxy keeps Resident style: {:?}",
        recording.modes.borrow()
    );
    assert!(
        recording
            .presentations
            .borrow()
            .iter()
            .any(|(id, rect, content)| *id == LogicalWindowId(1)
                && *rect == original_rect
                && matches!(content, StandInContent::Snapshot(None))),
        "the Transition cover is presented over the live window"
    );
    assert!(
        recording
            .presentations
            .borrow()
            .iter()
            .all(|(id, _, _)| *id != LogicalWindowId(2)),
        "the resident proxy is not re-presented: {:?}",
        recording.presentations.borrow()
    );
    assert!(
        recording
            .registered
            .borrow()
            .iter()
            .any(|(id, _)| *id == LogicalWindowId(1)),
        "the real window registers its capture target"
    );
}

/// Ticket 04 class 2: every drag step updates only the stand-in frames; the
/// real-window writer and the EUI/parking suppression path stay untouched.
#[test]
fn split_handle_drag_ticks_only_write_stand_in_frames() {
    let (mut host, writer, _desktop, _state, recording, handle_centre, horizontal) =
        follow_host(&[]);
    writer.writes().borrow_mut().clear();
    recording.stand_in_frames.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();
    recording
        .transition_resize_parking_suppressed
        .borrow_mut()
        .clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_centre,
    });
    let writes_after_down = writer.writes().borrow().len();
    assert_eq!(writes_after_down, 2);
    let presentations_after_down = recording.presentations.borrow().len();
    let suppressed_after_down = recording
        .transition_resize_parking_suppressed
        .borrow()
        .len();

    for offset in [-50.0, -20.0, 30.0] {
        let point = axis_point(handle_centre, horizontal, offset);
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
        assert_eq!(
            writer.writes().borrow().len(),
            writes_after_down,
            "drag tick at {offset} writes no real window"
        );
        let expected = current_layout_targets(&host);
        let frames = recording.stand_in_frames.borrow().clone();
        let latest: BTreeMap<LogicalWindowId, Rect> = frames
            .iter()
            .rev()
            .take(2)
            .map(|(id, rect)| (*id, *rect))
            .collect();
        for window_id in [LogicalWindowId(1), LogicalWindowId(2)] {
            assert_eq!(
                latest.get(&window_id),
                Some(&expected[&window_id]),
                "drag tick at {offset} presents the current slot frame for {window_id:?}"
            );
        }
        assert_eq!(
            recording.presentations.borrow().len(),
            presentations_after_down,
            "drag tick at {offset} presents no new cover"
        );
        assert_eq!(
            recording
                .transition_resize_parking_suppressed
                .borrow()
                .len(),
            suppressed_after_down,
            "drag tick at {offset} performs no EUI/parking suppression operation"
        );
    }
}

/// Ticket 04 class 3: the release Unparks windows whose final slot fits and
/// hides their stand-ins without retiring them; a window whose target no
/// longer fits switches to Resident and is never Unparked.
#[test]
fn split_handle_release_unparks_fitting_windows_and_keeps_unfitting_resident() {
    use slat_platform_api::legacy::{StandInMode, WindowLimits};
    // Initial window 1 is 870pt wide (fits); shrinking it past 40pt leaves
    // less than 850pt, so its release target no longer holds the window.
    let mut min_width = WindowLimits::unconstrained();
    min_width.min_width = Some(850.0);
    min_width.min_height = Some(10.0);
    min_width.min_width_known = true;
    min_width.min_height_known = true;
    let (mut host, writer, _desktop, _state, recording, handle_centre, horizontal) =
        follow_host(&[(1, min_width)]);
    assert!(
        recording.presented_windows().is_empty(),
        "precondition: both windows start as real windows"
    );
    writer.writes().borrow_mut().clear();
    recording.events.borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_centre,
    });
    let drag_point = axis_point(handle_centre, horizontal, -40.0);
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: drag_point,
    });
    let final_targets = current_layout_targets(&host);
    assert!(final_targets[&LogicalWindowId(1)].size.width < 850.0);
    let writes_before_release = writer.writes().borrow().len();
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: drag_point,
    });

    let writes = writer.writes().borrow().clone();
    let release_writes = &writes[writes_before_release..];
    assert_eq!(
        release_writes.len(),
        1,
        "only the fitting window Unparks: {release_writes:?}"
    );
    assert_eq!(release_writes[0].window_id, WindowId(2));
    assert!(release_writes[0].kind.is_unpark());
    assert_eq!(
        release_writes[0].frame,
        Some(final_targets[&LogicalWindowId(2)])
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Resident),
        "the unfitting window switches to Resident: {:?}",
        recording.modes.borrow()
    );
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(1)),
        "the Resident cover stays presented"
    );
    assert!(
        !recording.presented_windows().contains(&LogicalWindowId(2)),
        "the fitting cover hides after Unpark"
    );
    assert_eq!(
        recording.rects.borrow().get(&LogicalWindowId(1)).copied(),
        Some(final_targets[&LogicalWindowId(1)]),
        "the Resident cover presents at the final slot frame"
    );
    assert!(
        recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "the release hides only, never retires: {:?}",
        recording.events.borrow()
    );
}

/// Ticket 04 class 4: a cancel restores the pre-drag ratio and returns every
/// parked window to its original slot, leaving no stand-in or parked window
/// behind; a resident proxy keeps its Resident stand-in without an Unpark.
#[test]
fn split_handle_drag_cancel_restores_layout_and_keeps_resident_standin() {
    use slat_platform_api::legacy::StandInMode;
    let (mut host, writer, _desktop, _state, recording, handle_centre, horizontal) =
        follow_host(&[]);
    let baseline_ratio = current_view(&host.spaces).slot_profile().ratio(0);
    let baseline_targets = current_layout_targets(&host);
    writer.writes().borrow_mut().clear();
    recording.events.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_centre,
    });
    let drag_point = axis_point(handle_centre, horizontal, -40.0);
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: drag_point,
    });
    assert_ne!(
        current_view(&host.spaces).slot_profile().ratio(0),
        baseline_ratio
    );
    let writes_before_cancel = writer.writes().borrow().len();
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());

    assert_eq!(
        current_view(&host.spaces).slot_profile().ratio(0),
        baseline_ratio,
        "cancel restores the pre-drag ratio"
    );
    let writes = writer.writes().borrow().clone();
    let cancel_writes = &writes[writes_before_cancel..];
    assert_eq!(
        cancel_writes.len(),
        2,
        "one Unpark per covered window: {cancel_writes:?}"
    );
    assert!(cancel_writes.iter().all(|write| write.kind.is_unpark()));
    for write in cancel_writes {
        let logical = crate::test_support_ids::legacy_surface_to_logical(write.window_id);
        assert_eq!(write.frame, Some(baseline_targets[&logical]));
    }
    assert!(
        recording.presented_windows().is_empty(),
        "cancel withdraws every stand-in"
    );
    assert!(
        recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "cancel hides only, never retires"
    );
    assert!(!host.split_handle_drag.is_active());

    // A resident proxy stays Resident through a cancelled drag: no Park, no
    // Unpark, and its stand-in remains presented.
    let resident_limits = slat_platform_api::legacy::WindowLimits::from_sizes(
        Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
        None,
    );
    let (mut host, writer, _desktop, _state, recording, handle_centre, horizontal) =
        follow_host(&[(2, resident_limits)]);
    assert!(recording.presented_windows().contains(&LogicalWindowId(2)));
    writer.writes().borrow_mut().clear();
    recording.events.borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_centre,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: axis_point(handle_centre, horizontal, -40.0),
    });
    let writes_before_cancel = writer.writes().borrow().len();
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());
    let writes = writer.writes().borrow().clone();
    let cancel_writes = &writes[writes_before_cancel..];
    assert_eq!(
        cancel_writes.len(),
        1,
        "only the real window Unparks on cancel: {cancel_writes:?}"
    );
    assert_eq!(cancel_writes[0].window_id, WindowId(1));
    assert!(cancel_writes[0].kind.is_unpark());
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Transition)
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .all(|(id, mode)| *id != LogicalWindowId(2) || *mode == StandInMode::Resident)
    );
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(2)),
        "the resident proxy keeps its stand-in"
    );
}
