use crate::*;

pub(super) fn spool_daemon_binary() -> Result<PathBuf, ProbeFailure> {
    std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set for RM-SPACE-003".into())
        })
}

pub(super) fn wait_for_daemon(socket: &Path) -> Result<(), ProbeFailure> {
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

pub(super) fn spool_cli_effective(home: &Path) -> Result<String, ProbeFailure> {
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

pub(super) fn spool_cli_defaults(home: &Path) -> Result<String, ProbeFailure> {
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

pub(super) fn quit_daemon(socket: &Path) -> Result<(), ProbeFailure> {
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
pub(super) fn validate_mode_verdicts(records: &[serde_json::Value]) -> Result<(), ProbeFailure> {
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
            "stretch durations are not distinguishable by intermediate-frame span: \
             T120={short}ms T250={medium}ms T400={long}ms"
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
