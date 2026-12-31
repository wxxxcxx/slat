use super::probe::DISPLAY_DIRECTIONS;
use crate::*;

pub(super) fn read_window_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} frame readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} frame is unreadable")))
}

pub(super) fn restore_probe_window(
    desktop: &SystemDesktop,
    window_id: WindowId,
    source_space: slat_platform_api::legacy::SpaceId,
    source_display: &slat_platform_api::legacy::DisplayInfo,
    source_frame: Rect,
) -> Result<(), ProbeFailure> {
    let mut failures = Vec::new();
    let membership_restored = match desktop.spaces_of_window(window_id) {
        Ok(Some(spaces)) if spaces.as_slice() == [source_space] => true,
        Ok(Some(_)) | Ok(None) => false,
        Err(error) => {
            failures.push(format!("read membership before cleanup: {error}"));
            false
        }
    };
    if !membership_restored {
        match desktop.move_windows_to_space(&[window_id], source_space) {
            slat_platform_api::legacy::WindowSpaceMoveOutcome::Dispatched
            | slat_platform_api::legacy::WindowSpaceMoveOutcome::Indeterminate => {
                if let Err(error) =
                    wait_for_exact_window_space(desktop, window_id, source_space, "cleanup")
                {
                    failures.push(error);
                }
            }
            slat_platform_api::legacy::WindowSpaceMoveOutcome::Unsupported
            | slat_platform_api::legacy::WindowSpaceMoveOutcome::Failed => {
                failures.push("move window back to source Space failed".into());
            }
        }
    }
    match desktop.switch_space(
        source_space,
        &source_display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    ) {
        // The probe never arms the override slot, so a readback cannot be
        // interrupted; the arm exists for exhaustiveness only.
        slat_platform_api::legacy::SpaceSwitchOutcome::Switched
        | slat_platform_api::legacy::SpaceSwitchOutcome::Noop
        | slat_platform_api::legacy::SpaceSwitchOutcome::Superseded => {}
        slat_platform_api::legacy::SpaceSwitchOutcome::Unsupported
        | slat_platform_api::legacy::SpaceSwitchOutcome::Failed => {
            failures.push("switch to source Space failed".into());
        }
    }
    if let Err(error) =
        SystemWindowWriter::new().write(window_id, WriteIntent::place(source_frame, false))
    {
        failures.push(format!("restore source frame failed: {error}"));
    } else if let Err(error) = wait_for_window_frame(desktop, window_id, source_frame, "cleanup") {
        failures.push(error);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "container display move cleanup failed: {}",
            failures.join("; ")
        )))
    }
}

pub(super) fn wait_for_window_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match read_window_frame(desktop, window_id, label) {
            Ok(observed) if frames_match_with_accessibility_rounding(observed, expected) => {
                return Ok(());
            }
            Ok(observed) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} left window #{} at {observed:?}, expected {expected:?}",
                    window_id.0
                ));
            }
            Err(error) if Instant::now() >= deadline => return Err(format!("{error:?}")),
            Ok(_) | Err(_) => pump_main_loop(Duration::from_millis(50)),
        }
    }
}

pub(super) fn wait_for_exact_window_space(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected_space: slat_platform_api::legacy::SpaceId,
    label: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.as_slice() == [expected_space] => return Ok(()),
            Ok(other) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} left window #{} in {other:?}, expected only Space #{}",
                    window_id.0, expected_space.0
                ));
            }
            Err(error) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} could not read window #{} membership: {error}",
                    window_id.0
                ));
            }
            Ok(_) | Err(_) => pump_main_loop(Duration::from_millis(50)),
        }
    }
}

pub(super) fn rpc_window_id_is(value: &serde_json::Value, expected: WindowId) -> bool {
    value
        .as_str()
        .and_then(|value| value.parse::<u32>().ok())
        .map(WindowId)
        == Some(expected)
}

pub(super) fn display_move_directions(
    displays: &[slat_platform_api::legacy::DisplayInfo],
    source: &slat_platform_api::legacy::DisplayId,
    target: &slat_platform_api::legacy::DisplayId,
) -> Option<(FocusDirection, FocusDirection)> {
    let direction_to = DISPLAY_DIRECTIONS.into_iter().find(|direction| {
        slat_platform_api::legacy::adjacent_display(displays, source, *direction)
            .is_some_and(|display| &display.id == target)
    })?;
    let direction_back = DISPLAY_DIRECTIONS.into_iter().find(|direction| {
        slat_platform_api::legacy::adjacent_display(displays, target, *direction)
            .is_some_and(|display| &display.id == source)
    })?;
    Some((direction_to, direction_back))
}

pub(super) fn frames_match_with_accessibility_rounding(observed: Rect, expected: Rect) -> bool {
    const ACCESSIBILITY_ROUNDING_TOLERANCE: f64 = 1.0;
    (observed.origin.x - expected.origin.x).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.origin.y - expected.origin.y).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.width - expected.size.width).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.height - expected.size.height).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
}
