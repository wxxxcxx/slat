use super::probe::RECONCILE_RPC_TIMEOUT;
use crate::restore_probes::send_probe_rpc;
use crate::*;

pub(super) const FAILURE_DUMP_ARTIFACT: &str = "reconcile-failure-dump.json";
const SPACE_PRECONDITION_TIMEOUT: Duration = Duration::from_secs(3);
const SPACE_PRECONDITION_INTERVAL: Duration = Duration::from_millis(100);

/// The single Space every helper belongs to, or the split that prevents one.
///
/// A helper with no readable Space, or helpers spread over more than one
/// Space, cannot be chained by a daemon that only knows its current Space, so
/// the caller must repair or refuse the fixture instead of waiting for
/// adoption.
pub(super) fn shared_helper_space(
    membership: &[(WindowId, Vec<slat_platform_api::legacy::SpaceId>)],
) -> Result<slat_platform_api::legacy::SpaceId, String> {
    let mut spaces = Vec::new();
    for (window_id, window_spaces) in membership {
        if window_spaces.is_empty() {
            return Err(format!("helper #{} reported no Space", window_id.0));
        }
        for space in window_spaces {
            if !spaces.contains(space) {
                spaces.push(*space);
            }
        }
    }
    match spaces.as_slice() {
        [space] => Ok(*space),
        [] => Err("no helper reported a Space".into()),
        _ => Err(format!(
            "helpers are split across Spaces: {}",
            membership
                .iter()
                .map(|(window_id, window_spaces)| {
                    format!("#{} -> {:?}", window_id.0, window_spaces)
                })
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub(super) fn helper_space_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<Vec<(WindowId, Vec<slat_platform_api::legacy::SpaceId>)>, ProbeFailure> {
    window_ids
        .iter()
        .map(|window_id| {
            desktop
                .spaces_of_window(*window_id)
                .map(|spaces| (*window_id, spaces.unwrap_or_default()))
                .map_err(|error| {
                    ProbeFailure::Failed(format!(
                        "reconcile helper #{} Space read: {error}",
                        window_id.0
                    ))
                })
        })
        .collect()
}

fn wait_for_helper_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    accept: impl Fn(&[(WindowId, Vec<slat_platform_api::legacy::SpaceId>)]) -> bool,
) -> Result<Vec<(WindowId, Vec<slat_platform_api::legacy::SpaceId>)>, ProbeFailure> {
    let deadline = Instant::now() + SPACE_PRECONDITION_TIMEOUT;
    loop {
        let membership = helper_space_membership(desktop, window_ids)?;
        if accept(&membership) {
            return Ok(membership);
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "reconcile helper Space precondition did not settle: {membership:?}"
            )));
        }
        pump_main_loop(SPACE_PRECONDITION_INTERVAL);
    }
}

/// Make every reconcile helper live in the Space the daemon will adopt.
///
/// The helpers are created by a separate AppKit process whose
/// orderFront/activate can move the desktop to another Space mid-creation, and
/// a helper created before that switch stays behind. Normalize instead of
/// reporting "never adopted" six seconds later: activate the Space the helpers
/// share, or move a split fixture back onto the active Space.
pub(super) fn normalize_reconcile_space(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<(), ProbeFailure> {
    let display = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("reconcile display read: {error}")))?
        .into_iter()
        .find(|display| display.is_active)
        .ok_or_else(|| ProbeFailure::Failed("reconcile probe had no active display".into()))?;
    let membership = wait_for_helper_membership(desktop, window_ids, |membership| {
        membership
            .iter()
            .all(|(_, window_spaces)| !window_spaces.is_empty())
    })?;
    match shared_helper_space(&membership) {
        Ok(target) => {
            let current = desktop
                .current_space(&display.id)
                .map_err(|error| ProbeFailure::Failed(format!("reconcile current Space: {error}")))?
                .ok_or_else(|| {
                    ProbeFailure::Failed("reconcile display reported no current Space".into())
                })?;
            if current == target {
                probe_log!(
                    "reconcile_space=current space:{} helpers:{}",
                    target.0,
                    window_ids.len()
                );
                return Ok(());
            }
            probe_log!(
                "reconcile_space=switching from:{} to:{}",
                current.0,
                target.0
            );
            match desktop.switch_space(
                target,
                &display.id,
                slat_platform_api::legacy::SpaceSwitchAnimation::System,
                slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
                None,
            ) {
                SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {}
                outcome => {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space switch to #{} was {}",
                        target.0,
                        outcome.as_str()
                    )));
                }
            }
            let deadline = Instant::now() + SPACE_PRECONDITION_TIMEOUT;
            loop {
                let current = desktop.current_space(&display.id).ok().flatten();
                let active = desktop.active_space().ok().flatten();
                if current == Some(target) && active == Some(target) {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space switch to #{} did not settle: current={current:?} active={active:?}",
                        target.0
                    )));
                }
                pump_main_loop(SPACE_PRECONDITION_INTERVAL);
            }
            Ok(())
        }
        Err(split) => {
            let active = desktop
                .active_space()
                .map_err(|error| ProbeFailure::Failed(format!("reconcile active Space: {error}")))?
                .ok_or_else(|| {
                    ProbeFailure::Failed("reconcile probe had no active Space".into())
                })?;
            probe_log!(
                "reconcile_space=repairing split:{} target:{}",
                split,
                active.0
            );
            match desktop.move_windows_to_space(window_ids, active) {
                slat_platform_api::legacy::WindowSpaceMoveOutcome::Dispatched
                | slat_platform_api::legacy::WindowSpaceMoveOutcome::Indeterminate => {}
                outcome => {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space split could not be repaired ({outcome:?}): {split}"
                    )));
                }
            }
            wait_for_helper_membership(
                desktop,
                window_ids,
                |membership| matches!(shared_helper_space(membership), Ok(space) if space == active),
            )?;
            probe_log!("reconcile_space=repaired space:{}", active.0);
            Ok(())
        }
    }
}

/// Persist a failure-time `dump` so the next reader can tell a daemon that
/// never chained the window from a layout command that never wrote a frame.
pub(super) fn capture_failure_dump(socket: &Path, daemon_root: &Path) {
    let directory = std::env::var_os(EVIDENCE_DIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| daemon_root.to_path_buf());
    let response = send_probe_rpc(
        socket,
        r#"{"id":"reconcile-failure-dump","method":"dump"}"#,
        RECONCILE_RPC_TIMEOUT,
    );
    match response.and_then(|response| {
        write_failure_dump(&directory, &response)
            .map_err(|error| ProbeFailure::Failed(format!("write failure dump: {error}")))
    }) {
        Ok(path) => probe_log!("reconcile_failure_dump={}", path.display()),
        Err(error) => probe_log!("reconcile_failure_dump=unavailable error:{error:?}"),
    }
}

pub(super) fn write_failure_dump(directory: &Path, contents: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let path = directory.join(FAILURE_DUMP_ARTIFACT);
    fs::write(&path, contents)?;
    Ok(path)
}
