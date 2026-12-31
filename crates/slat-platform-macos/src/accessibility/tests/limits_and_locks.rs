use crate::accessibility::AXWindowFacts;
use crate::accessibility::enhanced_ui_guard::hold_for;
use crate::accessibility::limits::{
    AttributeAvailability, AttributeAvailabilityCache, AttributeRead, apply_attribute_limits,
    combine_window_limits_availability,
};

use slat_platform_api::legacy::{ProcessId, ReadError, WindowLimits};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// `AXMinSize` / `AXMaxSize` answer -25205 on every macOS 27 window, so the
/// process must pay for that discovery once, not once per window per
/// snapshot generation.
#[test]
fn an_unsupported_size_attribute_is_probed_once_per_process() {
    let cache = AttributeAvailabilityCache::new();
    let probes = Cell::new(0);
    let mut read = || -> AttributeRead<f64> {
        probes.set(probes.get() + 1);
        AttributeRead::Unsupported
    };

    for _ in 0..8 {
        assert_eq!(cache.read(&mut read), Ok(None));
    }

    assert_eq!(
        probes.get(),
        1,
        "only the first read may reach Accessibility"
    );
    assert_eq!(cache.state(), AttributeAvailability::Unsupported);
}

/// -25212 (`kAXErrorNoValue`) means the attribute exists and has no value
/// on this window. It must not disable later windows: `AXIdentifier` is
/// exactly this case, where some applications answer and some do not.
#[test]
fn a_no_value_answer_keeps_the_attribute_available_for_later_windows() {
    let cache = AttributeAvailabilityCache::new();
    let probes = Cell::new(0);
    let values = [None, Some("TerminalWindowRestoration")];
    let mut read = || {
        let value = values[probes.get().min(values.len() - 1)];
        probes.set(probes.get() + 1);
        AttributeRead::Read(value.map(str::to_string))
    };

    assert_eq!(cache.read(&mut read), Ok(None));
    assert_eq!(
        cache.read(&mut read),
        Ok(Some("TerminalWindowRestoration".into()))
    );

    assert_eq!(
        probes.get(),
        2,
        "a no-value answer is not a missing attribute"
    );
    assert_eq!(cache.state(), AttributeAvailability::Available);
}

/// A timeout or a denied read says nothing about support; the next read
/// must probe again instead of silently returning `None` forever.
#[test]
fn an_unreadable_probe_leaves_the_attribute_unknown() {
    let cache = AttributeAvailabilityCache::new();
    let probes = Cell::new(0);
    let mut read = || {
        probes.set(probes.get() + 1);
        if probes.get() == 1 {
            AttributeRead::Failed(ReadError::Timeout("AXMinSize".into()))
        } else {
            AttributeRead::Read(Some(320.0))
        }
    };

    assert_eq!(
        cache.read(&mut read),
        Err(ReadError::Timeout("AXMinSize".into()))
    );
    assert_eq!(cache.state(), AttributeAvailability::Unknown);
    assert_eq!(cache.read(&mut read), Ok(Some(320.0)));
    assert_eq!(probes.get(), 2, "the retry must reach Accessibility");
}

/// Facts read from a window that cannot answer keep `WindowLimits` fully
/// unknown; no panic and no invented bound. SkyLight-supplied limits keep
/// their values through the conservative merge.
#[test]
fn unreadable_size_facts_leave_limits_unknown_without_panicking() {
    let facts = AXWindowFacts::default();
    let mut limits = WindowLimits::unknown();
    apply_attribute_limits(&mut limits, &facts);
    assert_eq!(limits, WindowLimits::unknown());
    assert!(limits.any_unknown());

    let skylight = WindowLimits::from_sizes(
        Some(slat_platform_api::legacy::Size::new(320.0, 200.0)),
        Some(slat_platform_api::legacy::Size::new(5_000.0, 4_000.0)),
    );
    let mut merged = skylight;
    apply_attribute_limits(&mut merged, &facts);
    assert_eq!(
        merged, skylight,
        "an absent AX attribute must not erase the WindowServer bound"
    );
}

/// Both attributes have to conclude unsupported before the source is
/// SkyLight-only; one supported attribute still makes Accessibility a
/// source, and one pending probe leaves the answer unknown.
#[test]
fn window_limits_availability_needs_both_attributes_to_conclude() {
    use AttributeAvailability::{Available, Unknown, Unsupported};
    use slat_platform_api::legacy::WindowLimitsAvailability::{Accessibility, WindowServerOnly};

    assert_eq!(
        combine_window_limits_availability(Unsupported, Unsupported),
        WindowServerOnly
    );
    assert_eq!(
        combine_window_limits_availability(Unsupported, Available),
        Accessibility
    );
    assert_eq!(
        combine_window_limits_availability(Available, Available),
        Accessibility
    );
    assert_eq!(
        combine_window_limits_availability(Unsupported, Unknown),
        slat_platform_api::legacy::WindowLimitsAvailability::Unknown
    );
    assert_eq!(
        combine_window_limits_availability(Unknown, Unknown),
        slat_platform_api::legacy::WindowLimitsAvailability::Unknown
    );
}

/// `AXEnhancedUserInterface` is a property of one application element, so two
/// applications must not share the state that decides when to toggle it. The
/// registry hands the same per-application state back for the same pid, which
/// is what keeps one application's frame protocol serial.
#[test]
fn enhanced_ui_write_locks_are_per_application() {
    let first = hold_for(ProcessId(48_001));
    let same = hold_for(ProcessId(48_001));
    let other = hold_for(ProcessId(48_002));
    assert!(
        Arc::ptr_eq(&first, &same),
        "one application keeps one write lock"
    );
    assert!(
        !Arc::ptr_eq(&first, &other),
        "different applications write under different locks"
    );
}

/// The guard is RAII: dropping it (including on an early return) releases
/// the application's lock, so a settled restore cannot block the next one.
#[test]
fn dropping_the_write_guard_releases_the_application_lock() {
    let lock = hold_for(ProcessId(48_003));
    let guard = lock.lock().unwrap();
    let acquired = Arc::new(AtomicBool::new(false));
    let (attempting, observed) = mpsc::channel();
    let waiter = {
        let lock = Arc::clone(&lock);
        let acquired = Arc::clone(&acquired);
        std::thread::spawn(move || {
            attempting.send(()).unwrap();
            let _guard = lock.lock().unwrap();
            acquired.store(true, Ordering::SeqCst);
        })
    };
    observed.recv().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !acquired.load(Ordering::SeqCst),
        "the same application stays serialized while the guard is held"
    );
    drop(guard);
    waiter.join().unwrap();
    assert!(
        acquired.load(Ordering::SeqCst),
        "dropping the guard releases the application's lock"
    );
}

/// A panic inside a frame protocol must not leak the application's lock.
/// The mutex becomes poisoned, and the same recovery the writer uses
/// (`into_inner`) still acquires it, so later restores of that application
/// are not deadlocked behind a panicking worker.
#[test]
fn a_panicking_protocol_releases_the_application_lock() {
    let lock = hold_for(ProcessId(48_004));
    let panicking = Arc::clone(&lock);
    let outcome = std::thread::spawn(move || {
        let _guard = panicking.lock().unwrap();
        panic!("synthetic panic while holding the write lock");
    })
    .join();
    assert!(outcome.is_err(), "the worker panicked as scripted");
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
}
