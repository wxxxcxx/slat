use super::super::{
    ApplicationResponsiveness, EnumerationGapReason, SNAPSHOT_GENERATION_BUDGET,
    SNAPSHOT_PID_BUDGET, SnapshotCacheState, capture_with,
};
use super::fake_reads::{
    FakeReads, fake_element, real_inventory_window, run_generation, run_generation_resuming,
};
use slat_platform_api::legacy::{ProcessId, WindowFactAge, WindowId};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The real-machine long tail: one application that never answers
/// `AXHidden`/`AXWindows`. Before the budget it paid a full messaging
/// timeout per read and the whole generation — and the reconcile gate —
/// waited on it. Now it is cut at its own slice, the generation still
/// publishes every other application's facts, and the gap is reported once.
#[test]
fn an_unresponsive_application_cannot_hold_the_generation() {
    let start = Instant::now();
    let clock = Rc::new(Cell::new(start));
    let (good, bad) = (ProcessId(101), ProcessId(202));
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.unresponsive.insert(bad);
    reads
        .elements
        .insert(good, vec![fake_element(WindowId(10))]);
    let windows = vec![
        real_inventory_window(WindowId(10), good, true),
        real_inventory_window(WindowId(20), bad, false),
    ];
    let mut responsiveness = ApplicationResponsiveness::default();

    let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

    let elapsed = clock.get().saturating_duration_since(start);
    assert!(
        elapsed <= SNAPSHOT_GENERATION_BUDGET,
        "one unresponsive application must not outlive the generation budget: {elapsed:?}"
    );
    assert!(
        elapsed >= SNAPSHOT_PID_BUDGET,
        "the slow application was cut at its slice, not answered for free: {elapsed:?}"
    );
    assert!(
        snapshot.facts_by_window.contains_key(&WindowId(10)),
        "the responsive application's facts still made it into the generation"
    );
    let gaps = snapshot
        .enumeration_gaps
        .iter()
        .filter(|gap| gap.pid == bad)
        .collect::<Vec<_>>();
    assert_eq!(gaps.len(), 1, "one gap per application, not one per read");
    assert_eq!(gaps[0].reason, EnumerationGapReason::UnresponsiveRead);
}

/// The bounded generation still becomes the published one: readers see the
/// responsive application's facts instead of waiting for the slow one.
#[test]
fn a_generation_with_an_unresponsive_application_still_publishes() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let (good, bad) = (ProcessId(101), ProcessId(202));
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.unresponsive.insert(bad);
    reads
        .elements
        .insert(good, vec![fake_element(WindowId(10))]);
    let windows = vec![
        real_inventory_window(WindowId(10), good, true),
        real_inventory_window(WindowId(20), bad, false),
    ];
    let mut responsiveness = ApplicationResponsiveness::default();
    let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

    let mut state = SnapshotCacheState::default();
    state.schedule_refresh();
    let request = state.next_refresh().expect("a refresh is in flight");
    assert!(state.publish(request, snapshot), "the generation publishes");

    let published = state.current().expect("the bounded generation is readable");
    assert!(published.facts_by_window.contains_key(&WindowId(10)));
}

/// Recovery: an application that answers again replaces its missing facts
/// on the next generation instead of staying stale.
#[test]
fn a_recovered_application_replaces_its_facts_next_generation() {
    let start = Instant::now();
    let clock = Rc::new(Cell::new(start));
    let (good, bad) = (ProcessId(101), ProcessId(202));
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.unresponsive.insert(bad);
    reads
        .elements
        .insert(good, vec![fake_element(WindowId(10))]);
    // Both windows are on-screen, so the dormancy rule never applies.
    let windows = vec![
        real_inventory_window(WindowId(10), good, true),
        real_inventory_window(WindowId(20), bad, true),
    ];
    let mut responsiveness = ApplicationResponsiveness::default();
    let mut state = SnapshotCacheState::default();

    state.schedule_refresh();
    let first = state.next_refresh().expect("first refresh is in flight");
    let first_snapshot = run_generation(&mut reads, &mut responsiveness, windows.clone());
    assert!(!first_snapshot.facts_by_window.contains_key(&WindowId(20)));
    assert!(state.publish(first, first_snapshot));

    // The application answers again, and enough time passed for the
    // cooldown to expire.
    clock.set(clock.get() + Duration::from_secs(2));
    reads.unresponsive.clear();
    reads.elements.insert(bad, vec![fake_element(WindowId(20))]);
    state.schedule_refresh();
    let second = state.next_refresh().expect("second refresh is in flight");
    let second_snapshot = run_generation(&mut reads, &mut responsiveness, windows);
    assert!(second_snapshot.facts_by_window.contains_key(&WindowId(20)));
    assert!(state.publish(second, second_snapshot));

    let published = state.current().expect("second generation is readable");
    assert!(
        published.facts_by_window.contains_key(&WindowId(20)),
        "the recovered application's facts are current again"
    );
    assert!(matches!(
        published.facts_age_by_window.get(&WindowId(20)),
        Some(WindowFactAge::Current { .. })
    ));
}

/// An application with no on-screen window that has never yielded a window
/// element is not worth an Accessibility round trip: `AXWindows` could not
/// return a layout-writable window. It goes dormant after the first timeout
/// and is read again only once one of its windows becomes on-screen.
#[test]
fn an_off_screen_application_that_never_enumerates_goes_dormant() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let bad = ProcessId(202);
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.unresponsive.insert(bad);
    let off_screen = vec![real_inventory_window(WindowId(20), bad, false)];
    let mut responsiveness = ApplicationResponsiveness::default();

    // First probe: `AXHidden` times out and uses the whole slice, which is
    // the only evidence available.
    let first = run_generation(&mut reads, &mut responsiveness, off_screen.clone());
    assert_eq!(reads.hidden_reads.get(&bad), Some(&1));
    assert_eq!(
        first.enumeration_gaps.first().map(|gap| gap.reason),
        Some(EnumerationGapReason::UnresponsiveRead)
    );

    // Second generation: no Accessibility round trip at all.
    clock.set(clock.get() + Duration::from_secs(2));
    let second = run_generation(&mut reads, &mut responsiveness, off_screen);
    assert_eq!(
        reads.hidden_reads.get(&bad),
        Some(&1),
        "a dormant application is not read"
    );
    assert_eq!(
        second.enumeration_gaps.first().map(|gap| gap.reason),
        Some(EnumerationGapReason::UnresponsiveRead),
        "the reader still learns its facts are stale"
    );

    // One of its windows becomes on-screen: the read is meaningful again.
    clock.set(clock.get() + Duration::from_secs(2));
    let on_screen = vec![real_inventory_window(WindowId(20), bad, true)];
    run_generation(&mut reads, &mut responsiveness, on_screen);
    assert_eq!(
        reads.hidden_reads.get(&bad),
        Some(&2),
        "an on-screen window wakes the application for a new probe"
    );
}

/// The conservative half of the rule: an application with an on-screen
/// window is never made dormant, however many reads it misses.
#[test]
fn an_on_screen_application_that_times_out_is_never_dormant() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let bad = ProcessId(202);
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.unresponsive.insert(bad);
    let windows = vec![real_inventory_window(WindowId(20), bad, true)];
    let mut responsiveness = ApplicationResponsiveness::default();

    run_generation(&mut reads, &mut responsiveness, windows.clone());
    clock.set(clock.get() + Duration::from_secs(2));
    run_generation(&mut reads, &mut responsiveness, windows);
    assert_eq!(
        reads.hidden_reads.get(&bad),
        Some(&2),
        "an on-screen application is retried, never skipped permanently"
    );
    assert!(!responsiveness.is_dormant(bad));
}

/// The other conservative half: an application that has already answered
/// `AXWindows` with a window element stays readable even once its windows
/// are off-screen. The earlier enumeration is proof the read can return
/// something, so a later timeout is not evidence the application is
/// structurally useless.
#[test]
fn an_application_that_enumerated_before_is_never_dormant() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let pid = ProcessId(202);
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.elements.insert(pid, vec![fake_element(WindowId(20))]);
    let mut responsiveness = ApplicationResponsiveness::default();

    let on_screen = vec![real_inventory_window(WindowId(20), pid, true)];
    run_generation(&mut reads, &mut responsiveness, on_screen);
    assert!(!responsiveness.is_dormant(pid));

    // It stops answering while off-screen; the earlier success must keep
    // it on the regular read schedule.
    reads.unresponsive.insert(pid);
    let off_screen = vec![real_inventory_window(WindowId(20), pid, false)];
    clock.set(clock.get() + Duration::from_secs(2));
    run_generation(&mut reads, &mut responsiveness, off_screen);
    assert!(
        !responsiveness.is_dormant(pid),
        "an application that enumerated once is never assumed useless"
    );
}

/// The slice is one total per application, not one allowance per read: a
/// slow `AXHidden` leaves only the rest of the slice to `AXWindows` instead
/// of handing it a fresh 100 ms. Real measurement before this: one pid
/// spent 117–219 ms of a 250 ms generation.
#[test]
fn a_slow_attribute_cannot_buy_the_application_a_second_slice() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let (good, slow) = (ProcessId(101), ProcessId(202));
    let mut reads = FakeReads::new(Rc::clone(&clock));
    reads.hidden_delay.insert(slow, Duration::from_millis(60));
    reads.window_delay.insert(slow, Duration::from_secs(1));
    reads
        .elements
        .insert(good, vec![fake_element(WindowId(10))]);
    let windows = vec![
        real_inventory_window(WindowId(10), good, true),
        real_inventory_window(WindowId(20), slow, true),
    ];
    let mut responsiveness = ApplicationResponsiveness::default();
    let start = clock.get();

    let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

    assert_eq!(
        reads.element_timeouts.get(&slow),
        Some(&Duration::from_millis(40)),
        "AXWindows only got what AXHidden left of the one slice"
    );
    let elapsed = clock.get().saturating_duration_since(start);
    assert!(
        elapsed <= SNAPSHOT_PID_BUDGET + Duration::from_millis(5),
        "the application stayed inside its slice: {elapsed:?}"
    );
    assert!(snapshot.facts_by_window.contains_key(&WindowId(10)));
    assert!(
        snapshot
            .enumeration_gaps
            .iter()
            .any(|gap| gap.pid == slow && gap.reason == EnumerationGapReason::UnresponsiveRead)
    );
}

/// A generation cut by the budget resumes at the application it was cut
/// in, so a fixed PID order cannot leave the same applications unread
/// generation after generation.
#[test]
fn a_generation_cut_by_the_budget_resumes_at_the_first_unread_application() {
    let clock = Rc::new(Cell::new(Instant::now()));
    let pids = (1..=6)
        .map(|offset| ProcessId(100 + offset))
        .collect::<Vec<_>>();
    let mut reads = FakeReads::new(Rc::clone(&clock));
    let mut windows = Vec::new();
    for (index, pid) in pids.iter().enumerate() {
        let window_id = WindowId(10 + index as u32);
        reads.elements.insert(*pid, vec![fake_element(window_id)]);
        // Four applications fit in the generation, the fifth is cut.
        reads.window_delay.insert(*pid, Duration::from_millis(60));
        windows.push(real_inventory_window(window_id, *pid, true));
    }
    windows.sort_by_key(|window| window.pid);
    let mut responsiveness = ApplicationResponsiveness::default();
    let mut resume_at = None;

    let first = run_generation_resuming(
        &mut reads,
        &mut responsiveness,
        &mut resume_at,
        windows.clone(),
    );
    assert_eq!(
        resume_at,
        Some(ProcessId(105)),
        "the generation stopped in the fifth application"
    );
    assert!(!first.facts_by_window.contains_key(&WindowId(14)));
    let reads_before_second = reads.read_order.len();

    let second = run_generation_resuming(&mut reads, &mut responsiveness, &mut resume_at, windows);
    assert_eq!(
        reads.read_order[reads_before_second],
        ProcessId(105),
        "the next generation starts at the application that was cut"
    );
    assert!(
        second.facts_by_window.contains_key(&WindowId(14)),
        "the cut application's facts arrive next generation"
    );
    assert_ne!(resume_at, Some(ProcessId(105)), "it moved past 105");
}

/// The WindowServer inventory is charged to the generation budget. It
/// cannot be interrupted, so an inventory that uses the budget leaves the
/// generation with nothing for the applications, and the snapshot records
/// the inventory's cost so the engine can say why.
#[test]
fn the_windowserver_inventory_is_charged_to_the_generation_budget() {
    let start = Instant::now();
    let clock = Rc::new(Cell::new(start));
    let mut reads = FakeReads::new(Rc::clone(&clock));
    let pid = ProcessId(101);
    reads.elements.insert(pid, vec![fake_element(WindowId(10))]);
    let windows = vec![real_inventory_window(WindowId(10), pid, true)];
    let mut responsiveness = ApplicationResponsiveness::default();
    let mut resume_at = None;

    let inventory_clock = Rc::clone(&clock);
    let enumerate = move || {
        inventory_clock.set(inventory_clock.get() + Duration::from_millis(260));
        Ok(windows.clone())
    };
    let read_clock = Rc::clone(&clock);
    let now = move || read_clock.get();
    let seq = || 0_u64;
    let snapshot = capture_with(
        enumerate,
        &mut reads,
        &now,
        &seq,
        &mut responsiveness,
        &mut resume_at,
    )
    .expect("the fake inventory succeeds");

    assert_eq!(snapshot.inventory_elapsed, Duration::from_millis(260));
    assert!(snapshot.inventory_starved_pids());
    assert!(
        snapshot.facts_by_window.is_empty(),
        "the generation had no time left for any application"
    );
    assert!(reads.hidden_reads.is_empty(), "no application was read");
    assert_eq!(
        resume_at,
        Some(pid),
        "the next generation starts at the application that was never read"
    );
}
