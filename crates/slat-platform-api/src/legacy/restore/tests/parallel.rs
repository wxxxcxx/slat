use super::super::ParallelRestoreService;
use super::support::{OFFSCREEN, VISIBLE, failed_windows, fake, managed_and_parked};
use crate::legacy::{LogicalWindowId, ProcessId};
use slat_core::frame_is_visible;
use std::time::{Duration, Instant};

#[test]
fn parallel_restore_runs_one_application_at_a_time_and_overlaps_different_ones() {
    // Two applications, two windows each: the same app must stay serial,
    // different apps must be able to overlap.
    let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
    let (desktop, writer, diagnostics, rendezvous) = fake(&windows, &[], 0, 2);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(unrestored, 0);
    assert_eq!(
        rendezvous.arrived(),
        2,
        "both applications reached their first write at the same time"
    );
    assert_eq!(
        rendezvous.timeouts(),
        0,
        "a sequential restore would have timed out here"
    );

    let world = desktop.0.lock().unwrap();
    assert_eq!(
        world.writes.len(),
        4,
        "every window is written exactly once"
    );
    assert_eq!(
        world.same_app_overlaps, 0,
        "two writes of one application must never be in flight together"
    );
    assert!(
        world.cross_app_overlaps > 0,
        "writes of different applications must be able to overlap"
    );
    let threads_by_pid = |pid: ProcessId| {
        let mut threads = world
            .writes
            .iter()
            .filter(|write| write.pid == pid)
            .map(|write| write.thread)
            .collect::<Vec<_>>();
        threads.dedup();
        threads
    };
    let first_app_threads = threads_by_pid(ProcessId(1));
    let second_app_threads = threads_by_pid(ProcessId(2));
    assert_eq!(
        first_app_threads.len(),
        1,
        "one application is restored by one worker, in order"
    );
    assert_eq!(second_app_threads.len(), 1);
    assert_ne!(
        first_app_threads[0], second_app_threads[0],
        "different applications are restored by different workers"
    );
    let windows_by_pid = |pid: ProcessId| {
        world
            .writes
            .iter()
            .filter(|write| write.pid == pid)
            .map(|write| write.window)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        windows_by_pid(ProcessId(1)),
        vec![LogicalWindowId(10), LogicalWindowId(11)],
        "one application's windows keep their order inside the group"
    );
    assert_eq!(
        windows_by_pid(ProcessId(2)),
        vec![LogicalWindowId(20), LogicalWindowId(21)]
    );
    assert!(
        world
            .frames
            .values()
            .all(|frame| frame_is_visible(*frame, &[VISIBLE])),
        "every window landed on screen"
    );
    let summary = diagnostics
        .events()
        .into_iter()
        .find(|event| event.message == "restore ran per application")
        .expect("the pass records that it ran per application");
    assert_eq!(summary.fields.get("groups").map(String::as_str), Some("2"));
    assert_eq!(
        summary.fields.get("max_parallel").map(String::as_str),
        Some("8")
    );
}

#[test]
fn parallel_restore_emits_diagnostics_in_application_then_window_order() {
    let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[11, 21], 0, 2);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(unrestored, 2, "the refused windows are counted");
    assert_eq!(
        failed_windows(&diagnostics.events()),
        vec!["11".to_string(), "21".to_string()],
        "one group's lines are emitted together, in pid order, whatever order the workers finished"
    );
}

#[test]
fn parallel_restore_counts_every_window_when_the_deadline_is_already_spent() {
    let windows = [(10, 1), (11, 1), (20, 2)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .with_deadline(Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(
        unrestored, 3,
        "windows left behind by the deadline are unrestored, not success"
    );
    let deadline_events = diagnostics
        .events()
        .into_iter()
        .filter(|event| event.message == "restore deadline exceeded")
        .collect::<Vec<_>>();
    assert_eq!(deadline_events.len(), 2, "one record per application group");
    assert!(
        diagnostics.events().iter().all(|event| {
            event.message != "restore deadline exceeded"
                || event
                    .fields
                    .get("remaining_windows")
                    .is_some_and(|value| value.parse::<usize>().unwrap_or(0) > 0)
        }),
        "the record names how many windows were not attempted"
    );
}

#[test]
fn an_unreadable_inventory_is_never_a_clean_parallel_restore_pass() {
    let windows = [(10, 1), (20, 2), (30, 3)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 3);
    let (managed, _) = managed_and_parked(&windows);

    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .graceful_restore(&managed, &[]);

    assert!(
        unrestored > 0,
        "a parallel pass with an unreadable inventory must not report a clean quit: {unrestored}"
    );
    assert!(
        diagnostics
            .events()
            .iter()
            .any(|event| event.message == "restore window enumeration failed"),
        "the read failure is diagnosed"
    );
}

#[test]
fn a_slow_application_does_not_hold_up_other_groups_and_loses_only_its_remaining_windows() {
    let windows = [(10, 1), (11, 1), (20, 2)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
    desktop
        .0
        .lock()
        .unwrap()
        .slow
        .insert(LogicalWindowId(10), Duration::from_millis(900));
    let (managed, parked) = managed_and_parked(&windows);

    let started = Instant::now();
    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .with_deadline(Duration::from_millis(300))
        .graceful_restore(&managed, &parked);
    let elapsed = started.elapsed();

    assert_eq!(
        unrestored, 1,
        "only the window the spent budget left unattempted is counted"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "the pass waits for the slow call, not for the group"
    );
    let world = desktop.0.lock().unwrap();
    assert!(
        frame_is_visible(world.frames[&LogicalWindowId(20)], &[VISIBLE]),
        "the other application finished while the slow one was in flight"
    );
    assert!(
        frame_is_visible(world.frames[&LogicalWindowId(10)], &[VISIBLE]),
        "the slow write that was already in flight still lands"
    );
    assert_eq!(
        world.frames[&LogicalWindowId(11)],
        OFFSCREEN,
        "no new window starts after the deadline"
    );
    assert!(
        !world
            .writes
            .iter()
            .any(|write| write.window == LogicalWindowId(11)),
        "the unattempted window has no write"
    );
    drop(world);

    let deadline_events = diagnostics
        .events()
        .into_iter()
        .filter(|event| event.message == "restore deadline exceeded")
        .collect::<Vec<_>>();
    assert_eq!(deadline_events.len(), 1, "one record for the slow group");
    assert_eq!(
        deadline_events[0]
            .fields
            .get("remaining_windows")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        deadline_events[0].fields.get("pid").map(String::as_str),
        Some("1")
    );
}

#[test]
fn an_unreadable_inventory_stops_at_the_pass_deadline_too() {
    let windows = [(10, 1), (20, 2)];
    let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
    let (managed, parked) = managed_and_parked(&windows);

    let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(1, Duration::ZERO)
        .with_deadline(Duration::ZERO)
        .graceful_restore(&managed, &parked);

    assert_eq!(
        unrestored, 3,
        "the no-inventory fallback counts the two unattempted windows plus the failed read"
    );
    assert!(
        desktop.0.lock().unwrap().writes.is_empty(),
        "the fallback starts no work after the deadline"
    );
    let events = diagnostics.events();
    let deadline = events
        .iter()
        .find(|event| event.message == "restore deadline exceeded")
        .expect("the fallback reports the spent budget");
    assert_eq!(
        deadline.fields.get("remaining_windows").map(String::as_str),
        Some("2")
    );
    assert!(
        !deadline.fields.contains_key("pid"),
        "the no-inventory path cannot name an application group"
    );
}
