use super::super::{RestoreGroup, RestoreService, group_windows_by_pid};
use super::support::{fake, managed_and_parked};
use crate::legacy::{DiagnosticLevel, LogicalWindowId, ProcessId};
use std::time::Duration;

#[test]
fn candidates_group_by_application_with_windows_in_order() {
    let groups = group_windows_by_pid([
        (LogicalWindowId(5), Some(ProcessId(9))),
        (LogicalWindowId(2), Some(ProcessId(3))),
        (LogicalWindowId(7), Some(ProcessId(3))),
        (LogicalWindowId(4), None),
    ]);
    assert_eq!(
        groups,
        vec![
            RestoreGroup {
                pid: Some(ProcessId(3)),
                windows: vec![LogicalWindowId(2), LogicalWindowId(7)],
            },
            RestoreGroup {
                pid: Some(ProcessId(9)),
                windows: vec![LogicalWindowId(5)],
            },
            RestoreGroup {
                pid: None,
                windows: vec![LogicalWindowId(4)],
            },
        ],
        "groups are ordered by pid, windows ascending, unknown owners last"
    );
}

#[test]
fn grouping_an_empty_plan_has_no_groups() {
    assert!(group_windows_by_pid([]).is_empty());
}

/// A candidate the application keeps out of the way is not written — not
/// even when it is this engine's own parked window that Accessibility
/// describes as minimized — but the skip is no longer silent: it is
/// diagnosed and counted, so `slat quit` cannot print a clean exit while
/// a candidate window stays where it was (ADR-0032 — a skipped write is
/// not a success).
#[test]
fn a_window_the_application_keeps_out_of_the_way_is_counted_not_skipped() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    desktop
        .0
        .lock()
        .unwrap()
        .minimized
        .insert(LogicalWindowId(10));
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
    assert!(
        diagnostics.events().iter().any(|event| {
            event.level == DiagnosticLevel::Error
                && event.message
                    == "window restore skipped: the application keeps the window out of the way"
                && event.fields.get("window").map(String::as_str) == Some("10")
        }),
        "the skip names the window instead of staying silent"
    );
    assert!(
        desktop.0.lock().unwrap().writes.is_empty(),
        "the window is still not written"
    );
}

/// A readable AX element that says `is_movable == false` leaves the write
/// to the application, but the candidate still stays where it was — so
/// the skip is diagnosed and counted instead of reported as a clean quit.
#[test]
fn a_window_the_application_refuses_to_move_is_counted_not_skipped() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    desktop
        .0
        .lock()
        .unwrap()
        .immovable
        .insert(LogicalWindowId(10));
    let managed = vec![LogicalWindowId(10)];

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
    assert!(
        diagnostics.events().iter().any(|event| {
            event.message == "window restore skipped: the application reports the window immovable"
        }),
        "the skip names the window instead of staying silent"
    );
    assert!(
        desktop.0.lock().unwrap().writes.is_empty(),
        "the window is still not written"
    );
}

/// A non-parked candidate whose live reads both answer nothing stays
/// where it was — a missing fact, not "nothing left to restore" (the same
/// rule the unreadable-inventory fallback follows) — so the skip is
/// diagnosed and counted instead of reported as a clean quit.
#[test]
fn a_candidate_no_live_read_can_describe_is_counted_not_skipped() {
    let windows = [(10, 1)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    desktop
        .0
        .lock()
        .unwrap()
        .unreadable
        .insert(LogicalWindowId(10));
    let managed = vec![LogicalWindowId(10)];

    let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert_eq!(
        unrestored, 1,
        "an unreadable candidate is not a restored one"
    );
    assert!(
        diagnostics.events().iter().any(|event| {
            event.message == "window restore skipped: the window could not be read"
        }),
        "the skip names the window instead of staying silent"
    );
    assert!(
        desktop.0.lock().unwrap().writes.is_empty(),
        "nothing was attempted for a window that cannot be read"
    );
}
