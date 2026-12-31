//! Stand-in Space and rect-convergence worlds, plus their diagnostic
//! readers.

use super::*;
use slat_platform_api::legacy::LogicalWindowId;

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
        TestDiagnostics::with_category(slat_platform_api::legacy::DiagnosticCategory::Engine);
    let desktop_diagnostics =
        TestDiagnostics::with_category(slat_platform_api::legacy::DiagnosticCategory::Desktop);
    let standin_diagnostics =
        TestDiagnostics::with_category(slat_platform_api::legacy::DiagnosticCategory::StandinSpace);
    let standins = StandInHost::from(standins)
        .with_writer(TestWriter(state.clone()))
        .with_window_reading(TestDesktop(state.clone()))
        .with_display_reading(TestDesktop(state.clone()))
        .with_diagnostics(standin_diagnostics.clone());
    let host = EngineHost::new(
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
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: engine_diagnostics,
            desktop_diagnostics,
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                standins,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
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
            (
                standin_window_number(LogicalWindowId(1)),
                vec![pinned_space],
            ),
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
