use super::panel_hit::{
    ExpectedHit, activate_probe_for_windowserver_reads, restore_previous_frontmost,
    wait_for_panel_hit_with,
};
use crate::*;
use objc2_app_kit::NSScreen;
use slat_platform_api::legacy::{BackdropSurface, BackdropSurfaceKey};
use slat_platform_macos::BackdropPresentationSpec;

/// The per-Space Underlay contract: one resident `BelowNormal(1)` panel that
/// draws backdrop bands and **nothing interactive**.
///
/// ADR-0045 moved both handle kinds to the Floating Overlay, so this probe now
/// asserts the complementary half of that decision: the Underlay owns zero
/// handle layers, installs zero input shape, and is permanently
/// `ignoresMouseEvents`, even when a daemon-shaped payload is thrown at it.
/// The WindowServer hit test is the part that proves the private shape really
/// is gone rather than merely reported as gone; it needs a live GUI session
/// with this process frontmost (see [`activate_probe_for_windowserver_reads`]).
///
/// The divider's own contract is `super::split_divider_contract::verify_split_divider_contract`.
pub(crate) fn verify_underlay_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("underlay contract needs the main thread".into()))?;
    let mut underlay = slat_platform_macos::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        true,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create underlay probe: {error}")))?;
    let displays = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read underlay probe displays: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("underlay probe found no display showing a Space".into())
        })?;
    let space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("underlay probe display had no current Space".into())
    })?;
    let band = BackdropSurface {
        key: BackdropSurfaceKey::Window(LogicalWindowId(1)),
        state: slat_platform_api::legacy::BackdropState::Maximized,
        rect: display.visible_frame,
        corner_radius: 16.0,
    };
    // A point inside the band, far from any edge: with no shape installed the
    // WindowServer must still route it to whatever window is underneath.
    let inside_band = Rect::new(
        band.rect.origin.x + band.rect.size.width / 2.0,
        band.rect.origin.y + band.rect.size.height / 2.0,
        4.0,
        4.0,
    );

    underlay.present(Some(space), std::slice::from_ref(&band));
    let attributes = underlay.panel_attributes();
    let [panel] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "underlay probe expected one resident panel, got {}",
            attributes.len()
        )));
    };
    if !panel.is_visible
        || !panel.ignores_mouse_events
        || !panel.nonactivating_panel
        || !panel.becomes_key_only_if_needed
        || !panel.accepts_first_mouse
        || !panel.transient
        || panel.can_join_all_spaces
        || !panel.ignores_cycle
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay panel window contract mismatch: {panel:?}"
        )));
    }
    if panel.level != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "the underlay panel must sit below normal windows, got level {}",
            panel.level
        )));
    }
    // The whole point of ADR-0045 on this panel: bands only.
    if panel.handle_layer_count != 0
        || !panel.input_shape_rects.is_empty()
        || panel.layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "the underlay must own bands only: bands={} handles={} shape={:?}",
            panel.layer_count, panel.handle_layer_count, panel.input_shape_rects
        )));
    }
    // The panel frame is the band union plus its soft-glow halo when the
    // style paints one (ADR-0029); handles no longer extend it.
    let glow = BackdropPresentationSpec::default()
        .band_style(band.state)
        .and_then(|style| style.glow())
        .map_or(0.0, |(radius, _)| radius);
    let expected_frame = Rect::new(
        band.rect.origin.x - glow,
        band.rect.origin.y - glow,
        band.rect.size.width + glow * 2.0,
        band.rect.size.height + glow * 2.0,
    );
    if (panel.frame.origin.x - expected_frame.origin.x).abs() > 0.5
        || (panel.frame.origin.y - expected_frame.origin.y).abs() > 0.5
        || (panel.frame.size.width - expected_frame.size.width).abs() > 0.5
        || (panel.frame.size.height - expected_frame.size.height).abs() > 0.5
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay panel frame {:?} is not the padded band rectangle {:?} (band {:?}, glow {glow})",
            panel.frame, expected_frame, band.rect
        )));
    }
    let window_number = panel.window_number;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;

    // The global off-switch hides the panel but keeps the window resident, so
    // a later Space reuses it instead of paying for a rebuild.
    underlay.present(None, &[]);
    let attributes = underlay.panel_attributes();
    let [paused] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "the global off-switch dropped the resident panel".into(),
        ));
    };
    if !paused.input_shape_rects.is_empty()
        || paused.handle_layer_count != 0
        || paused.window_number != window_number
        || !paused.ignores_mouse_events
        || paused.is_visible
    {
        return Err(ProbeFailure::Failed(format!(
            "the off-switch must keep the panel resident, hidden and \
             click-through: {paused:?}"
        )));
    }
    underlay.present(Some(space), std::slice::from_ref(&band));
    let attributes = underlay.panel_attributes();
    let [resumed] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "resuming the band presentation lost the resident panel".into(),
        ));
    };
    if resumed.window_number != window_number
        || !resumed.input_shape_rects.is_empty()
        || resumed.handle_layer_count != 0
        || !resumed.ignores_mouse_events
    {
        return Err(ProbeFailure::Failed(format!(
            "resume rebuilt or mis-shaped the underlay panel: {resumed:?}"
        )));
    }

    // The WindowServer half: a band pixel must not be answered by this panel.
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        inside_band,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point inside the band rectangle",
    )?;
    restore_previous_frontmost(marker, previous_frontmost)?;

    // Fail closed is now trivially true, and the probe still pins it: a
    // presenter told the capability is unavailable keeps painting bands.
    let mut disabled = slat_platform_macos::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create disabled underlay: {error}")))?;
    disabled.present(Some(space), std::slice::from_ref(&band));
    let attributes = disabled.panel_attributes();
    let [disabled] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "the disabled presenter lost its band panel".into(),
        ));
    };
    if disabled.handle_layer_count != 0
        || !disabled.input_shape_rects.is_empty()
        || !disabled.ignores_mouse_events
        || disabled.layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "an unavailable input shape must fail closed: {disabled:?}"
        )));
    }

    underlay.retain_handle_spaces(&BTreeSet::new());
    underlay.retain_handle_spaces(&BTreeSet::new());
    if !underlay.panel_attributes().is_empty() {
        return Err(ProbeFailure::Failed(
            "retiring the Known Space set kept an underlay panel".into(),
        ));
    }
    probe_log!(
        "underlay_contract=pass window:{window_number} space:{} level:below_normal \
         band_only:true no_handle_layer:true empty_shape:true band_passthrough:true \
         resident_pause:true fail_closed:true",
        space.0
    );
    Ok(())
}
