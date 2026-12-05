use super::panel_hit::{
    ExpectedHit, activate_probe_for_windowserver_reads, hit_test_cover_rects,
    place_uncovered_handle, restore_previous_frontmost, wait_for_panel_hit_with,
};
use crate::*;
use objc2_app_kit::NSScreen;
use spool_domain::{
    BackdropSurface, BackdropSurfaceKey, ProcessId, SplitHandlePlacement, SplitOrientation,
    WindowId,
};

/// The per-Space Underlay contract: one resident `BelowNormal(1)` panel that
/// draws backdrop bands and every handle, and installs an input shape equal to
/// the handle rectangles only.
///
/// Layer counts, the installed shape, the resident-pause behaviour and the
/// window facts are deterministic AppKit reads. The hit tests are answered by
/// the WindowServer and are the only part that proves the private shape really
/// takes effect on a `BelowNormal` window; they need a live GUI session and
/// they need this process to be frontmost (see
/// [`activate_probe_for_windowserver_reads`]). `run_probe` therefore calls this
/// before the fixture activates its helper.
pub(crate) fn verify_underlay_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("underlay contract needs the main thread".into()))?;
    let presentation = spool_domain::InteractionPresentationSpec::default();
    let mut underlay = spool_platform::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        presentation,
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
    // A `BelowNormal` panel only wins the WindowServer hit test on pixels no
    // Normal window covers (ADR-0038). A fixed screen offset can sit under the
    // user's browser or editor, which would make the contract report a z-order
    // failure the product does not have; the synthetic handles are therefore
    // placed on uncovered pixels of the display actually showing the Space.
    // The Slot Drag Handle is not a member of this panel any more (ADR-0043,
    // ticket 02): the Floating Overlay carries it, see
    // `verify_overlay_slot_contract`.
    let own_process = ProcessId(std::process::id() as i32);
    let covers = hit_test_cover_rects(own_process)?;
    let split_handle = place_uncovered_handle(
        display.visible_frame,
        8.0,
        64.0,
        &covers,
        &[],
        "Split Handle",
    )?;
    let split_placement = SplitHandlePlacement {
        split_id: spool_domain::NodeId(1),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: split_handle,
        parent_rect: display.visible_frame,
        available_length: display.visible_frame.size.width,
        state: spool_domain::SplitDividerState::Idle,
        seam_gap: 12.0,
    };
    // Bands and handles travel through the same panel; a band that covers the
    // handles keeps the panel frame large enough to draw them.
    let band = BackdropSurface {
        key: BackdropSurfaceKey::Window(WindowId(1)),
        state: spool_domain::BackdropState::Focus,
        rect: display.visible_frame,
        corner_radius: 16.0,
    };
    // Engine-space union of the band and every handle: the expected panel frame.
    let union = |rects: &[Rect]| -> Option<Rect> {
        let mut rects = rects.iter().copied();
        let first = rects.next()?;
        Some(rects.fold(first, |left, right| {
            let x = left.origin.x.min(right.origin.x);
            let y = left.origin.y.min(right.origin.y);
            let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
            let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
            Rect::new(x, y, max_x - x, max_y - y)
        }))
    };
    let expected_panel_frame = union(&[band.rect, split_handle])
        .ok_or_else(|| ProbeFailure::Failed("underlay contract fixture had no members".into()))?;
    // The installed shape is expressed against the PANEL, not the display:
    // `ShapeModel::desired` subtracts the panel frame, and the panel is the
    // union of the band and every handle. Localising against `display.frame`
    // instead differs by the menu-bar inset whenever the band is the visible
    // frame (31pt on a standard menu bar), which is exactly what silently
    // broke this assertion after 0f226a7f.
    let local = |rect: Rect| {
        Rect::new(
            rect.origin.x - expected_panel_frame.origin.x,
            rect.origin.y - expected_panel_frame.origin.y,
            rect.size.width,
            rect.size.height,
        )
    };
    let show_handles = |underlay: &mut spool_platform::SystemUnderlay| {
        underlay.present(Some(space), std::slice::from_ref(&band));
        underlay.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));
    };

    show_handles(&mut underlay);
    let attributes = underlay.panel_attributes();
    let [panel] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "underlay probe expected one resident panel, got {}",
            attributes.len()
        )));
    };
    if !panel.is_visible
        || panel.ignores_mouse_events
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
    if panel.input_shape_rects != [local(split_handle)]
        || panel.handle_layer_count != 1
        || panel.layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay shape/layer mismatch: bands={} handles={} shape={:?} expected={:?}",
            panel.layer_count,
            panel.handle_layer_count,
            panel.input_shape_rects,
            [local(split_handle)]
        )));
    }
    // The shape above is only meaningful if it was installed on the panel we
    // computed it against. Pin the panel frame to that union so a panel on the
    // wrong display, or one sized without a member, fails here instead of
    // letting a drift hide inside a coincidentally-matching shape.
    if (panel.frame.origin.x - expected_panel_frame.origin.x).abs() > 0.5
        || (panel.frame.origin.y - expected_panel_frame.origin.y).abs() > 0.5
        || (panel.frame.size.width - expected_panel_frame.size.width).abs() > 0.5
        || (panel.frame.size.height - expected_panel_frame.size.height).abs() > 0.5
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay panel frame {:?} is not the member union {:?}",
            panel.frame, expected_panel_frame
        )));
    }
    let window_number = panel.window_number;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;

    // Pause keeps the panel resident and drops handles plus the shape; resume
    // repopulates the same panel without a rebuild.
    underlay.clear_interaction_presentation();
    let attributes = underlay.panel_attributes();
    let [paused] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "clearing handle input dropped the resident panel".into(),
        ));
    };
    if !paused.input_shape_rects.is_empty()
        || paused.handle_layer_count != 0
        || paused.window_number != window_number
    {
        return Err(ProbeFailure::Failed(format!(
            "paused underlay must stay resident and click-through: {paused:?}"
        )));
    }
    show_handles(&mut underlay);
    let attributes = underlay.panel_attributes();
    let [resumed] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "resuming handle input lost the resident panel".into(),
        ));
    };
    if resumed.window_number != window_number
        || resumed.input_shape_rects != [local(split_handle)]
        || resumed.handle_layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "resume rebuilt or mis-shaped the underlay panel: {resumed:?}"
        )));
    }

    // A handle the band does not contain grows the panel; a band rectangle
    // never joins the shape.
    let outside_handle = Rect::new(
        display.frame.origin.x + 700.0,
        display.frame.origin.y + 600.0,
        8.0,
        64.0,
    );
    let outside_split = SplitHandlePlacement {
        split_id: spool_domain::NodeId(2),
        left_child_index: 0,
        orientation: SplitOrientation::Vertical,
        handle_rect: outside_handle,
        parent_rect: display.visible_frame,
        available_length: display.visible_frame.size.width,
        state: spool_domain::SplitDividerState::Idle,
        seam_gap: 12.0,
    };
    underlay
        .update_split_handles_for_space(space, &[split_placement.clone(), outside_split.clone()]);
    let attributes = underlay.panel_attributes();
    let [grown] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "adding a Split Handle changed the panel count".into(),
        ));
    };
    if grown.input_shape_rects != [local(split_handle), local(outside_handle)]
        || grown.handle_layer_count != 2
    {
        return Err(ProbeFailure::Failed(format!(
            "adding a Split Handle did not grow the shape: {grown:?}"
        )));
    }
    let contains_handle = grown.frame.origin.x <= outside_handle.origin.x
        && grown.frame.origin.y <= outside_handle.origin.y
        && grown.frame.origin.x + grown.frame.size.width
            >= outside_handle.origin.x + outside_handle.size.width
        && grown.frame.origin.y + grown.frame.size.height
            >= outside_handle.origin.y + outside_handle.size.height;
    if !contains_handle {
        return Err(ProbeFailure::Failed(format!(
            "the panel frame {:?} does not contain the handle {outside_handle:?}",
            grown.frame
        )));
    }
    underlay.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));

    let outside = Rect::new(
        display.frame.origin.x + 900.0,
        display.frame.origin.y + 150.0,
        1.0,
        1.0,
    );
    // Every check below is answered by WindowServer. `show_handles` presented
    // and installed the shape in this same run loop turn, so the surface may
    // not be committed yet; each assertion waits for its own commit. In-shape
    // handles are asserted first so the shared commit is proven before the
    // pass-through points are read.
    //
    // The panel is now ordered in, which is what lets this process actually
    // become frontmost; activate only here, so the WindowServer hit tests below
    // run for the frontmost app instead of returning another app's key window.
    // Each hit test reads the presenter's on-screen fact through a scoped
    // borrow, so the mutation steps between rounds re-borrow freely.
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::Panel,
        "the Split Handle center",
    )?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        outside,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point outside every handle",
    )?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        display.visible_frame,
        primary_height,
        ExpectedHit::AnythingElse,
        "the band rectangle",
    )?;

    // Removing the boundary must shrink the shape in the same pass.
    underlay.update_split_handles_for_space(space, &[]);
    let attributes = underlay.panel_attributes();
    let [shrunk] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "removing every Split Handle dropped the resident panel".into(),
        ));
    };
    if !shrunk.input_shape_rects.is_empty() || shrunk.handle_layer_count != 0 {
        return Err(ProbeFailure::Failed(format!(
            "removing the Split Handle left a stale shape: {shrunk:?}"
        )));
    }
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the removed Split Handle center",
    )?;
    // Every WindowServer read above needed the probe frontmost; hand the front
    // back before the fixture launches and activates its helper.
    restore_previous_frontmost(marker, previous_frontmost)?;

    // Fail closed: a presenter told the capability is unavailable keeps
    // painting bands, draws no handle, installs no shape, and takes no clicks.
    let mut disabled = spool_platform::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        presentation,
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create disabled underlay: {error}")))?;
    disabled.present(Some(space), std::slice::from_ref(&band));
    disabled.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));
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
         shape_hit:true handle_only_shape:true band_passthrough:true empty_shape_passthrough:true \
         resident_pause:true fail_closed:true",
        space.0
    );
    Ok(())
}
