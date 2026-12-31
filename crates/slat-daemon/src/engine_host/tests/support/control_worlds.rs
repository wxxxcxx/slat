//! Stand-in control fixtures: the presented control stand-in, the control
//! cluster geometry, and the green control's menu.

use super::*;
use slat_platform_api::legacy::LogicalWindowId;

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 01)
// ---------------------------------------------------------------------------

pub(crate) fn all_controls_enabled() -> StandInControlCapabilities {
    StandInControlCapabilities {
        close: slat_platform_api::legacy::ControlAvailability::available(),
        minimize: slat_platform_api::legacy::ControlAvailability::available(),
        fullscreen: slat_platform_api::legacy::ControlAvailability::available(),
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
    let observer = standins.clone();
    let (mut host, world, diagnostics) = host_with_state_and_config(
        config,
        standins.into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.standins.present(
        LogicalWindowId(1),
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
        standin_window_number(LogicalWindowId(1)),
        WindowLayer::Normal,
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        true,
    )];
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
}

pub(crate) fn control_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    TestDiagnostics,
) {
    host_with_control_standin(LayoutConfig::default())
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 02: the minimize control minimizes the real window)
// ---------------------------------------------------------------------------

/// Centre of the minimize control, derived from the same layout the engine
/// hit-tests so a presentation-spec change cannot aim the test at a neighbour.
pub(crate) fn minimize_control_center() -> Point {
    let layout = slat_platform_macos::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &slat_platform_api::legacy::StandInControlsPresentationSpec::default(),
    )
    .expect("the fixture stand-in fits the cluster");
    let button = layout
        .button(StandInControl::Minimize)
        .expect("the cluster lays out the minimize control");
    Point::new(
        button.origin.x + button.size.width / 2.0,
        button.origin.y + button.size.height / 2.0,
    )
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 03: the green control)
// ---------------------------------------------------------------------------

/// Centre of one control, derived from the same layout the engine hit-tests.
fn control_center(control: StandInControl) -> Point {
    let layout = slat_platform_macos::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &slat_platform_api::legacy::StandInControlsPresentationSpec::default(),
    )
    .expect("the fixture stand-in fits the cluster");
    let button = layout
        .button(control)
        .expect("the cluster lays out the control");
    Point::new(
        button.origin.x + button.size.width / 2.0,
        button.origin.y + button.size.height / 2.0,
    )
}

pub(crate) fn fullscreen_control_center() -> Point {
    control_center(StandInControl::Fullscreen)
}

pub(crate) fn close_control_center() -> Point {
    control_center(StandInControl::Close)
}
