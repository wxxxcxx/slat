use super::*;

pub(crate) fn install_slot_drag_tree(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    windows: &[WindowId],
) -> spool_domain::SlotProfile {
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(
        windows
            .iter()
            .enumerate()
            .map(|(index, window_id)| spool_domain::WindowChainEntry {
                window_id: *window_id,
                first_seen_seq: index as u64,
            })
            .collect(),
    );
    let profile = spool_domain::SlotProfile::from_ratios(vec![0.31, 0.47, 0.59]).unwrap();
    let tree = spool_domain::spine_tree(&chain, &profile, config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(windows[0])
            .without_layout_facts(),
    );
    profile
}

pub(crate) fn slot_drag_handle(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> spool_domain::SlotDragHandlePlacement {
    let display = host.target_display().unwrap();
    let space = host.engine.current_space().unwrap();
    let view = current_view(&host.engine);
    SlotDragState::handle_placement(
        space,
        &view.spine_tree(),
        view.focus_owner(),
        display.visible_frame,
        spool_domain::InteractionPresentationSpec::default(),
    )
    .expect("the focused tiled Slot exposes a Slot Drag Handle")
}

/// A settled layout pass — including the one `start` runs before any test installs
/// its drag tree — makes every window it wrote report its own `WindowMoved` and
/// `WindowResized`. `on_window_fact` absorbs one of each per accepted write, so
/// spend those echoes here: the next geometry fact models genuine external input.
pub(crate) fn absorb_settled_layout_echoes(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) {
    let window_ids = current_view(&host.engine).spine_tree().all_window_ids();
    for _ in 0..2 {
        for window_id in &window_ids {
            host.on_window_fact(WindowFactChange::Moved(*window_id));
            host.on_window_fact(WindowFactChange::Resized(*window_id));
        }
    }
    host.layout_geometry_echoes.clear();
}

/// Run one instant-presentation settled pass over the current (or named)
/// Known Space of `host`'s engine, the way the daemon's own
/// `apply_layout_for_directed` does but with the plain instant presentation
/// instead of the host's strategy. A Space with no state is the empty report.
pub(crate) fn run_settled_pass_on_engine(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    space: Option<SpaceId>,
    screen_bounds: Rect,
) -> spool_domain::LayoutPassReport {
    let facts = spool_domain::PassFacts {
        origin: spool_domain::PassOrigin::Background,
        screen_bounds,
        offscreen_corner: host.engine.offscreen_corner(),
    };
    let Some((tree, memory)) = host.engine.layout_pass_state(space) else {
        return spool_domain::LayoutPassReport::default();
    };
    let mut presentation = spool_domain::InstantPresentation;
    spool_domain::apply_settled_layout_with_transitions(
        &tree,
        facts,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        host.standins.as_mut(),
        memory,
        &mut presentation,
        Instant::now(),
    )
    .0
}

pub(crate) fn handle_destroyed(events: &RefCell<Vec<String>>) -> bool {
    events.borrow().iter().any(|event| {
        event.starts_with("slot-handle-destroy:")
            || event.starts_with("split-handle-destroy:")
            || event == "retain:0"
    })
}

/// A host whose only stand-in covers `rect`, with the two-window drag tree
/// imported and the frame-zero activation log cleared. `displays_override` is
/// installed before the host starts, so the startup reconcile sees the same
/// inventory a test will click in; `None` keeps the single default display.
pub(crate) fn host_with_stand_in_click_target(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
) {
    let (host, world, _) = host_with_stand_in_click_target_and_diagnostics(rect, displays_override);
    (host, world)
}

/// Same host as [`host_with_stand_in_click_target`], keeping the engine
/// diagnostic sink so a test can pin the refusal's level and aggregation.
pub(crate) fn host_with_stand_in_click_target_and_diagnostics(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), rect)),
    };
    let (mut host, world, diagnostics) = host_with_state_and_stand_ins(Box::new(standins));
    if let Some(displays) = displays_override {
        world.borrow_mut().displays = displays;
    }
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    {
        let mut world = world.borrow_mut();
        world.activated.clear();
        world.raised.clear();
        world.backdrop.clear();
    }
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

pub(crate) fn click_pointer_at(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    point: Point,
) {
    world.borrow_mut().pointer = point;
    world.borrow_mut().hit_test_order.clear();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
}

/// A refused click is not a Spool interaction at all: no Window Activation, no
/// Focus Backdrop, no focus move, and no drag of either kind.
pub(crate) fn assert_click_was_not_a_spool_interaction(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    assert!(
        world.borrow().activated.is_empty(),
        "a refused click must not activate"
    );
    assert!(world.borrow().backdrop.is_empty());
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        host.slot_drag.is_none(),
        "a refused click must not drag a slot"
    );
    assert!(
        !host.split_handle_drag.is_active(),
        "a refused click must not drag a Split Handle"
    );
}

pub(crate) fn single_display_with_spaces(current: u64, other: u64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(current),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(other),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(current)),
        name: "Main".into(),
        is_active: true,
    }
}

pub(crate) fn side_by_side_displays(
    source_space: SpaceId,
    target_space: SpaceId,
) -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: source_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(source_space),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: target_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(target_space),
            name: "Right".into(),
            is_active: false,
        },
    ]
}

/// The active display reports no current Space and only `visible` is shown, so
/// the current Space from before the traversal is no longer Visible.
pub(crate) fn displays_where_only_one_space_is_visible_and_the_active_display_reports_none(
    visible: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(visible, visible);
    // The left display becomes the active one without a readable current
    // Space; the right display keeps showing `visible`.
    displays[0].current_space = None;
    displays[0].spaces = None;
    displays
}

// ---------------------------------------------------------------------------
// stand-in Space reconciliation (standin-space/01)
// ---------------------------------------------------------------------------

pub(crate) fn host_with_standin_space_probe(
    world: TestWorld,
    standins: RecordingEngineStandIns,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let state = Rc::new(RefCell::new(world));
    // Distinct sinks per layer: the stand-in Space events must land in their
    // own `standin-space` reporter, never in the engine's.
    let engine_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::Engine);
    let desktop_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::Desktop);
    let standin_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::StandinSpace);
    let host = EngineHost::new(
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
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: engine_diagnostics,
            desktop_diagnostics,
            standin_diagnostics: standin_diagnostics.clone(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );
    (host, state, standin_diagnostics)
}

/// Window 1 is too large for its container, so it is a snapshot proxy whose
/// stand-in the scripted desktop pins to `pinned_space`. Window 2 fills its
/// container normally.
pub(crate) fn proxied_window_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        limits: HashMap::from([
            (
                WindowId(1),
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
            (standin_window_number(WindowId(1)), vec![pinned_space]),
        ]),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

pub(crate) fn standin_space_events(diagnostics: &TestDiagnostics) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message.starts_with("stand-in Space"))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// stand-in rect convergence (standin-space/02)
// ---------------------------------------------------------------------------

/// The layout rect the proxy was first presented with. Rect convergence uses
/// this cached `interaction_rect`, never a live read of the real window.
pub(crate) fn expected_standin_rect(standins: &RecordingEngineStandIns) -> DomainRect {
    standins.presentations.borrow()[0].1
}

pub(crate) fn standin_rect_events(diagnostics: &TestDiagnostics) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message.starts_with("stand-in rect"))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Focus adoption only follows Visible Spaces (space-activation/04)
// ---------------------------------------------------------------------------

/// A host where Space 7 is the only visible Space, but AX focus sits on
/// window 2, which the engine knows lives in the hidden Space 8.
pub(crate) fn host_with_ax_focus_in_a_hidden_space() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Both windows start in Space 7. Move window 2 into the known but hidden
    // Space 8 so the engine's tree for Space 8 owns it.
    host.engine.set_focused_window(Some(WindowId(2)));
    let moved =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);
    assert_eq!(moved, spool_domain::ContainerMoveOutcome::Moved);
    // AX focus now lands on the window that lives in the hidden Space.
    world.borrow_mut().focused_window = Some(WindowId(2));
    (host, world, diagnostics)
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 01)
// ---------------------------------------------------------------------------

pub(crate) fn all_controls_enabled() -> StandInControlCapabilities {
    StandInControlCapabilities {
        close: spool_domain::ControlAvailability::available(),
        minimize: spool_domain::ControlAvailability::available(),
        fullscreen: spool_domain::ControlAvailability::available(),
        is_full_screen: false,
    }
}

/// A host with one presented stand-in at `(0, 0, 400, 300)`, a single display,
/// and injected capabilities. The pointer starts outside everything.
pub(crate) fn host_with_control_standin(
    config: LayoutConfig,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    TestDiagnostics,
) {
    let standins = RecordingEngineStandIns::default();
    let mut observer = standins.clone();
    let (host, world, diagnostics) = host_with_state_and_config(
        config,
        Box::new(standins),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    observer.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    prepare_control_world(&world);
    (host, world, observer, diagnostics)
}

/// The display, z-order and capability facts a control hover needs. Shared by
/// the recording stand-ins and by the production wrapper wired below.
pub(crate) fn prepare_control_world(world: &Rc<RefCell<TestWorld>>) {
    let mut world = world.borrow_mut();
    world.displays = vec![DisplayInfo {
        id: DisplayId("test-display".into()),
        frame: DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Test Display".into(),
        is_active: true,
    }];
    world.hit_test_order = vec![hit_test_window(
        standin_window_number(WindowId(1)),
        WindowLayer::Normal,
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        true,
    )];
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
}
