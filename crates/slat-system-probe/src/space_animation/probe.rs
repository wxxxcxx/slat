use super::daemon::{
    quit_daemon, slat_cli_defaults, slat_cli_effective, slat_daemon_binary, validate_mode_verdicts,
    wait_for_daemon,
};
use super::sampler::{
    RM_SPACE_ANIMATION, Sampler, Scenario, delta_for, effective_config, menu_bars, summarize,
};
use crate::*;

fn run_scenario(
    desktop: &SystemDesktop,
    display: &slat_platform_api::legacy::DisplayInfo,
    source: slat_platform_api::legacy::SpaceId,
    order: &[slat_platform_api::legacy::SpaceId],
    user_spaces: &[slat_platform_api::legacy::SpaceId],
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
    // config can never come from the user's ~/.config/slat.
    let daemon_root = root.join(format!("daemon-{}", scenario.label()));
    fs::create_dir_all(&daemon_root).map_err(|error| format!("create daemon dir: {error}"))?;
    let home = daemon_root.join("home");
    fs::create_dir_all(&home).map_err(|error| format!("create temp home: {error}"))?;
    // `sun_path` is ~104 bytes on macOS. The probe temp root alone is ~80
    // bytes, so a socket under it cannot bind; keep config/logs in the temp
    // directory and use a short, unique socket path under /tmp (unique via
    // nanos, not by reusing a PID-derived path across sequential scenarios).
    let socket = PathBuf::from(format!(
        "/tmp/slat-t04-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let log = daemon_root.join("slat-daemon.log");
    let config_path = effective_config(&home, scenario).map_err(ProbeFailure::Failed)?;
    let effective = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from);

    let daemon = slat_daemon_binary()?;
    let mut child = Command::new(&daemon)
        .env("SLAT_SOCKET_PATH", &socket)
        .env("SLAT_DAEMON_LOG", &log)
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
            let defaults = slat_cli_defaults(&home)?;
            (
                defaults,
                format!("spaceSwitchAnimation = \"{}\"", scenario.mode().as_str()),
                format!("spaceStretchDurationMs = {}", scenario.duration_ms()),
            )
        } else {
            let effective = slat_cli_effective(&home)?;
            (
                effective,
                format!("spaceSwitchAnimation: {}", scenario.mode().as_str()),
                format!("spaceStretchDurationMs: {}", scenario.duration_ms()),
            )
        };
        if !effective.contains(&mode_line) || !effective.contains(&duration_line) {
            return Err(ProbeFailure::Failed(format!(
                "slat config for scenario {} disagrees with the configured values: {}",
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
            "after_bars": bars.iter().map(|bar| {
                let spaces = bar.spaces.iter().map(|s| s.0.to_string()).collect::<Vec<_>>().join(",");
                format!("{}:{spaces}@{},0,0,0", bar.id, bar.x as i64)
            }).collect::<Vec<_>>(),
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

pub(crate) fn probe_space_animation_modes(
    desktop: &SystemDesktop,
    display: &slat_platform_api::legacy::DisplayInfo,
    source: slat_platform_api::legacy::SpaceId,
    order: &[slat_platform_api::legacy::SpaceId],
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
        crate::restore_probe_space(desktop, source);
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
        "schema": "slat-space-animation-probe-v1",
        "case": RM_SPACE_ANIMATION,
        "scenarios": records,
    });
    let serialized = serde_json::to_string_pretty(&report).map_err(|error| {
        ProbeFailure::Failed(format!("serialize space animation evidence: {error}"))
    })?;
    let Some(evidence_dir) = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from) else {
        return Err(ProbeFailure::Failed(
            "RM-SPACE-003 needs SLAT_SYSTEM_PROBE_EVIDENCE_DIR".into(),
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
