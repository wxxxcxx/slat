use crate::*;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProbeOutcome {
    Passed,
    Skipped(String),
    /// The case's WindowServer/SkyLight half held, but a fact only the AX
    /// snapshot carries could not be read. This is neither a pass nor a
    /// failure: the case reports the missing fact and its reason so a
    /// transient snapshot generation never turns into a false regression.
    Unverified(String),
}

#[derive(Debug)]
pub(crate) enum ProbeFailure {
    Permission(String),
    /// The case asked the desktop for a fact or an action it could not finish,
    /// while every readable piece of evidence says the window still exists and
    /// the system is merely not answering (an application busy with the
    /// previous Accessibility request). It ends the case as `UNVERIFIED`
    /// instead of `FAIL`, exactly like [`ProbeOutcome::Unverified`].
    Unverified(String),
    Failed(String),
}

pub(crate) struct ProbeCleanup {
    pub(crate) helper_pid: Option<slat_platform_api::legacy::ProcessId>,
    pub(crate) root: std::path::PathBuf,
}

impl Drop for ProbeCleanup {
    fn drop(&mut self) {
        let pid = self
            .helper_pid
            .or_else(|| helper_pid_from_path(&self.root.join("helper-pid")));
        if let Some(pid) = pid {
            kill_helper_for_root(pid, &self.root);
        }
        persist_daemon_artifacts(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(crate) fn persist_daemon_artifacts(root: &Path) {
    let Some(evidence_dir) = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from) else {
        return;
    };
    if fs::create_dir_all(&evidence_dir).is_err() {
        return;
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name != "daemon.log" && name != "daemon.out" {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let artifact_name = relative.to_string_lossy().replace('/', "-");
            let _ = fs::copy(&path, evidence_dir.join(artifact_name));
        }
    }
}

pub(crate) fn helper_pid_from_path(path: &Path) -> Option<slat_platform_api::legacy::ProcessId> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .map(slat_platform_api::legacy::ProcessId)
}

pub(crate) fn kill_helper_for_root(pid: slat_platform_api::legacy::ProcessId, root: &Path) {
    let command = Command::new("/bin/ps")
        .args(["-p", &pid.0.to_string(), "-o", "command="])
        .output();
    if let Ok(output) = command {
        let command = String::from_utf8_lossy(&output.stdout);
        if !command.contains(&root.display().to_string()) {
            return;
        }
    } else {
        return;
    }

    unsafe {
        libc::kill(pid.0, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let alive = unsafe { libc::kill(pid.0, 0) == 0 };
        if !alive {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

impl From<String> for ProbeFailure {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

pub(crate) fn probe_environment(desktop: &SystemDesktop) -> Result<(), ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    if displays.is_empty() {
        return Err(ProbeFailure::Failed(
            "the system reported no displays".into(),
        ));
    }
    let active_display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?;
    let space_count = active_display
        .spaces
        .as_ref()
        .map(Vec::len)
        .unwrap_or_default();
    let ordinary_space_count = active_display
        .spaces
        .as_ref()
        .map(|spaces| {
            spaces
                .iter()
                .filter(|space| space.kind == slat_platform_api::legacy::SpaceType::UserDesktop)
                .count()
        })
        .unwrap_or_default();
    let display_summaries = displays
        .iter()
        .map(|display| {
            let ordinary = display
                .spaces
                .as_ref()
                .map(|spaces| {
                    spaces
                        .iter()
                        .filter(|space| {
                            space.kind == slat_platform_api::legacy::SpaceType::UserDesktop
                        })
                        .count()
                })
                .unwrap_or_default();
            format!(
                "{{\"id\":{},\"active\":{},\"ordinary_spaces\":{}}}",
                json_string(&display.id.0),
                display.is_active,
                ordinary
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    probe_log!(
        concat!(
            "environment displays:{} active_display:{} active_space:{:?} ",
            "active_display_spaces:{} active_ordinary_spaces:{}"
        ),
        displays.len(),
        active_display.id.0,
        active_space,
        space_count,
        ordinary_space_count
    );
    if let Some(spaces) = active_display.spaces.as_ref() {
        let described = spaces
            .iter()
            .map(|space| format!("{}:{:?}", space.id.0, space.kind))
            .collect::<Vec<_>>()
            .join(",");
        probe_log!("environment_space_kinds={described}");
    }
    emit_probe_event(&format!(
        concat!(
            "{{\"event\":\"environment\",\"display_count\":{},\"active_display\":{},",
            "\"active_space\":{},\"active_display_spaces\":{},\"active_ordinary_spaces\":{},",
            "\"displays\":[{}]}}"
        ),
        displays.len(),
        json_string(&active_display.id.0),
        active_space
            .map(|space| space.0.to_string())
            .unwrap_or_else(|| "null".into()),
        space_count,
        ordinary_space_count,
        display_summaries
    ));
    Ok(())
}
