use crate::accessibility::attributes::ax_error;
use crate::accessibility::controls::{
    ControlButtonAttempt, control_attempt_result, resolve_button_attempt,
    resolve_control_capabilities,
};
use crate::accessibility::element::{
    CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, MESSAGING_TIMEOUT_SECONDS,
};
use crate::accessibility::remote::{
    REMOTE_ELEMENT_ID_CACHE_LIMIT, REMOTE_ELEMENT_ID_LIMIT, REMOTE_SCAN_BUDGET,
    probe_cached_remote, remote_token, scan_remote_candidates,
};
use crate::accessibility::window::{FocusSource, first_matching_candidate, focus_sources};
use objc2_application_services::AXError;
use slat_platform_api::legacy::{
    ControlAvailability, ProcessId, ReadError, StandInControlCapabilities, WindowId,
    WindowWriteError,
};
use std::cell::Cell;
use std::time::{Duration, Instant};

/// The private entry point reads a fixed 20-byte token: pid at 0, an unused
/// word at 4, the `coco` marker at 8, and the element id at 0x0c. yabai and
/// AltTab build the same layout; a mistake here silently scans nothing.
#[test]
fn the_remote_token_carries_pid_marker_and_element_id() {
    let element_id = 0x1234_5678_9abc_u64;
    let token = remote_token(ProcessId(72_075), element_id).expect("token allocates");
    let bytes = token.to_vec();
    assert_eq!(bytes.len(), 0x14);
    assert_eq!(i32::from_ne_bytes(bytes[0..4].try_into().unwrap()), 72_075);
    assert_eq!(&bytes[4..8], &[0, 0, 0, 0]);
    assert_eq!(
        u32::from_ne_bytes(bytes[8..12].try_into().unwrap()),
        0x636f_636f
    );
    assert_eq!(
        u64::from_ne_bytes(bytes[0x0c..0x14].try_into().unwrap()),
        element_id
    );
}

/// The off-Space scan must stay bounded: a miss is the expensive case and
/// the quit path cannot afford an unbounded probe.
#[test]
fn the_off_space_scan_is_bounded() {
    assert_eq!(REMOTE_SCAN_BUDGET, Duration::from_millis(250));
    assert_eq!(REMOTE_ELEMENT_ID_LIMIT, 0x7ffe);
    assert_eq!(REMOTE_ELEMENT_ID_CACHE_LIMIT, 256);
}

/// `-25204` (`kAXErrorCannotComplete`) from the system-wide element must
/// not be the only way to name the focused window: AppKit's frontmost
/// application is tried first, and the system-wide query stays as the
/// fallback.
#[test]
fn the_frontmost_application_is_read_before_the_system_wide_element() {
    assert_eq!(
        focus_sources(Some(ProcessId(1019)), ProcessId(999)),
        vec![
            FocusSource::FrontmostApplication(ProcessId(1019)),
            FocusSource::SystemWideApplication,
        ]
    );
    assert_eq!(
        focus_sources(None, ProcessId(999)),
        vec![FocusSource::SystemWideApplication],
        "without an AppKit frontmost application only the documented query remains"
    );
    assert_eq!(
        focus_sources(Some(ProcessId(999)), ProcessId(999)),
        vec![FocusSource::SystemWideApplication],
        "Slat's own auxiliary windows must never name the focused window"
    );
    assert_eq!(
        focus_sources(Some(ProcessId(0)), ProcessId(999)),
        vec![FocusSource::SystemWideApplication],
        "a dead pid is not a usable source"
    );
}

#[test]
fn capabilities_prefer_buttons_and_fall_back_to_settable_window_attributes() {
    let available = ControlAvailability::available();
    let disabled = ControlAvailability::disabled();
    let missing = ControlAvailability::missing();

    // Buttons win even when the window attribute is settable.
    assert_eq!(
        resolve_control_capabilities(available, disabled, disabled, true, true, false),
        StandInControlCapabilities {
            close: available,
            minimize: disabled,
            fullscreen: disabled,
            is_full_screen: false,
        }
    );

    // No button element: a settable AXMinimized / AXFullScreen still makes
    // the action available.
    assert_eq!(
        resolve_control_capabilities(available, missing, missing, true, true, true),
        StandInControlCapabilities {
            close: available,
            minimize: available,
            fullscreen: available,
            is_full_screen: true,
        }
    );

    // Nothing settable and no element: the control is missing (hidden),
    // not disabled.
    assert_eq!(
        resolve_control_capabilities(available, missing, missing, false, false, false),
        StandInControlCapabilities {
            close: available,
            minimize: missing,
            fullscreen: missing,
            is_full_screen: false,
        }
    );
}

#[test]
fn messaging_timeout_is_fixed_at_500ms_and_cannot_complete_maps_to_timeout() {
    assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
    assert_eq!(
        ax_error(AXError::CannotComplete, "AXWindows"),
        ReadError::Timeout("AXWindows".into())
    );
    assert_eq!(
        ax_error(AXError::APIDisabled, "AXWindows"),
        ReadError::AccessibilityDenied
    );
    assert_eq!(
        ax_error(AXError::Failure, "AXWindows"),
        ReadError::Platform(format!(
            "AXWindows failed with AXError({})",
            AXError::Failure.0
        ))
    );
}

/// The button attempt flattens into the writer port's `Result` without
/// losing which side failed: a press succeeds, an unusable button carries
/// its reason, a refused press keeps its own variant.
#[test]
fn a_control_press_attempt_maps_to_the_writer_result() {
    assert_eq!(
        control_attempt_result(ControlButtonAttempt::Pressed),
        Ok(())
    );
    assert_eq!(
        control_attempt_result(ControlButtonAttempt::Unavailable(
            "AXMinimizeButton is disabled".into()
        )),
        Err(WindowWriteError::Platform(
            "AXMinimizeButton is disabled".into()
        ))
    );
    assert_eq!(
        control_attempt_result(ControlButtonAttempt::Refused(WindowWriteError::Platform(
            "AXPress timed out".into()
        ))),
        Err(WindowWriteError::Platform("AXPress timed out".into()))
    );
    assert_eq!(
        control_attempt_result(ControlButtonAttempt::Refused(
            WindowWriteError::AccessibilityDenied
        )),
        Err(WindowWriteError::AccessibilityDenied)
    );
}

/// The control ceiling is 75 ms while ordinary reads keep 500 ms.
#[test]
fn the_button_timeout_is_short_and_reads_keep_500ms() {
    assert_eq!(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, 0.075);
    assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
}

/// A disabled or absent button is never pressed; the reason names why.
#[test]
fn an_unusable_button_is_never_pressed() {
    for availability in [
        ControlAvailability::disabled(),
        ControlAvailability::missing(),
    ] {
        let expected = if availability.available {
            "AXMinimizeButton is disabled"
        } else {
            "window exposes no pressable AXMinimizeButton"
        };
        let presses = Cell::new(0);
        let attempt = resolve_button_attempt("AXMinimizeButton", Ok(availability), || {
            presses.set(presses.get() + 1);
            Ok(())
        });
        match &attempt {
            ControlButtonAttempt::Unavailable(reason) => assert_eq!(reason, expected),
            other => panic!("expected an unavailable button, got {other:?}"),
        }
        assert_eq!(presses.get(), 0, "an unusable button must not be pressed");
    }
}

/// An unreadable button probe is treated as unavailable, not fatal.
#[test]
fn an_unreadable_button_probe_is_unavailable() {
    let attempt = resolve_button_attempt(
        "AXMinimizeButton",
        Err("AX button actions timed out".into()),
        || panic!("an unreadable button must not be pressed"),
    );
    match &attempt {
        ControlButtonAttempt::Unavailable(reason) => assert_eq!(
            reason,
            "AXMinimizeButton could not be read: AX button actions timed out"
        ),
        other => panic!("expected an unavailable button, got {other:?}"),
    }
}

/// The single-window fallback only answers for the requested window, and
/// only from the attributes it is given, in order.
#[test]
fn the_single_window_fallback_matches_only_the_requested_window() {
    let identity =
        |window_id: &WindowId| -> Result<Option<WindowId>, ReadError> { Ok(Some(*window_id)) };

    // The focused window is a different one; the main window is the target.
    assert_eq!(
        first_matching_candidate(
            [Ok(Some(WindowId(2))), Ok(Some(WindowId(1)))],
            identity,
            WindowId(1),
        ),
        Ok(Some(WindowId(1))),
        "a candidate that is not the requested window must not be accepted"
    );

    // Neither attribute names the target: no match, not a wrong element.
    assert_eq!(
        first_matching_candidate(
            [Ok(Some(WindowId(2))), Ok(Some(WindowId(3)))],
            identity,
            WindowId(1),
        ),
        Ok(None)
    );

    // No focused window at all still leaves the main window to try.
    assert_eq!(
        first_matching_candidate([Ok(None), Ok(Some(WindowId(1)))], identity, WindowId(1)),
        Ok(Some(WindowId(1)))
    );

    // An unreadable focused attribute must not hide a readable main window.
    assert_eq!(
        first_matching_candidate(
            [
                Err(ReadError::Timeout("AXFocusedWindow".into())),
                Ok(Some(WindowId(1))),
            ],
            identity,
            WindowId(1),
        ),
        Ok(Some(WindowId(1)))
    );
}

/// The `AXWindows` lookup now routes through the same policy: a sibling
/// window whose identifier read answers `cannotComplete` is skipped, so a
/// readable target listed after it is still found. Losing that would put
/// back the `AX window identifier timed out` failure that made a healthy
/// helper window impossible to raise.
#[test]
fn an_unreadable_sibling_does_not_hide_the_requested_ax_window() {
    let identity =
        |window_id: &WindowId| -> Result<Option<WindowId>, ReadError> { Ok(Some(*window_id)) };
    let unreadable = || -> Result<Option<WindowId>, ReadError> {
        Err(ReadError::Timeout("AX window identifier".into()))
    };
    assert_eq!(
        first_matching_candidate(
            [Ok(Some(WindowId(2))), unreadable(), Ok(Some(WindowId(1))),],
            identity,
            WindowId(1),
        ),
        Ok(Some(WindowId(1))),
        "a busy sibling must not end the lookup before the target is seen"
    );
    // With nothing matched the failure is still reported, not `Ok(None)`.
    assert_eq!(
        first_matching_candidate([Ok(Some(WindowId(2))), unreadable()], identity, WindowId(1),),
        Err(ReadError::Timeout("AX window identifier".into()))
    );
}

/// A failed read is not proof the window is absent: with no candidate left
/// to match, the read error is the answer ADR-0032 wants.
#[test]
fn the_single_window_fallback_surfaces_a_read_failure_when_nothing_matches() {
    assert_eq!(
        first_matching_candidate(
            [
                Err(ReadError::Timeout("AXFocusedWindow".into())),
                Ok(Some(WindowId(2))),
            ],
            |window_id: &WindowId| Ok(Some(*window_id)),
            WindowId(1),
        ),
        Err(ReadError::Timeout("AXFocusedWindow".into()))
    );
    assert_eq!(
        first_matching_candidate(
            [Ok::<_, ReadError>(None), Ok(None)],
            |window_id: &WindowId| Ok(Some(*window_id)),
            WindowId(1),
        ),
        Ok(None)
    );
}

/// One illegal element id (`AXErrorIllegalArgument`, `-25201`) must not end
/// the whole off-Space scan before a later candidate names the target window.
#[test]
fn off_space_scan_skips_a_candidate_that_returns_illegal_argument() {
    let scanned = Cell::new(0usize);
    let hit = scan_remote_candidates(
        Instant::now() + Duration::from_secs(1),
        WindowId(42),
        |element_id| {
            scanned.set(scanned.get() + 1);
            if element_id == 0 {
                Err(ReadError::Platform(
                    "AX window identifier failed with AXError(-25201)".into(),
                ))
            } else if element_id == 3 {
                Ok(Some(element_id))
            } else {
                Ok(None)
            }
        },
    );
    assert_eq!(hit, Ok(Some(3)));
    assert_eq!(
        scanned.get(),
        4,
        "candidates after the failing id are tried"
    );
}

/// A cached id that answers `-25201` is forgotten and the full scan still
/// runs instead of surfacing the error or giving up.
#[test]
fn stale_cached_remote_id_is_forgotten_and_falls_back_to_scan() {
    let forgotten = Cell::new(0usize);
    let hit = probe_cached_remote(
        Some(12),
        |element_id| {
            assert_eq!(element_id, 12);
            Err(ReadError::Platform(
                "AX window identifier failed with AXError(-25201)".into(),
            ))
        },
        || forgotten.set(forgotten.get() + 1),
        || {
            scan_remote_candidates(
                Instant::now() + Duration::from_secs(1),
                WindowId(42),
                |element_id| {
                    if element_id == 7 {
                        Ok(Some(7u64))
                    } else if element_id < 7 {
                        Err(ReadError::Platform(
                            "AX window identifier failed with AXError(-25201)".into(),
                        ))
                    } else {
                        Ok(None)
                    }
                },
            )
        },
    );
    assert_eq!(hit, Ok(Some(7)));
    assert_eq!(forgotten.get(), 1, "the stale cached id is dropped");
}

/// Accessibility denial is still fatal on both the cached probe and a scan
/// candidate; it must bubble up immediately rather than being skipped.
#[test]
fn off_space_remote_denial_propagates_from_cache_and_scan() {
    let scanned = Cell::new(0usize);
    assert_eq!(
        probe_cached_remote::<u64>(
            Some(4),
            |_| Err(ReadError::AccessibilityDenied),
            || panic!("denial must not forget then rescan"),
            || Ok(None),
        ),
        Err(ReadError::AccessibilityDenied)
    );
    let result = scan_remote_candidates(
        Instant::now() + Duration::from_secs(1),
        WindowId(42),
        |element_id| -> Result<Option<u64>, ReadError> {
            scanned.set(scanned.get() + 1);
            if element_id == 0 {
                Ok(None)
            } else {
                Err(ReadError::AccessibilityDenied)
            }
        },
    );
    assert_eq!(result, Err(ReadError::AccessibilityDenied));
    assert_eq!(scanned.get(), 2, "the scan stops at the first denial");
}

/// Skipping unreadable candidates must not turn a scan that found nothing into
/// "no such window": the first read failure is still the answer.
#[test]
fn off_space_scan_reports_first_error_when_nothing_matches() {
    let hit = scan_remote_candidates(
        Instant::now() + Duration::from_secs(1),
        WindowId(42),
        |element_id| -> Result<Option<u64>, ReadError> {
            if element_id == 1 {
                Err(ReadError::Platform(
                    "AX window identifier failed with AXError(-25201)".into(),
                ))
            } else {
                Ok(None)
            }
        },
    );
    assert_eq!(
        hit,
        Err(ReadError::Platform(
            "AX window identifier failed with AXError(-25201)".into()
        ))
    );
}
