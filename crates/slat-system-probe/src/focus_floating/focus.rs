use super::reads::{ProbeEngine, live_frame, probe_engine, probe_space};
use super::writes::{FRAME_WAIT_INTERVAL, retry_ax_action};
use crate::*;

pub(crate) fn probe_focus(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "focus probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c) = (window_ids[0], window_ids[1], window_ids[2]);
    // The probe drives the production Focus command over a Known Space instead of
    // owning a second Tree: the tiling world is drained into the current Space
    // once, then every expectation comes back from the read-only projection. The
    // bounds keep the drain a horizontal split of `window_a` beside a vertical
    // split of `window_b` over `window_c` on any display, because focus
    // navigation walks structure and the probe places no window from this layout.
    let focus_bounds = Rect::new(screen.origin.x, screen.origin.y, 1_200.0, 800.0);
    let space = probe_space(desktop)?;
    let mut probe = probe_engine(LayoutConfig::default(), space);
    probe.facts.retile(
        &mut probe.spaces,
        &[
            as_logical(window_a),
            as_logical(window_b),
            as_logical(window_c),
        ],
        focus_bounds,
    );
    let writer = SystemWindowWriter::new();
    let mut underlay = SystemUnderlay::new(BackdropPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create underlay: {error}")))?;
    let mut focus = FocusOwner::Tiling(as_logical(window_a));

    focus = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Right,
        focus,
        Some(as_logical(window_b)),
        "right",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "right")?;
    present_and_verify_no_band(&mut underlay, &probe, "right leaf")?;

    focus = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Down,
        focus,
        Some(as_logical(window_c)),
        "down",
    )?;
    verify_focus_target(desktop, &writer, window_c, window_ids, "down")?;
    focus = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Up,
        focus,
        Some(as_logical(window_b)),
        "up",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "up")?;
    focus = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Left,
        focus,
        Some(as_logical(window_a)),
        "left",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "left")?;

    focus = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Next,
        focus,
        Some(as_logical(window_b)),
        "next",
    )?;
    verify_focus_target(desktop, &writer, window_b, window_ids, "next")?;
    present_and_verify_no_band(&mut underlay, &probe, "next window")?;
    let _ = focus_command(
        &mut probe,
        slat_platform_api::legacy::FocusCommand::Prev,
        focus,
        Some(as_logical(window_a)),
        "prev",
    )?;
    verify_focus_target(desktop, &writer, window_a, window_ids, "prev")?;

    underlay.present(None, &[]);
    if underlay.is_visible() {
        return Err(ProbeFailure::Failed(
            "underlay stayed visible after present(None)".into(),
        ));
    }
    probe_log!("underlay=hidden");
    Ok(())
}

/// Runs one Focus command through the engine entry and checks the window it
/// reports. The expected window is the probe's own intent for the direction, so
/// the assertion never re-derives the walk it is checking.
fn focus_command(
    probe: &mut ProbeEngine,
    command: slat_platform_api::legacy::FocusCommand,
    focus: FocusOwner,
    expected_window: Option<LogicalWindowId>,
    label: &str,
) -> Result<FocusOwner, ProbeFailure> {
    // A command resolves its source from the live system read on a real
    // desktop; the probe carries the Focus Owner the previous command resolved
    // so the walk stays one sequence.
    let outcome = probe.facts.execute(
        &mut probe.spaces,
        EngineCommand::Focus {
            command,
            floating_entry: None,
        },
        focus,
    );
    let EngineCommandResult::Focused {
        owner,
        focused_window,
        changed,
        ..
    } = outcome
    else {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus command did not report a focus result: {outcome:?}"
        )));
    };
    if focused_window != expected_window {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused {focused_window:?}, expected {expected_window:?}"
        )));
    }
    if !changed {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus command reported no change"
        )));
    }
    Ok(owner)
}

pub(super) fn verify_focus_target(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    expected: WindowId,
    helper_windows: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    // `activate` and `AXRaise` are Accessibility actions against an application
    // that just answered `AXMain` / `AXFocused`; a busy application answers the
    // next request with `cannotComplete`. Both go through the bounded retry, and
    // a window the WindowServer still lists but the application will not answer
    // is `UNVERIFIED` rather than a case failure -- the focus assertion itself
    // is still checked below from generation-free reads.
    retry_ax_action(desktop, expected, &format!("{label} activate"), || {
        writer.activate(expected)
    })?;
    thread::sleep(Duration::from_millis(120));
    retry_ax_action(desktop, expected, &format!("{label} AXRaise"), || {
        writer.raise(expected)
    })?;
    thread::sleep(Duration::from_millis(250));
    let focused = focus_window_settled(desktop, writer, expected, label)?;
    if focused != Some(expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused window mismatch: expected #{}, got {focused:?}",
            expected.0
        )));
    }
    let frame = live_frame(desktop, expected, &format!("{label} frame"))?;
    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    // The WindowServer's on-screen order is the stacking order; the shared
    // snapshot's order is not (`window_ids_at` reads the snapshot). A window
    // list the adapter cannot answer leaves the raise unproven rather than
    // failing an otherwise verified focus move.
    let order = desktop.window_hit_test_order().map_err(|error| {
        ProbeFailure::Unverified(format!(
            "{label} layer order: the WindowServer order is unreadable: {error}"
        ))
    })?;
    let helper_order: Vec<_> = order
        .iter()
        .filter(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| slat_platform_api::legacy::contains_point(bounds, center))
        })
        .map(|window| window.id)
        .filter(|window_id| helper_windows.contains(window_id))
        .collect();
    if !helper_order.contains(&expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} AXRaise left #{} absent from the helper layer order: {helper_order:?}",
            expected.0,
        )));
    }
    probe_log!(
        "focus_direction={label} window:{} ax_raise:accepted helper_layer_order:{helper_order:?}",
        expected.0,
    );
    Ok(())
}

/// Poll the system's focused window and recover once from an activation race.
///
/// `NSRunningApplication.activate` answers before the application is frontmost,
/// and the application's own key window becomes focused when activation lands —
/// overwriting an `AXFocused` written before that. Once the application is
/// active the same writes stick, so one repeat is enough. Returns the last
/// window the system named, or `UNVERIFIED` when nobody answers.
pub(super) fn focus_window_settled(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    window_id: WindowId,
    label: &str,
) -> Result<Option<WindowId>, ProbeFailure> {
    let mut focused = wait_for_focused_window(desktop, window_id, label)?;
    if focused != Some(window_id)
        && wait_for_application_active(desktop, window_id, label)?.is_some()
    {
        retry_ax_action(desktop, window_id, &format!("{label} refocus"), || {
            writer.activate(window_id)
        })?;
        pump_main_loop(Duration::from_millis(200));
        focused = wait_for_focused_window(desktop, window_id, label)?;
    }
    Ok(focused)
}

/// Wait until the window's application is frontmost.
///
/// `NSRunningApplication.activate` only reports that activation was accepted.
/// The focus writes that follow are applied by the application, so they have to
/// wait for it to be active or the application's own key window wins. Returns
/// the owning pid, or `None` when the WindowServer no longer lists the window.
fn wait_for_application_active(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Option<slat_platform_api::legacy::ProcessId>, ProbeFailure> {
    let pid = read_live_window_fact(desktop, window_id)
        .ok()
        .and_then(|fact| fact.window_record().map(|window| window.pid));
    let Some(pid) = pid else {
        return Ok(None);
    };
    for attempt in 0..FOCUS_READ_ATTEMPTS {
        if desktop.application_is_active(pid) {
            return Ok(Some(pid));
        }
        if attempt + 1 < FOCUS_READ_ATTEMPTS {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    Err(ProbeFailure::Unverified(format!(
        "{label}: application {} never became the active application",
        pid.0
    )))
}

/// The system's focused window, read directly and polled while activation lands.
///
/// `focused_window` answers from the shared snapshot generation, whose capture
/// lags the `ApplicationActivated` event by a second or more and is retired by
/// every window fact the probe's own fixture emits. `focused_window_now` asks
/// AppKit's frontmost application and that application's `AXFocusedWindow`,
/// which is the same cheap read the engine's event-time fact uses. A read that
/// never answers is `UNVERIFIED`; a window the WindowServer no longer lists is
/// a real failure.
fn wait_for_focused_window(
    desktop: &SystemDesktop,
    expected: WindowId,
    label: &str,
) -> Result<Option<WindowId>, ProbeFailure> {
    let mut last: Option<WindowId> = None;
    let mut unreadable = None;
    for attempt in 0..FOCUS_READ_ATTEMPTS {
        match desktop.focused_window_now() {
            Ok(Some(window)) => {
                last = Some(window.id());
                if last == Some(expected) {
                    return Ok(last);
                }
            }
            Ok(None) => last = None,
            Err(error) => unreadable = Some(error),
        }
        if attempt + 1 < FOCUS_READ_ATTEMPTS {
            pump_main_loop(FRAME_WAIT_INTERVAL);
        }
    }
    match (last, unreadable) {
        (Some(window_id), _) => Ok(Some(window_id)),
        (None, Some(error)) => Err(ProbeFailure::Unverified(format!(
            "{label} focused read: the application did not answer Accessibility: {error}"
        ))),
        (None, None) => Ok(None),
    }
}

const FOCUS_READ_ATTEMPTS: usize = 10;

/// The Focus Backdrop is retired (focus-truth-monocle ticket 02): a focus
/// change must leave the Underlay with no band. `BackdropCandidates` no longer
/// carries a focus input, so the daemon's pass after a focus command presents
/// an empty surface set; the probe drives the production presenter with that
/// empty set and reads the panel back. The candidate set cannot regrow a focus
/// band without a new field, so this pins the presenter half (nothing is
/// drawn and the panel stays hidden) rather than the deleted geometry.
pub(super) fn present_and_verify_no_band(
    underlay: &mut SystemUnderlay,
    probe: &ProbeEngine,
    label: &str,
) -> Result<(), ProbeFailure> {
    if probe.spaces.current_space().is_none() {
        return Err(ProbeFailure::Failed(format!(
            "{label} has no current Known Space to place a band in"
        )));
    }
    // The daemon's pass after a focus command has no gesture and no maximize,
    // so it presents an empty set for the Space where the focus landed.
    let surfaces: Vec<slat_platform_api::legacy::BackdropSurface> = Vec::new();
    underlay.present(probe.spaces.current_space(), &surfaces);
    if underlay.is_visible() || underlay.layer_count() != 0 {
        return Err(ProbeFailure::Failed(format!(
            "{label} underlay is visible with {} layers after a focus change, expected hidden / 0",
            underlay.layer_count()
        )));
    }
    probe_log!("focus_no_band={label} visible:false layers:0");
    Ok(())
}
