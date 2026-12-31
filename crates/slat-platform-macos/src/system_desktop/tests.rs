use super::desktop::select_standard_windows;
use super::gap_reporter::EnumerationGapReporter;
use crate::accessibility::AXWindowFacts;
use crate::window_snapshot::{EnumerationGapReason, WindowEnumerationGap, WindowSnapshot};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ProcessId, ReadError, Rect, Window,
    WindowFilterOptions, WindowId, WindowLayer,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn window(id: u32, pid: i32) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: None,
        layer: WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(Rect::new(0.0, 0.0, 300.0, 200.0)),
    }
}

fn standard_facts() -> AXWindowFacts {
    AXWindowFacts {
        subrole: Some("AXStandardWindow".into()),
        ..Default::default()
    }
}

fn snapshot(
    windows: Vec<Window>,
    facts_by_window: HashMap<WindowId, AXWindowFacts>,
    errors_by_pid: HashMap<ProcessId, ReadError>,
    errors_by_window: HashMap<WindowId, ReadError>,
) -> WindowSnapshot {
    let windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();
    WindowSnapshot {
        captured_at: Instant::now(),
        request_id: 1,
        invalidation_epoch: 0,
        windows,
        windows_by_id,
        facts_by_window,
        facts_read_seq: HashMap::new(),
        facts_age_by_window: HashMap::new(),
        errors_by_window,
        errors_by_pid,
        enumeration_gaps: Vec::new(),
        hidden_by_pid: HashMap::new(),
        bundle_ids_by_pid: HashMap::new(),
        focused: Ok(None),
        capture_error: None,
        inventory_elapsed: std::time::Duration::ZERO,
    }
}

fn select(snapshot: &WindowSnapshot) -> Result<Vec<Window>, ReadError> {
    select_standard_windows(
        snapshot,
        snapshot.windows.clone(),
        WindowFilterOptions::standard_visible(),
        ProcessId(999),
    )
}

#[test]
fn one_denied_pid_does_not_fail_the_standard_enumeration() {
    let readable = window(1, 11);
    let denied = window(2, 22);
    let denied_sibling = window(3, 22);
    let snapshot = snapshot(
        vec![readable.clone(), denied, denied_sibling],
        HashMap::from([(WindowId(1), standard_facts())]),
        HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
        HashMap::new(),
    );

    assert_eq!(
        select(&snapshot).expect("a single denied PID must not fail the batch"),
        vec![readable],
        "windows owned by the denied PID are skipped; every readable window survives"
    );
    assert_eq!(
        snapshot.denied_pid_count(),
        1,
        "the denial is recorded once per PID"
    );
}

#[test]
fn a_window_level_denial_is_skipped_not_fatal() {
    let readable = window(1, 11);
    let denied = window(2, 22);
    let snapshot = snapshot(
        vec![readable.clone(), denied],
        HashMap::from([(WindowId(1), standard_facts())]),
        HashMap::new(),
        HashMap::from([(WindowId(2), ReadError::AccessibilityDenied)]),
    );

    assert_eq!(
        select(&snapshot).expect("window denial must not fail the batch"),
        vec![readable]
    );
}

#[test]
fn every_candidate_denied_still_reports_a_global_denial() {
    let snapshot = snapshot(
        vec![window(2, 22), window(3, 22)],
        HashMap::new(),
        HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
        HashMap::new(),
    );

    assert_eq!(select(&snapshot), Err(ReadError::AccessibilityDenied));
}

#[test]
fn a_non_denial_error_keeps_the_historical_layer_fallback() {
    let timed_out = window(1, 11);
    let snapshot = snapshot(
        vec![timed_out.clone()],
        HashMap::new(),
        HashMap::from([(ProcessId(11), ReadError::Timeout("AXWindows".into()))]),
        HashMap::new(),
    );

    assert_eq!(
        select(&snapshot).expect("a timeout is not a permission denial"),
        vec![timed_out],
        "an unreadable subrole still falls back to a normal WindowServer layer"
    );
}

#[test]
fn an_empty_generation_is_not_a_denial() {
    let snapshot = snapshot(
        Vec::new(),
        HashMap::new(),
        HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
        HashMap::new(),
    );

    assert_eq!(select(&snapshot), Ok(Vec::new()));
}

#[derive(Default)]
struct Recorded(Arc<Mutex<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for Recorded {
    fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
        true
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.lock().expect("diagnostics lock").push(event);
    }
}

fn gap(pid: i32, real: usize, on_screen: usize, enumerated: usize) -> WindowEnumerationGap {
    WindowEnumerationGap {
        pid: ProcessId(pid),
        real_windows: real,
        on_screen_windows: on_screen,
        enumerated_windows: enumerated,
        reason: EnumerationGapReason::NoOnScreenWindow,
    }
}

/// Generations are event-driven and one generation is read once per
/// visible display, so the diagnostics must not repeat per read or per
/// application: one aggregated `Notice` plus one `Debug` per application
/// per generation.
#[test]
fn an_enumeration_gap_is_summarized_once_per_generation() {
    let recorded = Recorded::default();
    let events = Arc::clone(&recorded.0);
    let reporter = EnumerationGapReporter::new(Arc::new(recorded));
    let gaps = [gap(7, 3, 0, 0), gap(8, 1, 0, 0)];

    reporter.report(4, &gaps);
    reporter.report(4, &gaps);
    {
        let events = events.lock().expect("events");
        assert_eq!(
            events.len(),
            3,
            "one summary Notice plus one Debug line per application, once per generation"
        );
        assert_eq!(events[0].level, DiagnosticLevel::Notice);
        assert_eq!(events[0].fields.get("count").map(String::as_str), Some("2"));
        assert_eq!(
            events[0].fields.get("pids").map(String::as_str),
            Some("7,8")
        );
        assert_eq!(events[1].level, DiagnosticLevel::Debug);
        assert_eq!(
            events[1].fields.get("reason").map(String::as_str),
            Some("no_on_screen_window")
        );
        assert_eq!(
            events[1].fields.get("windows").map(String::as_str),
            Some("3")
        );
    }

    reporter.report(5, &gaps);
    assert_eq!(
        events.lock().expect("events").len(),
        6,
        "a later generation is a new fact and is reported again"
    );
}

/// The WindowServer inventory cannot be interrupted, so when it uses the
/// generation's budget the engine says so: one Notice per generation, and
/// nothing for an inventory that left the applications their slice.
#[test]
fn a_slow_windowserver_inventory_is_reported_once_per_generation() {
    let recorded = Recorded::default();
    let events = Arc::clone(&recorded.0);
    let reporter = EnumerationGapReporter::new(Arc::new(recorded));
    let mut snapshot = snapshot(Vec::new(), HashMap::new(), HashMap::new(), HashMap::new());

    snapshot.inventory_elapsed = std::time::Duration::from_millis(40);
    reporter.report_inventory(&snapshot);
    assert!(
        events.lock().expect("events").is_empty(),
        "an inventory that left a full slice is not reported"
    );

    snapshot.request_id = 9;
    snapshot.inventory_elapsed = std::time::Duration::from_millis(200);
    reporter.report_inventory(&snapshot);
    reporter.report_inventory(&snapshot);
    {
        let events = events.lock().expect("events");
        assert_eq!(events.len(), 1, "one line per generation");
        assert_eq!(events[0].level, DiagnosticLevel::Notice);
        assert_eq!(
            events[0].fields.get("inventory_ms").map(String::as_str),
            Some("200.0")
        );
    }

    snapshot.request_id = 10;
    reporter.report_inventory(&snapshot);
    assert_eq!(
        events.lock().expect("events").len(),
        2,
        "a later generation is a new fact and is reported again"
    );
}
