use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use spool_domain::{
    ContainerTree, DisplayAndSpaceReading, LayoutConfig, LayoutPadding, PermissionReading, Point,
    PointerReading, Rect, WindowFilterOptions, WindowId, WindowReading, WindowTileState,
    WindowWriting, evaluate_window_state,
};
use spool_platform::{SystemDesktop, SystemWindowWriter};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const WINDOW_MARKER: &str = "Spool Ticket 17 System Probe";
const MIN_SIZE: f64 = 320.0;
const MAX_SIZE: f64 = 900.0;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--window-helper") {
        run_window_helper(&args);
        return;
    }

    let result = run_probe();
    match result {
        Ok(()) => {
            println!("system_probe=passed");
        }
        Err(ProbeFailure::Permission(message)) => {
            println!("system_probe=blocked reason={message}");
            eprintln!("Accessibility permission is required for window facts: {message}");
            std::process::exit(3);
        }
        Err(ProbeFailure::Failed(message)) => {
            println!("system_probe=failed reason={message}");
            eprintln!("system probe failed: {message}");
            std::process::exit(1);
        }
    }
}

enum ProbeFailure {
    Permission(String),
    Failed(String),
}

impl From<String> for ProbeFailure {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

fn run_probe() -> Result<(), ProbeFailure> {
    let desktop = SystemDesktop::new();
    let permissions = desktop.permissions();
    println!(
        "accessibility_permission={} screen_capture_permission={}",
        yes_no(permissions.accessibility_granted),
        yes_no(permissions.screen_capture_granted)
    );
    if !permissions.accessibility_granted {
        return Err(ProbeFailure::Permission(
            "Accessibility is denied to the system probe process".into(),
        ));
    }

    let root = std::env::temp_dir().join(format!(
        "spool-ticket17-probe-{}-{}",
        std::process::id(),
        now_nanos()
    ));
    fs::create_dir_all(&root).map_err(|error| format!("create probe directory: {error}"))?;
    let id_path = root.join("window-id");
    let ready_path = root.join("ready");
    let mut helper = Command::new(std::env::current_exe().expect("probe executable path"))
        .arg("--window-helper")
        .arg(&id_path)
        .arg(&ready_path)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("spawn AppKit window helper: {error}"))?;
    wait_for_file(&ready_path, &mut helper, Duration::from_secs(8))?;
    let window_id = wait_for_window_id(&id_path, &mut helper, Duration::from_secs(8))?;
    thread::sleep(Duration::from_millis(300));

    let result = probe_window(&desktop, window_id);
    let _ = helper.kill();
    let _ = helper.wait();
    let _ = fs::remove_dir_all(&root);
    result
}

fn probe_window(desktop: &SystemDesktop, expected_id: WindowId) -> Result<(), ProbeFailure> {
    let mut filter = WindowFilterOptions::on_screen_any_window();
    filter.excludes_own_process_windows = false;
    let windows = desktop
        .windows(filter, None)
        .map_err(|error| ProbeFailure::Failed(format!("window enumeration: {error}")))?;
    println!("window_enumeration_count={}", windows.len());
    let window = windows
        .iter()
        .find(|window| window.id == expected_id)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "enumerated windows did not include helper #{}",
                expected_id.0
            ))
        })?;
    if window.layer != spool_domain::WindowLayer::Normal {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} reported layer {:?}, expected normal",
            expected_id.0, window.layer
        )));
    }
    if !window.is_on_screen {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} was not marked on screen",
            expected_id.0
        )));
    }
    println!(
        "window_enumeration=id:{} app:{} layer:{:?} onscreen:true",
        window.id.0,
        window.app_name.as_deref().unwrap_or("<unknown>"),
        window.layer
    );

    let live = desktop
        .live_window(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window facts: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("helper window disappeared during live read".into()))?;
    let frame = live
        .frame
        .ok_or_else(|| ProbeFailure::Failed("helper AX frame was unavailable".into()))?;
    if frame.size.width <= 0.0 || frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "helper frame was not measurable: {frame:?}"
        )));
    }
    if live.title.as_deref() != Some(WINDOW_MARKER) {
        return Err(ProbeFailure::Failed(format!(
            "helper title mismatch: {:?}",
            live.title
        )));
    }
    println!(
        "window_facts=title:{:?} frame:{:.0}x{:.0}",
        live.title, frame.size.width, frame.size.height
    );

    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let layer_order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("pointer layer order: {error}")))?;
    if !layer_order.contains(&expected_id) {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} missing from front-to-back layer order at {:?}: {:?}",
            expected_id.0, center, layer_order
        )));
    }
    println!(
        "layer_order_at_frame_center={:?}",
        layer_order
            .iter()
            .map(|window_id| window_id.0)
            .collect::<Vec<_>>()
    );

    let limits = desktop
        .size_limits(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window constraints: {error}")))?;
    if limits.min_width != Some(MIN_SIZE) || limits.min_height != Some(200.0) {
        return Err(ProbeFailure::Failed(format!(
            "minimum constraints mismatch: {limits:?}"
        )));
    }
    if limits.max_width != Some(MAX_SIZE) || limits.max_height != Some(700.0) {
        return Err(ProbeFailure::Failed(format!(
            "maximum constraints mismatch: {limits:?}"
        )));
    }
    println!("window_constraints={limits:?}");

    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    if display.visible_frame.size.width <= 0.0 || display.visible_frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "display visible frame was not measurable: {:?}",
            display.visible_frame
        )));
    }
    probe_window_writes(desktop, expected_id, display.visible_frame, limits)?;

    let spaces = display
        .spaces
        .as_ref()
        .ok_or_else(|| ProbeFailure::Failed("SkyLight Space inventory was unavailable".into()))?;
    if spaces.is_empty() {
        return Err(ProbeFailure::Failed(
            "SkyLight reported an empty managed-Space inventory".into(),
        ));
    }
    if display.current_space.is_none() {
        return Err(ProbeFailure::Failed(
            "SkyLight reported no current Space for the active display".into(),
        ));
    }
    println!(
        "display_space=display:{} menu_bar:{:.0} spaces:{:?} current:{:?}",
        display.id.0, display.menu_bar_height, spaces, display.current_space
    );

    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("no active Space reported".into()))?;
    if !spaces.contains(&active_space) {
        return Err(ProbeFailure::Failed(format!(
            "active Space #{} was absent from display #{}: {:?}",
            active_space.0, display.id.0, spaces
        )));
    }
    let window_spaces = desktop
        .spaces_of_window(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window Space membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("window Space membership was unavailable".into()))?;
    if !window_spaces.is_empty() && !window_spaces.contains(&active_space) {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} was in Spaces {:?}, not active Space #{}",
            expected_id.0, window_spaces, active_space.0
        )));
    }
    println!(
        "space_membership=active:{} window:{:?}",
        active_space.0, window_spaces
    );

    let pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("pointer location: {error}")))?;
    if !pointer.x.is_finite() || !pointer.y.is_finite() {
        return Err(ProbeFailure::Failed(format!(
            "pointer location was not finite: {pointer:?}"
        )));
    }
    println!("pointer_location={:.0},{:.0}", pointer.x, pointer.y);
    Ok(())
}

fn probe_window_writes(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible_frame: Rect,
    limits: spool_domain::WindowLimits,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let normal_container = Rect::new(
        visible_frame.origin.x + 40.0,
        visible_frame.origin.y + 40.0,
        (visible_frame.size.width - 80.0).min(700.0),
        500.0,
    );
    if visible_frame.size.width < 160.0 || visible_frame.size.height < 580.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame is too small for the Normal write probe: {visible_frame:?}"
        )));
    }
    let normal_state = evaluate_window_state(limits, normal_container);
    if normal_state
        != (WindowTileState::Normal {
            frame: normal_container,
        })
    {
        return Err(ProbeFailure::Failed(format!(
            "Normal probe selected the wrong state: {normal_state:?}"
        )));
    }
    writer
        .place(window_id, normal_container, false)
        .map_err(|error| ProbeFailure::Failed(format!("Normal place: {error}")))?;
    assert_readback(desktop, window_id, normal_container, "Normal")?;
    println!(
        "write_state=Normal frame:{:.0}x{:.0} at {:.0},{:.0}",
        normal_container.size.width,
        normal_container.size.height,
        normal_container.origin.x,
        normal_container.origin.y
    );

    let centered_width = (visible_frame.size.width - 40.0).min(1_100.0);
    let centered_height = (visible_frame.size.height - 40.0).min(800.0);
    if centered_width <= MAX_SIZE || centered_height <= 700.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame cannot exercise the max constraint: {visible_frame:?}"
        )));
    }
    let centered_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        centered_width,
        centered_height,
    );
    let before = container_geometry_for(window_id, centered_container);
    assert_eq_rect(
        before,
        centered_container,
        "Centered container before write",
    )?;
    let centered_state = evaluate_window_state(limits, centered_container);
    let WindowTileState::Centered {
        frame,
        container_rect,
    } = centered_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "Centered probe selected the wrong state: {centered_state:?}"
        )));
    };
    if container_rect != centered_container {
        return Err(ProbeFailure::Failed(
            "Centered state mutated its container geometry".into(),
        ));
    }
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("Centered place: {error}")))?;
    assert_readback(desktop, window_id, frame, "Centered")?;
    let after = container_geometry_for(window_id, centered_container);
    assert_eq_rect(after, before, "Centered container after write")?;
    println!(
        "write_state=Centered window:{:.0}x{:.0} container:{:.0}x{:.0}",
        frame.size.width, frame.size.height, container_rect.size.width, container_rect.size.height
    );

    let minimum_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        300.0,
        300.0,
    );
    let minimum_before = container_geometry_for(window_id, minimum_container);
    let minimum_state = evaluate_window_state(limits, minimum_container);
    let WindowTileState::Centered { frame, .. } = minimum_state else {
        return Err(ProbeFailure::Failed(format!(
            "minimum-clamp probe selected the wrong state: {minimum_state:?}"
        )));
    };
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("minimum-clamp place: {error}")))?;
    let clamped = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("minimum readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("minimum-clamp frame was unreadable".into()))?;
    if clamped.size.width + spool_domain::SIZE_TOLERANCE < MIN_SIZE {
        return Err(ProbeFailure::Failed(format!(
            "system minimum clamp was not observed: {:?}",
            clamped.size
        )));
    }
    let minimum_after = container_geometry_for(window_id, minimum_container);
    assert_eq_rect(
        minimum_after,
        minimum_before,
        "minimum-clamped container after write",
    )?;
    println!(
        "system_clamp=min requested:{:.0} observed:{:.0} container:{:.0}",
        frame.size.width, clamped.size.width, minimum_container.size.width
    );
    Ok(())
}

fn container_geometry_for(window_id: WindowId, screen_bounds: Rect) -> Rect {
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        gap: 0.0,
        ..LayoutConfig::default()
    };
    let mut tree = ContainerTree::new(config);
    tree.insert_dwindle(&[window_id], screen_bounds);
    tree.compute_layout(screen_bounds)
        .into_values()
        .next()
        .unwrap_or_default()
}

fn assert_readback(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let actual = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} readback frame was unreadable")))?;
    if (actual.origin.x - expected.origin.x).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.origin.y - expected.origin.y).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.size.width - expected.size.width).abs() > spool_domain::SIZE_TOLERANCE
        || (actual.size.height - expected.size.height).abs() > spool_domain::SIZE_TOLERANCE
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} AX readback mismatch: expected {expected:?}, got {actual:?}"
        )));
    }
    println!(
        "write_readback={label} frame:{:.0}x{:.0} at {:.0},{:.0}",
        actual.size.width, actual.size.height, actual.origin.x, actual.origin.y
    );
    Ok(())
}

fn assert_eq_rect(actual: Rect, expected: Rect, label: &str) -> Result<(), ProbeFailure> {
    if actual != expected {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed: expected {expected:?}, got {actual:?}"
        )));
    }
    Ok(())
}

fn run_window_helper(args: &[String]) {
    let id_path = Path::new(args.get(2).expect("window id path"));
    let ready_path = Path::new(args.get(3).expect("ready path"));
    let marker = MainThreadMarker::new().expect("AppKit helper must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    if !application.setActivationPolicy(NSApplicationActivationPolicy::Accessory) {
        eprintln!("APPKIT_HELPER setActivationPolicy failed");
        std::process::exit(1);
    }
    application.finishLaunching();
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(180.0, 240.0), NSSize::new(640.0, 480.0)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(WINDOW_MARKER));
    window.setMinSize(NSSize::new(MIN_SIZE, 200.0));
    window.setMaxSize(NSSize::new(MAX_SIZE, 700.0));
    window.setContentMinSize(NSSize::new(MIN_SIZE, 200.0));
    window.setContentMaxSize(NSSize::new(MAX_SIZE, 700.0));
    unsafe { window.setReleasedWhenClosed(false) };
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    application.activate();
    let window_id = window.windowNumber() as u32;
    fs::write(id_path, format!("{window_id}\n")).expect("write helper window id");
    fs::write(ready_path, b"ready\n").expect("write helper ready marker");
    println!("appkit_helper=ready window_id:{window_id}");
    application.run();
}

fn wait_for_file(
    path: &Path,
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("poll AppKit helper: {error}"))?
        {
            return Err(ProbeFailure::Failed(format!(
                "AppKit helper exited before ready with {status}"
            )));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not become ready".into(),
    ))
}

fn wait_for_window_id(
    path: &Path,
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<WindowId, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(id) = text.trim().parse::<u32>()
        {
            return Ok(WindowId(id));
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("poll AppKit helper: {error}"))?
        {
            return Err(ProbeFailure::Failed(format!(
                "AppKit helper exited before reporting a window ID with {status}"
            )));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not report a window ID".into(),
    ))
}

fn yes_no(value: bool) -> &'static str {
    if value { "granted" } else { "denied" }
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
