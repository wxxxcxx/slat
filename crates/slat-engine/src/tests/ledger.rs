//! Desired-state ledger tests moved from the daemon ledger suite.

use crate::{DesiredDiff, DesiredStateLedger, LedgerWindowKind, WriteOutcome};
use slat_core::{ProcessId, Rect};
use slat_platform_api::PlatformWindow;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn win(id: u64) -> PlatformWindow {
    PlatformWindow::from_raw_parts(id, 1)
}

#[test]
fn desired_ledger_matches_exact_and_within_tolerance_and_detects_drift() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));
    let id = win(1);
    let target = rect(100.0, 50.0, 500.0, 600.0);
    ledger.record_settled(id, WriteOutcome::Landed(target), LedgerWindowKind::Tiled);

    assert_eq!(ledger.diff_window(id, target, false), DesiredDiff::Matched);
    // Within tolerance: origin <= 1pt, size <= 2pt.
    assert_eq!(
        ledger.diff_window(id, rect(101.0, 49.0, 502.0, 598.0), false),
        DesiredDiff::Matched
    );
    // Beyond tolerance: drifted.
    assert!(matches!(
        ledger.diff_window(id, rect(120.0, 50.0, 500.0, 600.0), false),
        DesiredDiff::Drifted { .. }
    ));
}

#[test]
fn desired_ledger_skips_pending_writes_and_suspends_unstable_until_two_identical_polls() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));
    let id = win(2);
    let target = rect(0.0, 0.0, 400.0, 400.0);
    ledger.record_settled(id, WriteOutcome::Landed(target), LedgerWindowKind::Tiled);

    // Pending write skips diff even when observed differs.
    assert_eq!(
        ledger.diff_window(id, rect(250.0, 0.0, 400.0, 400.0), true),
        DesiredDiff::SkippedPending
    );

    // Unstable suspends diff until two consecutive polls match.
    let mid1 = rect(150.0, 0.0, 400.0, 400.0);
    let mid2 = rect(220.0, 0.0, 400.0, 400.0);
    ledger.record_settled(id, WriteOutcome::Unstable(mid1), LedgerWindowKind::Tiled);
    assert_eq!(
        ledger.diff_window(id, mid2, false),
        DesiredDiff::SkippedUnstable
    );
    assert_eq!(
        ledger.diff_window(id, mid2, false),
        DesiredDiff::ResumedStable { settled: mid2 }
    );
    assert_eq!(ledger.diff_window(id, mid2, false), DesiredDiff::Matched);
}

#[test]
fn desired_ledger_handles_parked_clamped_and_floating_window_classes() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));

    // Parked / SnapshotProxy tracks the actual parked frame (`visible == false`).
    let parked_id = win(10);
    let park_rect = rect(-1000.0, 800.0, 400.0, 500.0);
    ledger.record_settled(
        parked_id,
        WriteOutcome::Landed(park_rect),
        LedgerWindowKind::Parked,
    );
    assert!(!ledger.entry(parked_id).unwrap().visible);
    assert_eq!(
        ledger.diff_window(parked_id, park_rect, false),
        DesiredDiff::Matched
    );
    assert!(matches!(
        ledger.diff_window(parked_id, rect(100.0, 100.0, 400.0, 500.0), false),
        DesiredDiff::Drifted { .. }
    ));

    // Constrained / clamped window records the actual clamped frame, not slot.
    let clamped_id = win(11);
    let clamped_actual = rect(0.0, 0.0, 480.0, 600.0);
    ledger.record_settled(
        clamped_id,
        WriteOutcome::Clamped(clamped_actual),
        LedgerWindowKind::Tiled,
    );
    assert_eq!(
        ledger.diff_window(clamped_id, clamped_actual, false),
        DesiredDiff::Matched
    );

    // Floating window accepts external user moves and updates desired frame.
    let float_id = win(12);
    let float_initial = rect(100.0, 100.0, 300.0, 300.0);
    let float_moved = rect(350.0, 220.0, 300.0, 300.0);
    ledger.record_settled(
        float_id,
        WriteOutcome::Landed(float_initial),
        LedgerWindowKind::Floating,
    );
    assert_eq!(
        ledger.diff_window(float_id, float_moved, false),
        DesiredDiff::FloatingAccepted {
            previous: float_initial,
            observed: float_moved,
        }
    );
    // Subsequent poll at the new position matches without drift.
    assert_eq!(
        ledger.diff_window(float_id, float_moved, false),
        DesiredDiff::Matched
    );
}

#[test]
fn own_process_windows_never_enter_desired_ledger() {
    let own_pid = ProcessId(4242);
    let mut ledger = DesiredStateLedger::new(own_pid);
    let own_win = win(77);
    ledger.note_pending_kind(own_win, Some(own_pid), LedgerWindowKind::Tiled);
    ledger.seed_if_absent(
        own_win,
        own_pid,
        rect(0.0, 0.0, 100.0, 100.0),
        LedgerWindowKind::Tiled,
    );
    assert!(ledger.entry(own_win).is_none());
    assert_eq!(ledger.len(), 0);
}

#[test]
fn drifted_only_fires_on_new_or_changed_deviation_and_manual_clear() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));
    let id = win(20);
    let target = rect(100.0, 50.0, 500.0, 600.0);
    let drifted = rect(140.0, 50.0, 500.0, 600.0);
    let drifted_more = rect(180.0, 50.0, 500.0, 600.0);
    ledger.record_settled(id, WriteOutcome::Landed(target), LedgerWindowKind::Tiled);

    assert!(matches!(
        ledger.diff_window(id, drifted, false),
        DesiredDiff::Drifted { .. }
    ));
    assert_eq!(
        ledger.diff_window(id, drifted, false),
        DesiredDiff::DriftSuppressed {
            expected: target,
            observed: drifted,
        },
        "the same steady deviation is reported once"
    );
    assert!(matches!(
        ledger.diff_window(id, drifted_more, false),
        DesiredDiff::Drifted { .. }
    ));
    ledger.clear_drift_suppression(id);
    assert!(matches!(
        ledger.diff_window(id, drifted_more, false),
        DesiredDiff::Drifted { .. }
    ));
}
