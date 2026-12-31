//! Live `write_desired=true` path: desired derivation covers the managed
//! scenarios and the engine converge phase issues the geometry writes on fake
//! time.

use super::*;
use crate::engine_host::space::bg_worker::{
    BackgroundSpaceWorker, BgHydrateRequest, BgLayoutWriteRequest, BgSpaceEvent,
};
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::{LogicalWindowId, OffSpaceWindowFacts, WriteAxes};

#[derive(Default)]
struct RecordingBgState {
    layout_requests: Vec<BgLayoutWriteRequest>,
    events: Vec<BgSpaceEvent>,
}

#[derive(Clone, Default)]
struct RecordingBgWorker {
    state: Rc<RefCell<RecordingBgState>>,
}

impl BackgroundSpaceWorker for RecordingBgWorker {
    fn submit_hydrate(&mut self, _request: BgHydrateRequest) -> bool {
        true
    }

    fn submit_layout_writes(&mut self, request: BgLayoutWriteRequest) -> bool {
        self.state.borrow_mut().layout_requests.push(request);
        true
    }

    fn drain_events(&mut self) -> Vec<BgSpaceEvent> {
        std::mem::take(&mut self.state.borrow_mut().events)
    }
}

fn background_facts() -> OffSpaceWindowFacts {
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

fn assert_rect_close(actual: Rect, expected: Rect, label: &str) {
    assert!(
        (actual.origin.x - expected.origin.x).abs() <= 1.0
            && (actual.origin.y - expected.origin.y).abs() <= 1.0
            && (actual.size.width - expected.size.width).abs() <= 2.0
            && (actual.size.height - expected.size.height).abs() <= 2.0,
        "{label}: {actual:?} != {expected:?}"
    );
}

fn expected_tree_layout(
    host: &EngineHost<
        TestDesktop,
        crate::engine_host::EngineWindowWriter<TestWriter>,
        TestDiagnostics,
    >,
    surface: WindowId,
) -> Rect {
    let display = host.target_display().expect("display").visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    let logical = legacy_surface_to_logical(surface);
    let node = tree.find_leaf(logical).expect("leaf").0;
    layouts[&node]
}

#[test]
fn engine_converge_writes_tiled_layout_once_and_settles_on_fake_time() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    assert_eq!(
        world.borrow().writes,
        2,
        "the startup layout was issued once through engine converge"
    );
    for surface in [WindowId(1), WindowId(2)] {
        let expected = expected_tree_layout(&host, surface);
        assert_rect_close(world.borrow().frames[&surface], expected, "tiled frame");
    }
    let writes_after_start = world.borrow().writes;

    let t0 = Instant::now();
    host.on_tick_at(t0);
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "an already-aligned layout is adopted without a second place"
    );
    host.on_tick_at(t0 + Duration::from_millis(16));
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "a settled layout writes nothing on the next fake-time tick"
    );
    assert!(
        host.desired_entry(WindowId(1)).is_some(),
        "the observed landing enters the engine desired ledger"
    );
    assert!(host.pending_writes_empty(), "the tiled writes settled");
}

#[test]
fn engine_converge_covers_slot_profile_ratio_changes() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let before = world.borrow().frames[&WindowId(1)];
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    let result = host.execute(EngineCommand::AdjustLayoutRatio(
        slat_platform_api::legacy::LayoutRatioAction::Grow,
    ));
    assert!(matches!(
        result,
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied
        }
    ));
    let expected = expected_tree_layout(&host, WindowId(1));
    assert!(
        (expected.size.width - before.size.width).abs() > 1.0,
        "the ratio changed the slot geometry"
    );
    assert_rect_close(
        world.borrow().frames[&WindowId(1)],
        expected,
        "engine wrote the ratio-adjusted frame",
    );
}

#[test]
fn engine_converge_covers_floating_moves_and_accepts_external_moves() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let id = WindowId(3);
    world.borrow_mut().windows.push(dialog_window(id));
    world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    system_focused(&world, Some(id));
    host.note_focus_event(Some(id));

    let before = world.borrow().frames[&id];
    assert_eq!(
        host.move_floating_by_at(t0 + Duration::from_millis(16), 24.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    let moved = world.borrow().frames[&id];
    assert_rect_close(
        moved,
        Rect::new(
            before.origin.x + 24.0,
            before.origin.y,
            before.size.width,
            before.size.height,
        ),
        "engine wrote the floating move",
    );

    let writes_after_move = world.borrow().writes;
    let user_moved = Rect::new(
        moved.origin.x + 60.0,
        moved.origin.y + 20.0,
        moved.size.width,
        moved.size.height,
    );
    world.borrow_mut().frames.insert(id, user_moved);
    host.on_tick_at(t0 + Duration::from_millis(32));
    assert_rect_close(
        world.borrow().frames[&id],
        user_moved,
        "floating external move is accepted",
    );
    assert_eq!(
        world.borrow().writes,
        writes_after_move,
        "no pullback write follows an accepted floating move"
    );
}

#[test]
fn engine_converge_covers_maximize_and_parks_the_siblings_behind_covers() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let tiled = world.borrow().frames[&WindowId(1)];
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    assert!(matches!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered
        }
    ));
    assert_eq!(
        host.spaces.maximize_target(),
        Some(LogicalWindowId(1)),
        "the maximize state is active"
    );
    let display = host.target_display().expect("display").visible_frame;
    let maximized = world.borrow().frames[&WindowId(1)];
    assert!(
        (maximized.size.width - tiled.size.width).abs() > 50.0,
        "the engine wrote the maximized frame: {maximized:?} vs {tiled:?}"
    );
    assert!(
        slat_platform_api::legacy::frame_is_visible(maximized, &[display]),
        "the maximized target is on screen: {maximized:?}"
    );
    let sibling = world.borrow().frames[&WindowId(2)];
    assert!(
        !slat_platform_api::legacy::frame_is_visible(sibling, &[display]),
        "the sibling parks offscreen behind its cover: {sibling:?}"
    );
}

#[test]
fn engine_converge_covers_park_proxy_sequences() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let huge = slat_platform_api::legacy::WindowLimits::from_sizes(
        Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
        None,
    );
    world.borrow_mut().limits.insert(WindowId(1), huge);
    world.borrow_mut().limits.insert(WindowId(2), huge);
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);

    let parked: BTreeMap<LogicalWindowId, Rect> = host
        .spaces
        .layout_memory_for_space(SpaceId(7))
        .expect("layout memory")
        .parked_frames()
        .into_iter()
        .collect();
    assert_eq!(parked.len(), 2, "both leaves run resident proxy covers");
    for surface in [WindowId(1), WindowId(2)] {
        let logical = legacy_surface_to_logical(surface);
        let offscreen = parked[&logical];
        assert_rect_close(
            world.borrow().frames[&surface],
            offscreen,
            "engine wrote the offscreen park behind the cover",
        );
    }
    let writes_after_first = world.borrow().writes;
    host.on_tick_at(t0 + Duration::from_millis(16));
    assert_eq!(
        world.borrow().writes,
        writes_after_first,
        "the parked proxy sequence does not rewrite every tick"
    );
}

#[test]
fn engine_converge_respects_rule_floating_windows() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.set_rule_set(rule_set(vec![window_rule(
        RuleMatch {
            app_name: Some("Synthetic".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);

    let id = WindowId(3);
    let initial = Rect::new(40.0, 40.0, 200.0, 200.0);
    world.borrow_mut().windows.push(live_window(id));
    world
        .borrow_mut()
        .spaces
        .insert(id, vec![slat_platform_api::legacy::SpaceId(7)]);
    world.borrow_mut().frames.insert(id, initial);
    host.on_window_fact_at(
        WindowFactChange::Appeared(id),
        t0 + Duration::from_millis(16),
    );
    host.on_tick_at(t0 + Duration::from_millis(32));

    let logical = legacy_surface_to_logical(id);
    assert!(
        current_view(&host.spaces)
            .floating_layer()
            .contains(logical),
        "the rule classifies the new window as floating"
    );
    assert_rect_close(
        world.borrow().frames[&id],
        initial,
        "a rule-floating window keeps its live frame instead of a slot target",
    );
}

#[test]
fn engine_converge_covers_visible_space_rebuilds() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    let id = WindowId(3);
    world.borrow_mut().windows.push(live_window(id));
    world
        .borrow_mut()
        .spaces
        .insert(id, vec![slat_platform_api::legacy::SpaceId(8)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(40.0, 40.0, 200.0, 200.0));
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let writes_before_switch = world.borrow().writes;

    world.borrow_mut().space = slat_platform_api::legacy::SpaceId(8);
    let _ = host.request_reconcile();
    assert!(
        world.borrow().writes > writes_before_switch,
        "the rebuilt visible Space writes through the engine"
    );
    let expected = expected_tree_layout(&host, id);
    assert_rect_close(
        world.borrow().frames[&id],
        expected,
        "the rebuilt Space lays the new member out",
    );
}

#[test]
fn engine_converge_preserves_park_unpark_order_and_eui_suppression() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let target = expected_tree_layout(&host, WindowId(1));
    let park_at = Rect::new(1600.0, 1000.0, target.size.width, target.size.height);
    world.borrow_mut().write_intents.clear();
    world.borrow_mut().events.borrow_mut().clear();
    {
        let writer = host.writer.clone();
        writer
            .write(WindowId(1), WriteIntent::park(park_at))
            .expect("park captured");
        writer
            .write(WindowId(1), WriteIntent::unpark(target))
            .expect("unpark captured");
    }

    host.on_tick_at(t0 + Duration::from_millis(16));

    let state = world.borrow();
    let intents: Vec<WriteIntent> = state
        .write_intents
        .iter()
        .filter(|(id, _)| *id == WindowId(1))
        .map(|(_, intent)| *intent)
        .collect();
    assert!(
        matches!(
            intents.first().map(|intent| intent.kind),
            Some(WriteKind::Park { .. })
        ),
        "the park arm runs first with EUI suppression: {intents:?}"
    );
    assert!(
        matches!(
            intents.last().map(|intent| intent.kind),
            Some(WriteKind::Unpark { .. })
        ),
        "the unpark landing follows the park arm: {intents:?}"
    );
    let events = state.events.borrow().clone();
    let park_event = events
        .iter()
        .position(|event| event == "park:1")
        .expect("park write reached the platform writer");
    let unpark_event = events
        .iter()
        .position(|event| event == "unpark:1")
        .expect("unpark write reached the platform writer");
    assert!(
        park_event < unpark_event,
        "park precedes unpark: {events:?}"
    );
    assert_rect_close(state.frames[&WindowId(1)], target, "final landing frame");
}

#[test]
fn engine_converge_preserves_narrowed_axes_and_interactive_route() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let target = expected_tree_layout(&host, WindowId(1));
    world.borrow_mut().write_intents.clear();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().interactive_writes = 0;
    {
        let writer = host.writer.clone();
        writer
            .write(
                WindowId(1),
                WriteIntent {
                    frame: target,
                    kind: WriteKind::Place {
                        reach: Reach::Visible,
                        clamping: false,
                        pid: None,
                        interactive: true,
                        axes: WriteAxes::PositionOnly,
                    },
                },
            )
            .expect("interactive narrowed write captured");
    }

    host.on_tick_at(t0 + Duration::from_millis(16));

    let state = world.borrow();
    assert!(
        state
            .write_axes
            .contains(&(WindowId(1), WriteAxes::PositionOnly)),
        "the narrowed axes survive Engine convergence: {:?}",
        state.write_axes
    );
    let intent = state
        .write_intents
        .iter()
        .rev()
        .find(|(id, _)| *id == WindowId(1))
        .map(|(_, intent)| *intent)
        .expect("platform write recorded");
    assert!(
        matches!(
            intent.kind,
            WriteKind::Place {
                interactive: true,
                axes: WriteAxes::PositionOnly,
                ..
            }
        ),
        "interactive and narrowed axes reached the platform: {intent:?}"
    );
    assert!(state.interactive_writes > 0, "interactive route taken");
}

#[test]
fn engine_converge_preserves_off_space_reach_for_captured_writes() {
    let (mut host, world, _) = host_with_engine_writes();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let t0 = Instant::now();
    host.on_tick_at(t0);
    let target = expected_tree_layout(&host, WindowId(1));
    world.borrow_mut().write_intents.clear();
    world.borrow_mut().off_space_writes.clear();
    {
        let writer = host.writer.clone();
        writer
            .write(
                WindowId(1),
                WriteIntent {
                    frame: target,
                    kind: WriteKind::Place {
                        reach: Reach::OffSpace,
                        clamping: false,
                        pid: None,
                        interactive: false,
                        axes: WriteAxes::Full,
                    },
                },
            )
            .expect("off-Space write captured");
    }

    host.on_tick_at(t0 + Duration::from_millis(16));

    let state = world.borrow();
    assert!(
        state.off_space_writes.contains(&WindowId(1)),
        "the off-Space locator ran: {:?}",
        state.off_space_writes
    );
    let intent = state
        .write_intents
        .iter()
        .rev()
        .find(|(id, _)| *id == WindowId(1))
        .map(|(_, intent)| *intent)
        .expect("platform write recorded");
    assert!(
        matches!(
            intent.kind,
            WriteKind::Place {
                reach: Reach::OffSpace,
                ..
            }
        ),
        "off-Space reach reached the platform: {intent:?}"
    );
}

#[test]
fn background_prelayout_writes_through_engine_convergence_and_ledger() {
    let (host, world, _) = host_with_engine_writes();
    {
        let mut state = world.borrow_mut();
        state.cg_inventory_readable = true;
        state.displays = vec![single_display_with_spaces(7, 8)];
        let mut window = live_window(WindowId(3));
        window.window.is_on_screen = false;
        state.windows.push(window);
        state.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        state
            .off_space_facts
            .insert((ProcessId(9), WindowId(3)), background_facts());
    }
    let worker = RecordingBgWorker::default();
    let mut host = host.with_bg_worker(Box::new(worker.clone()));
    host.start();
    let display = host.target_display().expect("display");
    host.spaces.ensure_space(SpaceId(8));
    assert!(host.spaces.insert_into_space(
        SpaceId(8),
        LogicalWindowId(3),
        display.visible_frame,
        FocusOwner::None,
    ));
    host.bg_pipeline
        .seed_hydrated_facts(SpaceId(8), WindowId(3), background_facts());
    host.bg_pipeline.mark_dirty_for_test(SpaceId(8));

    let now = Instant::now();
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().off_space_writes.clear();
    host.drain_background_space_layout_at(now);

    let request = worker
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("background layout request submitted");
    assert!(
        request.engine_owned,
        "live background pre-layout writes belong to Engine convergence"
    );
    {
        let state = world.borrow();
        assert!(
            state.off_space_writes.contains(&WindowId(3)),
            "Engine wrote the background window off-Space: {:?}",
            state.off_space_writes
        );
        let intent = state
            .write_intents
            .iter()
            .rev()
            .find(|(id, _)| *id == WindowId(3))
            .map(|(_, intent)| *intent)
            .expect("background platform write recorded");
        assert!(
            matches!(
                intent.kind,
                WriteKind::Place {
                    reach: Reach::OffSpace,
                    interactive: false,
                    ..
                }
            ),
            "background placement keeps the off-Space non-interactive contract: {intent:?}"
        );
    }
    assert!(
        host.write_is_pending(WindowId(3)),
        "the background write is tracked by the settlement confirmer"
    );

    let target = request.place_targets[&WindowId(3)];
    if let Some(window) = world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(3))
    {
        window.window.cg_bounds = Some(target);
    }
    let _ = host.engine.observe(now);
    assert!(
        host.desired_entry(WindowId(3)).is_some(),
        "the background write settled into the engine desired ledger"
    );
    worker
        .state
        .borrow_mut()
        .events
        .push(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: request.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(target))]),
        });
    host.drain_background_space_events(now);
    assert!(!host.bg_pipeline.is_dirty(SpaceId(8)));
    let desired = host.derive_desired_state();
    assert!(
        desired
            .windows
            .iter()
            .all(|window| window.id != host.platform_window(WindowId(3))),
        "the finalized background target leaves the convergence set"
    );
}

#[test]
fn background_prelayout_retry_reconverges_through_engine_within_budget() {
    use crate::engine_host::space::bg_settle::BG_LAYOUT_SETTLE_RETRY_DELAY;
    let (host, world, _) = host_with_engine_writes();
    {
        let mut state = world.borrow_mut();
        state.cg_inventory_readable = true;
        state.displays = vec![single_display_with_spaces(7, 8)];
        let mut window = live_window(WindowId(3));
        window.window.is_on_screen = false;
        state.windows.push(window);
        state.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        state
            .off_space_facts
            .insert((ProcessId(9), WindowId(3)), background_facts());
    }
    let worker = RecordingBgWorker::default();
    let mut host = host.with_bg_worker(Box::new(worker.clone()));
    host.start();
    let display = host.target_display().expect("display");
    host.spaces.ensure_space(SpaceId(8));
    assert!(host.spaces.insert_into_space(
        SpaceId(8),
        LogicalWindowId(3),
        display.visible_frame,
        FocusOwner::None,
    ));
    host.bg_pipeline
        .seed_hydrated_facts(SpaceId(8), WindowId(3), background_facts());
    host.bg_pipeline.mark_dirty_for_test(SpaceId(8));

    let now = Instant::now();
    host.drain_background_space_layout_at(now);
    let first = worker
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("first background layout request");
    let target = first.place_targets[&WindowId(3)];
    let stale = Rect::new(
        target.origin.x + 10.0,
        target.origin.y + 10.0,
        target.size.width,
        target.size.height,
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(3), stale);
    let writes_after_first = world.borrow().off_space_writes.len();
    worker
        .state
        .borrow_mut()
        .events
        .push(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: first.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(stale))]),
        });
    host.drain_background_space_events(now);
    assert!(host.bg_pipeline.is_dirty(SpaceId(8)));
    assert_eq!(host.bg_pipeline.settle_retries_used(SpaceId(8)), 1);

    host.drain_background_space_layout_at(now + Duration::from_millis(50));
    assert_eq!(
        worker.state.borrow().layout_requests.len(),
        1,
        "the retry respects the settle cooldown budget"
    );
    host.drain_background_space_layout_at(now + BG_LAYOUT_SETTLE_RETRY_DELAY);
    assert_eq!(worker.state.borrow().layout_requests.len(), 2);
    {
        let state = world.borrow();
        assert!(
            state.off_space_writes.len() > writes_after_first,
            "the due retry re-issues its background write through Engine convergence"
        );
        assert!(
            state
                .write_axes
                .contains(&(WindowId(3), WriteAxes::PositionOnly)),
            "the narrowed retry axes reach the platform: {:?}",
            state.write_axes
        );
    }
}
