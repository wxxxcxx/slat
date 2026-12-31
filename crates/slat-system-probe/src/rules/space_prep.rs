use crate::*;

/// The Space preparation every fixture case needs before it launches.
pub(crate) enum ProbeSpacePrep {
    /// The desktop is on the canonical user Space; `original` is where it was.
    Ready { original: SpaceId },
    /// The environment cannot host the case; the runner records BLOCKED.
    Skip(String),
}

/// Put the desktop on a deterministic user Space before the fixture launches.
///
/// `AXWindows` only lists the active Space, and every per-Space AppKit surface
/// binds to whichever Space is frontmost when it first orders in (ADR-0024).
/// A case that creates helper windows therefore has to start from a known user
/// Space, and choosing "whatever Space the user left open" makes the core
/// suite's result depend on that starting Space. The canonical Space is the
/// active display's first user Space in its managed-Space order, so every run
/// begins from the same Space; the original is restored afterwards.
///
/// A display that cannot offer that Space, or a switch that does not read back,
/// is `Skip` — the runner records BLOCKED, never PASS.
pub(crate) fn prepare_probe_space(
    desktop: &SystemDesktop,
    require_target: bool,
) -> Result<ProbeSpacePrep, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(display) = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
    else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: no active display reported".into(),
        ));
    };
    let Some(spaces) = display.spaces.as_ref() else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: the active display's Space inventory is unreadable".into(),
        ));
    };
    let Some(original) = display.current_space else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: the active display reported no current Space".into(),
        ));
    };
    let required = if require_target { 2 } else { 1 };
    let prepared = match canonical_user_space(spaces, required) {
        Ok(prepared) => prepared,
        Err(reason) => {
            return Ok(ProbeSpacePrep::Skip(format!(
                "space-prep: display {} {reason}",
                display.id.0
            )));
        }
    };
    if original == prepared {
        emit_probe_event(&format!(
            concat!(
                "{{\"event\":\"space_preparation\",\"status\":\"PASS\",",
                "\"original\":{},\"prepared\":{},\"switched\":false}}",
            ),
            original.0, prepared.0
        ));
        probe_log!(
            "space_prepared=already space:{} user_spaces:{:?}",
            prepared.0,
            user_space_ids(spaces)
        );
        return Ok(ProbeSpacePrep::Ready { original });
    }
    let outcome = desktop.switch_space(
        prepared,
        &display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    pump_main_loop(Duration::from_millis(700));
    let landed = desktop.current_space(&display.id).ok().flatten() == Some(prepared)
        && desktop.active_space().ok().flatten() == Some(prepared);
    if !landed {
        // A switch can land on the display without becoming the active Space.
        // Put the user back before reporting BLOCKED instead of leaving the
        // desktop on a Space the case never ran from.
        restore_probe_space(desktop, original);
        return Ok(ProbeSpacePrep::Skip(format!(
            "space-prep: could not switch from Space #{} to canonical user Space #{} (switch {outcome:?})",
            original.0, prepared.0
        )));
    }
    emit_probe_event(&format!(
        "{{\"event\":\"space_preparation\",\"status\":\"PASS\",\"original\":{},\"prepared\":{},\"switched\":true}}",
        original.0, prepared.0
    ));
    probe_log!(
        "space_prepared=switched original:{} prepared:{} outcome:{outcome:?}",
        original.0,
        prepared.0
    );
    Ok(ProbeSpacePrep::Ready { original })
}

/// The user Spaces a display manages, in the display's own managed-Space order.
pub(crate) fn user_space_ids(spaces: &[slat_platform_api::legacy::SpaceInfo]) -> Vec<SpaceId> {
    spaces
        .iter()
        .filter(|space| space.kind == SpaceType::UserDesktop)
        .map(|space| space.id)
        .collect()
}

/// The canonical fixture Space: the first user Space in managed-Space order.
///
/// The order is the display's, not a sorted id list, so the choice is the same
/// on every run without assuming low Space ids are user desktops.
pub(crate) fn canonical_user_space(
    spaces: &[slat_platform_api::legacy::SpaceInfo],
    required: usize,
) -> Result<SpaceId, String> {
    let user_spaces = user_space_ids(spaces);
    if user_spaces.len() < required {
        return Err(format!(
            "lists {} user Space(s); {required} required",
            user_spaces.len()
        ));
    }
    Ok(user_spaces[0])
}

/// Best-effort return to the Space the user was on before the case.
pub(crate) fn restore_probe_space(desktop: &SystemDesktop, original: SpaceId) {
    let Ok(displays) = desktop.displays() else {
        return;
    };
    let Some(display) = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
    else {
        return;
    };
    if display.current_space == Some(original) {
        return;
    }
    let outcome = desktop.switch_space(
        original,
        &display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    pump_main_loop(Duration::from_millis(700));
    probe_log!(
        "space_restored=space:{} outcome:{outcome:?} observed:{:?}",
        original.0,
        desktop.current_space(&display.id).ok().flatten()
    );
}
