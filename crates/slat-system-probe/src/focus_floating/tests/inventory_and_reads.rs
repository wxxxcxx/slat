use super::super::reads::{
    ENUMERATION_ATTEMPTS, frame_from_window_server, observed_window, read_is_retryable,
    read_on_screen_windows, read_windows_settled,
};
use super::helpers::{FakeDesktop, live_window, window};
use slat_platform_api::legacy::{ProcessId, ReadError, Rect, WindowFilterOptions, WindowId};

#[test]
fn a_warming_ax_snapshot_does_not_hide_a_window_server_frame() {
    let frame = Rect::new(100.0, 50.0, 640.0, 480.0);
    let desktop = FakeDesktop::new(vec![window(2, 22, Some(frame))], None);

    assert_eq!(
        observed_window(&desktop, WindowId(2), "warming").unwrap(),
        (ProcessId(22), frame)
    );
    assert_eq!(desktop.live_attempts.get(), 0);
}

#[test]
fn an_invalidated_ax_snapshot_is_retried_until_it_settles() {
    let frame = Rect::new(10.0, 10.0, 400.0, 300.0);
    let mut desktop = FakeDesktop::new(Vec::new(), Some(live_window(2, 22, frame)));
    desktop.live_failures_before_success = Some(2);
    desktop.live_error = Some(ReadError::Unavailable(
        "AX window snapshot was invalidated".into(),
    ));

    assert_eq!(
        observed_window(&desktop, WindowId(2), "invalidated").unwrap(),
        (ProcessId(22), frame)
    );
    assert_eq!(desktop.live_attempts.get(), 3);
}

#[test]
fn a_snapshot_that_never_settles_fails_after_the_retry_budget() {
    let desktop = FakeDesktop::new(Vec::new(), None);

    let error = observed_window(&desktop, WindowId(2), "warming").unwrap_err();
    let message = format!("{error:?}");
    assert!(
        message.contains("AX window snapshot is warming"),
        "{message}"
    );
    assert_eq!(desktop.live_attempts.get(), 3);
}

#[test]
fn a_window_server_inventory_error_falls_back_to_the_ax_snapshot() {
    let frame = Rect::new(30.0, 40.0, 500.0, 350.0);
    let mut desktop = FakeDesktop::new(Vec::new(), Some(live_window(2, 22, frame)));
    desktop.inventory_error = Some(ReadError::Unavailable("CoreGraphics window list".into()));
    desktop.live_failures_before_success = Some(0);

    assert_eq!(
        observed_window(&desktop, WindowId(2), "fallback").unwrap(),
        (ProcessId(22), frame)
    );
}

#[test]
fn a_permanent_ax_failure_is_not_retried() {
    let mut desktop = FakeDesktop::new(Vec::new(), None);
    desktop.live_error = Some(ReadError::AccessibilityDenied);

    assert!(observed_window(&desktop, WindowId(2), "denied").is_err());
    assert_eq!(desktop.live_attempts.get(), 1);
}

#[test]
fn a_warming_snapshot_is_retried_for_a_snapshot_only_enumeration() {
    let expected = vec![window(9, 90, Some(Rect::new(0.0, 0.0, 10.0, 10.0)))];
    let mut desktop = FakeDesktop::new(Vec::new(), None);
    desktop.snapshot_windows = expected.clone();
    desktop.snapshot_error = Some(ReadError::Unavailable(
        "AX window snapshot was invalidated".into(),
    ));
    desktop.snapshot_failures_before_success = Some(1);

    let windows =
        read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate").unwrap();
    assert_eq!(windows, expected);
    assert_eq!(desktop.snapshot_attempts.get(), 2);
    assert_eq!(desktop.live_attempts.get(), 0);
}

#[test]
fn a_permanent_enumeration_failure_is_not_retried() {
    let mut desktop = FakeDesktop::new(Vec::new(), None);
    desktop.snapshot_error = Some(ReadError::AccessibilityDenied);

    assert!(read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate").is_err());
    assert_eq!(desktop.snapshot_attempts.get(), 1);
}

#[test]
fn a_snapshot_only_enumeration_uses_the_enumeration_retry_budget() {
    let mut desktop = FakeDesktop::new(Vec::new(), None);
    desktop.snapshot_error = Some(ReadError::Unavailable(
        "AX window snapshot is warming".into(),
    ));

    let error =
        read_windows_settled(&desktop, WindowFilterOptions::all(), None, "enumerate").unwrap_err();
    assert!(format!("{error:?}").contains("warming"), "{error:?}");
    assert_eq!(desktop.snapshot_attempts.get(), ENUMERATION_ATTEMPTS);
}

#[test]
fn the_on_screen_inventory_answers_without_the_ax_snapshot() {
    let expected = vec![window(3, 30, Some(Rect::new(1.0, 2.0, 300.0, 200.0)))];
    let mut desktop = FakeDesktop::new(expected.clone(), None);
    desktop.snapshot_error = Some(ReadError::Unavailable(
        "AX window snapshot is warming".into(),
    ));

    assert_eq!(
        read_on_screen_windows(&desktop, "inventory").unwrap(),
        expected
    );
    assert_eq!(desktop.snapshot_attempts.get(), 0);
}

#[test]
fn the_on_screen_inventory_falls_back_to_the_ax_snapshot() {
    let expected = vec![window(3, 30, Some(Rect::new(1.0, 2.0, 300.0, 200.0)))];
    let mut desktop = FakeDesktop::new(Vec::new(), None);
    desktop.inventory_error = Some(ReadError::Platform("CG list failed".into()));
    desktop.snapshot_windows = expected.clone();

    assert_eq!(
        read_on_screen_windows(&desktop, "inventory").unwrap(),
        expected
    );
    assert_eq!(desktop.snapshot_attempts.get(), 1);
}

#[test]
fn frame_from_window_server_resolves_the_requested_window() {
    let frame = Rect::new(10.0, 20.0, 300.0, 400.0);
    let windows = [
        window(1, 11, Some(Rect::new(0.0, 0.0, 100.0, 100.0))),
        window(2, 22, Some(frame)),
    ];

    assert_eq!(
        frame_from_window_server(&windows, WindowId(2)),
        Some((ProcessId(22), frame))
    );
    assert_eq!(frame_from_window_server(&windows, WindowId(3)), None);
}

#[test]
fn frame_from_window_server_needs_coregraphics_bounds() {
    let windows = [window(7, 70, None)];

    assert_eq!(frame_from_window_server(&windows, WindowId(7)), None);
}

#[test]
fn only_a_pending_snapshot_generation_is_retryable() {
    assert!(read_is_retryable(&ReadError::Unavailable(
        "AX window snapshot is warming".into()
    )));
    assert!(read_is_retryable(&ReadError::Unavailable(
        "AX window snapshot was invalidated".into()
    )));
    assert!(!read_is_retryable(&ReadError::AccessibilityDenied));
    assert!(!read_is_retryable(&ReadError::Timeout("AX read".into())));
    assert!(!read_is_retryable(&ReadError::Platform("boom".into())));
}
