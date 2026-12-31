use crate::*;

/// How long launch registration gets to report the windows it enumerated.
///
/// Successful registrations measured 21-44 ms on this host; the budget only
/// exists for a busy application, not an expected delay.
pub(crate) const LAUNCH_REGISTRATION_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the desktop gets to settle on a Space that can show the helper.
///
/// Launching an application while a fullscreen application owns the active
/// Space makes the system leave that Space; the switch completes on its own,
/// so waiting keeps the case runnable instead of turning its Space fact into a
/// failure.
pub(crate) const LAUNCH_REGISTRATION_SPACE_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const LAUNCH_REGISTRATION_SPACE_POLL: Duration = Duration::from_millis(50);

/// Whether `AXWindows` can list the helper's windows on the active Space.
///
/// `AXWindows` is scoped to the active Space (ADR-0034), so a window on another
/// Space is not enumerable — that is a true fact, not a registration miss.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LaunchRegistrationScope {
    /// Every helper window is listed on the active Space.
    Observable { active_space: SpaceId },
    /// At least one helper window lives on another Space.
    Elsewhere {
        active_space: SpaceId,
        windows_elsewhere: Vec<(WindowId, Vec<SpaceId>)>,
    },
    /// The Space facts the decision needs could not be read.
    Unreadable { reason: String },
}

pub(crate) fn launch_registration_scope(
    active_space: Option<SpaceId>,
    windows: &[(WindowId, Option<Vec<SpaceId>>)],
) -> LaunchRegistrationScope {
    let Some(active_space) = active_space else {
        return LaunchRegistrationScope::Unreadable {
            reason: "SkyLight reported no active Space".into(),
        };
    };
    let mut windows_elsewhere = Vec::new();
    for (window_id, spaces) in windows {
        let Some(spaces) = spaces else {
            return LaunchRegistrationScope::Unreadable {
                reason: format!(
                    "Space membership for window #{} was unavailable",
                    window_id.0
                ),
            };
        };
        // An empty membership list is not proof the window is elsewhere, the
        // same rule the desktop readers apply; only a readable list without the
        // active Space rules enumeration out.
        if !spaces.is_empty() && !spaces.contains(&active_space) {
            windows_elsewhere.push((*window_id, spaces.clone()));
        }
    }
    if windows_elsewhere.is_empty() {
        LaunchRegistrationScope::Observable { active_space }
    } else {
        LaunchRegistrationScope::Elsewhere {
            active_space,
            windows_elsewhere,
        }
    }
}

pub(crate) fn await_launch_registration_scope(
    desktop: &SystemDesktop,
    windows: &[WindowId],
    timeout: Duration,
) -> Result<LaunchRegistrationScope, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    loop {
        let active_space = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?;
        let memberships = windows
            .iter()
            .map(|window_id| {
                desktop
                    .spaces_of_window(*window_id)
                    .map(|spaces| (*window_id, spaces))
                    .map_err(|error| {
                        ProbeFailure::Failed(format!(
                            "Space membership for window #{}: {error}",
                            window_id.0
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let scope = launch_registration_scope(active_space, &memberships);
        if !matches!(scope, LaunchRegistrationScope::Elsewhere { .. }) || Instant::now() >= deadline
        {
            return Ok(scope);
        }
        CFRunLoop::run_in_mode(
            unsafe { kCFRunLoopDefaultMode },
            LAUNCH_REGISTRATION_SPACE_POLL.as_secs_f64(),
            false,
        );
    }
}

pub(crate) fn active_space_kind(desktop: &SystemDesktop, space: SpaceId) -> Option<SpaceType> {
    desktop
        .displays()
        .ok()?
        .into_iter()
        .find(|display| display.is_active)?
        .spaces?
        .into_iter()
        .find(|info| info.id == space)
        .map(|info| info.kind)
}

pub(crate) fn describe_windows(windows: &[(WindowId, Vec<SpaceId>)]) -> String {
    windows
        .iter()
        .map(|(window_id, spaces)| {
            let spaces = spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(",");
            format!("#{} in Spaces [{}]", window_id.0, spaces)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn describe_window_space_reads(desktop: &SystemDesktop, windows: &[WindowId]) -> String {
    windows
        .iter()
        .map(|window_id| match desktop.spaces_of_window(*window_id) {
            Ok(Some(spaces)) => {
                let spaces = spaces
                    .iter()
                    .map(|space| space.0.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("#{} -> [{}]", window_id.0, spaces)
            }
            Ok(None) => format!("#{} -> unavailable", window_id.0),
            Err(error) => format!("#{} -> unreadable({error})", window_id.0),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn helper_window_inventory_count(desktop: &SystemDesktop, pid: ProcessId) -> String {
    match desktop.window_bounds_inventory() {
        Ok(windows) => windows
            .iter()
            .filter(|window| window.pid == pid)
            .count()
            .to_string(),
        Err(error) => format!("unreadable({error})"),
    }
}

pub(crate) fn wait_for_file_path(path: &Path, timeout: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not become ready".into(),
    ))
}

pub(crate) fn wait_for_window_ids_path(
    path: &Path,
    timeout: Duration,
) -> Result<Vec<WindowId>, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path) {
            let ids: Vec<_> = text
                .lines()
                .filter_map(|line| line.trim().parse::<u32>().ok().map(WindowId))
                .collect();
            if !ids.is_empty() {
                return Ok(ids);
            }
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not report any window IDs".into(),
    ))
}

pub(crate) fn wait_for_pid_path(
    path: &Path,
    timeout: Duration,
) -> Result<slat_platform_api::legacy::ProcessId, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            return Ok(slat_platform_api::legacy::ProcessId(pid));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not report its pid".into(),
    ))
}

pub(crate) fn yes_no(value: bool) -> &'static str {
    if value { "granted" } else { "denied" }
}

pub(crate) fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
