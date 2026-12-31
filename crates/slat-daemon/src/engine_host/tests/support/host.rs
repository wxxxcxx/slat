use super::*;

pub(crate) fn live_window(id: WindowId) -> LiveWindow {
    LiveWindow {
        window: Window {
            id,
            pid: ProcessId(9),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        },
        frame: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        title: Some("Synthetic".into()),
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}

/// One entry of the injected WindowServer hit-test order.
///
/// `own` marks a window of Slat's own process, which is the process the fake
/// stand-ins belong to; every other window belongs to a synthetic application.
/// Dialogs and overlays opt into layers and alpha through the same record.
pub(crate) fn hit_test_window(id: WindowId, layer: WindowLayer, bounds: Rect, own: bool) -> Window {
    Window {
        id,
        pid: ProcessId(if own { 999 } else { 9 }),
        app_name: Some("Synthetic".into()),
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(bounds),
    }
}

pub(crate) fn host_with_state() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_stand_ins(TestStandIns::default().into())
}

pub(crate) fn host_with_state_and_stand_ins(
    stand_ins: StandInHost,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_components(stand_ins, Box::new(TestInteraction))
}

pub(crate) fn host_with_state_components(
    stand_ins: StandInHost,
    interaction: Box<dyn InteractionPresenting>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_components_and_stage_manager(
        stand_ins,
        interaction,
        Box::new(FakeStageManager::default()),
    )
}

pub(crate) fn host_with_state_components_and_stage_manager(
    stand_ins: StandInHost,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_config(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            // The Floating overlay owns drag outlines; drag backdrop surfaces
            // exist only when a background tint is configured.
            backdrop: slat_platform_api::legacy::BackdropConfig {
                drag_source: slat_platform_api::legacy::BackdropStateConfig {
                    background: slat_platform_api::legacy::BackdropColor::Rgba(1, 2, 3, 255),
                    border: slat_platform_api::legacy::BackdropColor::None,
                },
                drag_target: slat_platform_api::legacy::BackdropStateConfig {
                    background: slat_platform_api::legacy::BackdropColor::Rgba(4, 5, 6, 255),
                    border: slat_platform_api::legacy::BackdropColor::None,
                },
                drag_target_active: slat_platform_api::legacy::BackdropStateConfig {
                    background: slat_platform_api::legacy::BackdropColor::Rgba(7, 8, 9, 255),
                    border: slat_platform_api::legacy::BackdropColor::None,
                },
                ..slat_platform_api::legacy::BackdropConfig::default()
            },
            // Existing assertions describe the instant layout baseline; the
            // transition timeline has its own dedicated tests (ticket 02).
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        stand_ins,
        interaction,
        stage_manager,
    )
}

pub(crate) fn host_with_state_and_config(
    config: LayoutConfig,
    stand_ins: StandInHost,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics, _) = host_with_state_and_config_and_observer(
        config,
        stand_ins,
        interaction,
        stage_manager,
        TestObserver::default(),
    );
    (host, world, diagnostics)
}

fn fresh_test_world() -> Rc<RefCell<TestWorld>> {
    Rc::new(RefCell::new(TestWorld {
        live_focus_reads: 0,
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        limits: HashMap::from([
            (WindowId(1), WindowLimits::unconstrained()),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        window_limits_availability: slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
        frames: HashMap::new(),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_space_move: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        displays_reads: Cell::new(0),
        hit_test_order_reads: Cell::new(0),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        display_refresh_rate_hz: None,
        window_server_unreadable: BTreeSet::new(),
        window_server_dead: BTreeSet::new(),
        write_axes: Vec::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_state_fullscreen: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        fullscreen_exits: Vec::new(),
        fullscreen_on_failed_write: None,
        reject_presses_for: None,
        closed: Vec::new(),
        frontmost_application: None,
        fail_frontmost_application: false,
        terminated_pids: Vec::new(),
        reject_terminate: false,
        events: Rc::new(RefCell::new(Vec::new())),
        space_lifecycle_requests: Vec::new(),
        create_space_outcome: None,
        destroy_space_outcome: None,
        move_space_outcome: None,
        off_space_facts: HashMap::new(),
        fail_off_space_for: BTreeSet::new(),
        off_space_reads: Vec::new(),
        write_intents: Vec::new(),
    }))
}

pub(crate) fn host_with_engine_writes() -> (
    EngineHost<TestDesktop, crate::engine_host::EngineWindowWriter<TestWriter>, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let state = fresh_test_world();
    let diagnostics = TestDiagnostics::default();
    let stand_ins: StandInHost = TestStandIns::default().into();
    let mut stand_ins = stand_ins;
    stand_ins.wire_observation_ports(TestDesktop(state.clone()), TestDesktop(state.clone()));
    let stand_ins = stand_ins.wire_default_test_ports(
        TestWriter(state.clone()),
        TestDesktop(state.clone()),
        TestDesktop(state.clone()),
        diagnostics.clone(),
    );
    let config = LayoutConfig {
        space_padding: slat_platform_api::legacy::LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        backdrop: slat_platform_api::legacy::BackdropConfig {
            drag_source: slat_platform_api::legacy::BackdropStateConfig {
                background: slat_platform_api::legacy::BackdropColor::Rgba(1, 2, 3, 255),
                border: slat_platform_api::legacy::BackdropColor::None,
            },
            drag_target: slat_platform_api::legacy::BackdropStateConfig {
                background: slat_platform_api::legacy::BackdropColor::Rgba(4, 5, 6, 255),
                border: slat_platform_api::legacy::BackdropColor::None,
            },
            drag_target_active: slat_platform_api::legacy::BackdropStateConfig {
                background: slat_platform_api::legacy::BackdropColor::Rgba(7, 8, 9, 255),
                border: slat_platform_api::legacy::BackdropColor::None,
            },
            ..slat_platform_api::legacy::BackdropConfig::default()
        },
        layout_transition_animation: false,
        ..LayoutConfig::default()
    };
    let platform = crate::engine_host::platform::host_platform(
        TestDesktop(state.clone()),
        TestWriter(state.clone()),
    );
    let host: EngineHost<
        TestDesktop,
        crate::engine_host::EngineWindowWriter<TestWriter>,
        TestDiagnostics,
    > = EngineHost::new_with_platform(
        config,
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: diagnostics.clone(),
            desktop_diagnostics: diagnostics.clone(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                )),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
        platform,
    )
    .with_bg_worker(Box::new(
        crate::engine_host::space::bg_worker::InlineBgSpaceWorker::new(
            TestDesktop(state.clone()),
            TestWriter(state.clone()),
        ),
    ));
    (host, state, diagnostics)
}

pub(crate) fn host_with_state_and_config_and_observer(
    config: LayoutConfig,
    stand_ins: StandInHost,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
    observer: TestObserver,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
    TestObserver,
) {
    let state = fresh_test_world();
    let diagnostics = TestDiagnostics::default();
    let observer_handle = observer.clone();
    let mut stand_ins = stand_ins;
    stand_ins.wire_observation_ports(TestDesktop(state.clone()), TestDesktop(state.clone()));
    let stand_ins = stand_ins.wire_default_test_ports(
        TestWriter(state.clone()),
        TestDesktop(state.clone()),
        TestDesktop(state.clone()),
        diagnostics.clone(),
    );
    let host = EngineHost::new(
        config,
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: diagnostics.clone(),
            desktop_diagnostics: diagnostics.clone(),
            observer: Box::new(observer),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager,
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    interaction,
                )),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    )
    .with_bg_worker(Box::new(
        crate::engine_host::space::bg_worker::InlineBgSpaceWorker::new(
            TestDesktop(state.clone()),
            TestWriter(state.clone()),
        ),
    ));
    (host, state, diagnostics, observer_handle)
}

pub(crate) fn host() -> EngineHost<TestDesktop, TestWriter, TestDiagnostics> {
    host_with_state().0
}

/// Whether any presentation of the recorded run contained a drag surface.
pub(crate) fn presented_drag_state(world: &Rc<RefCell<TestWorld>>) -> bool {
    world
        .borrow()
        .backdrop
        .iter()
        .flatten()
        .flatten()
        .any(|surface| surface.state.is_drag())
}

pub(crate) fn presented_drag_state_of(
    world: &Rc<RefCell<TestWorld>>,
    state: BackdropState,
) -> bool {
    world
        .borrow()
        .backdrop
        .iter()
        .flatten()
        .flatten()
        .any(|surface| surface.state == state)
}

/// The surfaces of the most recent presentation.
pub(crate) fn last_backdrop_surfaces(world: &Rc<RefCell<TestWorld>>) -> Vec<BackdropSurface> {
    world
        .borrow()
        .backdrop
        .last()
        .cloned()
        .flatten()
        .unwrap_or_default()
}

/// Whether the most recent presentation still carries a drag surface.
pub(crate) fn last_backdrop_has_drag_state(world: &Rc<RefCell<TestWorld>>) -> bool {
    last_backdrop_surfaces(world)
        .iter()
        .any(|surface| surface.state.is_drag())
}
