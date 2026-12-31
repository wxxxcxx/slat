use super::metrics::{
    CpuPair, ProfileProcess, dirty_reason_delta, query_status, validate_idle_scenario,
    validate_no_window_transition_churn, validate_normal_scenario, window_transition_deltas,
};
use super::types::{
    CpuUsage, ENGINE_LOOP_STALL_MILLISECONDS, IME_FIXTURE_INVENTORY_ATTEMPTS,
    IME_FIXTURE_INVENTORY_INTERVAL, ProfileArtifact, ScenarioReport, StatusSnapshot,
};
use crate::interaction_probes::{
    post_mouse_drag_hold_async, titlebar_point, wait_for_daemon_responsive,
};
use crate::restore_probes::{wait_for_live_socket, wait_for_log_stage};
use crate::*;

pub(super) fn run_idle_scenario(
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
        concat!(
            "no Dirty Mark; loop cadence must remain near target without AX reconcile; ",
            "loopHz was omitted from the fixture and came from the bundled default",
        )
        .into(),
    );
    validate_idle_scenario(&report)?;
    if report.completed_reconciles_delta != 0 {
        return Err(ProbeFailure::Failed(format!(
            "idle Engine Loop completed {} reconciles without a Dirty Mark",
            report.completed_reconciles_delta
        )));
    }
    probe_log!(
        "engine_loop_idle=pass target:{}hz interval:{:.2}hz status_actual:{:.2}hz completed:+{} \
         overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} \
         window_appeared:+{} window_vanished:+{}",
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
pub(super) fn run_real_drag_scenario(
    desktop: &SystemDesktop,
    window_id: WindowId,
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    socket: &Path,
    daemon_pid: i32,
    window_server_pid: i32,
    evidence_dir: &Path,
) -> Result<ScenarioReport, ProbeFailure> {
    let (helper_pid, frame) = observed_window(desktop, window_id, "drag helper read")?;
    // A titlebar drag is native application input: the helper must be the
    // active application and this window its key window, or macOS spends the
    // synthetic press activating the app instead of moving the window.
    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
        && !application.isActive()
    {
        // Activation options stay empty (no all-windows raise, ADR-0026);
        // if cooperative activation is refused, fall back to the helper
        // taking the front itself for this desktop-disruptive fixture.
        let _ = desktop.activate_application(helper_pid);
        pump_main_loop(Duration::from_millis(150));
        if !application.isActive() {
            #[allow(deprecated)]
            let _ = application
                .activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
            pump_main_loop(Duration::from_millis(150));
        }
    }
    let _ = SystemWindowWriter::new().activate(window_id);
    pump_main_loop(Duration::from_millis(150));
    let start = titlebar_point(frame);
    let frontmost = desktop
        .frontmost_application()
        .ok()
        .flatten()
        .map(|application| application.pid);
    let stack = desktop
        .window_rects(None)
        .map(|windows| windows_under_point_in_order(&windows, start))
        .unwrap_or_default();
    probe_log!(
        "engine_loop_drag_preflight frontmost:{frontmost:?} helper:{} start:{start:?} under:{stack:?}",
        window_id.0
    );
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
        "engine_loop_real_drag=pass interval:{:.2}hz status_actual:{:.2}hz completed:+{} \
         overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} \
         window_appeared:+{} window_vanished:+{} source:{:?}->{:?}",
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

pub(super) fn run_ime_auxiliary_scenario(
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
        "Slat System Probe 中文输入法候选辅助窗",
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
            "synthetic nonstandard auxiliary window #{}; actual third-party Chinese IME \
             candidate input remains human-observable evidence",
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
        "engine_loop_ime_auxiliary=pass window:{} interval:{:.2}hz status_actual:{:.2}hz \
         completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms reconciles:+{} \
         window_appeared:+{} window_vanished:+{} boundary:synthetic-nonstandard",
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

pub(super) fn run_overrun_scenario(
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
            "debug-only SLAT_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS={ENGINE_LOOP_STALL_MILLISECONDS}; \
             release-build stall-injection behavior was not run"
        ),
    );
    report.notes = format!(
        "{}; maxFrameMilliseconds is daemon-lifetime scoped: before={:.2}ms after={:.2}ms \
         growth={:.2}ms; injected last-frame is the primary scene-local stall observation",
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
            "overrun fixture did not expose injected last-frame cost: last={:.2}ms \
             max_lifetime_before={:.2}ms max_lifetime_after={:.2}ms",
            report.last_frame_milliseconds_after,
            report.status_before.metrics.max_frame_milliseconds,
            report.max_frame_milliseconds_after,
        )));
    }
    let maximum_no_catch_up_loops = (duration * 75.0).ceil() as u64;
    if report.completed_loops_delta > maximum_no_catch_up_loops {
        return Err(ProbeFailure::Failed(format!(
            "overrun fixture completed {} loops in {duration:.2}s; this exceeds the no-catch-up \
             ceiling {maximum_no_catch_up_loops}",
            report.completed_loops_delta
        )));
    }
    probe_log!(
        "engine_loop_overrun_injection=pass interval:{:.2}hz status_actual:{:.2}hz \
         completed:+{} overruns:+{} last:{:.2}ms max_lifetime:{:.2}ms \
         max_lifetime_growth:{:.2}ms injection_ms:{} \
         release_build_stall_injection:NOT_OBSERVED",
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
