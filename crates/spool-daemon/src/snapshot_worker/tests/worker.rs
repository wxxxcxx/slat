use super::super::{ResizeCompletion, SnapshotWorkerEvent, ThreadedSnapshotWorker};
use super::support::{BlockingCapture, SendDesktop, SendDiagnostics, live, screenshot};
use spool_domain::{
    Capture, CaptureFailure, Rect, Size, SnapshotTarget, WindowId, WindowScreenshot,
};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A window whose resize is deferred before it was ever captured
/// still gets one old-ratio frame through the real worker thread — the
/// animating stand-in must receive a `Ready` event, not stay blank.
#[test]
fn a_deferred_resize_still_yields_a_ready_event_through_the_worker_thread() {
    #[derive(Clone)]
    struct CountingCapture(Arc<AtomicUsize>);

    impl Capture for CountingCapture {
        fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(screenshot())
        }
    }

    let captures = Arc::new(AtomicUsize::new(0));
    let mut worker = ThreadedSnapshotWorker::new(
        10_000,
        SendDesktop(Arc::new(Mutex::new(live(Rect::new(
            0.0, 0.0, 800.0, 400.0,
        ))))),
        CountingCapture(captures.clone()),
        SendDiagnostics,
        0.0,
    );
    worker.start();
    worker.register(
        WindowId(7),
        1,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut resize_request = None;
    while Instant::now() < deadline && resize_request.is_none() {
        resize_request = worker
            .drain_events()
            .into_iter()
            .find_map(|event| match event {
                SnapshotWorkerEvent::ResizeRequest {
                    window_id,
                    generation,
                    ..
                } => Some((window_id, generation)),
                _ => None,
            });
        if resize_request.is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let (window_id, generation) =
        resize_request.expect("the worker asks for the resize before capturing");
    worker.resize_completed(window_id, generation, ResizeCompletion::Deferred);

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut ready = None;
    while Instant::now() < deadline && ready.is_none() {
        ready = worker
            .drain_events()
            .into_iter()
            .find_map(|event| match event {
                SnapshotWorkerEvent::Ready { generation, .. } => Some(generation),
                _ => None,
            });
        if ready.is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    worker.stop();
    assert_eq!(
        ready,
        Some(generation),
        "a deferred resize must not starve the stand-in of its first frame"
    );
    assert_eq!(
        captures.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the deferral captured exactly one old-ratio frame"
    );
}

#[test]
fn capture_runs_off_the_calling_thread_and_returns_only_value_events() {
    let started = Arc::new((Mutex::new(false), Condvar::new()));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let captured_on_main = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capture = BlockingCapture {
        main_thread: std::thread::current().id(),
        started: started.clone(),
        release: release.clone(),
        captured_on_main: captured_on_main.clone(),
    };
    let mut worker = ThreadedSnapshotWorker::new(
        10_000,
        SendDesktop(Arc::new(Mutex::new(live(Rect::new(
            0.0, 0.0, 800.0, 400.0,
        ))))),
        capture,
        SendDiagnostics,
        0.0,
    );
    worker.start();
    let register_started = Instant::now();
    worker.register(
        WindowId(7),
        1,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    assert!(register_started.elapsed() < Duration::from_millis(100));
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut resize_request = None;
    while Instant::now() < deadline && resize_request.is_none() {
        resize_request = worker
            .drain_events()
            .into_iter()
            .find_map(|event| match event {
                SnapshotWorkerEvent::ResizeRequest {
                    window_id,
                    generation,
                    frame,
                } => Some((window_id, generation, frame)),
                _ => None,
            });
        if resize_request.is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let (window_id, generation, frame) =
        resize_request.expect("resize request before background capture");
    worker.resize_completed(window_id, generation, ResizeCompletion::Completed);
    let (lock, condvar) = &*started;
    let mut began = lock.lock().unwrap();
    while !*began {
        began = condvar.wait(began).unwrap();
    }
    drop(began);
    assert!(
        worker.drain_events().is_empty(),
        "no callback may run on the main thread"
    );

    let (lock, condvar) = &*release;
    *lock.lock().unwrap() = true;
    condvar.notify_all();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut ready = false;
    while Instant::now() < deadline && !ready {
        ready = worker
            .drain_events()
            .into_iter()
            .any(|event| matches!(event, SnapshotWorkerEvent::Ready { .. }));
        if !ready {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    worker.stop();
    assert!(ready);
    assert!(!captured_on_main.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(frame, Rect::new(0.0, 0.0, 800.0, 400.0));
}
