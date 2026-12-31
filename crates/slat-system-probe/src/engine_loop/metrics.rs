use super::types::{
    CpuUsage, ENGINE_LOOP_PROFILE_SECONDS, EngineLoopMetrics, ProfileArtifact, ScenarioReport,
    StatusSnapshot,
};
use crate::restore_probes::send_probe_rpc;
use crate::*;
use std::collections::BTreeMap;
use std::fs::File;
use std::process::{Child, Command, Stdio};

pub(super) fn dirty_reason_delta(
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

pub(super) fn window_transition_deltas(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
) -> (u64, u64) {
    let delta = dirty_reason_delta(before, after);
    (
        delta.get("windowAppeared").copied().unwrap_or(0),
        delta.get("windowVanished").copied().unwrap_or(0),
    )
}

pub(super) fn validate_no_window_transition_churn(
    (window_appeared_delta, window_vanished_delta): (u64, u64),
) -> Result<(), ProbeFailure> {
    if window_appeared_delta > 0 || window_vanished_delta > 0 {
        return Err(ProbeFailure::Failed(format!(
            "window fact churn detected: WindowAppeared +{window_appeared_delta}, WindowVanished \
             +{window_vanished_delta}; inspect self/IME/auxiliary window filtering"
        )));
    }
    Ok(())
}

pub(super) fn validate_idle_scenario(report: &ScenarioReport) -> Result<(), ProbeFailure> {
    let metrics = &report.status_after.metrics;
    validate_metrics(&report.status_after)?;
    if metrics.target_hz != 60 {
        return Err(ProbeFailure::Failed(format!(
            "{} targetHz was {}, expected 60",
            report.name, metrics.target_hz
        )));
    }
    // A converged, quiet daemon sleeps on the 200ms idle fallback (~5Hz);
    // a daemon whose idle convergence has not settled yet keeps the configured
    // 60Hz loop cadence. Both bounded regimes are valid; busy-spin or stall is
    // not.
    let cadence = report.interval_actual_hz;
    let idle_fallback = (3.0..=8.0).contains(&cadence);
    let target_loop = (45.0..=75.0).contains(&cadence);
    if !idle_fallback && !target_loop {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "{} idle interval cadence {:.2}Hz fell outside both 3..=8Hz (200ms idle fallback) ",
                "and 45..=75Hz (60Hz target loop)"
            ),
            report.name, cadence
        )));
    }
    validate_no_window_transition_churn((
        report.window_appeared_delta,
        report.window_vanished_delta,
    ))?;
    Ok(())
}

pub(super) fn validate_normal_scenario(
    report: &ScenarioReport,
    minimum_hz: f64,
) -> Result<(), ProbeFailure> {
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

pub(super) fn validate_metrics(snapshot: &StatusSnapshot) -> Result<(), ProbeFailure> {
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

pub(super) fn query_status(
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
pub(super) fn reconciles_settled(
    completed: u64,
    unchanged_for: Duration,
    stable_for: Duration,
) -> bool {
    completed > 0 && unchanged_for >= stable_for
}

pub(super) fn wait_for_stable_reconciles(
    socket: &Path,
    stable_for: Duration,
) -> Result<u64, ProbeFailure> {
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
pub(super) struct CpuPair {
    daemon_start: CpuRead,
    window_server_start: CpuRead,
    started: Instant,
}

impl CpuPair {
    pub(super) fn read(daemon_pid: i32, window_server_pid: i32) -> Result<Self, ProbeFailure> {
        Ok(Self {
            daemon_start: read_cpu_time(daemon_pid)?,
            window_server_start: read_cpu_time(window_server_pid)?,
            started: Instant::now(),
        })
    }

    pub(super) fn finish(
        self,
        daemon_pid: i32,
        window_server_pid: i32,
    ) -> Result<(CpuUsage, CpuUsage), ProbeFailure> {
        let duration = self.started.elapsed().as_secs_f64();
        let daemon_end = read_cpu_time(daemon_pid)?;
        let window_server_end = read_cpu_time(window_server_pid)?;
        Ok((
            cpu_usage(
                "slat-daemon",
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

pub(super) fn measure_window_server_baseline(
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

pub(super) fn parse_ps_cpu_time(raw: &str) -> Option<f64> {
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

pub(super) fn process_pid(process_name: &str) -> Result<i32, ProbeFailure> {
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

pub(super) struct ProfileProcess {
    child: Child,
    command: String,
    path: PathBuf,
    stderr_path: PathBuf,
    finished: bool,
}

impl ProfileProcess {
    pub(super) fn start(pid: i32, evidence_dir: &Path, label: &str) -> Result<Self, ProbeFailure> {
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

    pub(super) fn finish(mut self) -> Result<ProfileArtifact, ProbeFailure> {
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

pub(super) fn capture_window(window_id: WindowId, path: &Path) -> Result<(), ProbeFailure> {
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
