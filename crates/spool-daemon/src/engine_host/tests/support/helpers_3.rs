use super::*;

pub(crate) fn control_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    TestDiagnostics,
) {
    host_with_control_standin(LayoutConfig::default())
}

/// The platform-side presenter recorder. It stands in for
/// `SystemStandInPresenter`, so a call recorded here is the last hop before
/// AppKit draws.
#[derive(Clone, Default)]
pub(crate) struct RecordingPlatformPresenter {
    pub(crate) visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    pub(crate) presentations: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
}

impl StandInPresenter for RecordingPlatformPresenter {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}

    fn dismiss(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
        Some(standin_window_number(stand_in))
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.visibility.borrow_mut().push((stand_in, visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presentations.borrow_mut().push((stand_in, controls));
    }
}

pub(crate) struct NoopSnapshotRuntime;

impl SnapshotRuntime for NoopSnapshotRuntime {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, _window_id: WindowId, _generation: u64, _target: SnapshotTarget) {}
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(
        &self,
        _window_id: WindowId,
        _generation: u64,
        _completion: ResizeCompletion,
    ) {
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        Vec::new()
    }
}

/// Snapshot worker stand-in for the full control → grace → resize chain: tests
/// queue the events the real worker would emit and read back how the engine
/// loop answered them.
#[derive(Default)]
pub(crate) struct RecordingSnapshotRuntime {
    pub(crate) events: RefCell<Vec<SnapshotWorkerEvent>>,
    pub(crate) registrations: RefCell<Vec<(WindowId, u64)>>,
    pub(crate) completions: RefCell<Vec<(WindowId, u64, ResizeCompletion)>>,
}

impl RecordingSnapshotRuntime {
    pub(crate) fn last_generation(&self, window_id: WindowId) -> Option<u64> {
        self.registrations
            .borrow()
            .iter()
            .rev()
            .find_map(|(window, generation)| (*window == window_id).then_some(*generation))
    }

    pub(crate) fn queue_resize_request(
        &self,
        window_id: WindowId,
        generation: u64,
        frame: DomainRect,
    ) {
        self.events
            .borrow_mut()
            .push(SnapshotWorkerEvent::ResizeRequest {
                window_id,
                generation,
                frame,
            });
    }
}

impl SnapshotRuntime for Rc<RefCell<RecordingSnapshotRuntime>> {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, window_id: WindowId, generation: u64, _target: SnapshotTarget) {
        self.borrow()
            .registrations
            .borrow_mut()
            .push((window_id, generation));
    }
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        self.borrow()
            .completions
            .borrow_mut()
            .push((window_id, generation, completion));
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        std::mem::take(&mut *self.borrow().events.borrow_mut())
    }
}

/// The writer `ManagedStandIns` uses to park a real window before capture. The
/// engine's own `TestWriter` sits behind a separate path, so anything recorded
/// here is exactly the resize the snapshot worker asked for.
#[derive(Clone, Default)]
pub(crate) struct RecordingParkWriter {
    pub(crate) parks: Rc<RefCell<Vec<(WindowId, DomainRect)>>>,
}

impl WindowWriting for RecordingParkWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: DomainRect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.parks.borrow_mut().push((window_id, frame));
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

pub(crate) struct NoopWriter;

impl WindowWriting for NoopWriter {
    fn place(
        &self,
        _window_id: WindowId,
        _frame: DomainRect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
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

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 02: the minimize control minimizes the real window)
// ---------------------------------------------------------------------------

/// Centre of the minimize control, derived from the same layout the engine
/// hit-tests so a presentation-spec change cannot aim the test at a neighbour.
pub(crate) fn minimize_control_center() -> Point {
    let layout = spool_domain::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &spool_domain::StandInControlsPresentationSpec::default(),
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
// Stand-in controls (ticket 03: the green control and its menu)
// ---------------------------------------------------------------------------

/// Centre of one control, derived from the same layout the engine hit-tests.
pub(crate) fn control_center(control: StandInControl) -> Point {
    let layout = spool_domain::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &spool_domain::StandInControlsPresentationSpec::default(),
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

/// The single v1 menu, laid out against the fixture display.
pub(crate) fn fixture_menu_layout() -> spool_domain::StandInControlMenuLayout {
    let spec = spool_domain::StandInControlsPresentationSpec::default();
    let standin = DomainRect::new(0.0, 0.0, 400.0, 300.0);
    let cluster = spool_domain::standin_control_cluster(standin, &StandInControl::ALL, &spec)
        .expect("cluster");
    spool_domain::standin_control_menu_layout(
        &cluster,
        1,
        DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        &spec,
    )
    .expect("the green control anchors a menu")
}

pub(crate) fn menu_item_center() -> Point {
    let item = fixture_menu_layout().item_rects[0];
    Point::new(
        item.origin.x + item.size.width / 2.0,
        item.origin.y + item.size.height / 2.0,
    )
}

pub(crate) fn last_presented_menu(
    standins: &RecordingEngineStandIns,
) -> Option<Option<StandInControlMenuPresentation>> {
    standins
        .control_menus
        .borrow()
        .last()
        .cloned()
        .map(|(_, menu)| menu)
}

/// Hover the green control and run the loop boundary that opens the menu.
pub(crate) fn open_control_menu(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    standins: &RecordingEngineStandIns,
) {
    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    host.update_standin_control_menu();
    assert!(
        last_presented_menu(standins).is_some_and(|menu| menu.is_some()),
        "the green control's dwell opens the menu at the loop boundary"
    );
}

// ---- Window rules -------------------------------------------------------

pub(crate) fn window_rule(matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: None,
        matches,
        action,
    }
}

pub(crate) fn named_rule(name: &str, matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: Some(name.into()),
        matches,
        action,
    }
}

pub(crate) fn rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: false,
        rules,
    }
}

pub(crate) fn startup_rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: true,
        rules,
    }
}

pub(crate) fn host_with_scripted_rules(
    scenario: ScriptedScenario,
    rules: RuleSet,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.set_rule_set(rules);
    host
}

pub(crate) fn rule_diagnostics(
    diagnostics: &RecordingDiagnostics,
) -> Vec<spool_domain::DiagnosticEvent> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .filter(|event| event.message == "window rule decision")
        .cloned()
        .collect()
}

pub(crate) fn managed_layers(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> (bool, bool) {
    host.engine
        .current_space_view()
        .map_or((false, false), |view| {
            (
                view.window_chain().contains(window_id),
                view.floating_layer().contains(window_id),
            )
        })
}

// ---- Window rules: Space and Slot actions --------------------------------

pub(crate) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

pub(crate) fn space_index_action(index: usize) -> RuleAction {
    RuleAction::Space {
        target: RuleSpaceTarget::Index(index),
        follow: false,
        floating: false,
    }
}

/// Read the rule application state from `dump_snapshot`, the same projection
/// `spool status --windows` prints, instead of the private ledger.
pub(crate) fn rule_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    let dump = host.dump_snapshot();
    let label = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_application
        .clone()?;
    Some(match label.as_str() {
        "pending" => RuleApplication::Pending,
        "applied" => RuleApplication::Applied,
        "deferred" => RuleApplication::Deferred,
        "failed" => RuleApplication::Failed,
        "overridden" => RuleApplication::UserOverridden,
        other => panic!("unknown rule application label {other:?}"),
    })
}

/// Application state straight from the ledger, for windows that are not (yet)
/// a managed dump row (minimized, fullscreen, hidden).
pub(crate) fn decision_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    host.rule_ledgers
        .decisions
        .get(window_id)
        .and_then(RuleDecision::application)
}

pub(crate) fn rule_diagnostic_reasons(diagnostics: &RecordingDiagnostics) -> Vec<String> {
    rule_diagnostics(diagnostics)
        .iter()
        .filter_map(|event| event.fields.get("reason").cloned())
        .collect()
}

/// The startup-adoption diagnostic the baseline emits once, if it ran.
pub(crate) fn startup_adoption_fields(
    diagnostics: &RecordingDiagnostics,
) -> Option<std::collections::BTreeMap<String, String>> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .find(|event| event.message == "window rule startup adoption")
        .map(|event| event.fields.clone())
}

// ---------------------------------------------------------------------------
// Ticket 07: a native fullscreen Space takes over one display only.
//
// The fixture is two fake displays. The left one keeps a user desktop (Space
// 1); the right one is showing a native fullscreen Space (Space 2). The
// fullscreen Space is Visible — a display reports it as `current_space` — but
// it is not Managed: no adopt, no layout, no handles, no focus, no engine
// current Space.
// ---------------------------------------------------------------------------

/// The two-display fixture for ticket 07: `left` shows user desktop Space 1,
/// `right` shows native fullscreen Space 2 (and lists both, like SkyLight).
pub(crate) fn displays_with_a_fullscreen_sibling() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    displays[1].current_space = Some(SpaceId(2));
    displays
}
