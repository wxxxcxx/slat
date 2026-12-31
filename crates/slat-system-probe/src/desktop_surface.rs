use crate::*;

pub(crate) struct ProbeDesktopContext {
    pub(crate) display: slat_platform_api::legacy::DisplayInfo,
    /// The two facts only the AX snapshot carries. `None` when that generation
    /// never published (or published without them); `ax_unverified` says why.
    pub(crate) limits: Option<slat_platform_api::legacy::WindowLimits>,
    pub(crate) spaces: Vec<slat_platform_api::legacy::SpaceId>,
    pub(crate) active_space: slat_platform_api::legacy::SpaceId,
    /// Why the AX-only half is missing. `None` means the title and the size
    /// limits were read and agreed with the helper contract.
    pub(crate) ax_unverified: Option<String>,
}

pub(crate) fn active_display(
    desktop: &SystemDesktop,
) -> Result<slat_platform_api::legacy::DisplayInfo, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    displays
        .iter()
        .find(|display| display.is_active)
        .cloned()
        .or_else(|| displays.into_iter().next())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))
}

/// Facts the WindowServer, SkyLight, and AppKit answer without an AX snapshot
/// generation.
pub(crate) struct ProbeDesktopSurface {
    pub(crate) display: slat_platform_api::legacy::DisplayInfo,
    pub(crate) spaces: Vec<slat_platform_api::legacy::SpaceId>,
    pub(crate) active_space: slat_platform_api::legacy::SpaceId,
    pub(crate) helper_frame: Rect,
    /// The helper's WindowServer record, which names the owner pid the AX
    /// live reads below target.
    pub(crate) helper_window: Window,
}

/// The helper's window identity as the WindowServer reports it.
///
/// The CG record names the owning process, the layer, and on-screen membership,
/// so identity and layer order are provable without the AX generation. The
/// helper's AX title is a fact the case asserts, not the thing that proves the
/// case is looking at its own window: tying identity to it made every AX
/// generation that failed to publish look like a window-identity failure.
pub(crate) fn verify_helper_window_identity(
    windows: &[Window],
    expected_id: WindowId,
    helper_pid: ProcessId,
) -> Result<&Window, ProbeFailure> {
    let window = windows
        .iter()
        .find(|window| window.id == expected_id)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "enumerated windows did not include helper #{}",
                expected_id.0
            ))
        })?;
    if window.pid != helper_pid {
        return Err(ProbeFailure::Failed(format!(
            "window #{} is owned by pid {}, not helper pid {}",
            expected_id.0, window.pid.0, helper_pid.0
        )));
    }
    if window.layer != slat_platform_api::legacy::WindowLayer::Normal {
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
    Ok(window)
}

/// The surface half of the desktop preconditions.
///
/// Every read here is generation-independent on purpose: the WindowServer
/// inventory answers enumeration and bounds, SkyLight answers Spaces, and
/// AppKit answers the pointer. The probe's own AX observer retires the shared
/// snapshot on each fact change it delivers, and a full AX capture on this host
/// outlasts the warm wait, so a case that only needs surface facts (the capture
/// case) must not be able to block on that generation.
pub(crate) fn probe_desktop_surface(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: ProcessId,
) -> Result<ProbeDesktopSurface, ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    wait_for_onscreen_helper(desktop, expected_id)?;
    // The helper runs in its own process and is on screen, so the
    // WindowServer inventory can answer this enumeration without the AX
    // generation.
    let windows = read_on_screen_windows(desktop, "window enumeration")?;
    probe_log!("window_enumeration_count={}", windows.len());
    let window = verify_helper_window_identity(&windows, expected_id, helper_pid)?;
    probe_log!(
        "window_enumeration=id:{} pid:{} app:{} layer:{:?} onscreen:true",
        window.id.0,
        window.pid.0,
        window.app_name.as_deref().unwrap_or("<unknown>"),
        window.layer
    );

    // A frame assertion only needs origin and size, and the WindowServer
    // reports both for the same `CGWindowID` without a snapshot generation.
    let (_, frame) = observed_window(desktop, expected_id, "helper window")?;
    if frame.size.width <= 0.0 || frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "helper frame was not measurable: {frame:?}"
        )));
    }

    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    // Read the WindowServer's own front-to-back order instead of filtering the
    // AX snapshot by bounds: `OptionOnScreenOnly` is the list whose order is
    // the stacking order, and it needs no snapshot generation.
    let layer_order = desktop
        .window_hit_test_order()
        .map_err(|error| ProbeFailure::Failed(format!("pointer layer order: {error}")))?;
    let layer_order = windows_under_point_in_order(&layer_order, center);
    if !layer_order.contains(&expected_id) {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} missing from front-to-back layer order at {:?}: {:?}",
            expected_id.0, center, layer_order
        )));
    }
    probe_log!(
        "layer_order_at_frame_center={:?}",
        layer_order
            .iter()
            .map(|window_id| window_id.0)
            .collect::<Vec<_>>()
    );

    let display = active_display(desktop)?;
    if display.visible_frame.size.width <= 0.0 || display.visible_frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "display visible frame was not measurable: {:?}",
            display.visible_frame
        )));
    }
    let spaces = display
        .spaces
        .clone()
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
    probe_log!(
        "display_space=display:{} menu_bar:{:.0} spaces:{:?} current:{:?}",
        display.id.0,
        display.menu_bar_height,
        spaces,
        display.current_space
    );

    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("no active Space reported".into()))?;
    let space_ids = spaces.iter().map(|space| space.id).collect::<Vec<_>>();
    if !space_ids.contains(&active_space) {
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
    probe_log!(
        "space_membership=active:{} window:{:?}",
        active_space.0,
        window_spaces
    );

    let pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("pointer location: {error}")))?;
    if !pointer.x.is_finite() || !pointer.y.is_finite() {
        return Err(ProbeFailure::Failed(format!(
            "pointer location was not finite: {pointer:?}"
        )));
    }
    probe_log!("pointer_location={:.0},{:.0}", pointer.x, pointer.y);

    Ok(ProbeDesktopSurface {
        display,
        spaces: space_ids,
        active_space,
        helper_frame: frame,
        helper_window: window.clone(),
    })
}

/// What one AX-only fact read proves.
///
/// `Unverified` and `Mismatch` are deliberately different: a generation that
/// never published says nothing about the helper, while a published fact that
/// disagrees with the helper contract is a real regression.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AxFactVerdict<T> {
    Verified(T),
    Unverified(String),
    Mismatch(String),
}

/// Turn a failed AX-fact read into the reason an `UNVERIFIED` case records.
///
/// A permission failure stays a permission failure: a case that cannot read
/// Accessibility at all is `BLOCKED`, not merely unverified.
pub(crate) fn unverified_reason(failure: ProbeFailure) -> Result<String, ProbeFailure> {
    match failure {
        ProbeFailure::Permission(message) => Err(ProbeFailure::Permission(message)),
        ProbeFailure::Unverified(reason) => Err(ProbeFailure::Unverified(reason)),
        ProbeFailure::Failed(message) => Ok(message),
    }
}

/// Decide what a settled live-window read proves about the helper.
///
/// Identity is still checked here (`pid`), because this is the one read that
/// names the window's owner from AX; the WindowServer identity assertion in
/// [`probe_desktop_surface`] is the one that no longer needs a generation.
pub(crate) fn classify_live_window(
    expected_id: WindowId,
    helper_pid: ProcessId,
    live: Result<slat_platform_api::legacy::LiveWindow, String>,
) -> AxFactVerdict<String> {
    match live {
        Ok(live) if live.window.pid != helper_pid => AxFactVerdict::Mismatch(format!(
            "window #{} is owned by pid {}, not helper pid {}",
            expected_id.0, live.window.pid.0, helper_pid.0
        )),
        Ok(live) => match live.title.as_deref() {
            Some(title) if title.starts_with(WINDOW_MARKER) => {
                AxFactVerdict::Verified(title.to_string())
            }
            Some(title) => AxFactVerdict::Mismatch(format!("helper title mismatch: {title:?}")),
            None => AxFactVerdict::Unverified(format!(
                "the published AX generation carried no AXTitle for helper #{}",
                expected_id.0
            )),
        },
        Err(error) => AxFactVerdict::Unverified(format!("window facts: {error}")),
    }
}

/// The desktop preconditions for the cases whose contract includes the helper
/// title and size limits.
///
/// Title and size limits are read as live facts for the helper's own window
/// instead of through the shared snapshot generation. A whole-session AX
/// capture measured 1.1-1.9s on the reference host and publishes only when no
/// window-fact notification arrives while it runs, so waiting for it turns two
/// cheap reads into a timeout; the probe's fixture itself emits the six-kind
/// notification storm right before the case. See
/// [`read_live_ax_facts_settled`].
///
/// A read that still fails leaves the WindowServer/SkyLight half of the case
/// intact: the caller reports `UNVERIFIED` with the reason instead of turning a
/// transient AX failure into a case failure.
pub(crate) fn probe_desktop_reads(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: ProcessId,
) -> Result<ProbeDesktopContext, ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    let surface = probe_desktop_surface(desktop, window_ids, helper_pid)?;
    let window = &surface.helper_window;

    let live = match read_live_ax_facts_settled(desktop, window, "window facts") {
        Ok(live) => Ok(live),
        Err(failure) => Err(unverified_reason(failure)?),
    };
    let mut ax_unverified = None;
    match classify_live_window(expected_id, helper_pid, live) {
        AxFactVerdict::Verified(title) => probe_log!(
            "window_facts=title:{title:?} frame:{:.0}x{:.0} source:ax-live",
            surface.helper_frame.size.width,
            surface.helper_frame.size.height
        ),
        AxFactVerdict::Mismatch(reason) => return Err(ProbeFailure::Failed(reason)),
        AxFactVerdict::Unverified(reason) => ax_unverified = Some(reason),
    }

    // The title names the same application the limits do; if AX did not answer
    // for the title at all, the second read would only repeat the failure.
    let limits = match ax_unverified {
        Some(_) => None,
        None => match read_live_ax_limits_settled(desktop, window, "window constraints") {
            Ok(limits)
                if limits.min_width == Some(MIN_SIZE)
                    && limits.min_height == Some(MIN_HELPER_HEIGHT)
                    && limits.max_width == Some(MAX_SIZE)
                    && limits.max_height == Some(HELPER_MAX_HEIGHT) =>
            {
                probe_log!("window_constraints={limits:?}");
                Some(limits)
            }
            Ok(limits) => {
                return Err(ProbeFailure::Failed(format!(
                    "window constraints mismatch: {limits:?}"
                )));
            }
            Err(failure) => {
                ax_unverified = Some(format!(
                    "window constraints: {}",
                    unverified_reason(failure)?
                ));
                None
            }
        },
    };

    Ok(ProbeDesktopContext {
        display: surface.display,
        limits,
        spaces: surface.spaces,
        active_space: surface.active_space,
        ax_unverified,
    })
}

pub(crate) fn wait_for_onscreen_helper(
    desktop: &SystemDesktop,
    expected_id: WindowId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_count = 0;
    while Instant::now() < deadline {
        let windows = read_on_screen_windows(desktop, "helper enumeration").unwrap_or_default();
        last_count = windows.len();
        if windows
            .iter()
            .any(|window| window.id == expected_id && window.is_on_screen)
        {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "helper #{} did not enter on-screen enumeration within 5s; last count={last_count}",
        expected_id.0
    )))
}
