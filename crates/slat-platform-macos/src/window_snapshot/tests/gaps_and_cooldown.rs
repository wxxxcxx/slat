use super::super::{
    ApplicationResponsiveness, EnumerationGapReason, SKIP_OFFSCREEN_AX_ENUMERATION,
    UNRESPONSIVE_MAX_COOLDOWN, WindowEnumerationGap, enumeration_gap, on_screen_window_counts,
    real_window_counts, skips_ax_enumeration, unresponsive_cooldown,
};
use super::support::cg_window;
use slat_platform_api::legacy::ProcessId;

#[test]
fn unresponsive_cooldown_doubles_to_a_bound() {
    assert_eq!(unresponsive_cooldown(1), std::time::Duration::from_secs(1));
    assert_eq!(unresponsive_cooldown(2), std::time::Duration::from_secs(2));
    assert_eq!(unresponsive_cooldown(3), std::time::Duration::from_secs(4));
    assert_eq!(unresponsive_cooldown(4), std::time::Duration::from_secs(8));
    assert_eq!(unresponsive_cooldown(5), std::time::Duration::from_secs(16));
    assert_eq!(unresponsive_cooldown(6), std::time::Duration::from_secs(32));
    assert_eq!(unresponsive_cooldown(7), UNRESPONSIVE_MAX_COOLDOWN);
    assert_eq!(unresponsive_cooldown(9), UNRESPONSIVE_MAX_COOLDOWN);
}

/// One missed read is transient: the next attempt still happens. Only a
/// process that misses again is left alone, and a success forgets it
/// immediately.
#[test]
fn a_single_timeout_does_not_start_a_cooldown_but_a_streak_does() {
    let mut responsiveness = ApplicationResponsiveness::default();
    let now = std::time::Instant::now();
    assert!(responsiveness.may_read(ProcessId(1), now));
    responsiveness.record_timeout(ProcessId(1), now, 1);
    assert!(
        responsiveness.may_read(ProcessId(1), now),
        "a busy application is retried on the next generation"
    );
    responsiveness.record_timeout(ProcessId(1), now, 1);
    assert!(
        !responsiveness.may_read(ProcessId(1), now),
        "a second consecutive timeout starts the cooldown"
    );
    let after_cooldown = now + std::time::Duration::from_secs(2);
    assert!(responsiveness.may_read(ProcessId(1), after_cooldown));
    responsiveness.record_timeout(ProcessId(1), after_cooldown, 1);
    assert!(
        !responsiveness.may_read(ProcessId(1), after_cooldown),
        "a third timeout backs off further"
    );
    assert!(responsiveness.may_read(
        ProcessId(1),
        after_cooldown + std::time::Duration::from_secs(3)
    ));
    responsiveness.record_success(ProcessId(1), 1, now);
    assert!(responsiveness.may_read(ProcessId(1), now));
}

/// `AXWindows` lists only the active Space's windows, so an application
/// whose windows are elsewhere answers empty without an error. The
/// generation must mark that application as unenumerated — but only when
/// the WindowServer still shows it owns a real window, or every menubar
/// agent would be reported on every snapshot.
#[test]
fn an_empty_enumeration_over_real_windows_is_recorded_as_unenumerated() {
    let mut on_screen = cg_window(
        1,
        7,
        slat_platform_api::legacy::WindowLayer::Normal,
        slat_platform_api::legacy::Rect::new(0.0, 0.0, 900.0, 600.0),
    );
    on_screen.is_on_screen = true;
    let windows = [
        on_screen,
        // A per-application helper strip, not a window the user sees.
        cg_window(
            2,
            8,
            slat_platform_api::legacy::WindowLayer::Normal,
            slat_platform_api::legacy::Rect::new(0.0, 0.0, 1920.0, 30.0),
        ),
        cg_window(
            3,
            9,
            slat_platform_api::legacy::WindowLayer::Floating,
            slat_platform_api::legacy::Rect::new(10.0, 10.0, 200.0, 200.0),
        ),
        cg_window(
            4,
            999,
            slat_platform_api::legacy::WindowLayer::Normal,
            slat_platform_api::legacy::Rect::new(0.0, 0.0, 500.0, 500.0),
        ),
    ];

    let counts = real_window_counts(&windows, ProcessId(999));
    assert_eq!(counts.get(&ProcessId(7)), Some(&1));
    assert!(
        !counts.contains_key(&ProcessId(8)),
        "a 1920×30 status strip is not evidence of a real window"
    );
    assert!(
        !counts.contains_key(&ProcessId(9)),
        "a non-normal layer is not a real application window"
    );
    assert!(
        !counts.contains_key(&ProcessId(999)),
        "Slat's own windows are excluded like everywhere else in the capture"
    );

    let on_screen = on_screen_window_counts(&windows, ProcessId(999));
    assert_eq!(on_screen.get(&ProcessId(7)), Some(&1));
    assert!(
        !on_screen.contains_key(&ProcessId(8)),
        "a helper strip is never an on-screen real window"
    );

    assert_eq!(
        enumeration_gap(ProcessId(7), 1, 1, 0),
        Some(WindowEnumerationGap {
            pid: ProcessId(7),
            real_windows: 1,
            on_screen_windows: 1,
            enumerated_windows: 0,
            reason: EnumerationGapReason::EmptyOnScreenEnumeration,
        }),
        "an empty AXWindows over an on-screen window is a gap, not a windowless application"
    );
    assert_eq!(
        enumeration_gap(ProcessId(7), 1, 1, 1),
        None,
        "enumerating every on-screen window proves the application was enumerated"
    );
    assert_eq!(
        enumeration_gap(ProcessId(8), 0, 0, 0),
        None,
        "an application the WindowServer gives no real window is genuinely windowless"
    );
}

#[test]
fn gap_reasons_distinguish_off_screen_from_not_yet_enumerated() {
    assert_eq!(
        enumeration_gap(ProcessId(3), 2, 0, 0).map(|gap| gap.reason),
        Some(EnumerationGapReason::NoOnScreenWindow),
        "real windows but none on-screen means another Space (or minimized/hidden)"
    );
    assert_eq!(
        enumeration_gap(ProcessId(3), 2, 2, 0).map(|gap| gap.reason),
        Some(EnumerationGapReason::EmptyOnScreenEnumeration),
        "on-screen windows the enumeration has not caught up with are a different gap"
    );
    assert_eq!(
        enumeration_gap(ProcessId(3), 3, 3, 1).map(|gap| gap.reason),
        Some(EnumerationGapReason::PartialEnumeration),
        "fewer enumerated than on-screen is a partial enumeration signal"
    );
    assert_eq!(
        enumeration_gap(ProcessId(3), 3, 1, 1),
        None,
        "enumerating every on-screen window is not a gap even when the application owns more"
    );
}

#[test]
fn offscreen_prefilter_is_disabled_until_real_machine_evidence() {
    assert!(
        !skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, 0),
        "the prefilter stays off until a real-machine comparison confirms kCGWindowIsOnscreen"
    );
    assert!(
        !skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, 2),
        "an application with on-screen windows is always read"
    );
    assert!(
        skips_ax_enumeration(true, 0),
        "when enabled, a pid without on-screen windows is skipped"
    );
    assert!(
        !skips_ax_enumeration(true, 1),
        "when enabled, one on-screen window still needs the AX read"
    );
}
