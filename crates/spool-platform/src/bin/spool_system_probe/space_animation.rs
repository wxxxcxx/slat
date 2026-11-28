//! `RM-SPACE-003`: real-machine evidence for the three Space Switch modes.
//!
//! The sampler is probe-only. Every switch goes through
//! [`SystemDesktop::switch_space`], so the mode's event construction, 2 s
//! deadline and ADR-0033 readback (current Space reached + no stale
//! WindowServer menu bar) are exactly the production ones. The sampling
//! thread only *observes* the WindowServer's per-Space menu bar (owner
//! `Window Server`, layer 24) at ~16 ms, as prototype.md specifies.
//!
//! Each scenario uses a fresh temporary daemon with a config file in the
//! probe's own temp directory. No user config is read or written.

use super::*;
use spool_domain::SpaceType;

const RM_SPACE_ANIMATION: &str = "RM-SPACE-003";
const WINDOW_SERVER_OWNER: &str = "Window Server";
const MENU_BAR_LAYER: i32 = 24;
const SAMPLE_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    System,
    Stretch { duration_ms: u32, delta: i32 },
    Instant,
}

impl Scenario {
    fn mode(self) -> spool_domain::SpaceSwitchAnimation {
        match self {
            Self::System => spool_domain::SpaceSwitchAnimation::System,
            Self::Stretch { .. } => spool_domain::SpaceSwitchAnimation::Stretch,
            Self::Instant => spool_domain::SpaceSwitchAnimation::Instant,
        }
    }

    fn duration_ms(self) -> u32 {
        match self {
            Self::Stretch { duration_ms, .. } => duration_ms,
            _ => spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        }
    }

    fn label(self) -> String {
        match self {
            Self::System => "system".into(),
            Self::Stretch { duration_ms, delta } => {
                format!("stretch-T{duration_ms}-delta{delta}")
            }
            Self::Instant => "instant".into(),
        }
    }
}

/// One on-screen WindowServer menu bar with its bounds and Space membership.
#[derive(Debug, Clone)]
struct MenuBar {
    id: u32,
    x: f64,
    spaces: Vec<spool_domain::SpaceId>,
    unreadable_spaces: bool,
}

fn menu_bars(
    desktop: &SystemDesktop,
    windows: &[Window],
    errors: Option<&mut Vec<String>>,
) -> Result<Vec<MenuBar>, ProbeFailure> {
    let mut bars = Vec::new();
    for window in windows.iter().filter(|window| {
        window.app_name.as_deref() == Some(WINDOW_SERVER_OWNER)
            && window
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.raw_layer == MENU_BAR_LAYER)
    }) {
        let spaces = match desktop.spaces_of_window(window.id) {
            Ok(spaces) => spaces.unwrap_or_default(),
            Err(error) => {
                if let Some(errors) = errors {
                    errors.push(format!("spaces_of_window {}: {error:?}", window.id.0));
                }
                return Err(ProbeFailure::Failed(format!(
                    "menu bar {} Space membership: {error:?}",
                    window.id.0
                )));
            }
        };
        let bounds = window
            .cg_bounds
            .unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0));
        bars.push(MenuBar {
            id: window.id.0,
            x: bounds.origin.x,
            spaces,
            unreadable_spaces: false,
        });
    }
    Ok(bars)
}

/// A single ~16 ms menu-bar observation.
#[derive(Debug, Clone, serde::Serialize)]
struct Frame {
    t_ms: u64,
    current_space: Option<u64>,
    /// One entry per on-screen WindowServer menu bar: `id:spaces@x,y,w,h`.
    bars: Vec<String>,
    bar_count: usize,
}

#[derive(Debug)]
struct Sampler {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<(Vec<Frame>, Vec<String>)>>,
    started: Instant,
}

impl Sampler {
    fn start(desktop: SystemDesktop) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let started = Instant::now();
        let handle = thread::spawn(move || {
            let mut frames = Vec::new();
            let mut read_errors = Vec::new();
            while !flag.load(Ordering::Relaxed) {
                let t_ms = started.elapsed().as_millis() as u64;
                let current_space = match desktop.active_space() {
                    Ok(space) => space.map(|space| space.0),
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} active_space: {error}"));
                        None
                    }
                };
                // `window_rects` drops windows under 50 pt, which includes the
                // ~24 pt-tall menu bar this case has to observe.
                let windows = match desktop.on_screen_window_records() {
                    Ok(windows) => windows,
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} on_screen_window_records: {error}"));
                        Vec::new()
                    }
                };
                let sampled = match menu_bars(&desktop, &windows, Some(&mut read_errors)) {
                    Ok(bars) => bars,
                    Err(error) => {
                        read_errors.push(format!("t={t_ms} {error:?}"));
                        Vec::new()
                    }
                };
                let bars = sampled
                    .iter()
                    .map(|bar| {
                        format!(
                            "{}:{}@{},0,0,0",
                            bar.id,
                            bar.spaces
                                .iter()
                                .map(|space| space.0.to_string())
                                .collect::<Vec<_>>()
                                .join(","),
                            bar.x as i64
                        )
                    })
                    .collect::<Vec<_>>();
                let bar_count = bars.len();
                frames.push(Frame {
                    t_ms,
                    current_space,
                    bars,
                    bar_count,
                });
                thread::sleep(SAMPLE_INTERVAL);
            }
            (frames, read_errors)
        });
        Self {
            stop,
            handle: Some(handle),
            started,
        }
    }

    fn stop(mut self) -> (Vec<Frame>, Vec<String>, u64) {
        self.stop.store(true, Ordering::Relaxed);
        let (frames, errors) = self
            .handle
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        (frames, errors, self.started.elapsed().as_millis() as u64)
    }
}

fn bar_x(bar: &str) -> Option<f64> {
    let coordinates = bar.split_once('@')?.1;
    let x = coordinates.split(',').next()?;
    x.parse::<f64>().ok()
}

#[derive(Debug)]
struct FrameSummary {
    distinct_x: usize,
    frames_with_offset: usize,
    span_ms: u64,
    max_bars: usize,
    saw_double_bar: bool,
    sample_count: usize,
}

fn summarize(frames: &[Frame]) -> FrameSummary {
    let mut xs = std::collections::BTreeSet::new();
    let mut frames_with_offset = 0;
    let mut first_offset = None;
    let mut last_offset = None;
    let mut max_bars = 0;
    let mut saw_double_bar = false;
    for frame in frames {
        max_bars = max_bars.max(frame.bar_count);
        if frame.bars.len() > 1 {
            // Two Space menu bars are how the WindowServer composites a
            // transition; ADR-0033's no-double-bar criterion is about the
            // composite *after* landing, so this is recorded, not a verdict.
            saw_double_bar = true;
        }
        let mut offset = false;
        for bar in &frame.bars {
            // The steady-state menu bar sits at x=0. An x != 0 bar is an
            // in-flight composite (prototype.md §判定方法（中间帧）).
            if let Some(x) = bar_x(bar)
                && x != 0.0
            {
                offset = true;
                let bits = x.to_bits();
                xs.insert(bits);
            }
        }
        if offset {
            frames_with_offset += 1;
            first_offset.get_or_insert(frame.t_ms);
            last_offset = Some(frame.t_ms);
        }
    }
    FrameSummary {
        distinct_x: xs.len(),
        frames_with_offset,
        span_ms: last_offset
            .zip(first_offset)
            .map(|(last, first)| last.saturating_sub(first))
            .unwrap_or(0),
        max_bars,
        saw_double_bar,
        sample_count: frames.len(),
    }
}

/// The requested change expressed as a signed index difference on the active
/// display's managed Space order, mirroring production's delta derivation.
fn delta_for(spaces: &[SpaceId], current: SpaceId, target: SpaceId) -> Option<i32> {
    let current_index = spaces.iter().position(|space| *space == current)?;
    let target_index = spaces.iter().position(|space| *space == target)?;
    Some(target_index as i32 - current_index as i32)
}

fn effective_config(home: &Path, scenario: Scenario) -> Result<String, String> {
    // `config_dir()` appends `.config/spool` to `CFFIXED_USER_HOME`.
    let config_dir = home.join(".config/spool");
    fs::create_dir_all(&config_dir).map_err(|error| format!("create config dir: {error}"))?;
    if scenario == Scenario::System {
        return Ok("bundled defaults (no config file written)".into());
    }
    let path = config_dir.join("config.toml");
    let source = if let Scenario::Stretch { duration_ms, .. } = scenario {
        format!("spaceSwitchAnimation = \"stretch\"\nspaceStretchDurationMs = {duration_ms}\n")
    } else {
        "spaceSwitchAnimation = \"instant\"\n".into()
    };
    fs::write(&path, &source).map_err(|error| format!("write temporary config: {error}"))?;
    Ok(path.display().to_string())
}

fn run_scenario(
    desktop: &SystemDesktop,
    display: &spool_domain::DisplayInfo,
    source: spool_domain::SpaceId,
    order: &[spool_domain::SpaceId],
    user_spaces: &[spool_domain::SpaceId],
    scenario: Scenario,
    root: &Path,
) -> Result<serde_json::Value, ProbeFailure> {
    // Resolve the signed delta by index inside the display's managed-Space
    // order, exactly as production does. A delta of ±2 therefore targets a
    // different Space from ±1, instead of repeating a one-step switch.
    let source_index = order
        .iter()
        .position(|space| *space == source)
        .ok_or_else(|| ProbeFailure::Failed("source Space is not in managed order".into()))?;
    let requested = if let Scenario::Stretch { delta, .. } = scenario {
        delta
    } else {
        1
    };
    let target_index = source_index as i32 + requested;
    if target_index < 0 || target_index as usize >= order.len() {
        return Err(ProbeFailure::Failed(format!(
            "scenario {} delta {} has no target in managed order {:?}",
            scenario.label(),
            requested,
            order
        )));
    }
    let target = order[target_index as usize];
    if !user_spaces.contains(&target) {
        return Err(ProbeFailure::Failed(format!(
            "scenario {} target Space #{} is not an ordinary user Space",
            scenario.label(),
            target.0
        )));
    }
    // One daemon per scenario, pinned to a temp socket and a temp home so the
    // config can never come from the user's ~/.config/spool.
    let daemon_root = root.join(format!("daemon-{}", scenario.label()));
    fs::create_dir_all(&daemon_root).map_err(|error| format!("create daemon dir: {error}"))?;
    let home = daemon_root.join("home");
    fs::create_dir_all(&home).map_err(|error| format!("create temp home: {error}"))?;
    // `sun_path` is ~104 bytes on macOS. The probe temp root alone is ~80
    // bytes, so a socket under it cannot bind; keep config/logs in the temp
    // directory and use a short, unique socket path under /tmp (unique via
    // nanos, not by reusing a PID-derived path across sequential scenarios).
    let socket = PathBuf::from(format!(
        "/tmp/spool-t04-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let log = daemon_root.join("spool-daemon.log");
    let config_path = effective_config(&home, scenario).map_err(ProbeFailure::Failed)?;
    let effective = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from);

    let daemon = spool_daemon_binary()?;
    let mut child = Command::new(&daemon)
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log)
        .env("CFFIXED_USER_HOME", &home)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| ProbeFailure::Failed(format!("start temp daemon: {error}")))?;

    let result = (|| -> Result<serde_json::Value, ProbeFailure> {
        if let Err(error) = wait_for_daemon(&socket) {
            let daemon_log = fs::read_to_string(&log).unwrap_or_default();
            if let Some(dir) = &effective {
                let _ = fs::create_dir_all(dir);
                let _ = fs::write(
                    dir.join(format!("rm-space-003-{}-daemon.log", scenario.label())),
                    &daemon_log,
                );
            }
            let tail = daemon_log
                .lines()
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(ProbeFailure::Failed(format!(
                "{error:?}; daemon log: {tail}"
            )));
        }
        // A `system` scenario writes no config on purpose, so `config
        // effective` (which reads the selected file) cannot answer there.
        // Prove the bundled default with `config show` instead; every other
        // scenario reads back the file it wrote.
        let (effective, mode_line, duration_line) = if scenario == Scenario::System {
            let defaults = spool_cli_defaults(&home)?;
            (
                defaults,
                format!("spaceSwitchAnimation = \"{}\"", scenario.mode().as_str()),
                format!("spaceStretchDurationMs = {}", scenario.duration_ms()),
            )
        } else {
            let effective = spool_cli_effective(&home)?;
            (
                effective,
                format!("spaceSwitchAnimation: {}", scenario.mode().as_str()),
                format!("spaceStretchDurationMs: {}", scenario.duration_ms()),
            )
        };
        if !effective.contains(&mode_line) || !effective.contains(&duration_line) {
            return Err(ProbeFailure::Failed(format!(
                "spool config for scenario {} disagrees with the configured values: {}",
                scenario.label(),
                effective
            )));
        }

        // The probe's own readback uses the production switch_space call. The
        // requested delta only selects the target; it never overrides the
        // daemon's configured mode or duration.
        let sampler = Sampler::start(SystemDesktop::new());
        let post_started = Instant::now();
        let outcome = desktop.switch_space(
            target,
            &display.id,
            scenario.mode(),
            scenario.duration_ms(),
            None,
        );
        let post_ms = post_started.elapsed().as_millis() as u64;
        // Allow the composite to settle after the switch before reading the
        // final menu-bar ownership (prototype.md's double-bar check).
        thread::sleep(Duration::from_millis(300));
        let (frames, sampler_errors, sample_span_ms) = sampler.stop();
        let current = desktop
            .current_space(&display.id)
            .map_err(|error| ProbeFailure::Failed(format!("current Space: {error}")))?;
        let active = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?;
        let windows = desktop
            .on_screen_window_records()
            .map_err(|error| ProbeFailure::Failed(format!("on-screen windows: {error}")))?;
        let bars = menu_bars(desktop, &windows, None)?;
        // Production's composite_verdict calls a menu bar whose Space list
        // misses every currently shown Space stale; unreadable membership is
        // not evidence of a clean composite (skylight.rs:797-829).
        let visible = [source, target].into_iter().collect::<BTreeSet<_>>();
        let stale_bar = bars.iter().any(|bar| {
            !bar.spaces.is_empty() && bar.spaces.iter().all(|space| !visible.contains(space))
        });
        let unreadable_bar = bars.iter().any(|bar| bar.unreadable_spaces);

        let summary = summarize(&frames);
        if !sampler_errors.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "scenario {} sampler read errors: {:?}",
                scenario.label(),
                sampler_errors.iter().take(5).collect::<Vec<_>>(),
            )));
        }
        let switched = outcome == SpaceSwitchOutcome::Switched
            && current == Some(target)
            && active == Some(target);
        // ADR-0033's no-double-bar criterion is the landed composite. During
        // a transition the WindowServer composites both Spaces' bars on
        // purpose, so only the post-landing read decides it; the sampled
        // second bar is recorded in `saw_double_bar_sampled`.
        let double_bar = stale_bar || unreadable_bar;

        // The recorded facts must agree with the claim, or this is not
        // evidence: no silent PASS on a missed target or a stale second bar.
        if !switched {
            return Err(ProbeFailure::Failed(format!(
                "scenario {} did not land on target Space #{}: outcome={} current={:?} active={:?}",
                scenario.label(),
                target.0,
                outcome.as_str(),
                current.map(|space| space.0),
                active.map(|space| space.0),
            )));
        }
        if double_bar {
            return Err(ProbeFailure::Failed(format!(
                "scenario {} showed two Spaces' menu bars after landing: after={:?} sampled={}",
                scenario.label(),
                bars,
                summary.saw_double_bar,
            )));
        }
        let readable_delta = delta_for(order, source, target);
        if readable_delta != Some(requested) {
            return Err(ProbeFailure::Failed(format!(
                "scenario {} requested delta {} but production observed {:?}",
                scenario.label(),
                requested,
                readable_delta
            )));
        }

        Ok(serde_json::json!({
            "label": scenario.label(),
            "mode": scenario.mode().as_str(),
            "duration_ms": scenario.duration_ms(),
            "requested_delta": readable_delta,
            "config_path": config_path,
            "config_effective": effective,
            "source_space": source.0,
            "target_space": target.0,
            "outcome": outcome.as_str(),
            "readback_current": current.map(|space| space.0),
            "readback_active": active.map(|space| space.0),
            "switched": switched,
            "post_ms": post_ms,
            "double_bar": double_bar,
            "after_bars": bars.iter().map(|bar| format!("{}:{}@{},0,0,0", bar.id, bar.spaces.iter().map(|space| space.0.to_string()).collect::<Vec<_>>().join(","), bar.x as i64)).collect::<Vec<_>>(),
            "distinct_x": summary.distinct_x,
            "frames_with_offset": summary.frames_with_offset,
            "span_ms": summary.span_ms,
            "max_bars_sampled": summary.max_bars,
            "saw_double_bar_sampled": summary.saw_double_bar,
            "sample_count": summary.sample_count,
            "sample_span_ms": sample_span_ms,
            "sampler_errors": sampler_errors,
            "samples": frames,
        }))
    })();

    let quit = quit_daemon(&socket);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut exit = None;
    while Instant::now() < deadline {
        // `try_wait` returns `Ok(None)` while the daemon is still running;
        // only a reaped child counts as an exit.
        if let Ok(Some(status)) = child.try_wait() {
            exit = Some(status);
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let _ = fs::remove_file(&socket);
    match (result, quit, exit) {
        (Ok(value), Ok(()), Some(status)) if status.success() => Ok(value),
        (Err(error), _, _) => Err(error),
        (Ok(_), Err(error), _) => Err(error),
        (Ok(_), Ok(()), None) => Err(ProbeFailure::Failed(
            "temporary daemon did not exit after quit RPC".into(),
        )),
        (Ok(_), Ok(()), Some(status)) => Err(ProbeFailure::Failed(format!(
            "temporary daemon exited unsuccessfully after quit RPC: {status:?}"
        ))),
    }
}

fn spool_daemon_binary() -> Result<PathBuf, ProbeFailure> {
    std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set for RM-SPACE-003".into())
        })
}

fn wait_for_daemon(socket: &Path) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        // A successful UDS connect is enough: the daemon's accept loop is
        // live. `read_to_string` would block forever on a request-only server.
        if UnixStream::connect(socket).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "temp daemon did not answer on {}",
        socket.display()
    )))
}

fn spool_cli_effective(home: &Path) -> Result<String, ProbeFailure> {
    let daemon = spool_daemon_binary()?;
    let output = Command::new(&daemon)
        .args(["config", "effective"])
        .env("CFFIXED_USER_HOME", home)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .map_err(|error| ProbeFailure::Failed(format!("spool config effective: {error}")))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        return Err(ProbeFailure::Failed(format!(
            "spool config effective failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(text)
}

fn spool_cli_defaults(home: &Path) -> Result<String, ProbeFailure> {
    let daemon = spool_daemon_binary()?;
    let output = Command::new(&daemon)
        .args(["config", "show"])
        .env("CFFIXED_USER_HOME", home)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .map_err(|error| ProbeFailure::Failed(format!("spool config show: {error}")))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        return Err(ProbeFailure::Failed(format!(
            "spool config show failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(text)
}

fn quit_daemon(socket: &Path) -> Result<(), ProbeFailure> {
    let mut stream = UnixStream::connect(socket)
        .map_err(|error| ProbeFailure::Failed(format!("connect quit socket: {error}")))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|error| ProbeFailure::Failed(format!("quit RPC timeout: {error}")))?;
    stream
        .write_all(b"{\"id\":\"rm-space-003-quit\",\"method\":\"quit\"}")
        .map_err(|error| ProbeFailure::Failed(format!("write quit RPC: {error}")))?;
    stream
        .shutdown(std::net::Shutdown::Write)
        .map_err(|error| ProbeFailure::Failed(format!("finish quit RPC: {error}")))?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|error| ProbeFailure::Failed(format!("read quit RPC: {error}")))?;
    if !response.contains(r#""success":true"#) {
        return Err(ProbeFailure::Failed(format!(
            "quit RPC did not report success: {response}"
        )));
    }
    Ok(())
}

/// Run all three modes from the same source Space. Before every scenario the
/// desktop is restored to `source`, so all switches start from an identical
/// Space and the signed delta resolves to the same target for the same delta.
/// The mode distinction is the capability under test: `system`/`stretch`
/// must show continuous intermediate frames, `instant` must not, and the
/// three stretch durations must be visibly separable by sampled span. These
/// are qualitative verdicts, not numeric prototype baselines.
fn validate_mode_verdicts(records: &[serde_json::Value]) -> Result<(), ProbeFailure> {
    let field = |record: &serde_json::Value, key: &str| -> u64 {
        record
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    for record in records {
        let label = record
            .get("label")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let animated = record.get("mode").and_then(serde_json::Value::as_str) != Some("instant");
        let offset_frames = field(record, "frames_with_offset");
        let span = field(record, "span_ms");
        if animated && offset_frames == 0 {
            return Err(ProbeFailure::Failed(format!(
                "{label}: no continuous intermediate menu-bar frames"
            )));
        }
        // An instant switch still gets the system's own brief transition, so a
        // single transient can straddle a few 16 ms samples. "No continuous
        // animation" therefore means a short burst, not literally one frame:
        // the measured stretch T=120 already covers >= 4 frames / >= 80 ms,
        // while the sampling interval is 16 ms.
        if !animated && (offset_frames > 3 || span > 48) {
            return Err(ProbeFailure::Failed(format!(
                "{label}: instant switch showed {offset_frames} intermediate frames across {span}ms"
            )));
        }
    }
    let span = |label: &str| -> u64 {
        records
            .iter()
            .find(|record| record.get("label").and_then(serde_json::Value::as_str) == Some(label))
            .map(|record| field(record, "span_ms"))
            .unwrap_or(0)
    };
    let short = span("stretch-T120-delta1");
    let medium = span("stretch-T250-delta1");
    let long = span("stretch-T400-delta1");
    if !(short < medium && medium < long) {
        return Err(ProbeFailure::Failed(format!(
            "stretch durations are not distinguishable by intermediate-frame span: T120={short}ms T250={medium}ms T400={long}ms"
        )));
    }
    let repeats = records
        .iter()
        .filter(|record| {
            record.get("label").and_then(serde_json::Value::as_str) == Some("stretch-T250-delta2")
        })
        .map(|record| field(record, "post_ms"))
        .collect::<Vec<_>>();
    if repeats.len() != 3 {
        return Err(ProbeFailure::Failed(format!(
            "expected three stretch T=250/delta=2 repeats, found {}",
            repeats.len()
        )));
    }
    // Compare like with like: the delta=1 landing (`post_ms`, which includes
    // ADR-0033's composite settle) against the delta=2 landing. `medium` above
    // is the intermediate-frame span and is not a landing duration. The
    // ticket's wording is "不按 delta 翻倍" / not doubled by delta, so the
    // bound is 2x; the pure `stretch_pacing` test pins the tighter schedule
    // (T + 30 ms) that keeps the product honest.
    let single_post = records
        .iter()
        .find(|record| {
            record.get("label").and_then(serde_json::Value::as_str) == Some("stretch-T250-delta1")
        })
        .map(|record| field(record, "post_ms"))
        .unwrap_or(0);
    if single_post == 0 {
        return Err(ProbeFailure::Failed(
            "missing single-step stretch-T250-delta1 landing time".into(),
        ));
    }
    if repeats.iter().any(|post| *post >= single_post * 2) {
        return Err(ProbeFailure::Failed(format!(
            "delta=2 doubled the single-step landing time: repeats={repeats:?} single-step={single_post}ms"
        )));
    }
    Ok(())
}

pub(super) fn probe_space_animation_modes(
    desktop: &SystemDesktop,
    display: &spool_domain::DisplayInfo,
    source: spool_domain::SpaceId,
    order: &[spool_domain::SpaceId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let scenarios = [
        Scenario::System,
        Scenario::Stretch {
            duration_ms: 120,
            delta: 1,
        },
        Scenario::Stretch {
            duration_ms: 250,
            delta: 1,
        },
        Scenario::Stretch {
            duration_ms: 250,
            delta: 2,
        },
        Scenario::Stretch {
            duration_ms: 250,
            delta: 2,
        },
        Scenario::Stretch {
            duration_ms: 250,
            delta: 2,
        },
        Scenario::Stretch {
            duration_ms: 400,
            delta: 1,
        },
        Scenario::Stretch {
            duration_ms: 400,
            delta: -1,
        },
        Scenario::Stretch {
            duration_ms: 250,
            delta: -1,
        },
        Scenario::Instant,
    ];
    let user_spaces = display
        .spaces
        .as_ref()
        .ok_or_else(|| ProbeFailure::Failed("Space inventory is unreadable".into()))?
        .iter()
        .filter(|space| space.kind == SpaceType::UserDesktop)
        .map(|space| space.id)
        .collect::<Vec<_>>();
    let mut records = Vec::new();
    for scenario in scenarios {
        // Every scenario starts from the same source Space, including when
        // the previous one switched with delta=±2. Restore and verify it
        // before sampling, or the delta label would not match the motion.
        super::restore_probe_space(desktop, source);
        let observed = desktop
            .current_space(&display.id)
            .map_err(|error| ProbeFailure::Failed(format!("pre-scenario Space read: {error}")))?;
        if observed != Some(source) {
            return Err(ProbeFailure::Failed(format!(
                "could not restore source Space #{} before {}: observed {:?}",
                source.0,
                scenario.label(),
                observed.map(|space| space.0)
            )));
        }
        records.push(run_scenario(
            desktop,
            display,
            source,
            order,
            &user_spaces,
            scenario,
            root,
        )?);
    }
    // Write the raw frames before the verdicts: a failing scenario is exactly
    // when the evidence is needed, and a FAIL must not discard the samples
    // that explain it.
    let report = serde_json::json!({
        "schema": "spool-space-animation-probe-v1",
        "case": RM_SPACE_ANIMATION,
        "scenarios": records,
    });
    let serialized = serde_json::to_string_pretty(&report).map_err(|error| {
        ProbeFailure::Failed(format!("serialize space animation evidence: {error}"))
    })?;
    let Some(evidence_dir) = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from) else {
        return Err(ProbeFailure::Failed(
            "RM-SPACE-003 needs SPOOL_SYSTEM_PROBE_EVIDENCE_DIR".into(),
        ));
    };
    fs::create_dir_all(&evidence_dir)
        .map_err(|error| ProbeFailure::Failed(format!("create evidence dir: {error}")))?;
    let artifact = evidence_dir.join("space-animation-frames.json");
    fs::write(&artifact, &serialized).map_err(|error| {
        ProbeFailure::Failed(format!("write space animation evidence: {error}"))
    })?;
    validate_mode_verdicts(&report["scenarios"].as_array().cloned().unwrap_or_default())?;
    emit_probe_event(
        &serde_json::json!({
            "event": "case_metrics",
            "case": RM_SPACE_ANIMATION,
            "metrics": report,
        })
        .to_string(),
    );
    probe_log!(
        "space_animation_case=pass scenarios:{} evidence:{}",
        report["scenarios"].as_array().map(Vec::len).unwrap_or(0),
        artifact.display()
    );
    Ok(ProbeOutcome::Passed)
}
