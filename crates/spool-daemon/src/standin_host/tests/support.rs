use super::super::{ManagedStandIns, SnapshotRuntime};
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ProxyFacts, ProxyInventory, Rect,
    SnapshotTarget, StandIn, StandInContent, StandInControlsPresentation, StandInMode,
    StandInPresenter, WindowId, WindowScreenshot, WindowWriteError, WindowWriting, WriteIntent,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Records what the wrapper diagnoses. Suppressed resize parking is a
/// `standin-space` decision, so its evidence lands here.
#[derive(Default)]
pub(super) struct RecordingDiagnostics(pub(super) Rc<RefCell<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for RecordingDiagnostics {
    fn category(&self) -> spool_domain::DiagnosticCategory {
        spool_domain::DiagnosticCategory::StandinSpace
    }

    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        level != DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.borrow_mut().push(event);
    }
}

/// Build the wrapper with scripted facts that never decide a landing:
/// these tests exercise presentation bookkeeping, not `settle`.
pub(super) fn managed(
    presenter: Box<dyn StandInPresenter>,
    snapshots: Box<dyn SnapshotRuntime>,
    writer: Box<dyn WindowWriting>,
) -> ManagedStandIns {
    managed_with_diagnostics(
        presenter,
        snapshots,
        writer,
        Box::new(RecordingDiagnostics::default()),
    )
}

pub(super) fn managed_with_diagnostics(
    presenter: Box<dyn StandInPresenter>,
    snapshots: Box<dyn SnapshotRuntime>,
    writer: Box<dyn WindowWriting>,
    diagnostics: Box<dyn DiagnosticsReporting>,
) -> ManagedStandIns {
    ManagedStandIns::new(
        presenter,
        snapshots,
        writer,
        Box::new(spool_testkit::ScriptedDesktop::default()),
        Box::new(spool_testkit::ScriptedDesktop::default()),
        diagnostics,
        500,
    )
}

#[derive(Default)]
pub(super) struct Presenter {
    pub(super) events: Rc<RefCell<Vec<(WindowId, StandInContent)>>>,
    /// The rect of every present, in order: a Ready arriving during an
    /// AppKit flight must present at the flight's endpoint, not at the
    /// stale pre-flight rect.
    pub(super) rects: Rc<RefCell<Vec<(WindowId, Rect)>>>,
    pub(super) dismissed: Rc<RefCell<Vec<WindowId>>>,
    pub(super) faded: Rc<RefCell<Vec<(WindowId, u64)>>>,
    /// Windows whose platform proxy was destroyed (wrong-Space rebuild or
    /// leaving management), as opposed to merely hidden by `dismiss`.
    pub(super) retired: Rc<RefCell<Vec<WindowId>>>,
    pub(super) controls_visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    pub(super) controls: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
    pub(super) modes: Rc<RefCell<Vec<(WindowId, StandInMode)>>>,
    /// Resident proxies with their presence. `dismiss` keeps the entry and
    /// clears presence, which is the `settle(Hide)` shape the resident
    /// proxy model needs (ADR-0038 §5).
    pub(super) proxies: Rc<RefCell<BTreeMap<WindowId, bool>>>,
}

impl StandInPresenter for Presenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.events
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), content));
        self.rects
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), rect));
        self.proxies
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), true);
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        Some(LogicalWindowId(stand_in.0 + 1_000))
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.modes
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), mode));
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.dismissed
            .borrow_mut()
            .push(legacy_logical_to_surface(stand_in));
        self.proxies
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), false);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.faded
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), duration_ms));
        self.dismiss(stand_in);
    }

    fn retire(&mut self, stand_in: StandIn) {
        self.retired
            .borrow_mut()
            .push(legacy_logical_to_surface(stand_in));
        self.proxies
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.controls_visibility
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.controls
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), controls));
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        let proxies: Vec<ProxyFacts> = self
            .proxies
            .borrow()
            .iter()
            .map(|(window_id, shown)| ProxyFacts {
                window_id: legacy_surface_to_logical(*window_id),
                shown: *shown,
                window_number: shown
                    .then(|| legacy_surface_to_logical(WindowId(window_id.0 + 1_000))),
            })
            .collect();
        ProxyInventory {
            resident: proxies.len(),
            shown: proxies.iter().filter(|proxy| proxy.shown).count(),
            proxies,
        }
    }
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }
}

pub(super) type RecordedResizeResult = (WindowId, u64, ResizeCompletion);

#[derive(Default)]
pub(super) struct Runtime {
    pub(super) events: RefCell<Vec<SnapshotWorkerEvent>>,
    pub(super) registrations: RefCell<Vec<(WindowId, u64)>>,
    pub(super) unregistered: RefCell<Vec<WindowId>>,
    pub(super) resize_results: RefCell<Vec<RecordedResizeResult>>,
    pub(super) immediate_captures: RefCell<BTreeMap<WindowId, spool_domain::WindowScreenshot>>,
    pub(super) immediate_capture_calls: RefCell<Vec<WindowId>>,
}

impl SnapshotRuntime for Rc<RefCell<Runtime>> {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, window_id: WindowId, generation: u64, _target: SnapshotTarget) {
        self.borrow_mut()
            .registrations
            .borrow_mut()
            .push((window_id, generation));
    }
    fn unregister(&self, window_id: WindowId) {
        self.borrow_mut().unregistered.borrow_mut().push(window_id);
    }
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        self.borrow_mut()
            .resize_results
            .borrow_mut()
            .push((window_id, generation, completion));
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        std::mem::take(&mut *self.borrow().events.borrow_mut())
    }
    fn capture_immediate(&self, window_id: WindowId) -> Option<spool_domain::WindowScreenshot> {
        self.borrow()
            .immediate_capture_calls
            .borrow_mut()
            .push(window_id);
        self.borrow()
            .immediate_captures
            .borrow()
            .get(&window_id)
            .cloned()
    }
}

#[derive(Clone, Default)]
pub(super) struct RecordingWriter {
    pub(super) writes: Rc<RefCell<Vec<(std::thread::ThreadId, WindowId, Rect)>>>,
}

impl WindowWriting for RecordingWriter {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.writes
            .borrow_mut()
            .push((std::thread::current().id(), window_id, intent.frame));
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

pub(super) fn screenshot(byte: u8) -> WindowScreenshot {
    WindowScreenshot {
        data: vec![byte],
        pixel_width: 100,
        pixel_height: 50,
        decoded_rgba: None,
    }
}
