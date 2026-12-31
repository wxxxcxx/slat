use super::panel_hit::{
    ExpectedHit, activate_probe_for_windowserver_reads, hit_test_cover_rects,
    place_uncovered_handle, restore_previous_frontmost, wait_for_panel_hit_with,
};
use crate::*;
use objc2_app_kit::NSScreen;
use slat_platform_api::legacy::{
    InteractionPresentationSpec, ProcessId, ProxyInventory, SlotDragHandlePlacement,
};
use slat_platform_macos::{
    ExpectedMembers, LayerFacts, SpaceLayerFacts, SystemInteraction, layer_violations,
};

/// The Slot Drag Handle's Overlay contract (ADR-0043 §4, ticket 02): the
/// Floating panel draws the resident handle layer only while the daemon's
/// reveal verdict says so, and the input shape is then exactly the handle's
/// visible rectangles — every other pixel of the full-screen panel passes
/// through. Hidden, the panel returns to fully click-through.
///
/// The structural reads (layer hidden/visible, installed shape, mouse
/// transparency, residency) are deterministic AppKit facts; the WindowServer
/// hit tests need a live GUI session and the frontmost probe (same rules as
/// `verify_underlay_contract`).
pub(crate) fn verify_overlay_slot_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new().ok_or_else(|| {
        ProbeFailure::Failed("overlay slot contract needs the main thread".into())
    })?;
    let presentation = InteractionPresentationSpec::default();
    let mut overlay = SystemInteraction::new_with_handles(
        presentation,
        BackdropPresentationSpec::default(),
        true,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create overlay slot probe: {error}")))?;
    let displays = SystemDesktop::new().displays().map_err(|error| {
        ProbeFailure::Failed(format!("read overlay slot probe displays: {error}"))
    })?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("overlay slot probe found no display showing a Space".into())
        })?;
    let space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("overlay slot probe display had no current Space".into())
    })?;
    let own_process = ProcessId(std::process::id() as i32);
    let covers = hit_test_cover_rects(own_process)?;
    let handle = place_uncovered_handle(
        display.visible_frame,
        presentation.slot_drag_handle.hit_size.0,
        presentation.slot_drag_handle.hit_size.1,
        &covers,
        &[],
        "Slot Drag Handle",
    )?;
    let hidden_placement = SlotDragHandlePlacement {
        space_id: space,
        source_slot: 0,
        source_window: LogicalWindowId(1),
        slot_rect: display.visible_frame,
        handle_rect: handle,
        visible_rects: vec![handle],
        revealed: false,
    };
    let revealed_placement = SlotDragHandlePlacement {
        revealed: true,
        ..hidden_placement.clone()
    };

    // Hidden first: the panel must never accept clicks before a reveal.
    overlay.update_slot_drag_handle_for_space(space, Some(hidden_placement.clone()));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "overlay slot probe expected one resident panel, got {}",
            facts.len()
        )));
    };
    // Ticket 142, D2: an unrevealed placement must also keep the handle's own
    // layer hidden. A resting grip that draws while no input shape is
    // installed is a visible element the user cannot interact with, and it is
    // exactly what made the handle look permanently on screen.
    if panel.window_number <= 0
        || !panel.is_visible
        || !panel.ignores_mouse_events
        || !panel.input_shape_rects.is_empty()
        || panel
            .slot_handle
            .as_ref()
            .is_none_or(|handle| handle.revealed)
        || panel
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.layer_visible)
        || panel.visible_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "the hidden Slot Drag Handle must draw nothing and leave the Overlay \
             fully click-through: {panel:?}"
        )));
    }
    let idle_proxies = ProxyInventory::default();
    let idle_presented = BTreeSet::new();
    let violations = layer_violations(&LayerFacts {
        space: SpaceLayerFacts {
            space,
            underlay: None,
            overlay: Some(panel),
            expected: ExpectedMembers::default(),
            slot_handle_revealed: false,
            split_divider_revealed: false,
        },
        proxies: &idle_proxies,
        presented: &idle_presented,
    });
    if !violations.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "the Overlay with a hidden Slot Drag Handle is not idle: {violations:?}"
        )));
    }

    // Revealed: the handle layer shows and the shape installs over the visible
    // rectangles. The installed shape is window-local against the display
    // frame (the Overlay panel covers the owner display).
    // The Overlay panel's shape is expressed against the display frame (the
    // panel covers the owner display): a pure origin translation.
    let local_shape = vec![Rect::new(
        handle.origin.x - display.frame.origin.x,
        handle.origin.y - display.frame.origin.y,
        handle.size.width,
        handle.size.height,
    )];
    overlay.update_slot_drag_handle_for_space(space, Some(revealed_placement.clone()));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "revealing the Slot Drag Handle lost the resident panel: {}",
            facts.len()
        )));
    };
    if panel.ignores_mouse_events
        || panel.input_shape_rects != local_shape
        || panel
            .slot_handle
            .as_ref()
            .is_none_or(|handle| !handle.revealed || !handle.layer_visible)
    {
        return Err(ProbeFailure::Failed(format!(
            "the revealed Slot Drag Handle must install its visible shape: \
             shape={:?} expected={local_shape:?} panel={panel:?}",
            panel.input_shape_rects
        )));
    }

    // The WindowServer hit test: the revealed handle pixel is answered by the
    // Overlay panel; a pixel outside the handle still passes through.
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;
    let outside = Rect::new(
        display.frame.origin.x + display.frame.size.width - 8.0,
        display.frame.origin.y + display.frame.size.height - 8.0,
        4.0,
        4.0,
    );
    let window_number = panel.window_number;
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        handle,
        primary_height,
        ExpectedHit::Panel,
        "the revealed Slot Drag Handle center",
    )?;
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        outside,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point outside the revealed handle",
    )?;

    // Hidden again: the shape is gone and the panel is click-through on the
    // same pixel that was just captured.
    overlay.update_slot_drag_handle_for_space(space, Some(hidden_placement));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(
            "hiding the Slot Drag Handle lost the resident panel".into(),
        ));
    };
    if !panel.ignores_mouse_events
        || !panel.input_shape_rects.is_empty()
        || panel
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.revealed || handle.layer_visible)
    {
        return Err(ProbeFailure::Failed(format!(
            "the hidden Slot Drag Handle must uninstall its shape again: {panel:?}"
        )));
    }
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the hidden Slot Drag Handle center",
    )?;
    restore_previous_frontmost(marker, previous_frontmost)?;

    // Fail closed: a presenter told the capability is unavailable keeps
    // drawing decorations but never shows the handle, installs no shape, and
    // takes no clicks — even when the daemon would reveal it (ADR-0043, the
    // Overlay counterpart of the Underlay probe's disabled presenter).
    let mut disabled = SystemInteraction::new_with_handles(
        presentation,
        BackdropPresentationSpec::default(),
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create disabled overlay: {error}")))?;
    disabled.update_slot_drag_handle_for_space(space, Some(revealed_placement));
    let facts = disabled.overlay_panel_facts();
    let [disabled] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(
            "the disabled overlay presenter lost its panel".into(),
        ));
    };
    if !disabled.ignores_mouse_events
        || !disabled.input_shape_rects.is_empty()
        || disabled
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.revealed || handle.layer_visible)
        || disabled.visible_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "an unavailable input shape must fail closed on the Overlay: {disabled:?}"
        )));
    }

    // Retire the Known Space set: the resident overlay goes away.
    overlay.retain_overlay_spaces(&BTreeSet::new());
    if !overlay.overlay_panel_facts().is_empty() {
        return Err(ProbeFailure::Failed(
            "retiring the Known Space set kept an overlay panel".into(),
        ));
    }
    probe_log!(
        "overlay_slot_contract=pass window:{window_number} space:{} revealed_shape:true \
         outside_passthrough:true hidden_passthrough:true resident_window:true fail_closed:true",
        space.0
    );
    Ok(())
}
