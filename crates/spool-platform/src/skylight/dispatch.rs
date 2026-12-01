use super::switch::{INPUT_DISPATCH_DEADLINE, INPUT_PUMP_INTERVAL};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

/// Run the main run loop until this process's synthesized chord has cleared
/// every consuming session tap in front of it.
///
/// A consuming session tap (the daemon's global-hotkey tap) only delivers a
/// queued event once its run-loop source fires, and that source lives on the
/// main thread. Sleeping through the readback keeps the chord stuck at the tap
/// while the tap waits for the thread the readback is holding — the switch then
/// times out with the desktop already moved. Returning to the run loop lets the
/// tap release the chord, which is exactly what lets the switch land.
///
/// "Cleared" is observed, not assumed: a temporary listen-only tap sits just
/// downstream of the consuming tap, so seeing the chord there proves the hotkey
/// tap already let it through. That is the only fact this wait needs; whether
/// the Space actually changed is still read from the WindowServer afterwards.
pub(super) fn pump_until_input_dispatched() {
    // The gesture travels between processes, so only a run loop can carry it
    // forward; off an AppKit main thread there is nothing to pump, and the
    // observe/readback path is unchanged from before this fix.
    if !is_main_thread() {
        return;
    }
    let deadline = Instant::now() + INPUT_DISPATCH_DEADLINE;
    if let Some(observer) = DispatchObserver::install() {
        while !observer.seen_any() && Instant::now() < deadline {
            pump_run_loop_for(INPUT_PUMP_INTERVAL);
        }
        return;
    }
    // Without an observer the chord cannot be shown to have cleared the tap.
    // Keep returning the thread to its run loop for the whole window anyway:
    // that is what lets the hotkey tap release the chord, and the readback
    // still decides the outcome.
    while Instant::now() < deadline {
        pump_run_loop_for(INPUT_PUMP_INTERVAL);
    }
}

/// One bounded run-loop turn. A zero timeout returns immediately instead of
/// entering the loop, which keeps a missing timer from turning this into a busy
/// spin.
pub(super) fn pump_run_loop_for(duration: Duration) {
    let seconds = duration.as_secs_f64();
    if seconds <= 0.0 {
        return;
    }
    // `kCFRunLoopDefaultMode` is a common mode and carries the tap's source;
    // the second argument says to return as soon as it handles a source.
    let _ = objc2_core_foundation::CFRunLoop::run_in_mode(
        unsafe { Some(objc2_core_foundation::kCFRunLoopDefaultMode.expect("default mode is set")) },
        seconds,
        false,
    );
}

/// Whether the current thread is the process's AppKit main thread.
pub(super) fn is_main_thread() -> bool {
    objc2::MainThreadMarker::new().is_some()
}

/// A listen-only session tap that records our own synthesized chord.
///
/// It is created after the chord is posted and placed at the tail of the
/// session tap chain, so it sees a key event only once every consuming tap in
/// front of it — including the daemon's global-hotkey tap — has let the event
/// through. Observing the chord here is therefore proof the hotkey tap
/// released it, which is the one fact the dispatch wait needs. It is
/// listen-only, so it never alters or consumes what it observes, and it is
/// dropped at the end of the switch.
struct DispatchObserver {
    tap: CFRetained<objc2_core_foundation::CFMachPort>,
    source: CFRetained<objc2_core_foundation::CFRunLoopSource>,
    /// Owns the tap callback's `Rc` context; dropping it frees that allocation.
    _context: DispatchObserverContext,
    seen: std::rc::Rc<std::cell::Cell<usize>>,
}

/// Reclaims the raw `Rc` context handed to the event-tap callback.
struct DispatchObserverContext(std::rc::Rc<std::cell::Cell<usize>>);

impl Drop for DispatchObserverContext {
    fn drop(&mut self) {
        let pointer = std::rc::Rc::as_ptr(&self.0);
        // The tap is invalidated and its source removed in `DispatchObserver`'s
        // drop before this field is dropped, so no callback can race this.
        unsafe { drop(std::rc::Rc::from_raw(pointer)) };
    }
}

impl DispatchObserver {
    fn install() -> Option<Self> {
        use objc2_core_foundation::CFMachPort;
        use std::ffi::c_void;

        let seen = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let context = std::rc::Rc::into_raw(std::rc::Rc::clone(&seen)) as *mut c_void;
        // KeyDown carries the chord's arrival; KeyUp trails immediately and is
        // not needed to prove the tap released the pair.
        let mask = 1_u64 << CGEventType::KeyDown.0;
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask,
                Some(record_key_down),
                context,
            )
        };
        let Some(tap) = tap else {
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
            CFMachPort::invalidate(&tap);
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        let Some(main_loop) = objc2_core_foundation::CFRunLoop::main() else {
            CFMachPort::invalidate(&tap);
            unsafe {
                drop(std::rc::Rc::from_raw(
                    context.cast::<std::cell::Cell<usize>>(),
                ))
            };
            return None;
        };
        main_loop.add_source(Some(&source), unsafe {
            objc2_core_foundation::kCFRunLoopCommonModes
        });
        CGEvent::tap_enable(&tap, true);
        Some(Self {
            tap,
            source,
            _context: DispatchObserverContext(std::rc::Rc::clone(&seen)),
            seen,
        })
    }

    fn seen_any(&self) -> bool {
        // One observed event already proves the hotkey tap released the chord;
        // waiting for every step would only add latency.
        self.seen.get() > 0
    }
}

impl Drop for DispatchObserver {
    fn drop(&mut self) {
        // Disable and detach before `_context` frees the callback's memory.
        CGEvent::tap_enable(&self.tap, false);
        if let Some(main_loop) = objc2_core_foundation::CFRunLoop::main() {
            main_loop.remove_source(Some(&self.source), unsafe {
                objc2_core_foundation::kCFRunLoopCommonModes
            });
        }
        objc2_core_foundation::CFMachPort::invalidate(&self.tap);
    }
}

unsafe extern "C-unwind" fn record_key_down(
    _proxy: objc2_core_graphics::CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut std::ffi::c_void,
) -> *mut CGEvent {
    if event_type == CGEventType::KeyDown
        && let Some(seen) = NonNull::new(user_info.cast::<std::cell::Cell<usize>>())
    {
        // SAFETY: the pointer is the `Rc` allocation the installing observer
        // keeps alive for the tap's whole lifetime.
        let seen = unsafe { seen.as_ref() };
        // Only our own synthetic HID events carry this source PID; unrelated
        // keystrokes that happen to arrive are ignored.
        let source_pid = CGEvent::integer_value_field(
            Some(unsafe { event.as_ref() }),
            objc2_core_graphics::CGEventField::EventSourceUnixProcessID,
        );
        if source_pid == std::process::id() as i64 {
            seen.set(seen.get() + 1);
        }
    }
    event.as_ptr()
}
