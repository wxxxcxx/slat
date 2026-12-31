use crate::*;

pub(crate) fn schedule_probe_on_run_loop(case: Option<ProbeCase>) {
    unsafe extern "C-unwind" {
        fn CFAbsoluteTimeGetCurrent() -> f64;
    }

    unsafe extern "C-unwind" fn fire(_timer: *mut CFRunLoopTimer, info: *mut c_void) {
        let case = unsafe { *Box::from_raw(info.cast::<Option<ProbeCase>>()) };
        report_probe_result(case, run_probe(case));
    }

    let Some(run_loop) = CFRunLoop::current() else {
        report_probe_result(
            case,
            Err(ProbeFailure::Failed(
                "current CFRunLoop unavailable at probe start".into(),
            )),
        );
    };
    let fire_date = unsafe { CFAbsoluteTimeGetCurrent() } + 0.1;
    let info = Box::into_raw(Box::new(case));
    let mut context = CFRunLoopTimerContext {
        version: 0,
        info: info.cast(),
        retain: None,
        release: None,
        copyDescription: None,
    };
    let Some(timer) =
        (unsafe { CFRunLoopTimer::new(None, fire_date, 0.0, 0, 0, Some(fire), &mut context) })
    else {
        unsafe { drop(Box::from_raw(info)) };
        report_probe_result(
            case,
            Err(ProbeFailure::Failed(
                "probe CFRunLoopTimer was not created".into(),
            )),
        );
    };
    run_loop.add_timer(Some(&timer), unsafe { kCFRunLoopDefaultMode });
    // The run loop retains the timer; the process exits from its callback.
    std::mem::forget(timer);
}

pub(crate) fn space_kind_label(kind: SpaceType) -> &'static str {
    match kind {
        SpaceType::UserDesktop => "user",
        SpaceType::FullscreenApp => "fullscreen",
        SpaceType::Other(_) => "other",
    }
}

pub(crate) fn space_kind_for(
    displays: &[slat_platform_api::legacy::DisplayInfo],
    space: SpaceId,
) -> Option<SpaceType> {
    displays.iter().find_map(|display| {
        display
            .spaces
            .as_ref()?
            .iter()
            .find(|info| info.id == space)
            .map(|info| info.kind)
    })
}

pub(crate) fn optional_json_string(value: Option<&str>) -> String {
    value.map(json_string).unwrap_or_else(|| "null".into())
}

pub(crate) fn render_space_state(
    display_list: &[slat_platform_api::legacy::DisplayInfo],
    active_space: Option<SpaceId>,
) -> String {
    let displays = display_list
        .iter()
        .map(|display| {
            let spaces = match display.spaces.as_ref() {
                Some(spaces) => format!(
                    "[{}]",
                    spaces
                        .iter()
                        .map(|info| format!(
                            "{{\"id\":{},\"kind\":{},\"kind_raw\":{}}}",
                            info.id.0,
                            json_string(space_kind_label(info.kind)),
                            info.kind.raw()
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                None => "null".to_string(),
            };
            format!(
                "{{\"id\":{},\"name\":{},\"active\":{},\"current_space\":{},\"spaces\":{}}}",
                json_string(&display.id.0),
                json_string(&display.name),
                display.is_active,
                display
                    .current_space
                    .map(|space| space.0.to_string())
                    .unwrap_or_else(|| "null".into()),
                spaces
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let active_kind = active_space.and_then(|space| space_kind_for(display_list, space));
    format!(
        "{{\"active_space\":{},\"active_kind\":{},\"active_kind_raw\":{},\"displays\":[{}]}}",
        active_space
            .map(|space| space.0.to_string())
            .unwrap_or_else(|| "null".into()),
        active_kind
            .map(|kind| json_string(space_kind_label(kind)))
            .unwrap_or_else(|| "null".into()),
        active_kind
            .map(|kind| kind.raw().to_string())
            .unwrap_or_else(|| "null".into()),
        displays
    )
}

pub(crate) fn read_space_state(
    desktop: &SystemDesktop,
) -> Result<(Vec<slat_platform_api::legacy::DisplayInfo>, Option<SpaceId>), String> {
    let displays = desktop
        .displays()
        .map_err(|error| format!("display enumeration: {error}"))?;
    let active_space = desktop
        .active_space()
        .map_err(|error| format!("active Space: {error}"))?;
    Ok((displays, active_space))
}

/// Report the live Space topology, and optionally perform one explicit switch.
///
/// The runner decides which ordinary user Space to normalize to; this entry
/// point only reads and writes through the production adapter, so the switch
/// behaves exactly like a daemon-driven one (ADR-0033's system gesture).
pub(crate) fn run_space_request(request: SpaceRequest) -> ! {
    let desktop = SystemDesktop::new();
    let read = read_space_state(&desktop);
    let (before_displays, before_active, read_error) = match read {
        Ok((displays, active)) => (displays, active, None),
        Err(error) => (Vec::new(), None, Some(error)),
    };
    match request {
        SpaceRequest::State => {
            let status = if read_error.is_some() {
                "BLOCKED"
            } else {
                "PASS"
            };
            emit_probe_event(&format!(
                "{{\"event\":\"space_state\",\"status\":{},\"reason\":{},\"state\":{}}}",
                json_string(status),
                optional_json_string(read_error.as_deref()),
                render_space_state(&before_displays, before_active)
            ));
            std::process::exit(if status == "BLOCKED" { 3 } else { 0 });
        }
        SpaceRequest::Switch { space, display } => {
            if let Some(error) = read_error {
                emit_probe_event(&format!(
                    concat!(
                        "{{\"event\":\"space_switch\",\"status\":\"BLOCKED\",\"reason\":{},",
                        "\"outcome\":null,\"target_space\":{},\"target_display\":{},",
                        "\"verified\":false,\"before\":{},\"after\":{}}}"
                    ),
                    json_string(&error),
                    space.0,
                    json_string(&display),
                    render_space_state(&before_displays, before_active),
                    render_space_state(&before_displays, before_active)
                ));
                std::process::exit(3);
            }
            let display_id = DisplayId(display.clone());
            let outcome = desktop.switch_space(
                space,
                &display_id,
                slat_platform_api::legacy::SpaceSwitchAnimation::System,
                slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
                None,
            );
            let (after_displays, after_active, after_error) = match read_space_state(&desktop) {
                Ok((displays, active)) => (displays, active, None),
                Err(error) => (Vec::new(), None, Some(error)),
            };
            let after_kind = space_kind_for(&after_displays, space);
            let verified = after_error.is_none()
                && after_active == Some(space)
                && after_kind == Some(SpaceType::UserDesktop);
            let status = if verified { "PASS" } else { "BLOCKED" };
            let reason = if verified {
                None
            } else {
                Some(after_error.unwrap_or_else(|| {
                    format!(
                        "switch_space({}) on {} returned {} but the readback is active Space {:?} ({:?})",
                        space.0,
                        display_id.0,
                        outcome.as_str(),
                        after_active.map(|space| space.0),
                        after_kind.map(space_kind_label)
                    )
                }))
            };
            emit_probe_event(&format!(
                concat!(
                    "{{\"event\":\"space_switch\",\"status\":{},\"reason\":{},",
                    "\"outcome\":{},\"target_space\":{},\"target_display\":{},",
                    "\"verified\":{},\"before\":{},\"after\":{}}}"
                ),
                json_string(status),
                optional_json_string(reason.as_deref()),
                json_string(outcome.as_str()),
                space.0,
                json_string(&display_id.0),
                verified,
                render_space_state(&before_displays, before_active),
                render_space_state(&after_displays, after_active)
            ));
            std::process::exit(if status == "BLOCKED" { 3 } else { 0 });
        }
    }
}

pub(crate) fn report_probe_result(
    case: Option<ProbeCase>,
    result: Result<ProbeOutcome, ProbeFailure>,
) -> ! {
    let case_id = case.map_or("legacy-all", ProbeCase::id);
    match result {
        Ok(ProbeOutcome::Passed) => {
            probe_log!("system_probe=passed");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"PASS\",\"reason\":null}}",
                json_string(case_id)
            ));
            std::process::exit(0);
        }
        Ok(ProbeOutcome::Skipped(reason)) => {
            probe_log!("system_probe=skipped reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"SKIPPED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(4);
        }
        Ok(ProbeOutcome::Unverified(reason)) => {
            probe_log!("system_probe=unverified reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"UNVERIFIED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(2);
        }
        Err(ProbeFailure::Unverified(reason)) => {
            probe_log!("system_probe=unverified reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"UNVERIFIED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(2);
        }
        Err(ProbeFailure::Permission(message)) => {
            probe_log!("system_probe=blocked reason={message}");
            eprintln!("Accessibility permission is required for window facts: {message}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"BLOCKED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&message)
            ));
            std::process::exit(3);
        }
        Err(ProbeFailure::Failed(message)) => {
            probe_log!("system_probe=failed reason={message}");
            eprintln!("system probe failed: {message}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"FAIL\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&message)
            ));
            std::process::exit(1);
        }
    }
}
