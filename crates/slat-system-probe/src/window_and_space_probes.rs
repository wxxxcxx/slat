use crate::*;

pub(crate) fn probe_window(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: ProcessId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let context = probe_desktop_reads(desktop, window_ids, helper_pid)?;
    let expected_id = window_ids[0];
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    // The legacy all-in-one pass is not a regression case, so it has no
    // UNVERIFIED status to report: it needs the constraints to run its write
    // assertions and fails closed when the AX generation never published.
    let limits = context.limits.ok_or_else(|| {
        ProbeFailure::Failed(
            context
                .ax_unverified
                .unwrap_or_else(|| "window constraints were unreadable".into()),
        )
    })?;
    probe_window_writes(desktop, expected_id, context.display.visible_frame, limits)?;
    probe_manual_reconcile(desktop, window_ids, probe_root)?;
    probe_restore_visible_and_clamp(
        desktop,
        window_ids[0],
        *window_ids.get(2).ok_or_else(|| {
            ProbeFailure::Failed("restore probe needs three helper windows".into())
        })?,
        context.display.visible_frame,
    )?;
    probe_multidisplay_restore(desktop, window_ids[1], &displays)?;
    let _ = probe_space_switch(
        desktop,
        &context.display,
        &context.spaces,
        context.active_space,
    )?;
    probe_capture_and_standin(
        desktop,
        expected_id,
        context.display.visible_frame,
        context.active_space,
        probe_root,
    )?;
    Ok(())
}

pub(crate) fn probe_space_switch(
    desktop: &SystemDesktop,
    display: &slat_platform_api::legacy::DisplayInfo,
    spaces: &[slat_platform_api::legacy::SpaceId],
    original: slat_platform_api::legacy::SpaceId,
) -> Result<bool, ProbeFailure> {
    let Some(target) = spaces.iter().copied().find(|space| *space != original) else {
        probe_log!(
            "space_switch=skipped reason:single_space managed_spaces:{} active:{}",
            spaces.len(),
            original.0
        );
        return Ok(false);
    };

    let outcome = desktop.switch_space(
        target,
        &display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    pump_main_loop(Duration::from_millis(700));
    let target_observed = desktop
        .current_space(&display.id)
        .map_err(|error| ProbeFailure::Failed(format!("target Space readback: {error}")))?
        == Some(target)
        && desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("target active Space: {error}")))?
            == Some(target);

    let restore = desktop.switch_space(
        original,
        &display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    pump_main_loop(Duration::from_millis(700));
    let original_observed = desktop
        .current_space(&display.id)
        .map_err(|error| ProbeFailure::Failed(format!("restored Space readback: {error}")))?
        == Some(original)
        && desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("restored active Space: {error}")))?
            == Some(original);

    match (outcome, target_observed, restore, original_observed) {
        (SpaceSwitchOutcome::Switched, true, SpaceSwitchOutcome::Switched, true) => {
            probe_log!(
                "space_switch=passed original:{} target:{} restored:{}",
                original.0,
                target.0,
                original.0
            );
            Ok(true)
        }
        (SpaceSwitchOutcome::Unsupported, _, _, true) => {
            probe_log!(
                "space_switch=skipped reason:setter_unavailable original:{} target:{}",
                original.0,
                target.0
            );
            Ok(false)
        }
        (outcome, target_observed, restore, original_observed) => {
            Err(ProbeFailure::Failed(format!(
                concat!(
                    "Space switch probe failed: switch={outcome:?} ",
                    "target_observed={target_observed} restore={restore:?} ",
                    "original_observed={original_observed}"
                ),
                outcome = outcome,
                target_observed = target_observed,
                restore = restore,
                original_observed = original_observed
            )))
        }
    }
}

/// Wait until the helper's first window stops moving.
///
/// The fixture ends its window-fact sequence with a minimize/deminiaturize
/// cycle. The `restored` notification the probe waits for arrives while AppKit
/// is still putting the window back, and the WindowServer keeps reporting
/// intermediate frames for well over a second. A case that starts in that
/// window parks or writes the helper and then races the animation: the
/// WindowServer frame keeps changing under the assertion, and the application
/// answers `cannotComplete` to Accessibility while it animates. Three identical
/// WindowServer frames in a row is the settled state the cases are written
/// against.
pub(crate) fn wait_for_helper_settled(
    desktop: &SystemDesktop,
    window_id: WindowId,
    root: &Path,
) -> Result<(), ProbeFailure> {
    let complete_path = root.join("helper-sequence-complete");
    let mut previous = None;
    let mut identical = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = None;
    while Instant::now() < deadline {
        let frame = desktop.window_server_frame(window_id);
        let sequence_complete = complete_path.is_file();
        if sequence_complete && frame.is_some() && frame == previous {
            identical += 1;
            if identical >= 2 {
                probe_log!("helper_settled frame:{frame:?}");
                return Ok(());
            }
        } else {
            identical = 0;
        }
        last = frame;
        previous = frame;
        pump_main_loop(Duration::from_millis(150));
    }
    Err(ProbeFailure::Failed(format!(
        "helper window #{} never stopped moving or completing its fixture sequence; \
         sequence_complete={}, last WindowServer frame {last:?}",
        window_id.0,
        complete_path.is_file()
    )))
}

pub(crate) fn probe_restore_visible_and_clamp(
    desktop: &SystemDesktop,
    visible_id: WindowId,
    clamped_id: WindowId,
    visible_frame: Rect,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let offscreen = Rect::new(
        visible_frame.origin.x + visible_frame.size.width - 1.0,
        visible_frame.origin.y + visible_frame.size.height / 2.0 - 300.0,
        600.0,
        600.0,
    );
    retry_ax_action(desktop, visible_id, "park visible-restore probe", || {
        writer.write(visible_id, WriteIntent::park(offscreen))
    })?;
    // The application owns when the parked write lands, so poll the live frame
    // — read for this one window, never from the shared snapshot generation
    // this probe's own writes keep retiring.
    let parked = wait_for_live_frame(desktop, visible_id, "parked frame", |frame| {
        is_offscreen(frame, &[visible_frame])
    })?;
    if !is_offscreen(parked, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "the restore probe could not park the helper offscreen: {parked:?}"
        )));
    }
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[as_logical(visible_id)], &[as_logical(visible_id)]);
    let restored = match wait_for_live_frame(desktop, visible_id, "restored frame", |frame| {
        frame_is_visible(frame, &[visible_frame])
    }) {
        Ok(frame) if unrestored == 0 => frame,
        Ok(frame) => {
            return Err(ProbeFailure::Failed(format!(
                concat!(
                    "graceful restore did not place helper #{} in the visible area: ",
                    "unrestored={unrestored} frame={frame:?}"
                ),
                visible_id.0,
                unrestored = unrestored,
                frame = frame
            )));
        }
        Err(ProbeFailure::Failed(reason)) => {
            return Err(ProbeFailure::Failed(format!(
                "{reason}; unrestored={unrestored}"
            )));
        }
        Err(other) => return Err(other),
    };
    probe_log!(
        "graceful_restore=visible window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        visible_id.0,
        restored.size.width,
        restored.size.height,
        restored.origin.x,
        restored.origin.y
    );

    retry_ax_action(desktop, clamped_id, "park clamped-restore probe", || {
        writer.write(clamped_id, WriteIntent::park(offscreen))
    })?;
    let unrestored = service.graceful_restore(&[as_logical(clamped_id)], &[as_logical(clamped_id)]);
    let clamped = live_frame(desktop, clamped_id, "clamped frame readback")?;
    if unrestored != 0 || !frame_is_visible(clamped, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "system-clamped restore was not accepted as visible: unrestored={unrestored} frame={clamped:?}"
        )));
    }
    probe_log!(
        "graceful_restore=systemClamp window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        clamped_id.0,
        clamped.size.width,
        clamped.size.height,
        clamped.origin.x,
        clamped.origin.y
    );
    Ok(())
}

pub(crate) fn probe_multidisplay_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    displays: &[slat_platform_api::legacy::DisplayInfo],
) -> Result<(), ProbeFailure> {
    let Some(second_display) = displays.iter().find(|display| !display.is_active) else {
        probe_log!("multi_display_restore=skipped reason:single_display");
        return Ok(());
    };
    let visible = second_display.visible_frame;
    let destination = Rect::new(
        visible.origin.x + 30.0,
        visible.origin.y + 30.0,
        500.0,
        350.0,
    );
    let writer = SystemWindowWriter::new();
    retry_ax_action(desktop, window_id, "move helper to second display", || {
        writer.write(window_id, WriteIntent::place(destination, false))
    })?;
    let before = wait_for_live_frame(desktop, window_id, "second-display readback", |frame| {
        frame_is_visible(frame, &[visible])
    })?;
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[as_logical(window_id)], &[]);
    let after = live_frame(desktop, window_id, "second-display restore readback")?;
    if unrestored != 0 || after != before || !diagnostics.0.borrow().is_empty() {
        return Err(ProbeFailure::Failed(format!(
            concat!(
                "a visible second-display window was not left alone: ",
                "before={before:?} after={after:?} unrestored={unrestored} diagnostics={:?}"
            ),
            diagnostics.0.borrow(),
            before = before,
            after = after,
            unrestored = unrestored
        )));
    }
    probe_log!(
        "multi_display_restore=passed display:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        second_display.id.0,
        after.size.width,
        after.size.height,
        after.origin.x,
        after.origin.y
    );
    Ok(())
}
