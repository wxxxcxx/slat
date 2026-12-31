use crate::*;

#[derive(Debug, PartialEq)]
pub(crate) struct StandInPresentationFields {
    level: i64,
    transient: bool,
    managed: bool,
    can_join_all_spaces: bool,
    animation_behavior: i64,
    has_shadow: bool,
    corner_radius: f64,
    masks_to_bounds: bool,
    stretches_snapshot: bool,
    snapshot_fills_bounds: bool,
    badge: slat_platform_macos::StandInBadgeAttributes,
}

impl From<&slat_platform_macos::StandInWindowAttributes> for StandInPresentationFields {
    fn from(attributes: &slat_platform_macos::StandInWindowAttributes) -> Self {
        Self {
            level: attributes.level,
            transient: attributes.transient,
            managed: attributes.managed,
            can_join_all_spaces: attributes.can_join_all_spaces,
            animation_behavior: attributes.animation_behavior,
            has_shadow: attributes.has_shadow,
            corner_radius: attributes.corner_radius,
            masks_to_bounds: attributes.masks_to_bounds,
            stretches_snapshot: attributes.stretches_snapshot,
            snapshot_fills_bounds: attributes.snapshot_fills_bounds,
            badge: attributes.badge,
        }
    }
}

/// The proxy inventory is the only fact that separates "the proxy window
/// exists" from "the proxy is presented": every presented set stays keyed by
/// the presentation, so a hidden-but-resident proxy appears here and nowhere
/// else (ADR-0038 §5). The probe asserts the two counts agree with the live
/// presenter instead of trusting the retirement policy of the day.
pub(crate) fn assert_proxy_inventory(
    presenter: &SystemStandInPresenter,
    stage: &str,
) -> Result<(), ProbeFailure> {
    let inventory = presenter.proxy_inventory();
    let shown_from_states = inventory.proxies.iter().filter(|proxy| proxy.shown).count();
    if inventory.resident != inventory.proxies.len()
        || inventory.shown != shown_from_states
        || inventory.shown != presenter.presented_count()
        || inventory.resident < inventory.shown
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy inventory disagrees with its states at `{stage}`: {inventory:?} presented:{}",
            presenter.presented_count()
        )));
    }
    probe_log!(
        "standin_proxies=pass stage:{stage} resident:{} shown:{}",
        inventory.resident,
        inventory.shown
    );
    Ok(())
}

pub(crate) fn standin_attributes(
    presenter: &SystemStandInPresenter,
    stand_in: WindowId,
    stage: &str,
) -> Result<slat_platform_macos::StandInWindowAttributes, ProbeFailure> {
    presenter
        .window_attributes(stand_in)
        .ok_or_else(|| ProbeFailure::Failed(format!("{stage} stand-in window was not found")))
}

pub(crate) fn assert_standin_badge(
    attributes: &slat_platform_macos::StandInWindowAttributes,
    container: Rect,
    presentation: StandInPresentationSpec,
    stage: &str,
) -> Result<(), ProbeFailure> {
    let badge = attributes.badge;
    if badge.hidden {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is hidden: {attributes:?}"
        )));
    }
    let Some(owner_pid) = badge.owner_pid else {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge has no owner pid, so no application icon could be loaded: {attributes:?}"
        )));
    };
    if !badge.has_image {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge did not load an icon for owner pid {}: {attributes:?}",
            owner_pid.0
        )));
    }
    if !badge.above_snapshot {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is not layered above the snapshot: {attributes:?}"
        )));
    }
    let side = (container.size.width.min(container.size.height) * presentation.icon_side_fraction)
        .min(presentation.icon_max_side);
    let expected = Rect::new(
        (container.size.width - side) / 2.0,
        (container.size.height - side) / 2.0,
        side,
        side,
    );
    let frame = badge.frame;
    let tolerance = 1e-6;
    if (frame.origin.x - expected.origin.x).abs() > tolerance
        || (frame.origin.y - expected.origin.y).abs() > tolerance
        || (frame.size.width - expected.size.width).abs() > tolerance
        || (frame.size.height - expected.size.height).abs() > tolerance
    {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is not centered at the fixed ratio: expected {expected:?}, got {frame:?}"
        )));
    }
    if frame.size.width > presentation.icon_max_side + tolerance
        || frame.size.height > presentation.icon_max_side + tolerance
    {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge exceeds {}pt: {frame:?}",
            presentation.icon_max_side
        )));
    }
    probe_log!(
        "standin_badge={stage} frame:{:.0}x{:.0} at {:.0},{:.0} visible:{} above_snapshot:{} owner_pid:{}",
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y,
        !badge.hidden,
        badge.above_snapshot,
        owner_pid.0
    );
    Ok(())
}

/// Explains a badge with no image: was the owner process resolved at all, does
/// it have a running application, and does that application expose an icon?
pub(crate) fn log_standin_icon_diagnostic(desktop: &SystemDesktop, helper_window_id: WindowId) {
    let ax = desktop.live_window(helper_window_id);
    let cg_pid = desktop
        .window_rects(None)
        .ok()
        .and_then(|windows| {
            windows
                .into_iter()
                .find(|window| window.id == helper_window_id)
        })
        .map(|window| window.pid);
    let resolved = ax
        .as_ref()
        .ok()
        .and_then(|live| live.as_ref())
        .map(|live| live.window.pid)
        .filter(|pid| pid.0 > 0)
        .or_else(|| cg_pid.filter(|pid| pid.0 > 0));
    let application = resolved
        .and_then(|pid| NSRunningApplication::runningApplicationWithProcessIdentifier(pid.0));
    probe_log!(
        "standin_icon_diag ax:{} cg_pid:{} resolved_pid:{} app_present:{} bundle:{:?} icon_present:{}",
        match &ax {
            Ok(Some(live)) => format!("ok pid:{}", live.window.pid.0),
            Ok(None) => "missing".to_string(),
            Err(error) => format!("error {error}"),
        },
        cg_pid
            .map(|pid| pid.0.to_string())
            .unwrap_or_else(|| "none".into()),
        resolved
            .map(|pid| pid.0.to_string())
            .unwrap_or_else(|| "none".into()),
        application.is_some(),
        application
            .as_ref()
            .and_then(|application| application.bundleIdentifier())
            .map(|identifier| identifier.to_string()),
        application
            .as_ref()
            .and_then(|application| application.icon())
            .is_some(),
    );
}

pub(crate) fn probe_capture_and_standin(
    desktop: &SystemDesktop,
    helper_window_id: WindowId,
    visible_frame: Rect,
    active_space: slat_platform_api::legacy::SpaceId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let capture = SystemCapture::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let screenshot = loop {
        match capture.capture(helper_window_id) {
            Ok(screenshot) => break screenshot,
            Err(slat_platform_api::legacy::CaptureFailure::PermissionDenied) => {
                return Err(ProbeFailure::Permission(
                    "ScreenCaptureKit reported missing Screen Recording permission".into(),
                ));
            }
            Err(error) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(100));
                if Instant::now() >= deadline {
                    return Err(ProbeFailure::Failed(format!(
                        "ScreenCaptureKit capture did not become available: {error}"
                    )));
                }
            }
            Err(error) => {
                return Err(ProbeFailure::Failed(format!(
                    "ScreenCaptureKit capture failed: {error}"
                )));
            }
        }
    };
    if screenshot.data.is_empty() || screenshot.pixel_width == 0 || screenshot.pixel_height == 0 {
        return Err(ProbeFailure::Failed(
            "ScreenCaptureKit returned an empty screenshot".into(),
        ));
    }
    let screenshot_path = probe_root.join("helper-window.png");
    fs::write(&screenshot_path, &screenshot.data)
        .map_err(|error| format!("write captured screenshot: {error}"))?;
    let evidence_path = std::env::var_os(EVIDENCE_DIR_ENV).map(|directory| {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory)
            .map_err(|error| format!("create probe evidence directory: {error}"))?;
        let path = directory.join(format!(
            "screencapturekit-window-{}.png",
            helper_window_id.0
        ));
        fs::copy(&screenshot_path, &path)
            .map_err(|error| format!("preserve captured screenshot: {error}"))?;
        Ok::<_, String>(path)
    });
    let evidence_path = match evidence_path {
        Some(result) => Some(result?),
        None => None,
    };
    probe_log!(
        "screencapturekit=passed window:{} bytes:{} pixels:{}x{} path:{} evidence:{}",
        helper_window_id.0,
        screenshot.data.len(),
        screenshot.pixel_width,
        screenshot.pixel_height,
        screenshot_path.display(),
        evidence_path
            .as_deref()
            .map_or_else(|| "<temporary>".into(), |path| path.display().to_string())
    );

    let presentation = StandInPresentationSpec::default();
    let mut presenter = SystemStandInPresenter::new(
        SystemDesktop::new(),
        presentation,
        slat_platform_api::legacy::StandInControlsPresentationSpec::default(),
        slat_platform_api::legacy::StandInResidentChromeSpec::default(),
    )
    .map_err(ProbeFailure::Failed)?;
    let standin_rect = Rect::new(
        visible_frame.origin.x + 40.0,
        visible_frame.origin.y + 40.0,
        320.0,
        180.0,
    );
    log_standin_icon_diagnostic(desktop, helper_window_id);
    presenter.present(
        as_logical(helper_window_id),
        standin_rect,
        StandInContent::Snapshot(None),
    );
    assert_proxy_inventory(&presenter, "production")?;
    let before_snapshot = standin_attributes(&presenter, helper_window_id, "production")?;
    assert_standin_badge(
        &before_snapshot,
        standin_rect,
        presentation,
        "before_snapshot",
    )?;
    presenter.present(
        as_logical(helper_window_id),
        standin_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let attributes = standin_attributes(&presenter, helper_window_id, "production")?;
    assert_standin_badge(&attributes, standin_rect, presentation, "with_snapshot")?;
    let small_rect = Rect::new(standin_rect.origin.x, standin_rect.origin.y, 120.0, 100.0);
    presenter.present(
        as_logical(helper_window_id),
        small_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let small_attributes = standin_attributes(&presenter, helper_window_id, "small")?;
    assert_standin_badge(
        &small_attributes,
        small_rect,
        presentation,
        "small_container",
    )?;
    presenter.present(
        as_logical(helper_window_id),
        standin_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    // These fields are read from the live NSWindow this process presented, not
    // from the AX snapshot, so the collection-behavior contract is verifiable
    // even while a snapshot generation is warming. Do not move this assertion
    // onto `live_window` / `size_limits`: those are AX reads and would turn an
    // evidence-source stall into a false product failure.
    if attributes.level != 0
        || !attributes.transient
        || attributes.managed
        || attributes.can_join_all_spaces
        || attributes.animation_behavior != NSWindowAnimationBehavior::None.0 as i64
        || !attributes.has_shadow
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in NSWindow attributes mismatch: {attributes:?}"
        )));
    }
    let standin_spaces = desktop
        .spaces_of_window(attributes.window_id)
        .map_err(|error| format!("stand-in Space membership: {error}"))?;
    // A transient window that SkyLight reports in no Space says nothing about
    // the contract; `transient: true` and `can_join_all_spaces: false` above
    // are the asserted facts. Record the skip instead of letting the empty
    // list read like a membership that was checked.
    if standin_spaces.as_ref().is_none_or(Vec::is_empty) {
        probe_log!(
            "standin_space_membership=unverified reason:skylight-reported-no-space window:{}",
            attributes.window_id.0
        );
    }
    if let Some(membership) = &standin_spaces
        && !membership.is_empty()
        && !membership.contains(&active_space)
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in #{} belonged to {:?}, not active Space #{}",
            attributes.window_id.0, membership, active_space.0
        )));
    }
    probe_log!(
        concat!(
            "standin_window=id:{} level:{} transient:{} managed:{} ",
            "can_join_all_spaces:{} animation_behavior:{} has_shadow:{} spaces:{:?}"
        ),
        attributes.window_id.0,
        attributes.level,
        attributes.transient,
        attributes.managed,
        attributes.can_join_all_spaces,
        attributes.animation_behavior,
        attributes.has_shadow,
        standin_spaces
    );
    assert_standin_lifecycle(
        &mut presenter,
        helper_window_id,
        standin_rect,
        &attributes,
        screenshot,
    )?;
    Ok(())
}

/// Item #170: dismissal hides the resident proxy, re-presenting reuses the
/// same window, and only an explicit retire drops it (ADR-0038 §5).
fn assert_standin_lifecycle(
    presenter: &mut SystemStandInPresenter,
    helper_window_id: WindowId,
    standin_rect: Rect,
    attributes: &slat_platform_macos::StandInWindowAttributes,
    screenshot: slat_platform_api::legacy::WindowScreenshot,
) -> Result<(), ProbeFailure> {
    presenter.dismiss(as_logical(helper_window_id));
    presenter.dismiss(as_logical(helper_window_id));
    if presenter.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "stand-in dismissal did not order the window out".into(),
        ));
    }
    if presenter.resident_count() != 1 {
        return Err(ProbeFailure::Failed(
            "stand-in dismissal destroyed the resident proxy".into(),
        ));
    }
    assert_proxy_inventory(presenter, "dismissed")?;
    // Re-present and re-read the same attributes. A one-shot check could pass
    // while later windows silently fall back to the AppKit default animation
    // behavior, and the reused window proves dismiss did not recreate it.
    presenter.present(
        as_logical(helper_window_id),
        standin_rect,
        StandInContent::Snapshot(Some(screenshot)),
    );
    assert_proxy_inventory(presenter, "re-presented")?;
    let recreated = standin_attributes(presenter, helper_window_id, "re-presented")?;
    if recreated.window_id != attributes.window_id {
        return Err(ProbeFailure::Failed(format!(
            "a dismiss/present recreated the proxy window: before={} after={}",
            attributes.window_id.0, recreated.window_id.0
        )));
    }
    if StandInPresentationFields::from(&recreated) != StandInPresentationFields::from(attributes) {
        return Err(ProbeFailure::Failed(format!(
            "re-presented stand-in attributes drifted: before={attributes:?} after={recreated:?}"
        )));
    }
    probe_log!(
        "standin_window_reused=id:{} animation_behavior:{} has_shadow:{}",
        recreated.window_id.0,
        recreated.animation_behavior,
        recreated.has_shadow
    );
    presenter.dismiss(as_logical(helper_window_id));
    presenter.retire(as_logical(helper_window_id));
    if presenter.resident_count() != 0 {
        return Err(ProbeFailure::Failed(
            "retire did not drop the resident proxy".into(),
        ));
    }
    assert_proxy_inventory(presenter, "retired")?;
    probe_log!("standin_lifecycle=presented,dismissed,idempotent_dismiss,reused,dismissed,retired");
    Ok(())
}
