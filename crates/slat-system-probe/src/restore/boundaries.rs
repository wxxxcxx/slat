use super::daemon::ProbeDiagnostics;
use super::shutdown::park_for_restore;
use crate::*;

pub(crate) fn probe_restore_skip_boundaries(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: slat_platform_api::legacy::ProcessId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("boundary display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for restore boundaries".into()))?;
    let writer = SystemWindowWriter::new();
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);

    park_for_restore(desktop, window_ids[2], visible)?;
    retry_ax_action(desktop, window_ids[2], "minimize restore boundary", || {
        writer.minimize(window_ids[2])
    })?;
    wait_for_live_fact(
        desktop,
        window_ids[2],
        "minimized restore boundary",
        FACT_WAIT_ATTEMPTS,
        |window| window.is_minimized,
    )?;
    let before_minimized =
        wait_for_settled_live_frame(desktop, window_ids[2], "minimized boundary frame")?;
    let unrestored = service.graceful_restore(
        &window_ids
            .iter()
            .map(|id| as_logical(*id))
            .collect::<Vec<_>>(),
        &[],
    );
    let after_minimized =
        wait_for_settled_live_frame(desktop, window_ids[2], "minimized boundary frame")?;
    if unrestored != 1 || before_minimized != after_minimized {
        return Err(ProbeFailure::Failed(format!(
            "minimized helper was moved or its skip was not counted: \
             before={before_minimized:?} after={after_minimized:?} count={unrestored}"
        )));
    }
    probe_log!("graceful_restore_boundary=minimized left_alone_counted");

    park_for_restore(desktop, window_ids[0], visible)?;
    let frame = live_frame(desktop, window_ids[0], "hide boundary frame")?;
    let activation_click = post_mouse_pair_async(center(frame), CGEventFlags::empty());
    pump_main_loop(Duration::from_millis(350));
    activation_click
        .join()
        .map_err(|_| ProbeFailure::Failed("hide boundary activation click failed".into()))?;
    if !desktop.activate_application(helper_pid) {
        return Err(ProbeFailure::Failed(
            "NSRunningApplication could not activate the hide-boundary helper".into(),
        ));
    }
    let activation_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < activation_deadline
        && !desktop.application_is_active(helper_pid)
    {
        pump_main_loop(Duration::from_millis(50));
    }
    if !desktop.application_is_active(helper_pid) {
        return Err(ProbeFailure::Failed(
            "hide-boundary helper never became the active application".into(),
        ));
    }
    if unsafe { libc::kill(helper_pid.0, libc::SIGUSR1) } != 0 {
        return Err(ProbeFailure::Failed(format!(
            "request helper hide: {}",
            std::io::Error::last_os_error()
        )));
    }
    let status_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < status_deadline
        && !probe_root.join("visibility-status").is_file()
    {
        pump_main_loop(Duration::from_millis(50));
    }
    let visibility_status = fs::read_to_string(probe_root.join("visibility-status"))
        .unwrap_or_else(|_| "<missing>".into());
    let hidden_deadline = std::time::Instant::now() + Duration::from_secs(4);
    let mut hidden_observed = false;
    while std::time::Instant::now() < hidden_deadline {
        // A hidden window is a WindowServer fact: the inventory still lists the
        // record and reports it off screen. The application's own answer fills
        // in when the WindowServer reports it on screen but AX says hidden; an
        // unreadable application cannot prove the window is visible.
        let fact = read_live_window_fact(desktop, window_ids[0]).ok();
        let hidden_by_window_server = fact
            .as_ref()
            .and_then(|fact| fact.window_record())
            .is_some_and(|window| !window.is_on_screen);
        let hidden_by_ax = fact
            .as_ref()
            .is_some_and(|fact| fact.facts().is_none_or(|window| window.is_hidden));
        if hidden_by_window_server || hidden_by_ax {
            hidden_observed = true;
            break;
        }
        pump_main_loop(Duration::from_millis(50));
    }
    if hidden_observed {
        let before_hidden =
            wait_for_settled_live_frame(desktop, window_ids[0], "hidden boundary frame")?;
        let unrestored = service.graceful_restore(&[as_logical(window_ids[0])], &[]);
        let after_hidden =
            wait_for_settled_live_frame(desktop, window_ids[0], "hidden boundary frame")?;
        if unrestored != 1 || before_hidden != after_hidden {
            return Err(ProbeFailure::Failed(format!(
                "hidden helper was moved or its skip was not counted: \
                 before={before_hidden:?} after={after_hidden:?} count={unrestored}"
            )));
        }
        probe_log!("graceful_restore_boundary=hidden left_alone_counted");
    } else {
        let _ = unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) };
        return Err(ProbeFailure::Failed(format!(
            "real hide boundary could not be established through the helper application's \
             NSApplication.hide; helper_status={visibility_status:?}"
        )));
    }
    if unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) } != 0 {
        return Err(ProbeFailure::Failed(format!(
            "request helper unhide: {}",
            std::io::Error::last_os_error()
        )));
    }

    let mut filter = WindowFilterOptions::anywhere_any_window();
    filter.excludes_own_process_windows = false;
    // This scan measures AX frame readability, so it needs the snapshot; a
    // retired generation is retried rather than counted as an unreadable frame.
    let unreadable = read_windows_settled(desktop, filter, None, "unreadable scan")?
        .into_iter()
        .filter_map(|window| desktop.live_window(window.id).ok().flatten())
        .filter(|window| window.frame.is_none())
        .count();
    if unreadable == 0 {
        probe_log!(
            "unreadable_frame=not_observed reason:no_safe_real_window_with_missing_ax_frame"
        );
    } else {
        probe_log!("unreadable_frame=observed count:{unreadable} no_write_attempted");
    }
    let _ = unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) };
    wait_for_live_fact(
        desktop,
        window_ids[0],
        "unhidden restore boundary",
        FACT_WAIT_ATTEMPTS,
        |window| !window.is_hidden,
    )?;
    // Shared probe seam: empty activation options, no all-windows request
    // (ADR-0026).
    let _ = desktop.activate_application(helper_pid);
    pump_main_loop(Duration::from_millis(500));
    Ok(())
}

/// Attempts one boundary fact gets: ten per second for the three-second wait
/// the boundary checks were written against.
const FACT_WAIT_ATTEMPTS: usize = 30;
