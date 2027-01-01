use crate::*;

pub(crate) fn probe_window_writes(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible_frame: Rect,
    limits: slat_platform_api::legacy::WindowLimits,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let space = probe_space(desktop)?;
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
    let config = LayoutConfig::default();
    let normal_state = evaluate_placement_with_limits(limits, None, normal_container);
    if normal_state
        != (PlacementOutcome::Normal {
            frame: normal_container,
        })
    {
        return Err(ProbeFailure::Failed(format!(
            "Normal probe selected the wrong state: {normal_state:?}"
        )));
    }
    request_write_until_applied(desktop, &writer, window_id, normal_container, "Normal")?;
    probe_log!(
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
    let before = container_geometry_for(space, window_id, centered_container);
    assert_eq_rect(
        before,
        centered_container,
        "Centered container before write",
    )?;
    let centered_state = evaluate_placement_with_limits(limits, None, centered_container);
    let PlacementOutcome::Centered {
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
    request_write_until_applied(desktop, &writer, window_id, frame, "Centered")?;
    let after = container_geometry_for(space, window_id, centered_container);
    assert_eq_rect(after, before, "Centered container after write")?;
    probe_log!(
        "write_state=Centered window:{:.0}x{:.0} container:{:.0}x{:.0}",
        frame.size.width,
        frame.size.height,
        container_rect.size.width,
        container_rect.size.height
    );

    let minimum_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        MIN_SIZE - 5.0,
        300.0,
    );
    let minimum_before = container_geometry_for(space, window_id, minimum_container);
    let minimum_state = evaluate_placement_with_limits(limits, None, minimum_container);
    let PlacementOutcome::Centered { frame, .. } = minimum_state else {
        return Err(ProbeFailure::Failed(format!(
            "minimum-clamp probe selected the wrong state: {minimum_state:?}"
        )));
    };
    request_write_until_applied(desktop, &writer, window_id, frame, "minimum-clamp")?;
    let clamped = observed_frame(desktop, window_id, "minimum-clamp")?;
    if clamped.size.width + slat_platform_api::legacy::SIZE_TOLERANCE < MIN_SIZE {
        return Err(ProbeFailure::Failed(format!(
            "system minimum clamp was not observed: {:?}",
            clamped.size
        )));
    }
    let minimum_after = container_geometry_for(space, window_id, minimum_container);
    assert_eq_rect(
        minimum_after,
        minimum_before,
        "minimum-clamped container after write",
    )?;
    probe_log!(
        "system_clamp=min requested:{:.0} observed:{:.0} container:{:.0}",
        frame.size.width,
        clamped.size.width,
        minimum_container.size.width
    );

    let proxy_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        300.0,
        300.0,
    );
    let proxy_state =
        evaluate_layout_effect(limits, None, proxy_container, visible_frame, &config).0;
    let LayoutEffect::SnapshotProxy {
        target_aspect_ratio,
        best_capture_size,
        ..
    } = proxy_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "Proxy probe selected the wrong state: {proxy_state:?}"
        )));
    };
    // A container well below the minimum and below the removed icon-only
    // threshold still selects the single snapshot proxy state with a capture
    // target.
    let tiny_state = evaluate_layout_effect(
        limits,
        None,
        Rect::new(
            visible_frame.origin.x + 20.0,
            visible_frame.origin.y + 20.0,
            150.0,
            120.0,
        ),
        visible_frame,
        &config,
    )
    .0;
    let LayoutEffect::SnapshotProxy {
        target_aspect_ratio: tiny_ratio,
        best_capture_size: tiny_capture_size,
        ..
    } = tiny_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "small-container proxy probe selected the wrong state: {tiny_state:?}"
        )));
    };
    probe_log!(
        "write_state=SnapshotProxy ratio:{target_aspect_ratio:.2} capture:{:.0}x{:.0}",
        best_capture_size.width,
        best_capture_size.height
    );
    probe_log!(
        "write_state=SnapshotProxy small_container ratio:{tiny_ratio:.2} capture:{:.0}x{:.0}",
        tiny_capture_size.width,
        tiny_capture_size.height
    );

    Ok(())
}

pub(crate) static DOWNSTREAM_HOTKEY_KEY_DOWNS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn wait_for_log_substring(
    path: &Path,
    needle: &str,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::read_to_string(path).is_ok_and(|text| text.contains(needle)) {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon log never contained {needle}: {}",
        path.display()
    )))
}

/// Size limits the AppKit helper gives its Resizable windows: `(min_height,
/// max_width, max_height)`. All of them share `MIN_SIZE` as the minimum width.
///
/// `index` is the 1-based helper window number. The default fixture's third
/// window is the tall application-clamp model; the `--slot-drag-fixture`
/// variant gives every window the same small minimum and no effective maximum
/// so all three tile into the default three-Slot Window Chain.
pub(crate) fn helper_window_limits(index: usize, slot_drag_fixture: bool) -> (f64, f64, f64) {
    let minimum_height = if !slot_drag_fixture && index == 3 {
        TALL_HELPER_MIN_HEIGHT
    } else {
        MIN_HELPER_HEIGHT
    };
    if slot_drag_fixture {
        (minimum_height, SLOT_DRAG_MAX_SIZE, SLOT_DRAG_MAX_SIZE)
    } else {
        (minimum_height, MAX_SIZE, HELPER_MAX_HEIGHT)
    }
}
