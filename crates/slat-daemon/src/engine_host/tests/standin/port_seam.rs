//! Seam tests: `EngineHost` is driven through the semantic `StandInHostPort`
//! trait, not the concrete daemon `StandInHost`.

use super::super::*;
use crate::standin_host::StandInHost;
use slat_platform_api::legacy::LogicalWindowId;
use slat_platform_api::{StandInContent, StandInHostPort};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Default)]
struct RecordingPort {
    events: Rc<RefCell<Vec<&'static str>>>,
}

impl RecordingPort {
    fn note(&self, event: &'static str) {
        self.events.borrow_mut().push(event);
    }
}

impl StandInHostPort for RecordingPort {
    fn present(&mut self, _stand_in: LogicalWindowId, _rect: Rect, _content: StandInContent) {}

    fn dismiss(&mut self, _stand_in: LogicalWindowId) {}

    fn start(&mut self) {
        self.note("start");
    }

    fn stop(&mut self) {
        self.note("stop");
    }

    fn advance(&mut self, _now: Instant) {
        self.note("advance");
    }

    fn refresh_snapshots_if_due(&mut self, _now: Instant) {
        self.note("refresh_snapshots");
    }

    fn drain_events(&mut self) {
        self.note("drain_events");
    }
}

fn host_with_port<S: StandInHostPort + 'static>(
    port: S,
) -> EngineHost<TestDesktop, TestWriter, TestDiagnostics, S> {
    let state = Rc::new(RefCell::new(TestWorld::default()));
    let diagnostics = TestDiagnostics::default();
    EngineHost::new(
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: diagnostics.clone(),
            desktop_diagnostics: diagnostics,
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                port,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                )),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    )
}

#[test]
fn engine_host_drives_a_standin_host_port_implementation_through_the_trait() {
    let port = RecordingPort::default();
    let events = port.events.clone();
    let mut host = host_with_port(port);

    host.start();
    host.on_tick();

    let events = events.borrow();
    assert!(
        events.contains(&"start"),
        "startup must drive the port: {events:?}"
    );
    assert!(
        events.contains(&"advance"),
        "a tick must advance the port: {events:?}"
    );
    assert!(
        events.contains(&"drain_events"),
        "a tick must drain the port's events: {events:?}"
    );
}

#[test]
fn daemon_standin_host_implements_the_port() {
    fn assert_port<S: StandInHostPort>() {}
    assert_port::<StandInHost>();
}
