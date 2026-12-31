use super::super::live_ax::{
    DIRECT_AX_ATTEMPTS, read_live_ax_facts_with, read_live_ax_limits_with,
};
use super::super::reads::{
    active_display_space, live_frame, live_frame_with, windows_under_point_in_order,
};
use super::super::writes::{AX_ACTION_ATTEMPTS, retry_ax_action_with};
use super::helpers::{FakeDesktop, FakeLiveAx, live_window, window};
use crate::ProbeFailure;
use slat_platform_api::legacy::{
    DisplayId, DisplayInfo, Point, ReadError, Rect, SpaceId, WindowId,
};

#[test]
fn a_transient_ax_timeout_is_retried_for_the_helper_facts() {
    let mut desktop = FakeLiveAx::new();
    desktop.facts_error = Some(ReadError::Timeout("AX messaging timed out".into()));
    desktop.facts_failures_before_success = Some(2);
    let window = window(2, 22, None);

    assert_eq!(
        read_live_ax_facts_with(&desktop, &window, "facts", || {}).unwrap(),
        desktop.facts
    );
    assert_eq!(desktop.facts_attempts.get(), 3);
}

#[test]
fn a_permanent_direct_ax_failure_is_not_retried() {
    let mut desktop = FakeLiveAx::new();
    desktop.facts_error = Some(ReadError::AccessibilityDenied);
    let window = window(2, 22, None);

    assert!(read_live_ax_facts_with(&desktop, &window, "facts", || {}).is_err());
    assert_eq!(desktop.facts_attempts.get(), 1);
}

#[test]
fn a_direct_ax_read_that_never_settles_reports_the_last_status() {
    let mut desktop = FakeLiveAx::new();
    desktop.facts_error = Some(ReadError::Timeout("AX messaging timed out".into()));
    let window = window(2, 22, None);

    let error = read_live_ax_facts_with(&desktop, &window, "facts", || {}).unwrap_err();
    let message = format!("{error:?}");
    assert!(message.contains("AX messaging timed out"), "{message}");
    assert_eq!(desktop.facts_attempts.get(), DIRECT_AX_ATTEMPTS);
}

#[test]
fn direct_constraint_reads_use_the_same_bounded_budget() {
    let mut desktop = FakeLiveAx::new();
    desktop.limits_error = Some(ReadError::Timeout("SLS constraint query".into()));
    let window = window(2, 22, None);

    let error = read_live_ax_limits_with(&desktop, &window, "constraints", || {}).unwrap_err();
    assert!(
        format!("{error:?}").contains("stayed unreadable"),
        "{error:?}"
    );
    assert_eq!(desktop.limits_attempts.get(), DIRECT_AX_ATTEMPTS);
}

#[test]
fn the_layer_order_keeps_the_window_server_order_under_the_point() {
    let point = Point::new(50.0, 50.0);
    let windows = [
        window(1, 11, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
        window(2, 22, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
        window(3, 33, Some(Rect::new(200.0, 200.0, 100.0, 100.0))),
        window(4, 44, None),
    ];

    assert_eq!(
        windows_under_point_in_order(&windows, point),
        vec![WindowId(1), WindowId(2)]
    );
}

/// The restore landing assertion must read the WindowServer frame, not the
/// application's echo: AX reports the requested frame as soon as it accepts
/// the write.
#[test]
fn a_live_frame_prefers_the_window_server_bounds_over_the_ax_frame() {
    let server = Rect::new(1919.0, 1048.0, 382.0, 200.0);
    let echoed = Rect::new(610.0, 306.0, 700.0, 500.0);
    let mut desktop = FakeDesktop::new(vec![window(7, 4242, Some(server))], None);
    desktop.live_window = Some(live_window(7, 4242, echoed));

    assert_eq!(
        live_frame(&desktop, WindowId(7), "restored frame").unwrap(),
        server,
        "the application's AX echo must not stand in for the compositor's frame"
    );
}

/// A window the WindowServer no longer lists is a real failure; a window it
/// still lists but the application will not describe is `UNVERIFIED`, so a
/// busy application never reads as a regression.
#[test]
fn the_live_frame_read_separates_a_gone_window_from_a_busy_application() {
    let gone = FakeDesktop::new(Vec::new(), None);
    let message = format!(
        "{:?}",
        live_frame_with(&gone, WindowId(7), "restored frame", || {}).unwrap_err()
    );
    assert!(message.contains("does not exist"), "{message}");
    assert!(message.contains("restored frame"), "{message}");

    let mut busy = FakeDesktop::new(vec![window(7, 4242, None)], None);
    busy.live_error = Some(ReadError::Timeout("AX messaging timed out".into()));
    let failure = live_frame_with(&busy, WindowId(7), "restored frame", || {}).unwrap_err();
    let ProbeFailure::Unverified(message) = failure else {
        panic!("a busy application must be UNVERIFIED, got {failure:?}");
    };
    assert!(message.contains("still exists"), "{message}");
    assert!(message.contains("not answering Accessibility"), "{message}");
    assert!(message.contains("AX messaging timed out"), "{message}");
}

#[test]
fn a_retried_ax_action_reports_the_window_the_window_server_still_lists() {
    let desktop = FakeDesktop::new(vec![window(7, 4242, None)], None);
    let mut attempts = 0;
    let failure = retry_ax_action_with(
        &desktop,
        WindowId(7),
        "down AXRaise",
        || {
            attempts += 1;
            Err(slat_platform_api::legacy::WindowWriteError::Platform(
                "AX window identifier timed out".into(),
            ))
        },
        || {},
    )
    .unwrap_err();
    assert_eq!(attempts, AX_ACTION_ATTEMPTS);
    let ProbeFailure::Unverified(message) = failure else {
        panic!("a listed window must be UNVERIFIED, got {failure:?}");
    };
    assert!(message.contains("did not answer"), "{message}");
    assert!(
        message.contains("still in the WindowServer inventory"),
        "{message}"
    );
}

#[test]
fn a_retried_ax_action_fails_when_the_window_is_gone() {
    let desktop = FakeDesktop::new(Vec::new(), None);
    let failure = retry_ax_action_with(
        &desktop,
        WindowId(7),
        "down AXRaise",
        || {
            Err(slat_platform_api::legacy::WindowWriteError::WindowNotFound(
                WindowId(7),
            ))
        },
        || {},
    )
    .unwrap_err();
    match failure {
        ProbeFailure::Failed(message) => {
            assert!(message.contains("does not exist"), "{message}")
        }
        other => panic!("a vanished window must FAIL, got {other:?}"),
    }
}

#[test]
fn a_retried_ax_action_succeeds_on_a_later_attempt() {
    let desktop = FakeDesktop::new(vec![window(7, 4242, None)], None);
    let mut attempts = 0;
    retry_ax_action_with(
        &desktop,
        WindowId(7),
        "down AXRaise",
        || {
            attempts += 1;
            if attempts < 2 {
                Err(slat_platform_api::legacy::WindowWriteError::Platform(
                    "AX window identifier timed out".into(),
                ))
            } else {
                Ok(())
            }
        },
        || {},
    )
    .expect("the second attempt answers");
    assert_eq!(attempts, 2);
}

fn display(id: &str, active: bool, current_space: Option<u64>) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId(id.into()),
        frame: Rect::new(0.0, 0.0, 1_920.0, 1_080.0),
        visible_frame: Rect::new(0.0, 0.0, 1_920.0, 1_055.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: current_space.map(SpaceId),
        name: format!("Display {id}"),
        is_active: active,
    }
}

/// The local probe Engine must model the Space the desktop is actually
/// showing. A constant made `RM-FOCUS-001` pass only while the desktop
/// happened to sit on that Space: the per-Space backdrop never ordered in.
#[test]
fn the_probe_space_is_the_active_displays_current_space() {
    let displays = [
        display("secondary", false, Some(1)),
        display("active", true, Some(3987)),
    ];
    assert_eq!(active_display_space(&displays), Ok(SpaceId(3987)));
}

#[test]
fn the_probe_space_falls_back_to_the_first_display() {
    let displays = [display("only", false, Some(6283))];
    assert_eq!(active_display_space(&displays), Ok(SpaceId(6283)));
}

#[test]
fn the_probe_space_reports_an_unreadable_current_space() {
    let displays = [display("active", true, None)];
    let reason = active_display_space(&displays).unwrap_err();
    assert!(reason.contains("no current Space"), "{reason}");
}

#[test]
fn the_probe_space_reports_an_empty_display_inventory() {
    let reason = active_display_space(&[]).unwrap_err();
    assert!(reason.contains("no display reported"), "{reason}");
}
