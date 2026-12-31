use super::*;
use crate::test_support_ids::legacy_surface_to_logical;

pub(crate) fn scripted_window(id: u32) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: WindowId(id),
            pid: ProcessId(100 + id as i32),
            app_name: Some("Scripted".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 25.0, 700.0, 500.0)),
        },
        frame: Some(Rect::new(0.0, 25.0, 700.0, 500.0)),
        title: Some(format!("Scripted {id}")),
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

pub(crate) fn scripted_scenario(window_ids: &[u32]) -> ScriptedScenario {
    let scenario = ScriptedScenario::default();
    let state = scenario.desktop.state();
    {
        let mut world = state.borrow_mut();
        world.windows = window_ids.iter().copied().map(scripted_window).collect();
        // The scripted desktop answers the live focus port from this field,
        // so a command scenario starts with the first window focused unless it
        // says otherwise. Focus itself is never engine state.
        world.focused = window_ids.first().map(|id| scripted_window(*id));
    }
    scenario
}

/// Model the system reporting `focused` as its live focus fact.
///
/// The engine stores no focus, so a scenario states what the system says: the
/// `FocusChanged` event the daemon keeps, and the live read every command
/// makes.
pub(crate) fn scripted_focus(desktop: &slat_testkit::ScriptedDesktop, focused: Option<WindowId>) {
    scripted_state_focus(&desktop.state(), focused);
}

/// The same model for a scenario that already holds the state handle.
pub(crate) fn scripted_state_focus(
    state: &std::rc::Rc<std::cell::RefCell<slat_testkit::ScriptedDesktopState>>,
    focused: Option<WindowId>,
) {
    let mut state = state.borrow_mut();
    let window = focused.map(|window_id| {
        state
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
            // A scenario may name a window it never pushed into the world; the
            // fake only needs its identity.
            .unwrap_or_else(|| scripted_window(window_id.0))
    });
    state.focused = window;
}

pub(crate) fn payload_window_ids(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    space: &str,
) -> Vec<WindowId> {
    fn collect(node: &serde_json::Value, output: &mut Vec<WindowId>) {
        if let Some(raw) = node["windowId"].as_str() {
            output.push(WindowId(raw.parse().expect("window id is numeric")));
            return;
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect(child, output);
        }
    }
    let payload = host.tree_payload();
    let tree = &payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["spaceId"] == space)
        .unwrap()["tree"];
    let mut ids = Vec::new();
    collect(tree, &mut ids);
    ids
}

pub(crate) fn host_with_scripted_store(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    host_with_scripted_store_and_standins(scenario, profile_store, TestStandIns::default().into())
}

pub(crate) fn host_with_scripted_store_and_standins(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: StandInHost,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    host_with_scripted_store_standins_and_interaction(
        scenario,
        profile_store,
        stand_ins,
        Box::new(TestInteraction),
    )
}

/// A scripted host with an explicit layout config and stand-ins: the
/// transition timeline tests opt into `layoutTransitionAnimation` here.
/// Mechanism tests that assert against transition timeline progress pin the
/// duration to 200ms so their numeric advances do not drift with the
/// configured default (`layoutTransitionDurationMs`).
pub(crate) fn pinned_transition_mechanism_config() -> LayoutConfig {
    LayoutConfig {
        layout_transition_duration_ms: 200,
        ..LayoutConfig::default()
    }
}

/// Seed one park-path flight through the real presentation decision, with
/// the ADR-0021 enter order of a real begin: cover first (`present_cover`),
/// then the park write, then the flight. The handed limits violate the
/// accommodation predicate at `to` (ADR-0044 §1, 2026-12-03 Amendment), so
/// the same `decide` body a layout pass runs hands the window to a park-path
/// begin — the genuine mid-flight state, reached through the production
/// seam. The park matters beyond the write: the real window reads back
/// offscreen, so later passes treat even a target equal to the remembered
/// effect as a mismatch and re-route it (the retargeting tests rely on
/// this), exactly as after a pass-produced begin.
pub(crate) fn seed_stand_in_flight(
    host: &mut EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    writer: &ScriptedWindowWriter,
    standins: &mut dyn StandInPresenter,
    window_id: WindowId,
    from: Rect,
    to: Rect,
) {
    seed_stand_in_flight_at(
        host,
        writer,
        standins,
        window_id,
        from,
        to,
        std::time::Instant::now(),
    );
}

/// The same seed with an explicit timeline start: an exchange test that also
/// starts a real window's frame animation gives both legs one shared `now`,
/// the way one layout pass starts them (Item #167).
pub(crate) fn seed_stand_in_flight_at(
    host: &mut EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    writer: &ScriptedWindowWriter,
    standins: &mut dyn StandInPresenter,
    window_id: WindowId,
    from: Rect,
    to: Rect,
    now: std::time::Instant,
) {
    let display = host.target_display().unwrap().visible_frame;
    let corner = host.spaces.config().offscreen_corner;
    let _ = standins;
    host.standins.present(
        legacy_surface_to_logical(window_id),
        from,
        StandInContent::Snapshot(None),
    );
    let pass = PassFacts {
        origin: PassOrigin::Command,
        space_visibility: slat_platform_api::legacy::SpaceVisibility::Visible,
        screen_bounds: display,
        offscreen_corner: corner,
        standin_fade_out_duration_ms: 500,
    };
    // The target fits, so the unified route takes the landing intent.
    let limits = WindowLimits::unconstrained();
    let decision = host.presentation.decide(
        legacy_surface_to_logical(window_id),
        LayoutEffect::PlaceRealWindow(to),
        Some(from),
        &pass,
        limits,
        false,
        slat_platform_api::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin {
        from: begin_from, ..
    } = decision
    else {
        panic!("a park-path seed always begins (window {window_id:?}): {decision:?}");
    };
    // The park leg of a real begin (ADR-0021: cover, park once, fly).
    let park_at = slat_platform_api::legacy::calculate_offscreen_rect(from.size, display, corner);
    writer
        .write(window_id, WriteIntent::park(park_at))
        .expect("the seed's park write is accepted");
    host.presentation.began(&[PresentationBegin {
        window_id: legacy_surface_to_logical(window_id),
        from: begin_from,
        to,
    }]);
    host.fly_pending_stand_in_flights(now);
}

pub(crate) fn host_with_scripted_config(
    scenario: ScriptedScenario,
    config: LayoutConfig,
    stand_ins: StandInHost,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    host_with_scripted_config_and_store(
        scenario,
        config,
        crate::profile_store::SlotProfileStore::default(),
        stand_ins,
    )
}

pub(crate) fn host_with_scripted_config_and_store(
    scenario: ScriptedScenario,
    config: LayoutConfig,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: StandInHost,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let diagnostics = scenario.diagnostics.clone();
    let stand_ins = stand_ins.wire_default_test_ports(
        scenario.writer.clone(),
        scenario.desktop.clone(),
        scenario.desktop.clone(),
        scenario.diagnostics.clone(),
    );
    let bg_desktop = scenario.desktop.clone();
    let bg_writer = scenario.writer.clone();
    EngineHost::new(
        config,
        EngineHostDependencies {
            desktop: scenario.desktop,
            writer: scenario.writer,
            diagnostics: scenario.diagnostics.clone(),
            desktop_diagnostics: diagnostics,
            observer: Box::new(scenario.observer),
            events: Box::new(scenario.events),
            pointer: Box::new(scenario.pointer),
            stage_manager: Box::new(scenario.stage_manager),
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(DualPresentation::new(
                    Box::new(NullBackdrop),
                    Box::new(TestInteraction),
                )),
            ),
            profile_store,
        },
    )
    .with_bg_worker(Box::new(
        crate::engine_host::space::bg_worker::InlineBgSpaceWorker::new(bg_desktop, bg_writer),
    ))
}
