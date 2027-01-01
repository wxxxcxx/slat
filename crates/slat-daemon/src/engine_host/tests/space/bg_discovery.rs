//! Background `UserDesktop` Space discovery and AX fact hydration.

use super::super::*;
use slat_platform_api::legacy::{LogicalWindowId, OffSpaceWindowFacts, SpaceType};

fn background_window(id: u32) -> LiveWindow {
    let mut live = live_window(WindowId(id));
    // A window on a background Space is off-screen in WindowServer terms.
    live.window.is_on_screen = false;
    live
}

fn standard_facts() -> OffSpaceWindowFacts {
    OffSpaceWindowFacts {
        role: Some("AXWindow".into()),
        subrole: Some("AXStandardWindow".into()),
        min_size: None,
        max_size: None,
        title: Some("Background".into()),
        frame: Some(Rect::new(40.0, 40.0, 500.0, 400.0)),
        has_titlebar: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
    }
}

fn background_host(
    windows: &[LiveWindow],
    facts: Vec<(WindowId, OffSpaceWindowFacts)>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics) = host_with_state();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        for window in windows {
            let pid = window.window.pid;
            world.windows.push(window.clone());
            world.spaces.insert(window.id(), vec![SpaceId(8)]);
            if let Some((_, facts)) = facts.iter().find(|(id, _)| *id == window.id()) {
                world
                    .off_space_facts
                    .insert((pid, window.id()), facts.clone());
            }
        }
    }
    (host, world, diagnostics)
}

#[test]
fn background_user_desktop_standard_window_is_admitted_without_mutating_current_space() {
    let (mut host, world, _) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts())],
    );
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let current_before = host.spaces.current_space();
    let focus_before = host.focus_owner();

    // Discovery alone, without the tick's ticket-03 pre-layout drain, so the
    // admission dirty mark is observable before it is consumed.
    host.drain_background_space_discovery(Instant::now());

    let logical = LogicalWindowId(3);
    assert_eq!(current_before, Some(SpaceId(7)));
    assert_eq!(
        host.spaces.current_space(),
        current_before,
        "background admission must never switch current_space()"
    );
    assert_eq!(
        host.focus_owner(),
        focus_before,
        "background admission must not steal foreground focus"
    );
    assert!(
        host.spaces.contains_window_in_space(SpaceId(8), logical),
        "the standard background window joins Space 8's Known Space tree"
    );
    assert!(!host.spaces.contains_window_in_space(SpaceId(7), logical));
    assert!(
        host.bg_pipeline.is_dirty(SpaceId(8)),
        "admission marks the Space dirty for ticket 03 pre-layout"
    );
    assert_eq!(
        world.borrow().spaces.get(&WindowId(3)),
        Some(&vec![SpaceId(8)])
    );
}

#[test]
fn background_nonstandard_windows_are_rejected_before_tree_admission() {
    let dialog = OffSpaceWindowFacts {
        subrole: Some("AXDialog".into()),
        ..standard_facts()
    };
    let sheet = OffSpaceWindowFacts {
        subrole: Some("AXSheet".into()),
        ..standard_facts()
    };
    let (mut host, _world, _) = background_host(
        &[background_window(3), background_window(4)],
        vec![(WindowId(3), dialog), (WindowId(4), sheet)],
    );
    host.start();

    host.on_tick();

    assert!(
        !host.bg_pipeline.has_any_dirty(),
        "non-standard windows never mark a Space for pre-layout"
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3))
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(4))
    );
}

#[test]
fn non_tiling_standard_window_goes_to_the_floating_layer_not_the_tiling_chain() {
    let fixed = OffSpaceWindowFacts {
        is_resizable: false,
        ..standard_facts()
    };
    let (mut host, _world, _) =
        background_host(&[background_window(3)], vec![(WindowId(3), fixed)]);
    host.start();

    host.on_tick();

    let logical = LogicalWindowId(3);
    assert!(
        !host.spaces.tiling_window_ids().contains(&logical),
        "a non-resizable standard window must not enter the tiling chain"
    );
    assert!(
        host.spaces.is_floating_container(logical),
        "it lands in Space 8's Floating Layer, matching foreground classification"
    );
    assert!(!host.bg_pipeline.has_any_dirty());
}

#[test]
fn fullscreen_and_other_spaces_are_strictly_skipped() {
    let (mut host, world, _) = background_host(
        &[background_window(3), background_window(4)],
        vec![
            (WindowId(3), standard_facts()),
            (WindowId(4), standard_facts()),
        ],
    );
    {
        let mut world = world.borrow_mut();
        let mut display = single_display_with_spaces(7, 8);
        display.spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::FullscreenApp,
            },
            SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::Other(0),
            },
        ]);
        world.displays = vec![display];
        world.spaces.insert(WindowId(4), vec![SpaceId(9)]);
    }
    host.start();

    host.on_tick();

    assert!(
        world.borrow().off_space_reads.is_empty(),
        "FullscreenApp and Other Spaces are never enqueued"
    );
    assert!(!host.bg_pipeline.has_any_dirty());
}

#[test]
fn background_discovery_strictly_respects_the_per_tick_budget() {
    let (mut host, world, _) = background_host(
        &[
            background_window(3),
            background_window(4),
            background_window(5),
        ],
        vec![
            (WindowId(3), standard_facts()),
            (WindowId(4), standard_facts()),
            (WindowId(5), standard_facts()),
        ],
    );
    host.start();

    host.on_tick();
    assert_eq!(
        world.borrow().off_space_reads.len(),
        crate::engine_host::space::bg_pipeline::BG_DISCOVERY_BUDGET_PER_TICK,
        "one tick consumes at most the fixed budget"
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(5)),
        "the over-budget window waits for the next tick"
    );

    host.on_tick();
    assert_eq!(world.borrow().off_space_reads.len(), 3);
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(5))
    );
}

#[test]
fn foreground_drag_yields_the_background_tick_and_resumes_after_release() {
    let (mut host, world, _) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts())],
    );
    host.start();

    let placements = current_split_handles(&host);
    let handle = placements
        .first()
        .expect("a two-slot tree exposes a split handle");
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let space = host.spaces.current_space().expect("current Space adopted");
    assert!(host.split_handle_drag.begin(space, point, &placements));

    host.on_tick();
    assert!(
        world.borrow().off_space_reads.is_empty(),
        "a live split handle drag yields the whole tick with zero consumption"
    );

    host.split_handle_drag.end();
    host.on_tick();
    assert_eq!(world.borrow().off_space_reads, vec![WindowId(3)]);
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3))
    );
}

#[test]
fn foreground_layout_transition_yields_the_background_tick() {
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            layout_transition_animation: true,
            ..LayoutConfig::default()
        },
        TestStandIns::default().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        let window = background_window(3);
        let pid = window.window.pid;
        world.windows.push(window);
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .off_space_facts
            .insert((pid, WindowId(3)), standard_facts());
    }
    host.start();
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    host.presentation.begin_cover_flight(
        LogicalWindowId(1),
        rect,
        Rect::new(10.0, 10.0, 100.0, 100.0),
        slat_platform_api::legacy::FlightIntent::Land,
    );
    assert!(!host.presentation.is_idle());

    host.on_tick();

    assert!(
        world.borrow().off_space_reads.is_empty(),
        "a running layout transition yields the background tick"
    );
}

#[test]
fn foreground_slot_drag_yields_the_background_tick() {
    let (mut host, world, _) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts())],
    );
    host.start();
    // Establish the session-window baseline before arming the gesture; the
    // first poll cancels an armed Slot Drag because the window set changed.
    host.poll_session_window_set();
    let display = host.target_display().expect("display");
    let space = host.spaces.current_space().expect("current Space");
    let tree = host.spaces.tree_for_space(space).expect("tree");
    let memory = host
        .spaces
        .layout_memory_for_space(space)
        .expect("layout memory")
        .clone();
    let profile = host
        .spaces
        .slot_profile_for_space(space)
        .expect("slot profile")
        .clone();
    let presentation = slat_platform_api::legacy::InteractionPresentationSpec::default();
    let placement = SlotDragState::handle_placement(
        space,
        &tree,
        host.focus_owner(),
        display.visible_frame,
        presentation,
    )
    .expect("a focused tiled Slot exposes a drag handle");
    let point = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    let (hit_width, hit_height) = presentation.slot_drag_handle.hit_size;
    let drag = SlotDragState::begin(
        point,
        slat_core::SlotDragContext {
            space_id: space,
            tree: &tree,
            memory: &memory,
            focus_owner: host.focus_owner(),
            hovered_source: None,
            profile: &profile,
            screen_bounds: display.visible_frame,
            handle_hit_size: slat_core::Size::new(hit_width, hit_height),
            windows_front_to_back: &[],
        },
    )
    .expect("the handle point arms the Slot Drag");
    host.slot_drag = Some(drag);

    host.on_tick();

    assert!(
        world.borrow().off_space_reads.is_empty(),
        "a live Slot Drag yields the whole tick with zero consumption"
    );
}

#[test]
fn failed_off_space_read_is_diagnosed_and_cools_down_without_spinning() {
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts())],
    );
    world.borrow_mut().fail_off_space_for.insert(WindowId(3));
    host.start();

    host.on_tick();
    assert_eq!(world.borrow().off_space_reads.len(), 1);
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "background window AX facts unreadable"
                && event.fields.get("window").map(String::as_str) == Some("3")
        }),
        "a failed read reports a visible diagnostic: {:?}",
        diagnostics.0.borrow()
    );

    host.on_tick();
    assert_eq!(
        world.borrow().off_space_reads.len(),
        1,
        "the failed item backs off instead of retrying on the very next tick"
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3))
    );
    assert_eq!(
        host.bg_pipeline.queue_len(),
        1,
        "the item stays queued for a cooled-down retry"
    );
}

#[test]
fn exhausted_hydration_item_skips_enqueue_during_cooldown() {
    let (mut host, world, _) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts())],
    );
    world.borrow_mut().fail_off_space_for.insert(WindowId(3));
    host.start();
    let now = Instant::now();

    host.drain_background_space_discovery(now);
    assert_eq!(world.borrow().off_space_reads.len(), 1);
    host.drain_background_space_discovery(now + Duration::from_secs(1));
    assert_eq!(world.borrow().off_space_reads.len(), 2);
    host.drain_background_space_discovery(now + Duration::from_secs(3));
    assert_eq!(world.borrow().off_space_reads.len(), 3);
    assert!(host.bg_pipeline.queue_is_empty());

    let displays = world.borrow().displays.clone();
    host.enqueue_background_space_windows(&displays, &BTreeSet::new());
    assert!(
        host.bg_pipeline.queue_is_empty(),
        "an exhausted item must not re-enter the queue during the 60s cooldown"
    );
    host.drain_background_space_discovery(now + Duration::from_secs(4));
    assert_eq!(world.borrow().off_space_reads.len(), 3);
}

#[test]
fn hidden_and_minimized_background_windows_are_skipped_until_visible_again() {
    let mut hidden_win = background_window(3);
    hidden_win.is_hidden = true;
    let mut minimized_win = background_window(4);
    minimized_win.is_minimized = true;
    let minimized_facts = OffSpaceWindowFacts {
        is_minimized: true,
        ..standard_facts()
    };
    let (mut host, world, _) = background_host(
        &[hidden_win, minimized_win],
        vec![
            (WindowId(3), standard_facts()),
            (WindowId(4), minimized_facts),
        ],
    );
    host.start();
    host.drain_background_space_discovery(Instant::now());

    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3)),
        "hidden app window on a background Space must not be admitted into its tree"
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(4)),
        "minimized window on a background Space must not be admitted into its tree"
    );
    assert!(
        !host.bg_pipeline.is_dirty(SpaceId(8)),
        "skipped hidden/minimized windows must not dirty the background Space"
    );

    // Once the application is unhidden, the window is discovered normally
    // (it was skipped transiently, not permanently rejected).
    for window in &mut world.borrow_mut().windows {
        if window.id() == WindowId(3) {
            window.is_hidden = false;
        }
    }
    let displays = world.borrow().displays.clone();
    host.enqueue_background_space_windows(&displays, &BTreeSet::from([SpaceId(7)]));
    host.drain_background_space_discovery(Instant::now());
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3)),
        "unhidden background window must be admitted on the next discovery pass"
    );
}
