use super::interaction_probes::{
    post_mouse_drag_hold_async, stop_probe_daemon, titlebar_point, wait_for_daemon_responsive,
};
use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_engine_loop_stall,
    spawn_probe_daemon_with_windows, wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::process::{Child, Command, Stdio};

const ENGINE_LOOP_CASE_ID: &str = "RM-PERF-003";
const ENGINE_LOOP_ARTIFACT: &str = "engine-loop-diagnostics.json";
const ENGINE_LOOP_PROFILE_SECONDS: &str = "1";
const ENGINE_LOOP_STALL_MILLISECONDS: u64 = 40;
const IME_FIXTURE_INVENTORY_ATTEMPTS: usize = 3;
const IME_FIXTURE_INVENTORY_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineLoopMetrics {
    target_hz: u32,
    actual_hz: f64,
    completed_loops: u64,
    overrun_loops: u64,
    last_frame_milliseconds: f64,
    max_frame_milliseconds: f64,
    #[serde(default)]
    max_frame_milliseconds_scope: String,
    #[serde(default)]
    dirty_reason_counts: BTreeMap<String, u64>,
    #[serde(default)]
    completed_reconciles: u64,
}

#[derive(Debug, Clone, Serialize)]
struct StatusSnapshot {
    label: String,
    elapsed_seconds: f64,
    metrics: EngineLoopMetrics,
    raw_response: String,
}

#[derive(Debug, Clone, Serialize)]
struct CpuUsage {
    process: String,
    pid: i32,
    wall_seconds: f64,
    cpu_seconds: f64,
    percent: f64,
    start_raw: String,
    end_raw: String,
}

#[derive(Debug, Clone, Serialize)]
struct ProfileArtifact {
    command: String,
    path: String,
    stderr_path: String,
    size_bytes: u64,
    exit_code: i32,
}

#[derive(Debug, Clone, Serialize)]
struct ScenarioReport {
    name: String,
    duration_seconds: f64,
    completed_loops_delta: u64,
    overrun_loops_delta: u64,
    interval_actual_hz: f64,
    status_before: StatusSnapshot,
    status_after: StatusSnapshot,
    daemon_cpu: CpuUsage,
    window_server_cpu: CpuUsage,
    profile: ProfileArtifact,
    completed_reconciles_delta: u64,
    dirty_reason_counts_delta: BTreeMap<String, u64>,
    window_appeared_delta: u64,
    window_vanished_delta: u64,
    last_frame_milliseconds_after: f64,
    max_frame_milliseconds_after: f64,
    max_frame_milliseconds_growth: f64,
    max_frame_milliseconds_scope: &'static str,
    notes: String,
}

#[derive(Debug, Clone, Serialize)]
struct EngineLoopDiagnostics {
    schema: &'static str,
    case_id: &'static str,
    window_ids: Vec<u32>,
    normal_config: &'static str,
    idle: ScenarioReport,
    real_drag: ScenarioReport,
    ime_auxiliary: ScenarioReport,
    overrun_injection: ScenarioReport,
    window_server_baseline_after_daemon_stop: CpuUsage,
    release_build_stall_injection: &'static str,
    screenshot: String,
    artifact: String,
}

pub(super) fn probe_engine_loop_diagnostics(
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
        "engine_loop_case=pass windows:{},{},{} idle_hz:{:.2} idle_overruns:{} drag_hz:{:.2} drag_last_ms:{:.2} ime_hz:{:.2} overrun_hz:{:.2} overrun_loops:{} max_lifetime_ms:{:.2} max_lifetime_growth_ms:{:.2} spool_cpu:{:.2}% windowserver_cpu:{:.2}% windowserver_baseline:{:.2}% release_build_stall_injection:NOT_OBSERVED evidence:{}",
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

fn run_idle_scenario(
    socket: &Path,
    daemon_pid: i32,
    window_server_pid: i32,
    evidence_dir: &Path,
) -> Result<ScenarioReport, ProbeFailure> {
    let started = Instant::now();
    let profile = ProfileProcess::start(daemon_pid, evidence_dir, "engine-loop-idle")?;
    let cpu_start = CpuPair::read(daemon_pid, window_server_pid)?;
    let status_before = query_status(socket, "idle-before", started)?;
    pump_main_loop(Duration::from_secs(2));
    let status_after = query_status(socket, "idle-after", started)?;
    let duration = started.elapsed().as_secs_f64();
    let cpu = cpu_start.finish(daemon_pid, window_server_pid)?;
    let profile = profile.finish()?;
    let report = build_scenario(
        "idle",
        duration,
        status_before,
        status_after,
        cpu.0,
        cpu.1,
        profile,
        "no Dirty Mark; loop cadence must remain near target without AX reconcile; loopHz was omitted from the fixture and came from the bundled default".into(),
    );
    validate_normal_scenario(&report, 45.0)?;
    if report.completed_reconciles_delta != 0 {
        return Err(ProbeFailure::Failed(format!(
            "idle Engine Loop completed {} reconciles without a Dirty Mark",
            report.completed_reconciles_delta
        )));
    }
    probe_log!(
        "engine_loop_idle=pass target:{}hz interval:{:.2}hz status_actual:{:.2}hz completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} window_appeared:+{} window_vanished:+{}",
        report.status_after.metrics.target_hz,
        report.interval_actual_hz,
        report.status_after.metrics.actual_hz,
        report.completed_loops_delta,
        report.overrun_loops_delta,
        report.last_frame_milliseconds_after,
        report.max_frame_milliseconds_after,
        report.completed_reconciles_delta,
        report.window_appeared_delta,
        report.window_vanished_delta,
    );
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn run_real_drag_scenario(
    desktop: &SystemDesktop,
    window_id: WindowId,
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    socket: &Path,
    daemon_pid: i32,
    window_server_pid: i32,
    evidence_dir: &Path,
) -> Result<ScenarioReport, ProbeFailure> {
    let (helper_pid, frame) = observed_window(desktop, window_id, "drag helper read")?;
    // The lookup still gates the pump exactly as before; only the activation
    // primitive changed to the shared probe seam (empty options, no all-windows
    // request, ADR-0026).
    if NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0).is_some() {
        let _ = desktop.activate_application(helper_pid);
        pump_main_loop(Duration::from_millis(150));
    }
    let start = titlebar_point(frame);
    let end = Point::new(start.x + 38.0, start.y + 18.0);
    let pointer_before = pointer_events.lock().expect("pointer event lock").len();
    let started = Instant::now();
    let profile = ProfileProcess::start(daemon_pid, evidence_dir, "engine-loop-real-drag")?;
    let cpu_start = CpuPair::read(daemon_pid, window_server_pid)?;
    let status_before = query_status(socket, "drag-before", started)?;
    let (poster, dragged, release) =
        post_mouse_drag_hold_async(start, end, end, CGEventFlags::empty());
    if let Err(error) = dragged.recv_timeout(Duration::from_secs(3)) {
        let _ = release.send(());
        let _ = poster.join();
        return Err(ProbeFailure::Failed(format!(
            "real drag did not become held: {error}"
        )));
    }
    pump_main_loop(Duration::from_millis(900));
    let (_, held_frame) = observed_window(desktop, window_id, "held drag read")?;
    let cpu = cpu_start.finish(daemon_pid, window_server_pid)?;
    let _ = release.send(());
    let _ = poster.join();
    pump_main_loop(Duration::from_millis(300));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let profile = profile.finish()?;
    let status_after = query_status(socket, "drag-after-release", started)?;
    let duration = started.elapsed().as_secs_f64();
    let events = pointer_events.lock().expect("pointer event lock")[pointer_before..].to_vec();
    let has_down = events
        .iter()
        .any(|event| matches!(event, PointerEvent::MouseDown { .. }));
    let has_drag = events
        .iter()
        .any(|event| matches!(event, PointerEvent::MouseDragged { .. }));
    let has_up = events
        .iter()
        .any(|event| matches!(event, PointerEvent::MouseUp { .. }));
    if !has_down || !has_drag || !has_up {
        return Err(ProbeFailure::Failed(format!(
            "real drag pointer sequence was incomplete: down={has_down} drag={has_drag} up={has_up}"
        )));
    }
    if (held_frame.origin.x - frame.origin.x).abs() < 1.0
        && (held_frame.origin.y - frame.origin.y).abs() < 1.0
    {
        return Err(ProbeFailure::Failed(format!(
            "real titlebar drag did not move the source window: before={frame:?} held={held_frame:?}"
        )));
    }
    let report = build_scenario(
        "real_drag",
        duration,
        status_before,
        status_after,
        cpu.0,
        cpu.1,
        profile,
        "real unmodified titlebar drag; status includes release and bounded settle".into(),
    );
    validate_normal_scenario(&report, 30.0)?;
    probe_log!(
        "engine_loop_real_drag=pass interval:{:.2}hz status_actual:{:.2}hz completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} window_appeared:+{} window_vanished:+{} source:{:?}->{:?}",
        report.interval_actual_hz,
        report.status_after.metrics.actual_hz,
        report.completed_loops_delta,
        report.overrun_loops_delta,
        report.last_frame_milliseconds_after,
        report.max_frame_milliseconds_after,
        report.completed_reconciles_delta,
        report.window_appeared_delta,
        report.window_vanished_delta,
        frame,
        held_frame,
    );
    Ok(report)
}

/// Whether WindowServer registered the IME fixture window.
///
/// The fixture belongs to this probe process and the check deliberately covers
/// off-screen candidates, so the engine's own-process-excluded on-screen
/// inventory cannot answer it. The unfiltered WindowServer bounds inventory
/// can, and unlike the AX snapshot it does not pin a generation this probe's
/// own observer keeps retiring while the daemon writes. Only an inventory that
/// cannot answer at all falls back to the snapshot enumeration, which keeps its
/// settled retry budget.
fn ime_fixture_visible(
    desktop: &SystemDesktop,
    candidate_id: WindowId,
) -> Result<bool, ProbeFailure> {
    let mut inventory_error = None;
    for attempt in 0..IME_FIXTURE_INVENTORY_ATTEMPTS {
        match desktop.window_bounds_inventory() {
            Ok(windows) => {
                if windows.iter().any(|window| window.id == candidate_id) {
                    probe_log!(
                        "ime_fixture_inventory=visible window:{} records:{}",
                        candidate_id.0,
                        windows.len()
                    );
                    return Ok(true);
                }
            }
            Err(error) => inventory_error = Some(error.to_string()),
        }
        if attempt + 1 < IME_FIXTURE_INVENTORY_ATTEMPTS {
            pump_main_loop(IME_FIXTURE_INVENTORY_INTERVAL);
        }
    }
    if let Some(error) = inventory_error {
        probe_log!("ime_fixture_inventory=fallback error:{error}");
    }
    let all_filter = WindowFilterOptions::new(false, false, None, false);
    read_windows_settled(desktop, all_filter, None, "read IME fixture window")
        .map(|windows| windows.iter().any(|window| window.id == candidate_id))
}

fn run_ime_auxiliary_scenario(
    desktop: &SystemDesktop,
    socket: &Path,
    daemon_pid: i32,
    window_server_pid: i32,
    evidence_dir: &Path,
) -> Result<ScenarioReport, ProbeFailure> {
    let marker = MainThreadMarker::new().ok_or_else(|| {
        ProbeFailure::Failed("IME fixture requires the AppKit main thread".into())
    })?;
    let started = Instant::now();
    let profile = ProfileProcess::start(daemon_pid, evidence_dir, "engine-loop-ime-auxiliary")?;
    let cpu_start = CpuPair::read(daemon_pid, window_server_pid)?;
    let status_before = query_status(socket, "ime-before", started)?;

    let candidate = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(220.0, 220.0), NSSize::new(240.0, 76.0)),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    candidate.setTitle(&NSString::from_str(
        "Spool System Probe 中文输入法候选辅助窗",
    ));
    candidate.setLevel(NSNormalWindowLevel + 1);
    unsafe { candidate.setReleasedWhenClosed(false) };
    candidate.orderFrontRegardless();
    pump_main_loop(Duration::from_millis(180));

    let candidate_id = WindowId(candidate.windowNumber() as u32);
    if !ime_fixture_visible(desktop, candidate_id)? {
        candidate.close();
        return Err(ProbeFailure::Failed(format!(
            "IME-shaped auxiliary window #{} was not visible to WindowServer",
            candidate_id.0
        )));
    }
    // `standard_windows_only` resolves through the AX subrole, so the snapshot
    // is the only source for this filter.
    let standard_filter = WindowFilterOptions::new(true, true, None, false);
    let managed = read_windows_settled(
        desktop,
        standard_filter,
        None,
        "read managed IME candidates",
    )?;
    if managed.iter().any(|window| window.id == candidate_id) {
        candidate.close();
        return Err(ProbeFailure::Failed(format!(
            "IME-shaped auxiliary window #{} crossed the standard managed-window filter",
            candidate_id.0
        )));
    }

    for step in 0..36usize {
        let offset = (step % 9) as f64 * 2.0;
        candidate.setFrameOrigin(NSPoint::new(220.0 + offset, 220.0));
        pump_main_loop(Duration::from_millis(30));
    }
    let cpu = cpu_start.finish(daemon_pid, window_server_pid)?;
    candidate.close();
    pump_main_loop(Duration::from_millis(250));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let profile = profile.finish()?;
    let status_after = query_status(socket, "ime-after-close", started)?;
    let duration = started.elapsed().as_secs_f64();
    let report = build_scenario(
        "ime_auxiliary",
        duration,
        status_before,
        status_after,
        cpu.0,
        cpu.1,
        profile,
        format!(
            "synthetic nonstandard auxiliary window #{}; actual third-party Chinese IME candidate input remains human-observable evidence",
            candidate_id.0
        ),
    );
    validate_normal_scenario(&report, 30.0)?;
    if report.completed_reconciles_delta != 0 {
        return Err(ProbeFailure::Failed(format!(
            "IME-shaped auxiliary window caused {} completed reconciles",
            report.completed_reconciles_delta
        )));
    }
    probe_log!(
        "engine_loop_ime_auxiliary=pass window:{} interval:{:.2}hz status_actual:{:.2}hz completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} window_appeared:+{} window_vanished:+{} boundary:synthetic-nonstandard",
        candidate_id.0,
        report.interval_actual_hz,
        report.status_after.metrics.actual_hz,
        report.completed_loops_delta,
        report.overrun_loops_delta,
        report.last_frame_milliseconds_after,
        report.max_frame_milliseconds_after,
        report.completed_reconciles_delta,
        report.window_appeared_delta,
        report.window_vanished_delta,
    );
    Ok(report)
}

fn run_overrun_scenario(
    root: &Path,
    socket: &Path,
    daemon_child: &mut Child,
    evidence_dir: &Path,
    window_server_pid: i32,
) -> Result<ScenarioReport, ProbeFailure> {
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(500));
    let daemon_pid = daemon_child.id() as i32;
    let started = Instant::now();
    let profile = ProfileProcess::start(daemon_pid, evidence_dir, "engine-loop-overrun-injection")?;
    let cpu_start = CpuPair::read(daemon_pid, window_server_pid)?;
    let status_before = query_status(socket, "overrun-before", started)?;
    pump_main_loop(Duration::from_millis(2200));
    let status_after = query_status(socket, "overrun-after", started)?;
    let duration = started.elapsed().as_secs_f64();
    let cpu = cpu_start.finish(daemon_pid, window_server_pid)?;
    let profile = profile.finish()?;
    let mut report = build_scenario(
        "overrun_injection",
        duration,
        status_before,
        status_after,
        cpu.0,
        cpu.1,
        profile,
        format!(
            "debug-only SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS={ENGINE_LOOP_STALL_MILLISECONDS}; release-build stall-injection behavior was not run"
        ),
    );
    report.notes = format!(
        "{}; maxFrameMilliseconds is daemon-lifetime scoped: before={:.2}ms after={:.2}ms growth={:.2}ms; injected last-frame is the primary scene-local stall observation",
        report.notes,
        report.status_before.metrics.max_frame_milliseconds,
        report.max_frame_milliseconds_after,
        report.max_frame_milliseconds_growth,
    );
    if report.status_after.metrics.target_hz != 60 {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture targetHz was {}, expected 60",
            report.status_after.metrics.target_hz
        )));
    }
    if report.overrun_loops_delta < 8 {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture recorded only {} overrun loops",
            report.overrun_loops_delta
        )));
    }
    validate_no_window_transition_churn((
        report.window_appeared_delta,
        report.window_vanished_delta,
    ))?;
    if report.interval_actual_hz >= 45.0 {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture actual cadence stayed at {:.2}Hz, expected a visible drop below 45Hz",
            report.interval_actual_hz
        )));
    }
    if report.last_frame_milliseconds_after < 35.0 {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture did not expose injected last-frame cost: last={:.2}ms max_lifetime_before={:.2}ms max_lifetime_after={:.2}ms",
            report.last_frame_milliseconds_after,
            report.status_before.metrics.max_frame_milliseconds,
            report.max_frame_milliseconds_after,
        )));
    }
    let maximum_no_catch_up_loops = (duration * 75.0).ceil() as u64;
    if report.completed_loops_delta > maximum_no_catch_up_loops {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture completed {} loops in {duration:.2}s; this exceeds the no-catch-up ceiling {maximum_no_catch_up_loops}",
            report.completed_loops_delta
        )));
    }
    probe_log!(
        "engine_loop_overrun_injection=pass interval:{:.2}hz status_actual:{:.2}hz completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms max_lifetime_growth:{:.2}ms injection_ms:{} release_build_stall_injection:NOT_OBSERVED",
        report.interval_actual_hz,
        report.status_after.metrics.actual_hz,
        report.completed_loops_delta,
        report.overrun_loops_delta,
        report.last_frame_milliseconds_after,
        report.max_frame_milliseconds_after,
        report.max_frame_milliseconds_growth,
        ENGINE_LOOP_STALL_MILLISECONDS,
    );
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn build_scenario(
    name: &str,
    duration_seconds: f64,
    before: StatusSnapshot,
    after: StatusSnapshot,
    daemon_cpu: CpuUsage,
    window_server_cpu: CpuUsage,
    profile: ProfileArtifact,
    notes: String,
) -> ScenarioReport {
    let completed_loops_delta = after
        .metrics
        .completed_loops
        .saturating_sub(before.metrics.completed_loops);
    let overrun_loops_delta = after
        .metrics
        .overrun_loops
        .saturating_sub(before.metrics.overrun_loops);
    let completed_reconciles_delta = after
        .metrics
        .completed_reconciles
        .saturating_sub(before.metrics.completed_reconciles);
    let dirty_reason_counts_delta = dirty_reason_delta(
        &before.metrics.dirty_reason_counts,
        &after.metrics.dirty_reason_counts,
    );
    let (window_appeared_delta, window_vanished_delta) = window_transition_deltas(
        &before.metrics.dirty_reason_counts,
        &after.metrics.dirty_reason_counts,
    );
    let last_frame_milliseconds_after = after.metrics.last_frame_milliseconds;
    let max_frame_milliseconds_after = after.metrics.max_frame_milliseconds;
    let max_frame_milliseconds_growth =
        (max_frame_milliseconds_after - before.metrics.max_frame_milliseconds).max(0.0);
    ScenarioReport {
        name: name.into(),
        duration_seconds,
        completed_loops_delta,
        overrun_loops_delta,
        interval_actual_hz: completed_loops_delta as f64 / duration_seconds.max(f64::EPSILON),
        status_before: before,
        status_after: after,
        daemon_cpu,
        window_server_cpu,
        profile,
        completed_reconciles_delta,
        dirty_reason_counts_delta,
        window_appeared_delta,
        window_vanished_delta,
        last_frame_milliseconds_after,
        max_frame_milliseconds_after,
        max_frame_milliseconds_growth,
        max_frame_milliseconds_scope: "daemonLifetime",
        notes,
    }
}

fn dirty_reason_delta(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
) -> BTreeMap<String, u64> {
    after
        .iter()
        .filter_map(|(reason, count)| {
            let delta = count.saturating_sub(*before.get(reason).unwrap_or(&0));
            (delta > 0).then_some((reason.clone(), delta))
        })
        .collect()
}

fn window_transition_deltas(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
) -> (u64, u64) {
    let delta = dirty_reason_delta(before, after);
    (
        delta.get("windowAppeared").copied().unwrap_or(0),
        delta.get("windowVanished").copied().unwrap_or(0),
    )
}

fn validate_no_window_transition_churn(
    (window_appeared_delta, window_vanished_delta): (u64, u64),
) -> Result<(), ProbeFailure> {
    if window_appeared_delta > 0 || window_vanished_delta > 0 {
        return Err(ProbeFailure::Failed(format!(
            "window fact churn detected: WindowAppeared +{window_appeared_delta}, WindowVanished +{window_vanished_delta}; inspect self/IME/auxiliary window filtering"
        )));
    }
    Ok(())
}

fn validate_normal_scenario(report: &ScenarioReport, minimum_hz: f64) -> Result<(), ProbeFailure> {
    let metrics = &report.status_after.metrics;
    validate_metrics(&report.status_after)?;
    if metrics.target_hz != 60 {
        return Err(ProbeFailure::Failed(format!(
            "{} targetHz was {}, expected 60",
            report.name, metrics.target_hz
        )));
    }
    if report.interval_actual_hz < minimum_hz || report.interval_actual_hz > 75.0 {
        return Err(ProbeFailure::Failed(format!(
            "{} interval cadence {:.2}Hz fell outside {}..=75Hz",
            report.name, report.interval_actual_hz, minimum_hz
        )));
    }
    // `actualHz` is cumulative since daemon start and includes the slower
    // startup reconcile. Scenario cadence is derived from completed-loop delta.
    let allowed_overruns = (report.completed_loops_delta / 5).max(3);
    if report.overrun_loops_delta > allowed_overruns {
        return Err(ProbeFailure::Failed(format!(
            "{} recorded {} overrun loops out of {} completed; allowed {}",
            report.name, report.overrun_loops_delta, report.completed_loops_delta, allowed_overruns
        )));
    }
    validate_no_window_transition_churn((
        report.window_appeared_delta,
        report.window_vanished_delta,
    ))?;
    Ok(())
}

fn validate_metrics(snapshot: &StatusSnapshot) -> Result<(), ProbeFailure> {
    let metrics = &snapshot.metrics;
    if metrics.completed_loops == 0
        || !metrics.actual_hz.is_finite()
        || !metrics.last_frame_milliseconds.is_finite()
        || !metrics.max_frame_milliseconds.is_finite()
        || metrics.last_frame_milliseconds <= 0.0
        || metrics.max_frame_milliseconds <= 0.0
        || metrics.max_frame_milliseconds < metrics.last_frame_milliseconds
        || metrics.max_frame_milliseconds_scope != "daemonLifetime"
    {
        return Err(ProbeFailure::Failed(format!(
            "{} exposed invalid Engine Loop metrics: {metrics:?}",
            snapshot.label
        )));
    }
    Ok(())
}

fn query_status(
    socket: &Path,
    label: &str,
    started: Instant,
) -> Result<StatusSnapshot, ProbeFailure> {
    let payload = format!(r#"{{"id":"engine-loop-{label}","method":"status"}}"#);
    let raw_response = send_probe_rpc(socket, &payload, Duration::from_secs(5))?;
    let value: serde_json::Value = serde_json::from_str(&raw_response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "parse {label} status response: {error}: {raw_response}"
        ))
    })?;
    let metrics_value = value
        .pointer("/data/engineLoop")
        .or_else(|| value.get("engineLoop"))
        .cloned()
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "{label} status omitted data.engineLoop: {raw_response}"
            ))
        })?;
    let metrics_object = metrics_value.as_object().ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "{label} status engineLoop was not an object: {raw_response}"
        ))
    })?;
    for field in [
        "targetHz",
        "actualHz",
        "completedLoops",
        "overrunLoops",
        "lastFrameMilliseconds",
        "maxFrameMilliseconds",
        "maxFrameMillisecondsScope",
        "dirtyReasonCounts",
        "completedReconciles",
    ] {
        if !metrics_object.contains_key(field) {
            return Err(ProbeFailure::Failed(format!(
                "{label} status engineLoop omitted {field}: {raw_response}"
            )));
        }
    }
    let metrics = serde_json::from_value::<EngineLoopMetrics>(metrics_value).map_err(|error| {
        ProbeFailure::Failed(format!(
            "decode {label} Engine Loop metrics: {error}: {raw_response}"
        ))
    })?;
    let snapshot = StatusSnapshot {
        label: label.into(),
        elapsed_seconds: started.elapsed().as_secs_f64(),
        metrics,
        raw_response,
    };
    validate_metrics(&snapshot)?;
    Ok(snapshot)
}

/// Whether a completed-reconcile count can be accepted as quiescent.
///
/// A daemon that just entered its loop reports zero. Accepting that zero let
/// the caller start measuring the idle scenario before the startup reconcile
/// landed, so the reconcile surfaced as a Dirty Mark inside idle. Require at
/// least one completed pass in addition to an unchanged count.
fn reconciles_settled(completed: u64, unchanged_for: Duration, stable_for: Duration) -> bool {
    completed > 0 && unchanged_for >= stable_for
}

fn wait_for_stable_reconciles(socket: &Path, stable_for: Duration) -> Result<u64, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let started = Instant::now();
    let initial = query_status(socket, "quiescence", started)?;
    let mut last = initial.metrics.completed_reconciles;
    let mut unchanged_since = Instant::now();
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(100));
        let current = query_status(socket, "quiescence", started)?
            .metrics
            .completed_reconciles;
        if current != last {
            last = current;
            unchanged_since = Instant::now();
        } else if reconciles_settled(last, unchanged_since.elapsed(), stable_for) {
            probe_log!("engine_loop_reconcile_quiescent=pass completed_reconciles:{last}");
            return Ok(current);
        }
    }
    if last == 0 {
        return Err(ProbeFailure::Failed(
            "daemon completed no reconcile within the settle budget; status completedReconciles stayed at 0"
                .into(),
        ));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon reconciles did not remain quiescent for {stable_for:?}; status completedReconciles kept changing"
    )))
}

#[derive(Debug)]
struct CpuRead {
    raw: String,
    seconds: f64,
}

#[derive(Debug)]
struct CpuPair {
    daemon_start: CpuRead,
    window_server_start: CpuRead,
    started: Instant,
}

impl CpuPair {
    fn read(daemon_pid: i32, window_server_pid: i32) -> Result<Self, ProbeFailure> {
        Ok(Self {
            daemon_start: read_cpu_time(daemon_pid)?,
            window_server_start: read_cpu_time(window_server_pid)?,
            started: Instant::now(),
        })
    }

    fn finish(
        self,
        daemon_pid: i32,
        window_server_pid: i32,
    ) -> Result<(CpuUsage, CpuUsage), ProbeFailure> {
        let duration = self.started.elapsed().as_secs_f64();
        let daemon_end = read_cpu_time(daemon_pid)?;
        let window_server_end = read_cpu_time(window_server_pid)?;
        Ok((
            cpu_usage(
                "spool-daemon",
                daemon_pid,
                duration,
                self.daemon_start,
                daemon_end,
            ),
            cpu_usage(
                "WindowServer",
                window_server_pid,
                duration,
                self.window_server_start,
                window_server_end,
            ),
        ))
    }
}

fn measure_window_server_baseline(
    window_server_pid: i32,
    duration: Duration,
) -> Result<CpuUsage, ProbeFailure> {
    let start = read_cpu_time(window_server_pid)?;
    let started = Instant::now();
    pump_main_loop(duration);
    let wall_seconds = started.elapsed().as_secs_f64();
    let end = read_cpu_time(window_server_pid)?;
    Ok(cpu_usage(
        "WindowServer",
        window_server_pid,
        wall_seconds,
        start,
        end,
    ))
}

fn cpu_usage(process: &str, pid: i32, wall_seconds: f64, start: CpuRead, end: CpuRead) -> CpuUsage {
    let cpu_seconds = (end.seconds - start.seconds).max(0.0);
    CpuUsage {
        process: process.into(),
        pid,
        wall_seconds,
        cpu_seconds,
        percent: if wall_seconds > 0.0 {
            cpu_seconds / wall_seconds * 100.0
        } else {
            0.0
        },
        start_raw: start.raw,
        end_raw: end.raw,
    }
}

fn read_cpu_time(pid: i32) -> Result<CpuRead, ProbeFailure> {
    let output = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "time="])
        .output()
        .map_err(|error| ProbeFailure::Failed(format!("read pid {pid} CPU time: {error}")))?;
    if !output.status.success() {
        return Err(ProbeFailure::Failed(format!(
            "ps failed for pid {pid}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let seconds = parse_ps_cpu_time(&raw)
        .ok_or_else(|| ProbeFailure::Failed(format!("cannot parse pid {pid} CPU time {raw:?}")))?;
    Ok(CpuRead { raw, seconds })
}

fn parse_ps_cpu_time(raw: &str) -> Option<f64> {
    let (days, clock) = match raw.trim().split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, raw.trim()),
    };
    let fields = clock.split(':').collect::<Vec<_>>();
    let (hours, minutes, seconds) = match fields.as_slice() {
        [minutes, seconds] => (
            0,
            minutes.parse::<u64>().ok()?,
            seconds.parse::<f64>().ok()?,
        ),
        [hours, minutes, seconds] => (
            hours.parse::<u64>().ok()?,
            minutes.parse::<u64>().ok()?,
            seconds.parse::<f64>().ok()?,
        ),
        _ => return None,
    };
    if seconds >= 60.0 {
        return None;
    }
    if hours > 0 && minutes >= 60 {
        return None;
    }
    Some(days as f64 * 86_400.0 + hours as f64 * 3_600.0 + minutes as f64 * 60.0 + seconds)
}

fn process_pid(process_name: &str) -> Result<i32, ProbeFailure> {
    let output = Command::new("/usr/bin/pgrep")
        .args(["-x", process_name])
        .output()
        .map_err(|error| ProbeFailure::Failed(format!("find {process_name}: {error}")))?;
    if !output.status.success() {
        return Err(ProbeFailure::Failed(format!(
            "{process_name} is unavailable: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .and_then(|line| line.trim().parse::<i32>().ok())
        .ok_or_else(|| ProbeFailure::Failed(format!("{process_name} PID was not numeric")))
}

struct ProfileProcess {
    child: Child,
    command: String,
    path: PathBuf,
    stderr_path: PathBuf,
    finished: bool,
}

impl ProfileProcess {
    fn start(pid: i32, evidence_dir: &Path, label: &str) -> Result<Self, ProbeFailure> {
        let path = evidence_dir.join(format!("{label}.sample.txt"));
        let stderr_path = evidence_dir.join(format!("{label}.sample.stderr.txt"));
        let stdout = File::create(evidence_dir.join(format!("{label}.sample.stdout.txt")))
            .map_err(|error| ProbeFailure::Failed(format!("create sample stdout: {error}")))?;
        let stderr = File::create(&stderr_path)
            .map_err(|error| ProbeFailure::Failed(format!("create sample stderr: {error}")))?;
        let mut command = Command::new("/usr/bin/sample");
        command
            .args([&pid.to_string(), ENGINE_LOOP_PROFILE_SECONDS, "1", "-file"])
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let child = command
            .spawn()
            .map_err(|error| ProbeFailure::Failed(format!("start sample profile: {error}")))?;
        Ok(Self {
            child,
            command: format!(
                "/usr/bin/sample {pid} {ENGINE_LOOP_PROFILE_SECONDS} 1 -file {}",
                path.display()
            ),
            path,
            stderr_path,
            finished: false,
        })
    }

    fn finish(mut self) -> Result<ProfileArtifact, ProbeFailure> {
        let status = self
            .child
            .wait()
            .map_err(|error| ProbeFailure::Failed(format!("wait for sample profile: {error}")))?;
        self.finished = true;
        if !status.success() {
            let stderr = fs::read_to_string(&self.stderr_path).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                "sample profile failed with {status}: {stderr}"
            )));
        }
        let size_bytes = self
            .path
            .metadata()
            .map_err(|error| ProbeFailure::Failed(format!("stat sample profile: {error}")))?
            .len();
        if size_bytes == 0 {
            return Err(ProbeFailure::Failed(format!(
                "sample profile is empty: {}",
                self.path.display()
            )));
        }
        Ok(ProfileArtifact {
            command: self.command.clone(),
            path: file_name_string(&self.path),
            stderr_path: file_name_string(&self.stderr_path),
            size_bytes,
            exit_code: status.code().unwrap_or(-1),
        })
    }
}

impl Drop for ProfileProcess {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn capture_window(window_id: WindowId, path: &Path) -> Result<(), ProbeFailure> {
    let status = Command::new("/usr/sbin/screencapture")
        .arg("-x")
        .arg(format!("-l{}", window_id.0))
        .arg(path)
        .status()
        .map_err(|error| ProbeFailure::Failed(format!("capture helper window: {error}")))?;
    let size = fs::metadata(path)
        .map_err(|error| ProbeFailure::Failed(format!("stat helper screenshot: {error}")))?
        .len();
    if !status.success() || size == 0 {
        return Err(ProbeFailure::Failed(format!(
            "screencapture failed for window #{}: status={status} bytes={size}",
            window_id.0
        )));
    }
    probe_log!(
        "engine_loop_screenshot=pass window:{} bytes:{size} path:{}",
        window_id.0,
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        parse_ps_cpu_time, reconciles_settled, validate_no_window_transition_churn,
        window_transition_deltas,
    };
    use std::collections::BTreeMap;
    use std::time::Duration;

    #[test]
    fn cpu_time_parser_handles_macos_ps_formats() {
        assert_eq!(parse_ps_cpu_time("0:00.12"), Some(0.12));
        assert_eq!(parse_ps_cpu_time("12:34.50"), Some(754.5));
        assert_eq!(parse_ps_cpu_time("2:03:04.50"), Some(7384.5));
        assert_eq!(parse_ps_cpu_time("1-02:03:04.50"), Some(93_784.5));
        assert_eq!(parse_ps_cpu_time("2380:30.10"), Some(142830.1));
        assert_eq!(parse_ps_cpu_time("not-time"), None);
        assert_eq!(parse_ps_cpu_time("1:99.00"), None);
    }

    #[test]
    fn quiescence_requires_a_completed_reconcile_before_the_count_can_settle() {
        let stable_for = Duration::from_secs(1);

        assert!(
            !reconciles_settled(0, Duration::from_secs(10), stable_for),
            "a daemon that has not reconciled yet must not be accepted as quiescent"
        );
        assert!(
            !reconciles_settled(1, Duration::from_millis(500), stable_for),
            "a completed reconcile still has to remain unchanged for the full window"
        );
        assert!(reconciles_settled(1, stable_for, stable_for));
    }

    #[test]
    fn repeated_window_appeared_and_vanished_fact_churn_is_a_failure() {
        let before = BTreeMap::from([("windowAppeared".into(), 4), ("windowVanished".into(), 4)]);
        let after = BTreeMap::from([("windowAppeared".into(), 9), ("windowVanished".into(), 8)]);

        let deltas = window_transition_deltas(&before, &after);

        assert_eq!(deltas, (5, 4));
        let error = validate_no_window_transition_churn(deltas).unwrap_err();
        let message = format!("{error:?}");
        assert!(message.contains("WindowAppeared"), "{message}");
        assert!(message.contains("WindowVanished"), "{message}");
    }
}
