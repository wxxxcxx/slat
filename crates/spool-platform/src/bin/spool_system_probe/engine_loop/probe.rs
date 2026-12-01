use super::metrics::{
    capture_window, measure_window_server_baseline, process_pid, wait_for_stable_reconciles,
};
use super::scenarios::{
    run_idle_scenario, run_ime_auxiliary_scenario, run_overrun_scenario, run_real_drag_scenario,
};
use super::types::{
    ENGINE_LOOP_ARTIFACT, ENGINE_LOOP_CASE_ID, ENGINE_LOOP_STALL_MILLISECONDS,
    EngineLoopDiagnostics, ScenarioReport,
};
use crate::interaction_probes::{stop_probe_daemon, wait_for_daemon_responsive};
use crate::restore_probes::{
    probe_socket_path, spawn_probe_daemon_with_engine_loop_stall, spawn_probe_daemon_with_windows,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;
use std::process::Child;

pub(crate) fn probe_engine_loop_diagnostics(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "engine-loop diagnostics needs three helper windows, got {window_ids:?}"
        )));
    }
    let evidence_dir = std::env::var_os(EVIDENCE_DIR_ENV)
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("probe evidence directory is not set".into()))?;
    fs::create_dir_all(&evidence_dir)
        .map_err(|error| ProbeFailure::Failed(format!("create evidence directory: {error}")))?;
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let window_server_pid = process_pid("WindowServer")?;

    let normal_root = root.join("engine-loop-normal");
    fs::create_dir_all(&normal_root)
        .map_err(|error| ProbeFailure::Failed(format!("create engine-loop fixture: {error}")))?;
    fs::write(normal_root.join("config.toml"), "keys = []\n")
        .map_err(|error| ProbeFailure::Failed(format!("write engine-loop config: {error}")))?;
    let normal_socket = probe_socket_path("engine-loop-normal");
    let normal_result = (|| {
        let mut daemon_child =
            spawn_probe_daemon_with_windows(&daemon, window_ids, &normal_root, &normal_socket)?;
        let result = run_normal_daemon_scenarios(
            desktop,
            window_ids,
            pointer_events,
            &normal_root,
            &normal_socket,
            &mut daemon_child,
            &evidence_dir,
            window_server_pid,
        );
        stop_probe_daemon(&normal_socket, &mut daemon_child);
        result
    })();

    let overrun_root = root.join("engine-loop-overrun");
    fs::create_dir_all(&overrun_root)
        .map_err(|error| ProbeFailure::Failed(format!("create overrun fixture: {error}")))?;
    fs::write(overrun_root.join("config.toml"), "keys = []\nloopHz = 60\n")
        .map_err(|error| ProbeFailure::Failed(format!("write overrun config: {error}")))?;
    let overrun_socket = probe_socket_path("engine-loop-overrun");
    let overrun_result = (|| {
        let mut daemon_child = spawn_probe_daemon_with_engine_loop_stall(
            &daemon,
            window_ids,
            &overrun_root,
            &overrun_socket,
            ENGINE_LOOP_STALL_MILLISECONDS,
        )?;
        let result = run_overrun_scenario(
            &overrun_root,
            &overrun_socket,
            &mut daemon_child,
            &evidence_dir,
            window_server_pid,
        );
        stop_probe_daemon(&overrun_socket, &mut daemon_child);
        result
    })();

    let window_server_baseline =
        measure_window_server_baseline(window_server_pid, Duration::from_secs(2))?;
    let (mut idle, real_drag, ime_auxiliary) = normal_result?;
    let overrun_injection = overrun_result?;

    let screenshot = evidence_dir.join("engine-loop-helper.png");
    capture_window(window_ids[0], &screenshot)?;
    idle.notes = format!(
        "{} screenshot={}",
        idle.notes,
        screenshot.file_name().unwrap_or_default().to_string_lossy()
    );

    let artifact_path = evidence_dir.join(ENGINE_LOOP_ARTIFACT);
    let report = EngineLoopDiagnostics {
        schema: "spool-engine-loop-diagnostics-v1",
        case_id: ENGINE_LOOP_CASE_ID,
        window_ids: window_ids.iter().map(|window| window.0).collect(),
        normal_config: "keys only; loopHz omitted to exercise the bundled default",
        idle,
        real_drag,
        ime_auxiliary,
        overrun_injection,
        window_server_baseline_after_daemon_stop: window_server_baseline,
        release_build_stall_injection: "NOT OBSERVED",
        screenshot: screenshot
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        artifact: ENGINE_LOOP_ARTIFACT.into(),
    };
    let serialized = serde_json::to_string_pretty(&report).map_err(|error| {
        ProbeFailure::Failed(format!("serialize engine-loop evidence: {error}"))
    })?;
    fs::write(&artifact_path, serialized)
        .map_err(|error| ProbeFailure::Failed(format!("write engine-loop evidence: {error}")))?;
    let metrics_event = serde_json::json!({
        "event": "case_metrics",
        "case": ENGINE_LOOP_CASE_ID,
        "metrics": report,
    });
    emit_probe_event(&metrics_event.to_string());

    probe_log!(
        "engine_loop_case=pass windows:{},{},{} idle_hz:{:.2} idle_overruns:{} drag_hz:{:.2} \
         drag_last_ms:{:.2} ime_hz:{:.2} overrun_hz:{:.2} overrun_loops:{} max_lifetime_ms:{:.2} \
         max_lifetime_growth_ms:{:.2} spool_cpu:{:.2}% windowserver_cpu:{:.2}% \
         windowserver_baseline:{:.2}% release_build_stall_injection:NOT_OBSERVED evidence:{}",
        window_ids[0].0,
        window_ids[1].0,
        window_ids[2].0,
        report.idle.interval_actual_hz,
        report.idle.overrun_loops_delta,
        report.real_drag.interval_actual_hz,
        report.real_drag.last_frame_milliseconds_after,
        report.ime_auxiliary.interval_actual_hz,
        report.overrun_injection.interval_actual_hz,
        report.overrun_injection.overrun_loops_delta,
        report.overrun_injection.max_frame_milliseconds_after,
        report.overrun_injection.max_frame_milliseconds_growth,
        report.idle.daemon_cpu.percent,
        report.idle.window_server_cpu.percent,
        report.window_server_baseline_after_daemon_stop.percent,
        artifact_path.display(),
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_normal_daemon_scenarios(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
    socket: &Path,
    daemon_child: &mut Child,
    evidence_dir: &Path,
    window_server_pid: i32,
) -> Result<(ScenarioReport, ScenarioReport, ScenarioReport), ProbeFailure> {
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    pump_main_loop(Duration::from_millis(750));
    wait_for_stable_reconciles(socket, Duration::from_secs(1))?;

    let idle = run_idle_scenario(
        socket,
        daemon_child.id() as i32,
        window_server_pid,
        evidence_dir,
    )?;
    pump_main_loop(Duration::from_millis(500));
    let real_drag = run_real_drag_scenario(
        desktop,
        window_ids[0],
        pointer_events,
        socket,
        daemon_child.id() as i32,
        window_server_pid,
        evidence_dir,
    )?;
    pump_main_loop(Duration::from_millis(500));
    wait_for_stable_reconciles(socket, Duration::from_secs(1))?;
    let ime_auxiliary = run_ime_auxiliary_scenario(
        desktop,
        socket,
        daemon_child.id() as i32,
        window_server_pid,
        evidence_dir,
    )?;
    Ok((idle, real_drag, ime_auxiliary))
}
