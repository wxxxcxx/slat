use super::*;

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
    }
}

pub(crate) fn scripted_scenario(window_ids: &[u32]) -> ScriptedScenario {
    let scenario = ScriptedScenario::default();
    let state = scenario.desktop.state();
    state.borrow_mut().windows = window_ids.iter().copied().map(scripted_window).collect();
    scenario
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
    host_with_scripted_store_and_standins(
        scenario,
        profile_store,
        Box::new(TestStandIns::default()),
    )
}

pub(crate) fn host_with_scripted_store_and_standins(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: Box<dyn EngineStandIns>,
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

pub(crate) fn host_with_scripted_config(
    scenario: ScriptedScenario,
    config: LayoutConfig,
    stand_ins: Box<dyn EngineStandIns>,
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
    stand_ins: Box<dyn EngineStandIns>,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let diagnostics = scenario.diagnostics.clone();
    EngineHost::new(
        config,
        EngineHostDependencies {
            desktop: scenario.desktop,
            writer: scenario.writer,
            diagnostics: scenario.diagnostics.clone(),
            desktop_diagnostics: diagnostics,
            standin_diagnostics: scenario.diagnostics.clone(),
            observer: Box::new(scenario.observer),
            events: Box::new(scenario.events),
            pointer: Box::new(scenario.pointer),
            stage_manager: Box::new(scenario.stage_manager),
            ui: EngineUiPorts::new(stand_ins, Box::new(NullBackdrop), Box::new(TestInteraction)),
            profile_store,
        },
    )
}
