//! Main-thread owner of stand-in windows and background snapshot generations.

use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent, ThreadedSnapshotWorker};
use spool_domain::{
    Capture, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, ProxyInventory, Rect,
    SnapshotTarget, StandIn, StandInContent, StandInControlsPresentation, StandInLanding,
    StandInLandingFacts, StandInPresenter, StandInWrite, WindowId, WindowReading, WindowWriting,
    stand_in_landing,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) trait SnapshotRuntime {
    fn start(&mut self);
    fn stop(&mut self);
    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget);
    fn unregister(&self, window_id: WindowId);
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion);
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent>;
}

impl<D, C, G> SnapshotRuntime for ThreadedSnapshotWorker<D, C, G>
where
    D: WindowReading + Clone + Send + 'static,
    C: Capture + Clone + Send + 'static,
    G: DiagnosticsReporting + Clone + Send + 'static,
{
    fn start(&mut self) {
        ThreadedSnapshotWorker::start(self);
    }

    fn stop(&mut self) {
        ThreadedSnapshotWorker::stop(self);
    }

    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget) {
        ThreadedSnapshotWorker::register(self, window_id, generation, target);
    }

    fn unregister(&self, window_id: WindowId) {
        ThreadedSnapshotWorker::unregister(self, window_id);
    }

    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        ThreadedSnapshotWorker::resize_completed(self, window_id, generation, completion);
    }

    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        ThreadedSnapshotWorker::drain_events(self)
    }
}

pub(crate) trait EngineStandIns: StandInPresenter {
    fn start(&mut self);
    fn stop(&mut self);
    fn drain_events(&mut self);
    fn dismiss_all(&mut self);
    /// Settle a finished presentation from live facts (ADR-0038 §5).
    ///
    /// `Hide` withdraws the cover; `KeepShown` leaves it up because the real
    /// window cannot be shown at the target (or that cannot be proven). The
    /// returned landing lets the caller retry a `KeepShown` on a later pass.
    /// Presenters without fact ports fall back to dismissal.
    fn settle(&mut self, window_id: WindowId, _write: StandInWrite) -> StandInLanding {
        self.dismiss(window_id);
        StandInLanding::Hide
    }
    /// Destroy the platform proxy windows after the shutdown pass has hidden
    /// them. Pause/Stage Manager paths keep using `dismiss_all` (hide only).
    fn retire_all(&mut self) {}
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>);
    fn set_visible_windows(&mut self, _visible: &BTreeSet<WindowId>) {}
    fn stand_in_at(&self, _point: spool_domain::Point) -> Option<WindowId> {
        None
    }
    /// The presented rect of one stand-in, used for control layout and reveal.
    fn stand_in_rect(&self, _window_id: WindowId) -> Option<Rect> {
        None
    }
    /// The Spool-owned platform window number for one presented stand-in, for
    /// the z-order guard before dispatching a control action.
    fn standin_window_number(&self, _window_id: WindowId) -> Option<WindowId> {
        None
    }
    /// Every presented stand-in, so capability probing can visit them.
    fn presented_windows(&self) -> Vec<WindowId> {
        Vec::new()
    }
    /// Suppress presenting this window's stand-in while a control action is in
    /// its grace period: the real window was just revealed above it.
    fn set_control_grace(&mut self, _windows: &BTreeSet<WindowId>) {}
    /// Suppress the aspect-drift `ResizeRequest` → real-window parking linkage
    /// for these windows while a Split Handle drag covers them (ADR-0040): the
    /// drag stand-in's per-tick rect drift must not park or write the real
    /// window mid-gesture. Passing an empty set restores the linkage.
    fn set_resize_parking_suppressed(&mut self, _windows: &BTreeSet<WindowId>) {}
    /// The same suppression for windows in an active layout animation
    /// (ADR-0041, ADR-0044): a window whose stand-in is being animated by
    /// AppKit (or drifted by the legacy timeline, ticket 04 retires it) must
    /// not have its parked-offscreen real window parked again mid-animation.
    /// The condition this set represents was "timeline advancing" and is now
    /// "AppKit animation in flight". The two sets are
    /// independent owners — ending one presentation never lifts the other's
    /// suppression. Passing an empty set restores the linkage.
    fn set_transition_resize_parking_suppressed(&mut self, _windows: &BTreeSet<WindowId>) {}
    /// Every presented stand-in as `(engine window id, Spool-owned platform
    /// window number)`. Space reconciliation reads the platform window's actual
    /// Spaces from this number; stand-ins without a platform window are absent.
    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        Vec::new()
    }
    /// The content a presented stand-in currently shows, captured before
    /// `dismiss` clears the screenshot cache.
    fn standin_content(&self, _window_id: WindowId) -> Option<StandInContent> {
        None
    }
    /// The snapshot target registered for a presented stand-in, so a rebuild
    /// can resume background capture.
    fn standin_snapshot_target(&self, _window_id: WindowId) -> Option<SnapshotTarget> {
        None
    }
    /// The frame of the Spool-owned platform window for one presented stand-in.
    /// Rect mismatch convergence (standin-space/02) reads this; Space
    /// reconciliation itself needs only the window number.
    #[allow(dead_code)]
    fn standin_window_frame(&self, _window_id: WindowId) -> Option<Rect> {
        None
    }
    /// Every resident proxy, shown or hidden, with its presence and platform
    /// window number. This is the diagnostic counterpart of
    /// `presented_windows`: a hidden proxy is counted here and appears nowhere
    /// in `presented_*` (ADR-0038 §5).
    #[allow(dead_code)]
    fn proxy_inventory(&self) -> ProxyInventory {
        ProxyInventory::default()
    }
}

pub(crate) struct ManagedStandIns {
    presenter: Box<dyn StandInPresenter>,
    snapshots: Box<dyn SnapshotRuntime>,
    writer: Box<dyn WindowWriting>,
    /// Live window facts for the landing decision (`settle`). Read failures
    /// keep the cover up, so no fact is ever inferred from absence.
    window_reading: Box<dyn WindowReading>,
    /// Display and Space facts for the landing decision.
    display_reading: Box<dyn DisplayAndSpaceReading>,
    presented_rects: BTreeMap<WindowId, Rect>,
    snapshot_targets: BTreeMap<WindowId, (u64, SnapshotTarget)>,
    active_worker_targets: BTreeSet<WindowId>,
    visible_windows: BTreeSet<WindowId>,
    last_screenshots: BTreeMap<WindowId, spool_domain::WindowScreenshot>,
    next_generation: u64,
    /// Windows whose stand-in must not order front while a control action's
    /// grace period is open. Their rects and screenshots are still tracked so
    /// the cover reappears unchanged if the action fails.
    control_grace: BTreeSet<WindowId>,
    /// Windows whose real window must not be parked while a Split Handle drag
    /// covers them (ADR-0040): the drag stand-in's per-tick rect drift would
    /// otherwise trigger the aspect-drift `ResizeRequest` parking mid-gesture.
    resize_parking_suppressed: BTreeSet<WindowId>,
    /// The same suppression for windows a layout transition animates
    /// (ADR-0041): the timeline's per-tick drift must not park the parked
    /// real window mid-animation. A separate owner from the drag set.
    transition_resize_parking_suppressed: BTreeSet<WindowId>,
    /// The `standin-space` diagnostic sink for suppressed parking and other
    /// presentation decisions this wrapper makes on the engine's behalf.
    diagnostics: Box<dyn DiagnosticsReporting>,
}

impl ManagedStandIns {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        presenter: Box<dyn StandInPresenter>,
        snapshots: Box<dyn SnapshotRuntime>,
        writer: Box<dyn WindowWriting>,
        window_reading: Box<dyn WindowReading>,
        display_reading: Box<dyn DisplayAndSpaceReading>,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Self {
        Self {
            presenter,
            snapshots,
            writer,
            window_reading,
            display_reading,
            presented_rects: BTreeMap::new(),
            snapshot_targets: BTreeMap::new(),
            active_worker_targets: BTreeSet::new(),
            visible_windows: BTreeSet::new(),
            last_screenshots: BTreeMap::new(),
            next_generation: 0,
            control_grace: BTreeSet::new(),
            resize_parking_suppressed: BTreeSet::new(),
            transition_resize_parking_suppressed: BTreeSet::new(),
            diagnostics,
        }
    }

    fn next_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    /// Drop every fact this wrapper keeps about one presentation. Returns
    /// whether a stand-in was actually presented and therefore needs the
    /// presenter to take it off screen.
    ///
    /// Shared by `dismiss` (the object is gone, moved Space, paused or shut
    /// down) and `settle`'s `Hide` branch (the real window is provably there).
    fn forget_presentation(&mut self, stand_in: StandIn) -> bool {
        self.unregister_snapshot(stand_in);
        self.last_screenshots.remove(&stand_in);
        self.visible_windows.remove(&stand_in);
        self.control_grace.remove(&stand_in);
        self.presented_rects.remove(&stand_in).is_some()
    }

    #[cfg(test)]
    fn generation_for(&self, window_id: WindowId) -> Option<u64> {
        self.snapshot_targets
            .get(&window_id)
            .map(|(generation, _)| *generation)
    }
}

impl StandInPresenter for ManagedStandIns {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.visible_windows.insert(stand_in);
        let already_presented = self.presented_rects.insert(stand_in, rect).is_some();
        let effective_content = match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                self.last_screenshots.insert(stand_in, screenshot.clone());
                StandInContent::Snapshot(Some(screenshot))
            }
            StandInContent::Snapshot(None) if !already_presented => {
                StandInContent::Snapshot(self.last_screenshots.get(&stand_in).cloned())
            }
            other => other,
        };
        if !self.control_grace.contains(&stand_in) {
            self.presenter.present(stand_in, rect, effective_content);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        if self.forget_presentation(stand_in) {
            self.presenter.dismiss(stand_in);
        }
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.visible_windows.insert(stand_in);
        if self
            .snapshot_targets
            .get(&stand_in)
            .is_some_and(|(_, existing)| *existing == target)
            && self.active_worker_targets.contains(&stand_in)
        {
            return;
        }
        let generation = self.next_generation();
        self.snapshot_targets.insert(stand_in, (generation, target));
        self.active_worker_targets.insert(stand_in);
        self.snapshots.register(stand_in, generation, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        if self.snapshot_targets.remove(&stand_in).is_some() {
            self.next_generation();
            if self.active_worker_targets.remove(&stand_in) {
                self.snapshots.unregister(stand_in);
            }
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        if self.presented_rects.contains_key(&stand_in) {
            let _ = self.writer.raise(stand_in);
        }
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.presenter.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presenter.present_controls(stand_in, controls);
    }

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<spool_domain::StandInControlMenuPresentation>,
    ) {
        self.presenter.present_control_menu(stand_in, menu);
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
        self.presenter.stand_in_window_number(stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.presenter.stand_in_window_frame(stand_in)
    }

    fn animate_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect, duration_ms: u64) -> bool {
        self.presenter
            .animate_stand_in_frame(stand_in, rect, duration_ms)
    }

    fn cancel_stand_in_animation(&mut self, stand_in: StandIn) {
        self.presenter.cancel_stand_in_animation(stand_in);
    }

    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        self.presenter.drain_completed_stand_in_animations()
    }
}

impl EngineStandIns for ManagedStandIns {
    fn start(&mut self) {
        self.snapshots.start();
    }

    fn stop(&mut self) {
        self.snapshots.stop();
        self.presented_rects.clear();
        self.snapshot_targets.clear();
        self.active_worker_targets.clear();
        self.visible_windows.clear();
        self.last_screenshots.clear();
        self.control_grace.clear();
        self.resize_parking_suppressed.clear();
        self.transition_resize_parking_suppressed.clear();
    }

    fn drain_events(&mut self) {
        for event in self.snapshots.drain_events() {
            let window_id = event.window_id();
            let Some((generation, _)) = self.snapshot_targets.get(&window_id) else {
                continue;
            };
            if *generation != event.generation() {
                continue;
            }
            if !self.visible_windows.contains(&window_id) {
                continue;
            }
            if let SnapshotWorkerEvent::ResizeRequest { frame, .. } = event {
                if self.resize_parking_suppressed.contains(&window_id)
                    || self
                        .transition_resize_parking_suppressed
                        .contains(&window_id)
                {
                    // An active presentation owns this window's frame: parking
                    // the real window now would write behind a drag the user
                    // holds (ADR-0040) or behind a transition timeline animat-
                    // ing its stand-in (ADR-0041). The request stays open — the
                    // worker keeps the old ratio and asks again on the next
                    // refresh — so the linkage resumes from live facts once the
                    // presentation ends.
                    let (reason, message) = if self.resize_parking_suppressed.contains(&window_id) {
                        (
                            "splitHandleDrag",
                            "stand-in resize parking suppressed during split handle drag",
                        )
                    } else {
                        (
                            "layoutTransition",
                            "stand-in resize parking suppressed during layout transition",
                        )
                    };
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), reason.into());
                    self.diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        message,
                        fields,
                        BTreeMap::new(),
                    ));
                    self.snapshots.resize_completed(
                        window_id,
                        *generation,
                        ResizeCompletion::Deferred,
                    );
                    continue;
                }
                let completion = if self.control_grace.contains(&window_id) {
                    // A control action owns this window's frame until its
                    // grace period ends; parking it would undo a reveal. The
                    // request stays open: the worker keeps the old ratio and
                    // asks again on the next refresh.
                    ResizeCompletion::Deferred
                } else {
                    match self.writer.park_interactive(window_id, frame) {
                        Ok(()) => ResizeCompletion::Completed,
                        Err(error) => ResizeCompletion::Refused(error.to_string()),
                    }
                };
                self.snapshots
                    .resize_completed(window_id, *generation, completion);
                continue;
            }
            let Some(rect) = self.presented_rects.get(&window_id).copied() else {
                continue;
            };
            match event {
                SnapshotWorkerEvent::ResizeRequest { .. } => unreachable!(),
                SnapshotWorkerEvent::Ready { screenshot, .. } => {
                    self.last_screenshots.insert(window_id, screenshot.clone());
                    self.presenter.present(
                        window_id,
                        rect,
                        StandInContent::Snapshot(Some(screenshot)),
                    );
                }
                SnapshotWorkerEvent::PermissionDenied { .. }
                | SnapshotWorkerEvent::Unavailable { .. } => {
                    // A denied or failed capture is "no new snapshot", not a
                    // separate render state: keep the previous frame if there
                    // is one and otherwise leave the backdrop plus badge.
                    self.presenter
                        .present(window_id, rect, StandInContent::Snapshot(None));
                }
            }
        }
    }

    fn settle(&mut self, window_id: WindowId, write: StandInWrite) -> StandInLanding {
        // Nothing is on screen to settle; treat it as already hidden so a
        // caller retrying a pending cover drops it from its retry list.
        let Some(rect) = self.presented_rects.get(&window_id).copied() else {
            return StandInLanding::Hide;
        };
        let live = self.window_reading.live_window(window_id).ok().flatten();
        let window_spaces = match self.display_reading.spaces_of_window(window_id) {
            Ok(Some(spaces)) => Some(spaces),
            Ok(None) | Err(_) => None,
        };
        let displays = self.display_reading.displays().ok();
        let landing = stand_in_landing(&StandInLandingFacts {
            live: live.as_ref(),
            target: rect,
            window_spaces: window_spaces.as_deref(),
            displays: displays.as_deref(),
            write,
        });
        if landing == StandInLanding::Hide {
            self.forget_presentation(window_id);
        }
        self.presenter.settle(window_id, landing);
        landing
    }

    fn dismiss_all(&mut self) {
        let ids = self.presented_rects.keys().copied().collect::<Vec<_>>();
        for window_id in ids {
            self.dismiss(window_id);
        }
        self.snapshot_targets.clear();
        self.active_worker_targets.clear();
        self.visible_windows.clear();
        self.last_screenshots.clear();
        self.control_grace.clear();
        self.resize_parking_suppressed.clear();
        self.transition_resize_parking_suppressed.clear();
    }

    fn retire_all(&mut self) {
        // Shutdown already dismissed everything; this orders the resident
        // proxy windows out and forgets them so a restart never reuses a
        // window number from the previous daemon run.
        self.dismiss_all();
        self.presenter.retire_all();
    }

    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        let ids = self.presented_rects.keys().copied().collect::<Vec<_>>();
        for window_id in ids {
            if !keep.contains(&window_id) {
                self.dismiss(window_id);
            }
        }
        let snapshot_ids = self.snapshot_targets.keys().copied().collect::<Vec<_>>();
        for window_id in snapshot_ids {
            if !keep.contains(&window_id) {
                self.unregister_snapshot(window_id);
            }
        }
    }

    fn set_visible_windows(&mut self, visible: &BTreeSet<WindowId>) {
        self.visible_windows = visible.clone();
        let active = self
            .active_worker_targets
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for window_id in active {
            if !visible.contains(&window_id) {
                self.active_worker_targets.remove(&window_id);
                let next_gen = self.next_generation();
                if let Some((generation, _)) = self.snapshot_targets.get_mut(&window_id) {
                    *generation = next_gen;
                }
                self.snapshots.unregister(window_id);
            }
        }
        let to_resume = self
            .snapshot_targets
            .iter()
            .filter_map(|(window_id, (_, target))| {
                (visible.contains(window_id) && !self.active_worker_targets.contains(window_id))
                    .then_some((*window_id, *target))
            })
            .collect::<Vec<_>>();
        for (window_id, target) in to_resume {
            let generation = self.next_generation();
            if let Some((stored_generation, _)) = self.snapshot_targets.get_mut(&window_id) {
                *stored_generation = generation;
            }
            self.active_worker_targets.insert(window_id);
            self.snapshots.register(window_id, generation, target);
        }
    }

    fn stand_in_at(&self, point: spool_domain::Point) -> Option<WindowId> {
        self.presented_rects
            .iter()
            .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
    }

    fn stand_in_rect(&self, window_id: WindowId) -> Option<Rect> {
        self.presented_rects.get(&window_id).copied()
    }

    fn standin_window_number(&self, window_id: WindowId) -> Option<WindowId> {
        self.presenter.stand_in_window_number(window_id)
    }

    fn presented_windows(&self) -> Vec<WindowId> {
        self.presented_rects.keys().copied().collect()
    }

    fn set_control_grace(&mut self, windows: &BTreeSet<WindowId>) {
        self.control_grace = windows.clone();
    }

    fn set_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.resize_parking_suppressed = windows.clone();
    }

    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.transition_resize_parking_suppressed = windows.clone();
    }

    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        self.presented_rects
            .keys()
            .filter_map(|window_id| {
                self.presenter
                    .stand_in_window_number(*window_id)
                    .map(|number| (*window_id, number))
            })
            .collect()
    }

    fn standin_content(&self, window_id: WindowId) -> Option<StandInContent> {
        self.presented_rects
            .contains_key(&window_id)
            .then(|| StandInContent::Snapshot(self.last_screenshots.get(&window_id).cloned()))
    }

    fn standin_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.snapshot_targets
            .get(&window_id)
            .map(|(_, target)| *target)
    }

    fn standin_window_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.presenter.stand_in_window_frame(window_id)
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        self.presenter.proxy_inventory()
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineStandIns, ManagedStandIns, SnapshotRuntime};
    use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
    use spool_domain::{
        DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LiveWindow, Point, ProcessId,
        ProxyFacts, ProxyInventory, Rect, Size, SnapshotTarget, SpaceId, StandIn, StandInContent,
        StandInControl, StandInControlState, StandInControlsPresentation, StandInLanding,
        StandInPresenter, StandInWrite, Window, WindowId, WindowLayer, WindowScreenshot,
        WindowWriteError, WindowWriting,
    };
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;

    /// Records what the wrapper diagnoses. Suppressed resize parking is a
    /// `standin-space` decision, so its evidence lands here.
    #[derive(Default)]
    struct RecordingDiagnostics(Rc<RefCell<Vec<DiagnosticEvent>>>);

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
    fn managed(
        presenter: Box<dyn StandInPresenter>,
        snapshots: Box<dyn SnapshotRuntime>,
        writer: Box<dyn WindowWriting>,
    ) -> ManagedStandIns {
        ManagedStandIns::new(
            presenter,
            snapshots,
            writer,
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(RecordingDiagnostics::default()),
        )
    }

    #[derive(Default)]
    struct Presenter {
        events: Rc<RefCell<Vec<(WindowId, StandInContent)>>>,
        dismissed: Rc<RefCell<Vec<WindowId>>>,
        controls_visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
        controls: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
        /// Resident proxies with their presence. `dismiss` keeps the entry and
        /// clears presence, which is the `settle(Hide)` shape the resident
        /// proxy model needs (ADR-0038 §5).
        proxies: Rc<RefCell<BTreeMap<WindowId, bool>>>,
    }

    impl StandInPresenter for Presenter {
        fn present(&mut self, stand_in: StandIn, _rect: Rect, content: StandInContent) {
            self.events.borrow_mut().push((stand_in, content));
            self.proxies.borrow_mut().insert(stand_in, true);
        }

        fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
            Some(WindowId(stand_in.0 + 1_000))
        }

        fn dismiss(&mut self, stand_in: StandIn) {
            self.dismissed.borrow_mut().push(stand_in);
            self.proxies.borrow_mut().insert(stand_in, false);
        }

        fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
            self.controls_visibility
                .borrow_mut()
                .push((stand_in, visible));
        }

        fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
            self.controls.borrow_mut().push((stand_in, controls));
        }

        fn proxy_inventory(&self) -> ProxyInventory {
            let proxies: Vec<ProxyFacts> = self
                .proxies
                .borrow()
                .iter()
                .map(|(window_id, shown)| ProxyFacts {
                    window_id: *window_id,
                    shown: *shown,
                    window_number: shown.then(|| WindowId(window_id.0 + 1_000)),
                })
                .collect();
            ProxyInventory {
                resident: proxies.len(),
                shown: proxies.iter().filter(|proxy| proxy.shown).count(),
                proxies,
            }
        }
    }

    type RecordedResizeResult = (WindowId, u64, ResizeCompletion);

    #[derive(Default)]
    struct Runtime {
        events: RefCell<Vec<SnapshotWorkerEvent>>,
        registrations: RefCell<Vec<(WindowId, u64)>>,
        unregistered: RefCell<Vec<WindowId>>,
        resize_results: RefCell<Vec<RecordedResizeResult>>,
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
        fn resize_completed(
            &self,
            window_id: WindowId,
            generation: u64,
            completion: ResizeCompletion,
        ) {
            self.borrow_mut()
                .resize_results
                .borrow_mut()
                .push((window_id, generation, completion));
        }
        fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
            std::mem::take(&mut *self.borrow().events.borrow_mut())
        }
    }

    #[derive(Clone, Default)]
    struct RecordingWriter {
        writes: Rc<RefCell<Vec<(std::thread::ThreadId, WindowId, Rect)>>>,
    }

    impl WindowWriting for RecordingWriter {
        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            self.writes
                .borrow_mut()
                .push((std::thread::current().id(), window_id, frame));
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

    fn screenshot(byte: u8) -> WindowScreenshot {
        WindowScreenshot {
            data: vec![byte],
            pixel_width: 100,
            pixel_height: 50,
        }
    }

    #[test]
    fn a_presented_standin_reports_its_platform_window_and_captured_presentation() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(Presenter::default()),
            Box::new(runtime),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(70);
        let target = SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        };
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(Some(screenshot(4))),
        );
        managed.register_snapshot(window_id, target);

        assert_eq!(
            managed.presented_standins(),
            vec![(window_id, WindowId(1_070))],
            "the engine window maps to the platform window Spool owns"
        );
        assert_eq!(
            managed.standin_content(window_id),
            Some(StandInContent::Snapshot(Some(screenshot(4)))),
            "the last screenshot is capturable before dismiss clears it"
        );
        assert_eq!(managed.standin_snapshot_target(window_id), Some(target));

        managed.dismiss(window_id);

        assert!(managed.presented_standins().is_empty());
        assert_eq!(managed.standin_content(window_id), None);
        assert_eq!(managed.standin_snapshot_target(window_id), None);
    }

    #[test]
    fn control_visibility_and_presentation_reach_the_platform_presenter() {
        let presenter = Presenter::default();
        let visibility = presenter.controls_visibility.clone();
        let controls = presenter.controls.clone();
        let mut managed = managed(
            Box::new(presenter),
            Box::new(Rc::new(RefCell::new(Runtime::default()))),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(71);
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );

        let presentation = StandInControlsPresentation {
            controls: vec![
                StandInControlState {
                    control: StandInControl::Close,
                    enabled: true,
                },
                StandInControlState {
                    control: StandInControl::Minimize,
                    enabled: true,
                },
            ],
            hovered: Some(StandInControl::Close),
            pressed: Some(StandInControl::Close),
        };
        managed.set_controls_visible(window_id, true);
        managed.present_controls(window_id, presentation.clone());
        managed.set_controls_visible(window_id, false);

        assert_eq!(
            visibility.borrow().as_slice(),
            &[(window_id, true), (window_id, false)],
            "the wrapper must forward the fade in and out, not swallow it in the trait default"
        );
        assert_eq!(
            controls.borrow().as_slice(),
            &[(window_id, presentation)],
            "hover and pressed state must reach the platform presenter through the wrapper"
        );
    }

    #[test]
    fn resize_requests_are_written_on_the_calling_engine_loop_thread() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let mut managed = managed(
            Box::new(Presenter {
                events: Rc::default(),
                dismissed: Rc::default(),
                ..Presenter::default()
            }),
            Box::new(runtime.clone()),
            Box::new(writer),
        );
        let window_id = WindowId(59);
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::ResizeRequest {
                window_id,
                generation,
                frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
            });

        let engine_loop_thread = std::thread::current().id();
        managed.drain_events();

        assert_eq!(
            writes.borrow().as_slice(),
            &[(
                engine_loop_thread,
                window_id,
                Rect::new(1919.0, 1079.0, 800.0, 400.0)
            )]
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Completed)]
        );
    }

    #[test]
    fn a_resize_request_during_a_control_actions_grace_is_deferred_and_retried_afterwards() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let mut managed = managed(
            Box::new(Presenter::default()),
            Box::new(runtime.clone()),
            Box::new(writer),
        );
        let window_id = WindowId(59);
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        managed.set_control_grace(&BTreeSet::from([window_id]));
        let frame = Rect::new(1919.0, 1079.0, 800.0, 400.0);
        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame,
        };

        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();

        assert!(
            writes.borrow().is_empty(),
            "a control action owns the frame: the grace period must not park the window"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Deferred)],
            "the skipped resize is reported as deferred, never as completed"
        );

        managed.set_control_grace(&BTreeSet::new());
        runtime.borrow().events.borrow_mut().push(request);
        managed.drain_events();

        assert_eq!(
            writes.borrow().as_slice(),
            &[(std::thread::current().id(), window_id, frame)],
            "once the grace ends the same generation's request is written"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[
                (window_id, generation, ResizeCompletion::Deferred),
                (window_id, generation, ResizeCompletion::Completed),
            ]
        );
    }

    /// The Split Handle drag covering a window suppresses the aspect-drift
    /// parking linkage for exactly that window (ADR-0040): the request is
    /// deferred with a `standin-space` diagnostic, the real window is never
    /// written, and the linkage resumes once the suppression set is cleared.
    #[test]
    fn a_resize_request_under_a_split_handle_drag_is_suppressed_until_the_gesture_ends() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let diagnostics = RecordingDiagnostics::default();
        let events = diagnostics.0.clone();
        let mut managed = ManagedStandIns::new(
            Box::new(Presenter::default()),
            Box::new(runtime.clone()),
            Box::new(writer),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(diagnostics),
        );
        let window_id = WindowId(59);
        let other_id = WindowId(60);
        for target_window in [window_id, other_id] {
            managed.register_snapshot(
                target_window,
                SnapshotTarget {
                    target_aspect_ratio: 2.0,
                    best_capture_size: Size::new(800.0, 400.0),
                },
            );
        }
        let generation = managed.generation_for(window_id).unwrap();
        managed.set_resize_parking_suppressed(&BTreeSet::from([window_id]));
        let frame = Rect::new(1919.0, 1079.0, 800.0, 400.0);
        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame,
        };
        let uncovered_request = SnapshotWorkerEvent::ResizeRequest {
            window_id: other_id,
            generation: managed.generation_for(other_id).unwrap(),
            frame,
        };

        runtime.borrow().events.borrow_mut().push(request.clone());
        runtime.borrow().events.borrow_mut().push(uncovered_request);
        managed.drain_events();

        let parked: Vec<WindowId> = writes
            .borrow()
            .iter()
            .map(|(_, window_id, _)| *window_id)
            .collect();
        assert_eq!(
            parked,
            &[other_id],
            "only the uncovered window's parking linkage still runs during the drag"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[
                (window_id, generation, ResizeCompletion::Deferred),
                (
                    other_id,
                    managed.generation_for(other_id).unwrap(),
                    ResizeCompletion::Completed
                ),
            ],
            "the covered window's skipped resize is deferred, never completed"
        );
        let suppressed: Vec<String> = events
            .borrow()
            .iter()
            .filter(|event| {
                event.message == "stand-in resize parking suppressed during split handle drag"
            })
            .map(|event| {
                format!(
                    "{}|{}|{}",
                    event.fields.get("window").map(String::as_str).unwrap_or(""),
                    event.fields.get("reason").map(String::as_str).unwrap_or(""),
                    event.level == DiagnosticLevel::Notice
                )
            })
            .collect();
        assert_eq!(
            suppressed,
            &["59|splitHandleDrag|true".to_string()],
            "the suppression is not silent"
        );

        managed.set_resize_parking_suppressed(&BTreeSet::new());
        runtime.borrow().events.borrow_mut().push(request);
        managed.drain_events();

        assert!(
            writes
                .borrow()
                .iter()
                .any(|(_, window_id, _)| *window_id == WindowId(59)),
            "once the gesture ends the same window's request is written again"
        );
    }

    /// A layout transition animating a window suppresses the aspect-drift
    /// parking linkage for exactly that window (ADR-0041, ticket 02): the
    /// request is deferred with its own diagnostic, the real window is never
    /// written, and the linkage resumes once the animation finishes. The two
    /// suppression owners are independent: clearing one never lifts the other.
    #[test]
    fn a_resize_request_under_a_layout_transition_is_suppressed_until_the_animation_ends() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let diagnostics = RecordingDiagnostics::default();
        let events = diagnostics.0.clone();
        let mut managed = ManagedStandIns::new(
            Box::new(Presenter::default()),
            Box::new(runtime.clone()),
            Box::new(writer),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(diagnostics),
        );
        let window_id = WindowId(59);
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        managed.set_transition_resize_parking_suppressed(&BTreeSet::from([window_id]));
        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
        };
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();

        assert!(
            writes.borrow().is_empty(),
            "the animating window's real window is never written mid-animation"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Deferred)],
            "the animating window's skipped resize is deferred, never completed"
        );
        let suppressed: Vec<String> = events
            .borrow()
            .iter()
            .filter(|event| {
                event.message == "stand-in resize parking suppressed during layout transition"
            })
            .map(|event| {
                format!(
                    "{}|{}|{}",
                    event.fields.get("window").map(String::as_str).unwrap_or(""),
                    event.fields.get("reason").map(String::as_str).unwrap_or(""),
                    event.level == DiagnosticLevel::Notice
                )
            })
            .collect();
        assert_eq!(
            suppressed,
            &["59|layoutTransition|true".to_string()],
            "the transition suppression is not silent"
        );

        managed.set_transition_resize_parking_suppressed(&BTreeSet::new());
        runtime.borrow().events.borrow_mut().push(request);
        managed.drain_events();

        assert!(
            writes
                .borrow()
                .iter()
                .any(|(_, window_id, _)| *window_id == WindowId(59)),
            "once the animation ends the same window's request is written again"
        );
    }

    /// While a layout transition suppresses the resize (the real worker
    /// answers `Deferred`), a never-captured stand-in still receives one
    /// old-ratio `Ready` frame — the cover shows the stretched screenshot
    /// instead of blank glass for the whole animation.
    #[test]
    fn a_suppressed_transition_standin_still_receives_one_old_ratio_frame() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let presented = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            ..Presenter::default()
        };
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(writer),
        );
        let window_id = WindowId(59);
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        managed.set_transition_resize_parking_suppressed(&BTreeSet::from([window_id]));

        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
        };
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Deferred)],
            "the suppression still defers the write"
        );
        // Simulate the worker's first-deferral capture (the fix under test):
        // the `Ready` frame flows into the cover even while suppressed.
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation,
                screenshot: screenshot(4),
            });
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();

        let contents: Vec<StandInContent> = presented
            .borrow()
            .iter()
            .filter(|(stand_in, _)| *stand_in == window_id)
            .map(|(_, content)| content.clone())
            .collect();
        assert!(
            contents
                .iter()
                .any(|content| matches!(content, StandInContent::Snapshot(Some(_)))),
            "the animating stand-in received the old-ratio frame: {contents:?}"
        );
        assert!(
            writes.borrow().is_empty(),
            "the suppressed episode never wrote the real window"
        );
    }

    /// Ticket 05: one window can sit in both suppression owners at once — a
    /// Split Handle drag covering a window that is also mid-transition. The
    /// aspect-drift request is deferred once and diagnosed exactly once: the
    /// drag reason wins and the transition owner adds no second line. When the
    /// drag ends, the transition owner still owns the suppression.
    #[test]
    fn a_window_in_both_suppression_owners_reports_one_diagnostic() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let diagnostics = RecordingDiagnostics::default();
        let events = diagnostics.0.clone();
        let mut managed = ManagedStandIns::new(
            Box::new(Presenter::default()),
            Box::new(runtime.clone()),
            Box::new(writer),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(spool_testkit::ScriptedDesktop::default()),
            Box::new(diagnostics),
        );
        let window_id = WindowId(59);
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        let both = BTreeSet::from([window_id]);
        managed.set_resize_parking_suppressed(&both);
        managed.set_transition_resize_parking_suppressed(&both);
        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
        };
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();

        assert!(
            writes.borrow().is_empty(),
            "a window under either owner is never parked"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Deferred)],
            "the request is deferred exactly once"
        );
        let suppression: Vec<String> = events
            .borrow()
            .iter()
            .filter(|event| {
                event
                    .message
                    .starts_with("stand-in resize parking suppressed during")
            })
            .map(|event| {
                format!(
                    "{}|{}",
                    event.fields.get("reason").map(String::as_str).unwrap_or(""),
                    event.fields.get("window").map(String::as_str).unwrap_or("")
                )
            })
            .collect();
        assert_eq!(
            suppression,
            &["splitHandleDrag|59".to_string()],
            "two owners, one diagnostic: the drag reason wins and nothing is double-counted"
        );

        // Ending the drag does not lift the transition owner's suppression.
        managed.set_resize_parking_suppressed(&BTreeSet::new());
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();
        assert!(
            writes.borrow().is_empty(),
            "the still-animating window's request stays suppressed"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[
                (window_id, generation, ResizeCompletion::Deferred),
                (window_id, generation, ResizeCompletion::Deferred)
            ],
            "each request is deferred once, still never completed"
        );

        managed.set_transition_resize_parking_suppressed(&BTreeSet::new());
        runtime.borrow().events.borrow_mut().push(request);
        managed.drain_events();
        assert!(
            writes
                .borrow()
                .iter()
                .any(|(_, written, _)| *written == window_id),
            "once both owners release, the request is written again"
        );
    }

    #[test]
    fn a_deferred_resize_never_wakes_a_dismissed_standin() {
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let writer = RecordingWriter::default();
        let writes = writer.writes.clone();
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let mut managed = managed(
            Box::new(Presenter {
                dismissed: dismissed.clone(),
                ..Presenter::default()
            }),
            Box::new(runtime.clone()),
            Box::new(writer),
        );
        let window_id = WindowId(59);
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        managed.set_control_grace(&BTreeSet::from([window_id]));
        let request = SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
        };
        runtime.borrow().events.borrow_mut().push(request.clone());
        managed.drain_events();
        assert_eq!(
            runtime.borrow().resize_results.borrow().as_slice(),
            &[(window_id, generation, ResizeCompletion::Deferred)]
        );

        managed.dismiss(window_id);
        runtime.borrow().events.borrow_mut().push(request);
        managed.drain_events();

        assert_eq!(dismissed.borrow().as_slice(), &[window_id]);
        assert!(
            writes.borrow().is_empty(),
            "a dismissed stand-in's deferred resize must not write anything later"
        );
        assert_eq!(
            runtime.borrow().resize_results.borrow().len(),
            1,
            "the stale generation is discarded instead of completing after the dismiss"
        );
    }

    #[test]
    fn late_events_from_an_older_generation_cannot_replace_the_current_snapshot() {
        let presented = Rc::new(RefCell::new(Vec::new()));
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            dismissed,
            ..Presenter::default()
        };
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(60);
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let first_generation = managed.generation_for(window_id).unwrap();
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 1.0,
                best_capture_size: Size::new(500.0, 500.0),
            },
        );
        let second_generation = managed.generation_for(window_id).unwrap();
        assert!(second_generation > first_generation);

        runtime.borrow().events.borrow_mut().extend([
            SnapshotWorkerEvent::Ready {
                window_id,
                generation: first_generation,
                screenshot: screenshot(1),
            },
            SnapshotWorkerEvent::Ready {
                window_id,
                generation: second_generation,
                screenshot: screenshot(2),
            },
        ]);
        managed.drain_events();

        let events = presented.borrow();
        assert_eq!(events.len(), 2, "initial present + only current generation");
        assert_eq!(events[1].1, StandInContent::Snapshot(Some(screenshot(2))));
    }

    #[test]
    fn dismiss_invalidates_inflight_work_and_destroys_the_stand_in_exactly_once() {
        let presented = Rc::new(RefCell::new(Vec::new()));
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            dismissed: dismissed.clone(),
            ..Presenter::default()
        };
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(61);
        managed.present(
            window_id,
            Rect::new(0.0, 0.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();

        managed.dismiss(window_id);
        managed.dismiss(window_id);
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation,
                screenshot: screenshot(9),
            });
        managed.drain_events();

        assert_eq!(dismissed.borrow().as_slice(), &[window_id]);
        assert_eq!(
            presented.borrow().len(),
            1,
            "late frame must not resurrect a dismissed stand-in"
        );
        assert_eq!(
            runtime.borrow().unregistered.borrow().as_slice(),
            &[window_id]
        );
    }

    #[test]
    fn permission_denial_degrades_in_place_and_a_later_frame_restores_snapshot_content() {
        let presented = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            dismissed: Rc::default(),
            ..Presenter::default()
        };
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(62);
        managed.present(
            window_id,
            Rect::new(5.0, 6.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        runtime.borrow().events.borrow_mut().extend([
            SnapshotWorkerEvent::PermissionDenied {
                window_id,
                generation,
            },
            SnapshotWorkerEvent::Ready {
                window_id,
                generation,
                screenshot: screenshot(7),
            },
        ]);
        managed.drain_events();

        assert_eq!(
            presented
                .borrow()
                .iter()
                .map(|event| event.1.clone())
                .collect::<Vec<_>>(),
            vec![
                StandInContent::Snapshot(None),
                StandInContent::Snapshot(None),
                StandInContent::Snapshot(Some(screenshot(7))),
            ],
            "a denied capture keeps the stand-in without snapshot content instead of \
             switching render states"
        );
    }

    #[test]
    fn a_denied_refresh_keeps_the_existing_standin_and_reports_no_new_frame() {
        let presented = Rc::new(RefCell::new(Vec::new()));
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            dismissed: dismissed.clone(),
            ..Presenter::default()
        };
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(64);
        managed.present(
            window_id,
            Rect::new(5.0, 6.0, 400.0, 200.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            window_id,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let generation = managed.generation_for(window_id).unwrap();
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation,
                screenshot: screenshot(3),
            });
        managed.drain_events();
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::PermissionDenied {
                window_id,
                generation,
            });
        managed.drain_events();

        assert_eq!(
            presented
                .borrow()
                .last()
                .map(|(_, content)| content.clone()),
            Some(StandInContent::Snapshot(None)),
            "the denied refresh reports no new frame so the presenter keeps the old one"
        );
        assert!(
            dismissed.borrow().is_empty(),
            "a denied refresh must not tear down the stand-in"
        );
    }

    #[test]
    fn space_switch_pauses_offscreen_snapshots_without_dismissing_and_resumes_with_fresh_capture() {
        let presented = Rc::new(RefCell::new(Vec::new()));
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let presenter = Presenter {
            events: presented.clone(),
            dismissed: dismissed.clone(),
            ..Presenter::default()
        };
        let runtime = Rc::new(RefCell::new(Runtime::default()));
        let mut managed = managed(
            Box::new(presenter),
            Box::new(runtime.clone()),
            Box::new(RecordingWriter::default()),
        );
        let window_id = WindowId(63);
        let target = SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        };
        let rect = Rect::new(5.0, 6.0, 400.0, 200.0);

        managed.present(window_id, rect, StandInContent::Snapshot(None));
        managed.register_snapshot(window_id, target);
        let initial_gen = managed.generation_for(window_id).unwrap();
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation: initial_gen,
                screenshot: screenshot(1),
            });
        managed.drain_events();
        assert_eq!(
            presented
                .borrow()
                .last()
                .map(|(_, content)| content.clone()),
            Some(StandInContent::Snapshot(Some(screenshot(1))))
        );

        // Switch to another Space: stand-in must NOT be dismissed, but worker
        // registration pauses and late events while invisible are ignored.
        managed.set_visible_windows(&std::collections::BTreeSet::new());
        assert!(dismissed.borrow().is_empty());
        assert_eq!(
            runtime.borrow().unregistered.borrow().as_slice(),
            &[window_id]
        );
        let count_before_hidden = presented.borrow().len();
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation: initial_gen,
                screenshot: screenshot(99),
            });
        managed.drain_events();
        assert_eq!(presented.borrow().len(), count_before_hidden);

        // Switch back to Space: existing stand-in keeps previous frame
        // immediately, worker re-registers with a fresh generation, and the new
        // screenshot replaces the previous frame.
        managed.set_visible_windows(&std::collections::BTreeSet::from([window_id]));
        let resumed_gen = managed.generation_for(window_id).unwrap();
        assert!(resumed_gen > initial_gen);
        assert_eq!(runtime.borrow().registrations.borrow().len(), 2);
        assert!(dismissed.borrow().is_empty());

        managed.present(window_id, rect, StandInContent::Snapshot(None));
        assert_eq!(
            presented
                .borrow()
                .last()
                .map(|(_, content)| content.clone()),
            Some(StandInContent::Snapshot(None)),
            "existing stand-in window keeps its previous frame without re-decoding"
        );

        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Ready {
                window_id,
                generation: resumed_gen,
                screenshot: screenshot(2),
            });
        managed.drain_events();
        assert_eq!(
            presented
                .borrow()
                .last()
                .map(|(_, content)| content.clone()),
            Some(StandInContent::Snapshot(Some(screenshot(2))))
        );
        assert!(dismissed.borrow().is_empty());
    }
    // ---- settle: the landing decision ------------------------------------------

    const COVER: Rect = Rect::new(100.0, 100.0, 400.0, 200.0);

    fn live_window(id: WindowId, frame: Rect) -> LiveWindow {
        LiveWindow {
            window: Window {
                id,
                pid: ProcessId(7),
                app_name: Some("app".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            },
            frame: Some(frame),
            title: None,
            subrole: None,
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn scripted_state(window: Option<LiveWindow>) -> spool_testkit::ScriptedDesktopState {
        let mut state = spool_testkit::ScriptedDesktopState::default();
        if let Some(window) = window {
            state.windows.push(window);
        }
        state
    }

    /// `(wrapper, dismissed window ids, presented events)`
    type SettleFixture = (
        ManagedStandIns,
        Rc<RefCell<Vec<WindowId>>>,
        Rc<RefCell<Vec<(WindowId, StandInContent)>>>,
    );

    fn settle_fixture(
        desktop: &spool_testkit::ScriptedDesktop,
        presenter: Presenter,
    ) -> SettleFixture {
        let dismissed = presenter.dismissed.clone();
        let events = presenter.events.clone();
        let managed = ManagedStandIns::new(
            Box::new(presenter),
            Box::new(Rc::new(RefCell::new(Runtime::default()))),
            Box::new(RecordingWriter::default()),
            Box::new(desktop.clone()),
            Box::new(desktop.clone()),
            Box::new(RecordingDiagnostics::default()),
        );
        (managed, dismissed, events)
    }

    #[test]
    fn settle_hides_the_cover_only_when_every_live_fact_says_the_window_is_there() {
        let window_id = WindowId(80);
        let desktop = spool_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(
            window_id, COVER,
        ))));
        let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());

        managed.present(
            window_id,
            COVER,
            StandInContent::Snapshot(Some(screenshot(5))),
        );
        assert_eq!(
            EngineStandIns::settle(&mut managed, window_id, StandInWrite::Written),
            StandInLanding::Hide,
            "a visible, unminimized, unclipped window at the target lets the cover go"
        );

        assert_eq!(*dismissed.borrow(), vec![window_id]);
        assert_eq!(events.borrow().len(), 1, "settle-hide never re-presents");
        assert_eq!(managed.standin_content(window_id), None);
        assert!(managed.presented_windows().is_empty());
    }

    /// One disagreeing fact keeps the cover; the same fixture drains to `Hide`
    /// once the fact is fixed, so the test pins the fact and not the plumbing.
    #[test]
    fn settle_keeps_the_cover_when_any_live_fact_says_the_window_cannot_be_shown() {
        let window_id = WindowId(81);
        type Mutation = Box<dyn Fn(&mut spool_testkit::ScriptedDesktopState)>;
        let cases: Vec<(&str, StandInWrite, Mutation)> = vec![
            (
                "window minimized",
                StandInWrite::Written,
                Box::new(|state| {
                    state.windows[0].is_minimized = true;
                }),
            ),
            (
                "window hidden",
                StandInWrite::Written,
                Box::new(|state| {
                    state.windows[0].is_hidden = true;
                }),
            ),
            (
                "live frame disagrees with the target",
                StandInWrite::Written,
                Box::new(|state| state.windows[0].frame = Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
            ),
            (
                "live frame unreadable",
                StandInWrite::Written,
                Box::new(|state| state.windows[0].frame = None),
            ),
            (
                "live window absent",
                StandInWrite::Written,
                Box::new(|state| state.windows.clear()),
            ),
            (
                "live window read fails",
                StandInWrite::Written,
                Box::new(move |state| {
                    state.unreadable_live_windows.insert(window_id);
                }),
            ),
            (
                "Space membership read fails",
                StandInWrite::Written,
                Box::new(move |state| {
                    state.unreadable_window_spaces.insert(window_id);
                }),
            ),
            (
                "target Space is not visible",
                StandInWrite::Written,
                Box::new(|state| {
                    state.window_spaces.insert(WindowId(81), vec![SpaceId(2)]);
                }),
            ),
            (
                "live frame moved off the target",
                StandInWrite::Written,
                Box::new(|state| {
                    let far = Rect::new(5000.0, 5000.0, 400.0, 200.0);
                    state.windows[0].frame = Some(far);
                }),
            ),
            (
                "write rejected",
                StandInWrite::Rejected,
                Box::new(|_state| {}),
            ),
            (
                "write clamped",
                StandInWrite::ApplicationClamped,
                Box::new(|_state| {}),
            ),
        ];

        for (name, write, mutate) in cases {
            let mut state = scripted_state(Some(live_window(window_id, COVER)));
            state.window_spaces.insert(window_id, vec![SpaceId(1)]);
            mutate(&mut state);
            let desktop = spool_testkit::ScriptedDesktop::new(state);
            let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());
            managed.present(
                window_id,
                COVER,
                StandInContent::Snapshot(Some(screenshot(6))),
            );

            assert_eq!(
                EngineStandIns::settle(&mut managed, window_id, write),
                StandInLanding::KeepShown,
                "`{name}` must keep the cover up"
            );
            assert!(
                dismissed.borrow().is_empty(),
                "`{name}`: presenter.dismiss must not run"
            );
            assert_eq!(
                events.borrow().len(),
                1,
                "`{name}`: keeping the cover must not re-present (rebuild) it"
            );
            assert_eq!(
                managed.standin_content(window_id),
                Some(StandInContent::Snapshot(Some(screenshot(6)))),
                "`{name}`: the cached cover content stays available"
            );
            assert_eq!(managed.presented_windows(), vec![window_id]);
        }
    }

    /// The off-screen case needs the target itself to move, not just the live
    /// frame: the frame visibility test uses the presentation target.
    #[test]
    fn a_target_the_live_window_does_not_occupy_keeps_the_cover() {
        let window_id = WindowId(82);
        let far = Rect::new(5000.0, 5000.0, 400.0, 200.0);
        let state = scripted_state(Some(live_window(window_id, far)));
        let desktop = spool_testkit::ScriptedDesktop::new(state);
        let (mut managed, dismissed, _events) = settle_fixture(&desktop, Presenter::default());
        managed.present(window_id, far, StandInContent::Snapshot(None));

        assert_eq!(
            EngineStandIns::settle(&mut managed, window_id, StandInWrite::Written),
            StandInLanding::KeepShown
        );
        assert!(dismissed.borrow().is_empty());
    }

    #[test]
    fn settling_a_window_that_is_not_presented_is_a_no_op() {
        let desktop = spool_testkit::ScriptedDesktop::default();
        let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());

        assert_eq!(
            EngineStandIns::settle(&mut managed, WindowId(83), StandInWrite::Written),
            StandInLanding::Hide,
            "nothing is on screen, so there is nothing left to keep"
        );
        assert!(dismissed.borrow().is_empty());
        assert!(events.borrow().is_empty());
    }

    /// A `Hidden` proxy is resident but absent from every fact that decides
    /// visibility or clicks (ADR-0038 §5): `presented_windows`,
    /// `presented_standins`, `stand_in_at` and the Space reconciliation set all
    /// read the presentation set, and the inventory is the only place the
    /// resident proxy still appears.
    #[test]
    fn a_hidden_proxy_is_resident_but_present_nowhere_else() {
        let window_id = WindowId(84);
        let desktop = spool_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(
            window_id, COVER,
        ))));
        let presenter = Presenter::default();
        let proxies = presenter.proxies.clone();
        let (mut managed, _dismissed, _events) = settle_fixture(&desktop, presenter);

        managed.present(
            window_id,
            COVER,
            StandInContent::Snapshot(Some(screenshot(7))),
        );
        let rect = managed.stand_in_rect(window_id).expect("presented rect");
        assert_eq!(managed.presented_windows(), vec![window_id]);
        assert_eq!(
            managed.stand_in_at(Point::new(rect.origin.x + 1.0, rect.origin.y + 1.0)),
            Some(window_id)
        );
        assert_eq!(EngineStandIns::proxy_inventory(&managed).shown, 1);

        // Settling by live facts hides the proxy but keeps it resident; the
        // fake presenter models that by clearing presence, not existence.
        assert_eq!(
            EngineStandIns::settle(&mut managed, window_id, StandInWrite::Written),
            StandInLanding::Hide
        );
        assert!(proxies.borrow().contains_key(&window_id));

        assert!(managed.presented_windows().is_empty());
        assert!(managed.presented_standins().is_empty());
        assert!(managed.stand_in_rect(window_id).is_none());
        assert_eq!(
            managed.stand_in_at(Point::new(rect.origin.x + 1.0, rect.origin.y + 1.0)),
            None,
            "a hidden proxy must not win the stand-in hit test"
        );
        let inventory = EngineStandIns::proxy_inventory(&managed);
        assert_eq!(
            inventory.resident, 1,
            "the proxy is still resident; only its presentation is gone"
        );
        assert_eq!(inventory.shown, 0);
        assert!(
            inventory.proxies.iter().all(|proxy| !proxy.shown),
            "per-proxy state must agree with the count"
        );

        // The Space reconciliation set is `presented_standins`, which is empty:
        // a hidden proxy is never rebuilt or re-bound from here.
        let reconciliation: BTreeSet<WindowId> = managed
            .presented_standins()
            .into_iter()
            .map(|(window_id, _)| window_id)
            .collect();
        assert!(reconciliation.is_empty());
    }
}
