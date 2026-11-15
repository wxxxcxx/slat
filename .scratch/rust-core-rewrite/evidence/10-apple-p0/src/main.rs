#![allow(deprecated, non_snake_case)]

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
    NSEventModifierFlags, NSEventType, NSScreen, NSWindow, NSWindowStyleMask,
};
use objc2_application_services::{AXError, AXObserver, AXObserverCallback, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFString, CFType,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::env;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const TITLE_MAIN: &str = "Spool P0 A Main";
const TITLE_HELPER: &str = "Spool P0 A Helper";
const TITLE_AX: &str = "Spool P0 AX Helper";
const TITLE_HANG: &str = "Spool P0 AX Hung";
const MAIN_X: f64 = 620.0;
const HELPER_X: f64 = 120.0;
const WIN_Y: f64 = 300.0;
const WIN_W: f64 = 400.0;
const WIN_H: f64 = 240.0;

static LOCAL_DOWN: AtomicU64 = AtomicU64::new(0);
static LOCAL_UP: AtomicU64 = AtomicU64::new(0);
static GLOBAL_DOWN: AtomicU64 = AtomicU64::new(0);
static GLOBAL_UP: AtomicU64 = AtomicU64::new(0);
static MODIFIER_DOWN_OK: AtomicU64 = AtomicU64::new(0);
static AX_HELPER_ID_PATH: OnceLock<PathBuf> = OnceLock::new();
static AX_HELPER_WINDOW_PTR: std::sync::atomic::AtomicPtr<NSWindow> = std::sync::atomic::AtomicPtr::new(ptr::null_mut());
static AX_COUNTS: [AtomicU64; 6] = [
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
];

unsafe extern "C" {
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopStop(rl: *mut c_void);
    fn _AXUIElementGetWindow(element: &AXUIElement, wid: *mut u32) -> AXError;
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let result = match args.get(1).map(String::as_str) {
        Some("appkit-helper") => {
            helper_window(TITLE_HELPER, HELPER_X, None);
            return;
        }
        Some("ax-helper") => {
            let path = PathBuf::from(args.get(2).expect("helper output path"));
            let ready = PathBuf::from(args.get(3).expect("helper ready path"));
            let trigger = PathBuf::from(args.get(4).expect("helper trigger path"));
            ax_helper(path, ready, trigger);
            return;
        }
        Some("ax-hang") => {
            helper_hang(&PathBuf::from(args.get(2).expect("hang output path")));
            return;
        }
        Some("appkit") => run_appkit_probe(),
        Some("ax") => run_ax_probe(),
        Some("ax-external") => {
            let pid = args.get(2).and_then(|s| s.parse::<i32>().ok()).expect("ax-external PID");
            run_ax_external(pid)
        }
        Some("skylight") => run_skylight_probe(),
        Some("all") => run_all(),
        _ => {
            eprintln!("usage: spool-p0-probes <all|appkit|ax|skylight|appkit-helper|ax-helper PATH|ax-hang PATH>");
            std::process::exit(2);
        }
    };
    if let Err(err) = result {
        eprintln!("FAIL: {err}");
        std::process::exit(1);
    }
}

fn run_all() -> Result<(), String> {
    println!("=== P0-A: AppKit ===");
    run_appkit_probe()?;
    println!("=== P0-B: Accessibility ===");
    run_ax_probe()?;
    println!("=== P0-C: SkyLight ===");
    run_skylight_probe()?;
    Ok(())
}

fn make_window(mtm: MainThreadMarker, title: &str, x: f64, y: f64, w: f64, h: f64) -> Retained<NSWindow> {
    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(title));
    unsafe { window.setReleasedWhenClosed(false); }
    window
}

fn helper_window(title: &str, x: f64, output: Option<PathBuf>) {
    let mtm = MainThreadMarker::new().expect("helper must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    let old = app.activationPolicy();
    let accessory = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    println!("HELPER policy_old={old:?} accessory_ok={accessory}");
    app.finishLaunching();
    let window = make_window(mtm, title, x, WIN_Y, WIN_W, WIN_H);
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    app.activateIgnoringOtherApps(true);
    std::io::stdout().flush().ok();
    if let Some(path) = output {
        let id = window.windowNumber() as u32;
        fs::write(&path, format!("{id}\n")).expect("write helper window id");
        println!("HELPER window_id={id}");
        std::io::stdout().flush().ok();
    }
    app.run();
}


fn ax_helper(id_path: PathBuf, ready_path: PathBuf, trigger_path: PathBuf) {
    let mtm = MainThreadMarker::new().expect("AX helper must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    _ = app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.finishLaunching();
    AX_HELPER_ID_PATH.set(id_path).ok();
    fs::write(&ready_path, b"ready\n").expect("write AX ready");
    println!("AX_HELPER ready");
    std::io::stdout().flush().ok();
    let minim = trigger_path.with_extension("mini");
    let demini = trigger_path.with_extension("demini");
    thread::spawn(move || {
        while !trigger_path.exists() { thread::sleep(Duration::from_millis(25)); }
        DispatchQueue::main().exec_async(|| create_ax_helper_window());
        while !minim.exists() { thread::sleep(Duration::from_millis(25)); }
        DispatchQueue::main().exec_async(|| minimize_ax_helper_window());
        while !demini.exists() { thread::sleep(Duration::from_millis(25)); }
        DispatchQueue::main().exec_async(|| deminiaturize_ax_helper_window());
    });
    app.run();
}

extern "C" fn create_ax_helper_window() {
    let mtm = MainThreadMarker::new().expect("AX helper window must be created on main thread");
    let app = NSApplication::sharedApplication(mtm);
    let window = make_window(mtm, TITLE_AX, 900.0, WIN_Y, WIN_W, WIN_H);
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    app.activateIgnoringOtherApps(true);
    let id = window.windowNumber() as u32;
    if let Some(path) = AX_HELPER_ID_PATH.get() {
        fs::write(path, format!("{id}\n")).expect("write AX helper window id");
    }
    println!("AX_HELPER window_id={id}");
    std::io::stdout().flush().ok();
    AX_HELPER_WINDOW_PTR.store(Retained::as_ptr(&window) as *mut NSWindow, Ordering::SeqCst);
    std::mem::forget(window);
}

extern "C" fn minimize_ax_helper_window() {
    let ptr = AX_HELPER_WINDOW_PTR.load(Ordering::SeqCst);
    if !ptr.is_null() { unsafe { (&*ptr).miniaturize(None); } }
}

extern "C" fn deminiaturize_ax_helper_window() {
    let ptr = AX_HELPER_WINDOW_PTR.load(Ordering::SeqCst);
    if !ptr.is_null() { unsafe { (&*ptr).deminiaturize(None); } }
}

fn helper_hang(path: &PathBuf) {
    let mtm = MainThreadMarker::new().expect("hang helper must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let window = make_window(mtm, TITLE_HANG, 900.0, WIN_Y + 300.0, WIN_W, WIN_H);
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    app.activateIgnoringOtherApps(true);
    let id = window.windowNumber() as u32;
    fs::write(path, format!("{id}\n")).expect("write hang window id");
    println!("HANG window_id={id}");
    std::io::stdout().flush().ok();
    loop { thread::sleep(Duration::from_secs(60)); }
}

fn run_appkit_probe() -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("appkit probe must run on main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    let old = app.activationPolicy();
    let accessory = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    println!("P0-A policy_old={old:?} accessory_ok={accessory}");
    app.finishLaunching();

    let main_window = make_window(mtm, TITLE_MAIN, MAIN_X, WIN_Y, WIN_W, WIN_H);
    main_window.makeKeyAndOrderFront(None);
    main_window.orderFrontRegardless();
    app.activateIgnoringOtherApps(true);

    let child = Command::new(std::env::current_exe().unwrap())
        .arg("appkit-helper")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn appkit helper: {e}"))?;

    let mask = NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp;
    let global = RcBlock::new(|event: NonNull<NSEvent>| {
        let ev = unsafe { event.as_ref() };
        match ev.r#type() {
            NSEventType::LeftMouseDown => { GLOBAL_DOWN.fetch_add(1, Ordering::SeqCst); }
            NSEventType::LeftMouseUp => { GLOBAL_UP.fetch_add(1, Ordering::SeqCst); }
            _ => {}
        }
    });
    let local = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        let ev = unsafe { event.as_ref() };
        match ev.r#type() {
            NSEventType::LeftMouseDown => {
                LOCAL_DOWN.fetch_add(1, Ordering::SeqCst);
                let flags = ev.modifierFlags();
                if flags.contains(NSEventModifierFlags::Command) && flags.contains(NSEventModifierFlags::Option) {
                    MODIFIER_DOWN_OK.fetch_add(1, Ordering::SeqCst);
                }
            }
            NSEventType::LeftMouseUp => { LOCAL_UP.fetch_add(1, Ordering::SeqCst); }
            _ => {}
        }
        event.as_ptr()
    });
    let global_monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
    let local_monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
    if global_monitor.is_none() || local_monitor.is_none() {
        return Err(format!("monitor registration failed global={} local={}", global_monitor.is_some(), local_monitor.is_some()));
    }
    let global_ptr = Retained::as_ptr(global_monitor.as_ref().unwrap()) as usize;
    let local_ptr = Retained::as_ptr(local_monitor.as_ref().unwrap()) as usize;

    let screen_height = NSScreen::screens(mtm).firstObject().map(|s| s.frame().size.height).unwrap_or(1080.0);
    let main_center = cg_point(MAIN_X + WIN_W / 2.0, WIN_Y + WIN_H / 2.0, screen_height);
    let helper_center = cg_point(HELPER_X + WIN_W / 2.0, WIN_Y + WIN_H / 2.0, screen_height);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1000));
        post_click(main_center);
        thread::sleep(Duration::from_millis(250));
        for _ in 0..20 { post_click(main_center); thread::sleep(Duration::from_millis(30)); }
        thread::sleep(Duration::from_millis(400));
        post_click(helper_center);
        thread::sleep(Duration::from_millis(250));
        for _ in 0..20 { post_click(helper_center); thread::sleep(Duration::from_millis(30)); }
        thread::sleep(Duration::from_millis(600));

        if global_ptr != 0 { unsafe { NSEvent::removeMonitor(&*(global_ptr as *const objc2::runtime::AnyObject)); } }
        if local_ptr != 0 { unsafe { NSEvent::removeMonitor(&*(local_ptr as *const objc2::runtime::AnyObject)); } }
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();

        let local_down = LOCAL_DOWN.load(Ordering::SeqCst);
        let local_up = LOCAL_UP.load(Ordering::SeqCst);
        let global_down = GLOBAL_DOWN.load(Ordering::SeqCst);
        let global_up = GLOBAL_UP.load(Ordering::SeqCst);
        let mods = MODIFIER_DOWN_OK.load(Ordering::SeqCst);
        println!("P0-A counts local_down={local_down} local_up={local_up} global_down={global_down} global_up={global_up} modifier_down_ok={mods}");
        std::io::stdout().flush().ok();
        let pass = local_down >= 20 && local_up >= 20 && global_down >= 20 && global_up >= 20 && mods >= 20;
        std::process::exit(if pass { 0 } else { 1 });
    });

    app.run();
    Err("NSApplication.run returned unexpectedly".into())
}

fn cg_point(x: f64, cocoa_y: f64, screen_height: f64) -> objc2_core_foundation::CGPoint {
    objc2_core_foundation::CGPoint::new(x, screen_height - cocoa_y)
}

fn post_click(point: objc2_core_foundation::CGPoint) {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    if let Some(down) = CGEvent::new_mouse_event(source.as_deref(), CGEventType::LeftMouseDown, point, CGMouseButton::Left) {
        CGEvent::set_flags(Some(&down), CGEventFlags::MaskCommand | CGEventFlags::MaskAlternate);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
    }
    if let Some(up) = CGEvent::new_mouse_event(source.as_deref(), CGEventType::LeftMouseUp, point, CGMouseButton::Left) {
        CGEvent::set_flags(Some(&up), CGEventFlags::MaskCommand | CGEventFlags::MaskAlternate);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
    }
}

fn run_ax_probe() -> Result<(), String> {
    unsafe {
        let trusted = objc2_application_services::AXIsProcessTrusted();
        println!("P0-B ax_trusted={trusted}");
        if !trusted { return Err("Accessibility permission is not granted to the probe process".into()); }
    }

    let temp = std::env::temp_dir().join(format!("spool-p0-ax-{}.id", std::process::id()));
    let ready = std::env::temp_dir().join(format!("spool-p0-ax-{}.ready", std::process::id()));
    let trigger = std::env::temp_dir().join(format!("spool-p0-ax-{}.trigger", std::process::id()));
    let _ = fs::remove_file(&temp);
    let _ = fs::remove_file(&ready);
    let _ = fs::remove_file(&trigger);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("ax-helper").arg(&temp).arg(&ready).arg(&trigger)
        .stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("spawn ax helper: {e}"))?;
    let pid = child.id() as i32;
    let ready_deadline = Instant::now() + Duration::from_secs(4);
    while !ready.exists() {
        if Instant::now() > ready_deadline { return Err("AX helper did not signal ready".into()); }
        thread::sleep(Duration::from_millis(25));
    }
    thread::sleep(Duration::from_millis(250));

    let app_element = unsafe { AXUIElement::new_application(pid) };
    let _ = unsafe { app_element.set_messaging_timeout(0.25) };
    let observer = create_observer(pid, app_element.as_ref())?;
    fs::write(&trigger, b"go
").map_err(|e| format!("trigger AX helper: {e}"))?;
    let source = unsafe { observer.run_loop_source() };
    let rl = CFRunLoop::main().ok_or("no main runloop")?;
    rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });

    let observer_ptr = CFRetained::as_ptr(&observer).as_ptr() as usize;
    let worker_path = temp.clone();
    let worker = thread::spawn(move || -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(4);
        let expected = loop {
            if let Ok(s) = fs::read_to_string(&worker_path) {
                if let Ok(id) = s.trim().parse::<u32>() { break id; }
            }
            if Instant::now() > deadline { return Err("AX helper window did not appear".into()); }
            thread::sleep(Duration::from_millis(50));
        };
        thread::sleep(Duration::from_millis(250));
        let app = unsafe { AXUIElement::new_application(pid) };
        let _ = unsafe { app.set_messaging_timeout(0.25) };
        let window_deadline = Instant::now() + Duration::from_secs(4);
        let window = loop {
            if let Ok(wins) = unsafe { ax_windows(&app) } {
                if let Some(window) = wins.first() { break window.clone(); }
            }
            if Instant::now() > window_deadline { return Err("AX helper has no AX window".into()); }
            thread::sleep(Duration::from_millis(100));
        };
        let _ = unsafe { window.set_messaging_timeout(0.25) };
        let window_id = unsafe { ax_window_id(&window)? };
        println!("P0-B helper_expected_window_id={expected} ax_window_id={window_id}");
        if window_id != expected { return Err(format!("AX/CG window ID mismatch expected={expected} actual={window_id}")); }

        let obs = unsafe { &*(observer_ptr as *const AXObserver) };
        add_notification(obs, &window, "AXWindowMoved")?;
        add_notification(obs, &window, "AXWindowResized")?;
        add_notification(obs, &window, "AXWindowMiniaturized")?;
        add_notification(obs, &window, "AXWindowDeminiaturized")?;
        add_notification(obs, &window, "AXUIElementDestroyed")?;

        let before_pos = unsafe { ax_point(&window, "AXPosition")? };
        let target = NSPoint::new(950.0, 220.0);
        unsafe { set_ax_point(&window, "AXPosition", target)? };
        thread::sleep(Duration::from_millis(200));
        let after_pos = unsafe { ax_point(&window, "AXPosition")? };
        let pos_ok = (after_pos.x - target.x).abs() <= 1.0 && (after_pos.y - target.y).abs() <= 1.0;
        println!("P0-B position before={before_pos:?} target={target:?} after={after_pos:?} ok={pos_ok}");

        let before_size = unsafe { ax_size(&window, "AXSize")? };
        let target_size = NSSize::new(520.0, 300.0);
        unsafe { set_ax_size(&window, "AXSize", target_size)? };
        thread::sleep(Duration::from_millis(200));
        let after_size = unsafe { ax_size(&window, "AXSize")? };
        let size_ok = (after_size.width - target_size.width).abs() <= 2.0 && (after_size.height - target_size.height).abs() <= 2.0;
        println!("P0-B size before={before_size:?} target={target_size:?} after={after_size:?} ok={size_ok}");

        let mini_trigger = worker_path.with_extension("mini");
        let demini_trigger = worker_path.with_extension("demini");
        fs::write(&mini_trigger, b"mini\n").map_err(|e| format!("trigger helper minimize: {e}"))?;
        thread::sleep(Duration::from_millis(1300));
        fs::write(&demini_trigger, b"demini\n").map_err(|e| format!("trigger helper deminiaturize: {e}"))?;
        thread::sleep(Duration::from_millis(1500));

        let min_true_err = unsafe { window.set_attribute_value(&cfstr("AXMinimized"), CFBoolean::new(true).as_ref()) };
        thread::sleep(Duration::from_millis(300));
        let minimized_state = unsafe { ax_bool(&window, "AXMinimized") };
        let min_false_err = unsafe { window.set_attribute_value(&cfstr("AXMinimized"), CFBoolean::new(false).as_ref()) };
        thread::sleep(Duration::from_millis(300));
        let restored_state = unsafe { ax_bool(&window, "AXMinimized") };
        println!("P0-B ax_minimized_write true_err={min_true_err:?} minimized_read={minimized_state:?} false_err={min_false_err:?} restored_read={restored_state:?}");
        let raise_err = unsafe { window.perform_action(&cfstr("AXRaise")) };
        let main_err = unsafe { window.set_attribute_value(&cfstr("AXMain"), CFBoolean::new(true).as_ref()) };
        let focused_err = unsafe { window.set_attribute_value(&cfstr("AXFocused"), CFBoolean::new(true).as_ref()) };
        let close_result = unsafe { ax_element(&window, "AXCloseButton").and_then(|close| {
            let err = close.perform_action(&cfstr("AXPress"));
            if err == AXError::Success { Ok(()) } else { Err(format!("AXCloseButton press: {err:?}")) }
        }) };
        println!("P0-B ax_ops raise={raise_err:?} main={main_err:?} focused={focused_err:?} close={close_result:?}");

        thread::sleep(Duration::from_millis(1800));
        let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).status();
        thread::sleep(Duration::from_millis(500));
        let counts: Vec<u64> = AX_COUNTS.iter().map(|c| c.load(Ordering::SeqCst)).collect();
        println!("P0-B notification_counts created={} moved={} resized={} mini={} demini={} destroyed={}", counts[0], counts[1], counts[2], counts[3], counts[4], counts[5]);
        if !pos_ok || !size_ok { return Err("AX position/size readback outside tolerance".into()); }
        if counts[0] == 0 || counts[1] == 0 || counts[2] == 0 || counts[5] == 0 {
            return Err("helper did not emit created/moved/resized/destroyed notifications".into());
        }
        println!("P0-B helper_notification_scope=created,moved,resized,destroyed; mini-demini delegated to real-app probe");
        Ok(())
    });

    let stop_thread = thread::spawn(|| { thread::sleep(Duration::from_secs(9)); unsafe { CFRunLoopStop(CFRunLoopGetMain()) }; });
    CFRunLoop::run_in_mode(unsafe { objc2_core_foundation::kCFRunLoopDefaultMode }, 12.0, false);
    let result = worker.join().map_err(|e| format!("AX worker panic: {e:?}"))?;
    stop_thread.join().ok();
    rl.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    let _ = child.kill(); let _ = child.wait(); let _ = fs::remove_file(&temp); let _ = fs::remove_file(&ready); let _ = fs::remove_file(&trigger);
    result?;

    let hang_path = std::env::temp_dir().join(format!("spool-p0-hang-{}.id", std::process::id()));
    let _ = fs::remove_file(&hang_path);
    let mut hang = Command::new(std::env::current_exe().unwrap())
        .arg("ax-hang").arg(&hang_path)
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("spawn hang helper: {e}"))?;
    thread::sleep(Duration::from_millis(500));
    let hang_app = unsafe { AXUIElement::new_application(hang.id() as i32) };
    let _ = unsafe { hang_app.set_messaging_timeout(0.25) };
    let start = Instant::now();
    let result = unsafe { ax_copy_attr(&hang_app, "AXWindows") };
    let elapsed = start.elapsed();
    let _ = hang.kill(); let _ = hang.wait(); let _ = fs::remove_file(&hang_path);
    println!("P0-B hung_app_elapsed_ms={} result={:?}", elapsed.as_millis(), result.as_ref().err());
    if elapsed > Duration::from_millis(500) { return Err("unresponsive AX call exceeded 500ms".into()); }
    Ok(())
}


fn run_ax_external(pid: i32) -> Result<(), String> {
    let mut raw: *mut AXObserver = ptr::null_mut();
    let err = unsafe { AXObserver::create(pid, Some(ax_callback), NonNull::from(&mut raw)) };
    if err != AXError::Success { return Err(format!("AXObserverCreate external failed: {err:?}")); }
    let observer = unsafe { CFRetained::from_raw(NonNull::new(raw).unwrap()) };
    let source = unsafe { observer.run_loop_source() };
    let rl = CFRunLoop::main().ok_or("no main runloop")?;
    rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    let observer_ptr = CFRetained::as_ptr(&observer).as_ptr() as usize;

    let worker = thread::spawn(move || -> Result<(), String> {
        let app = unsafe { AXUIElement::new_application(pid) };
        let _ = unsafe { app.set_messaging_timeout(0.25) };
        let deadline = Instant::now() + Duration::from_secs(6);
        let window = loop {
            if let Ok(wins) = unsafe { ax_windows(&app) } {
                if let Some(window) = wins.first() { break window.clone(); }
            }
            if Instant::now() > deadline { return Err("external target has no AX window".into()); }
            thread::sleep(Duration::from_millis(100));
        };
        let _ = unsafe { window.set_messaging_timeout(0.25) };
        let wid = unsafe { ax_window_id(&window)? };
        println!("P0-B external_pid={pid} ax_window_id={wid}");
        let obs = unsafe { &*(observer_ptr as *const AXObserver) };
        add_notification(obs, &window, "AXWindowMoved")?;
        add_notification(obs, &window, "AXWindowResized")?;
        add_notification(obs, &window, "AXWindowMiniaturized")?;
        add_notification(obs, &window, "AXWindowDeminiaturized")?;
        add_notification(obs, &window, "AXUIElementDestroyed")?;

        let minimize_result = unsafe { ax_element(&window, "AXMinimizeButton").and_then(|button| {
            let err = button.perform_action(&cfstr("AXPress"));
            if err == AXError::Success { Ok(()) } else { Err(format!("AXMinimizeButton press: {err:?}")) }
        }) };
        println!("P0-B external_minimize_button={minimize_result:?}");
        thread::sleep(Duration::from_millis(1500));
        let minimized = unsafe { ax_bool(&window, "AXMinimized") };
        println!("P0-B external_minimized_read={minimized:?}");
        let false_err = unsafe { window.set_attribute_value(&cfstr("AXMinimized"), CFBoolean::new(false).as_ref()) };
        println!("P0-B external_deminiaturize_write={false_err:?}");
        thread::sleep(Duration::from_millis(1800));
        let restored = unsafe { ax_bool(&window, "AXMinimized") };
        println!("P0-B external_restored_read={restored:?}");

        let close_result = unsafe { ax_element(&window, "AXCloseButton").and_then(|button| {
            let err = button.perform_action(&cfstr("AXPress"));
            if err == AXError::Success { Ok(()) } else { Err(format!("AXCloseButton press: {err:?}")) }
        }) };
        println!("P0-B external_close={close_result:?}");
        thread::sleep(Duration::from_millis(1600));
        let counts: Vec<u64> = AX_COUNTS.iter().map(|c| c.load(Ordering::SeqCst)).collect();
        println!("P0-B external_notification_counts created={} moved={} resized={} mini={} demini={} destroyed={}", counts[0], counts[1], counts[2], counts[3], counts[4], counts[5]);
        if counts[3] == 0 || counts[4] == 0 || counts[5] == 0 {
            return Err("external app did not emit mini/demini/destroyed notifications".into());
        }
        Ok(())
    });

    let stop_thread = thread::spawn(|| { thread::sleep(Duration::from_secs(7)); unsafe { CFRunLoopStop(CFRunLoopGetMain()) }; });
    CFRunLoop::run_in_mode(unsafe { objc2_core_foundation::kCFRunLoopDefaultMode }, 10.0, false);
    let result = worker.join().map_err(|e| format!("external AX worker panic: {e:?}"))?;
    stop_thread.join().ok();
    rl.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    result
}

fn create_observer(pid: i32, app: &AXUIElement) -> Result<objc2_core_foundation::CFRetained<AXObserver>, String> {
    let mut raw: *mut AXObserver = ptr::null_mut();
    let callback: AXObserverCallback = Some(ax_callback);
    let err = unsafe { AXObserver::create(pid, callback, NonNull::from(&mut raw)) };
    if err != AXError::Success { return Err(format!("AXObserverCreate failed: {err:?}")); }
    let observer = unsafe { objc2_core_foundation::CFRetained::from_raw(NonNull::new(raw).unwrap()) };
    add_notification(&observer, app, "AXWindowCreated")?;
    Ok(observer)
}

unsafe extern "C-unwind" fn ax_callback(
    _observer: NonNull<AXObserver>, _element: NonNull<AXUIElement>, notification: NonNull<CFString>, _refcon: *mut c_void,
) {
    let text = unsafe { notification.as_ref().to_string() };
    let idx = match text.as_str() {
        "AXWindowCreated" => 0, "AXWindowMoved" => 1, "AXWindowResized" => 2,
        "AXWindowMiniaturized" => 3, "AXWindowDeminiaturized" => 4, "AXUIElementDestroyed" => 5,
        _ => return,
    };
    AX_COUNTS[idx].fetch_add(1, Ordering::SeqCst);
}

fn add_notification(observer: &AXObserver, element: &AXUIElement, name: &str) -> Result<(), String> {
    let attr = cfstr(name);
    let err = unsafe { observer.add_notification(element, &attr, ptr::null_mut()) };
    if err != AXError::Success && err != AXError::NotificationAlreadyRegistered {
        return Err(format!("AXObserverAddNotification {name} failed: {err:?}"));
    }
    Ok(())
}

fn cfstr(s: &str) -> objc2_core_foundation::CFRetained<CFString> { CFString::from_str(s) }

unsafe fn ax_copy_attr(element: &AXUIElement, name: &str) -> Result<objc2_core_foundation::CFRetained<CFType>, AXError> {
    let attr = cfstr(name);
    let mut raw: *const CFType = ptr::null();
    let err = unsafe { element.copy_attribute_value(&attr, NonNull::from(&mut raw)) };
    if err != AXError::Success { return Err(err); }
    Ok(unsafe { objc2_core_foundation::CFRetained::from_raw(NonNull::new(raw as *mut CFType).unwrap()) })
}

unsafe fn ax_windows(app: &AXUIElement) -> Result<Vec<objc2_core_foundation::CFRetained<AXUIElement>>, String> {
    let value = unsafe { ax_copy_attr(app, "AXWindows").map_err(|e| format!("AXWindows: {e:?}"))? };
    let opaque = value.downcast::<CFArray>().map_err(|_| "AXWindows was not a CFArray".to_string())?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(opaque) };
    let mut out = Vec::new();
    for i in 0..array.len() {
        if let Some(item) = array.get(i) { out.push(unsafe { objc2_core_foundation::CFRetained::cast_unchecked::<AXUIElement>(item) }); }
    }
    Ok(out)
}

unsafe fn ax_bool(element: &AXUIElement, name: &str) -> Result<bool, String> {
    let value = unsafe { ax_copy_attr(element, name).map_err(|e| format!("{name}: {e:?}"))? };
    let value = value.downcast::<CFBoolean>().map_err(|_| format!("{name}: not CFBoolean"))?;
    Ok(value.value())
}

unsafe fn ax_element(element: &AXUIElement, name: &str) -> Result<objc2_core_foundation::CFRetained<AXUIElement>, String> {
    let value = unsafe { ax_copy_attr(element, name).map_err(|e| format!("{name}: {e:?}"))? };
    Ok(unsafe { objc2_core_foundation::CFRetained::cast_unchecked::<AXUIElement>(value) })
}

unsafe fn ax_window_id(element: &AXUIElement) -> Result<u32, String> {
    let mut id = 0u32;
    let err = unsafe { _AXUIElementGetWindow(element, &mut id) };
    if err == AXError::Success && id != 0 { Ok(id) } else { Err(format!("_AXUIElementGetWindow failed: {err:?} id={id}")) }
}

unsafe fn ax_value(element: &AXUIElement, name: &str) -> Result<objc2_core_foundation::CFRetained<AXValue>, String> {
    let value = unsafe { ax_copy_attr(element, name).map_err(|e| format!("{name}: {e:?}"))? };
    value.downcast::<AXValue>().map_err(|_| format!("{name}: not AXValue"))
}

unsafe fn ax_point(element: &AXUIElement, name: &str) -> Result<NSPoint, String> {
    let value = unsafe { ax_value(element, name)? };
    let mut p = NSPoint::new(0.0, 0.0);
    if unsafe { value.value(AXValueType::CGPoint, NonNull::from(&mut p).cast()) } { Ok(p) } else { Err(format!("{name}: AXValue decode failed")) }
}

unsafe fn ax_size(element: &AXUIElement, name: &str) -> Result<NSSize, String> {
    let value = unsafe { ax_value(element, name)? };
    let mut s = NSSize::new(0.0, 0.0);
    if unsafe { value.value(AXValueType::CGSize, NonNull::from(&mut s).cast()) } { Ok(s) } else { Err(format!("{name}: AXValue decode failed")) }
}

unsafe fn set_ax_point(element: &AXUIElement, name: &str, value: NSPoint) -> Result<(), String> {
    let mut v = value;
    let ax = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut v).cast()).ok_or("AXValueCreate point failed")? };
    let err = unsafe { element.set_attribute_value(&cfstr(name), ax.as_ref()) };
    if err == AXError::Success { Ok(()) } else { Err(format!("{name}: set failed {err:?}")) }
}

unsafe fn set_ax_size(element: &AXUIElement, name: &str, value: NSSize) -> Result<(), String> {
    let mut v = value;
    let ax = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut v).cast()).ok_or("AXValueCreate size failed")? };
    let err = unsafe { element.set_attribute_value(&cfstr(name), ax.as_ref()) };
    if err == AXError::Success { Ok(()) } else { Err(format!("{name}: set failed {err:?}")) }
}

fn run_skylight_probe() -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("skylight probe must run on main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let window = make_window(mtm, "Spool P0 SkyLight", 1000.0, 250.0, 480.0, 320.0);
    window.setMinSize(NSSize::new(320.0, 200.0));
    window.setMaxSize(NSSize::new(900.0, 700.0));
    window.setContentMinSize(NSSize::new(320.0, 200.0));
    window.setContentMaxSize(NSSize::new(900.0, 700.0));
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    app.activateIgnoringOtherApps(true);
    CFRunLoop::run_in_mode(unsafe { objc2_core_foundation::kCFRunLoopDefaultMode }, 1.0, false);
    thread::sleep(Duration::from_millis(300));
    let wid = window.windowNumber() as u32;

    unsafe {
        let lib = libloading::Library::new("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight")
            .map_err(|e| format!("dlopen SkyLight: {e}"))?;
        let main_cid: libloading::Symbol<unsafe extern "C" fn() -> i32> = lib.get(b"SLSMainConnectionID").map_err(|e| format!("SLSMainConnectionID: {e}"))?;
        let active: libloading::Symbol<unsafe extern "C" fn(i32) -> u64> = lib.get(b"SLSGetActiveSpace").map_err(|e| format!("SLSGetActiveSpace: {e}"))?;
        let displays: libloading::Symbol<unsafe extern "C" fn(i32) -> *const CFArray<CFType>> = lib.get(b"SLSCopyManagedDisplaySpaces").map_err(|e| format!("SLSCopyManagedDisplaySpaces: {e}"))?;
        let spaces_for_windows: libloading::Symbol<unsafe extern "C" fn(i32, i32, *const CFArray) -> *const CFArray> = lib.get(b"SLSCopySpacesForWindows").map_err(|e| format!("SLSCopySpacesForWindows: {e}"))?;
        let query_windows: libloading::Symbol<unsafe extern "C" fn(i32, *const CFArray, isize) -> *const CFType> = lib.get(b"SLSWindowQueryWindows").map_err(|e| format!("SLSWindowQueryWindows: {e}"))?;
        let query_result_copy: libloading::Symbol<unsafe extern "C" fn(*const CFType) -> *const CFType> = lib.get(b"SLSWindowQueryResultCopyWindows").map_err(|e| format!("SLSWindowQueryResultCopyWindows: {e}"))?;
        let iter_advance: libloading::Symbol<unsafe extern "C" fn(*const CFType) -> bool> = lib.get(b"SLSWindowIteratorAdvance").map_err(|e| format!("SLSWindowIteratorAdvance: {e}"))?;
        let iter_window_id: libloading::Symbol<unsafe extern "C" fn(*const CFType) -> u32> = lib.get(b"SLSWindowIteratorGetWindowID").map_err(|e| format!("SLSWindowIteratorGetWindowID: {e}"))?;
        let iter_constraints: libloading::Symbol<unsafe extern "C" fn(*const CFType, *mut NSSize, *mut NSSize, *mut NSSize)> = lib.get(b"SLSWindowIteratorGetConstraints").map_err(|e| format!("SLSWindowIteratorGetConstraints: {e}"))?;
        let order_symbol = lib.get::<unsafe extern "C" fn(i32, u32, i32, u32) -> i32>(b"SLSOrderWindow").is_ok();

        let cid = main_cid();
        let active_space = active(cid);
        let display_ptr = displays(cid);
        let display_opaque = CFRetained::from_raw(NonNull::new(display_ptr as *mut CFArray).ok_or("SLSCopyManagedDisplaySpaces returned null")?);
        let display_array = CFRetained::cast_unchecked::<CFArray<CFType>>(display_opaque);
        let mut display_count = 0usize;
        let mut space_count = 0usize;
        let mut active_in_managed = false;
        for i in 0..display_array.len() {
            let entry = display_array.get(i).ok_or("missing display entry")?;
            let dict = entry.downcast::<CFDictionary>().map_err(|_| "display entry not dictionary")?;
            let dict = CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dict);
            display_count += 1;
            if let Some(spaces) = dict.get(&cfstr("Spaces")) {
                if let Ok(arr) = spaces.downcast::<CFArray>() {
                    let arr = CFRetained::cast_unchecked::<CFArray<CFType>>(arr);
                    space_count += arr.len();
                    for j in 0..arr.len() {
                        if let Some(space) = arr.get(j) {
                            if let Ok(sd) = space.downcast::<CFDictionary>() {
                                let sd = CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(sd);
                                if let Some(id) = space_id(&sd) { if id == active_space { active_in_managed = true; } }
                            }
                        }
                    }
                }
            }
        }
        println!("P0-C cid={cid} active_space={active_space} displays={display_count} spaces={space_count} active_in_managed={active_in_managed} order_symbol={order_symbol}");

        let one = CFNumber::new_i32(wid as i32);
        let wid_array = CFArray::from_retained_objects(&[one]);
        let spaces_ptr = spaces_for_windows(cid, 0x7, wid_array.as_opaque());
        let spaces = if spaces_ptr.is_null() { None } else {
            let opaque = CFRetained::from_raw(NonNull::new(spaces_ptr as *mut CFArray).unwrap());
            Some(CFRetained::cast_unchecked::<CFArray<CFNumber>>(opaque))
        };
        let mut window_space_ids = Vec::new();
        if let Some(ref arr) = spaces {
            for i in 0..arr.len() { if let Some(n) = arr.get(i) { if let Some(v) = n.as_i32() { window_space_ids.push(v as u64); } } }
        }
        println!("P0-C window_id={wid} spaces={window_space_ids:?}");
        let space_ok = window_space_ids.is_empty() || window_space_ids.iter().any(|s| *s == active_space);

        let query_ptr = query_windows(cid, wid_array.as_opaque(), 1);
        let query = CFRetained::from_raw(NonNull::new(query_ptr as *mut CFType).ok_or("SLSWindowQueryWindows returned null")?);
        let iterator_ptr = query_result_copy(&*query);
        let iterator = CFRetained::from_raw(NonNull::new(iterator_ptr as *mut CFType).ok_or("SLSWindowQueryResultCopyWindows returned null")?);
        let mut frames = Vec::new();
        while iter_advance(&*iterator) {
            let got = iter_window_id(&*iterator);
            if got != wid { continue; }
            let mut min = NSSize::new(0.0, 0.0); let mut max = NSSize::new(0.0, 0.0); let mut cur = NSSize::new(0.0, 0.0);
            iter_constraints(&*iterator, &mut min, &mut max, &mut cur);
            frames.push((min, max, cur));
        }
        let constraints_ok = frames.len() == 1 && frames[0].1.width >= 900.0 && frames[0].1.height >= 700.0;
        println!("P0-C constraints={frames:?} ok={constraints_ok}");

        let mut stable = frames.clone();
        for _ in 0..100 {
            let qptr = query_windows(cid, wid_array.as_opaque(), 1);
            let q = CFRetained::from_raw(NonNull::new(qptr as *mut CFType).ok_or("query null in stability loop")?);
            let iptr = query_result_copy(&*q);
            let it = CFRetained::from_raw(NonNull::new(iptr as *mut CFType).ok_or("iterator null in stability loop")?);
            while iter_advance(&*it) {
                if iter_window_id(&*it) == wid {
                    let mut min = NSSize::new(0.0, 0.0); let mut max = NSSize::new(0.0, 0.0); let mut cur = NSSize::new(0.0, 0.0);
                    iter_constraints(&*it, &mut min, &mut max, &mut cur);
                    stable.push((min, max, cur));
                }
            }
        }
        let stable_ok = stable.iter().all(|x| x == &frames[0]);
        println!("P0-C constraints_stability samples={} ok={stable_ok}", stable.len());
        if display_count > 0 && space_count > 0 && active_in_managed && constraints_ok && stable_ok && space_ok { Ok(()) } else {
            Err(format!("P0-C failed displays={display_count} spaces={space_count} active_in_managed={active_in_managed} space_ok={space_ok} constraints_ok={constraints_ok} stable_ok={stable_ok}"))
        }
    }
}

fn space_id(dict: &CFDictionary<CFString, CFType>) -> Option<u64> {
    for key in ["id64", "ManagedSpaceID"] {
        if let Some(v) = dict.get(&cfstr(key)) {
            if let Ok(n) = v.downcast::<CFNumber>() {
                if let Some(i) = n.as_i64() { return Some(i as u64); }
            }
        }
    }
    None
}
