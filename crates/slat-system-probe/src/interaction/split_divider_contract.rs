use super::panel_hit::{
    ExpectedHit, activate_probe_for_windowserver_reads, hit_test_cover_rects,
    restore_previous_frontmost, wait_for_panel_hit_with,
};
use crate::*;
use objc2_app_kit::NSScreen;
use slat_core::SplitOrientation;
use slat_platform_api::legacy::{
    InteractionPresentationSpec, NodeId, ProcessId, SplitDividerState, SplitHandlePlacement,
};
use slat_platform_macos::SystemInteraction;

/// The Split Divider's Overlay contract (ADR-0045).
///
/// Three claims, each read as an AppKit fact rather than as the daemon's
/// intent:
///
/// 1. `Idle` — the panel installs no shape, stays `ignoresMouseEvents`, and
///    paints no divider layer, so a resting Overlay is fully click-through.
/// 2. `Hover` — the panel installs exactly the divider's reachable pixels and
///    the WindowServer answers those pixels with the Overlay panel, which is
///    what `PointerOrigin::Local` will later depend on.
/// 3. Covered stretches — a divider whose reachable set is empty installs
///    nothing, so a seam hidden behind a window neither paints nor takes the
///    click that belongs to that window.
///
/// The WindowServer half needs a live GUI session with this process frontmost
/// (see [`activate_probe_for_windowserver_reads`]); the structural half is a
/// deterministic AppKit read.
pub(crate) fn verify_split_divider_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new().ok_or_else(|| {
        ProbeFailure::Failed("split divider contract needs the main thread".into())
    })?;
    let presentation = InteractionPresentationSpec::default();
    let mut overlay = SystemInteraction::new_with_handles(
        presentation,
        BackdropPresentationSpec::default(),
        true,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create split divider probe: {error}")))?;
    let displays = SystemDesktop::new().displays().map_err(|error| {
        ProbeFailure::Failed(format!("read split divider probe displays: {error}"))
    })?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("split divider probe found no display showing a Space".into())
        })?;
    let space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("split divider probe display had no current Space".into())
    })?;
    let visible = display.visible_frame;
    // A synthetic vertical seam down the middle of the display's visible
    // frame: the painted rail is the hover hairline, the hot zone is floored
    // at the presentation's minimum.
    let seam_thickness = presentation.split_divider.hover_line_thickness;
    let seam = Rect::new(
        visible.origin.x + (visible.size.width - seam_thickness) / 2.0,
        visible.origin.y,
        seam_thickness,
        visible.size.height,
    );
    let hot = Rect::new(
        seam.origin.x - (presentation.split_divider.min_hot_thickness - seam_thickness) / 2.0,
        seam.origin.y,
        presentation.split_divider.min_hot_thickness,
        seam.size.height,
    );
    let own_process = ProcessId(std::process::id() as i32);
    let covers = hit_test_cover_rects(own_process)?;

    // 1. Idle: no shape, click-through, no painted divider.
    overlay.update_split_handles_for_space(
        space,
        &[placement(seam, hot, SplitDividerState::Idle, Vec::new())],
    );
    let idle = expect_one_panel(&overlay, "the idle divider")?;
    if !idle.ignores_mouse_events || !idle.input_shape_rects.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "an idle Split Divider must leave the Overlay click-through: {idle:?}"
        )));
    }
    if idle
        .split_dividers
        .as_ref()
        .is_some_and(|dividers| dividers.painted != 0)
    {
        return Err(ProbeFailure::Failed(format!(
            "an idle Split Divider must paint no layer (ADR-0045 §4): {idle:?}"
        )));
    }

    // A seam fully covered by a real window: still idle, and its empty
    // reachable set must not install anything either. This is the case the
    // dispatch calls out — the covered stretch is absent from `visible_rects`.
    overlay.update_split_handles_for_space(
        space,
        &[placement(seam, hot, SplitDividerState::Hover, Vec::new())],
    );
    let covered = expect_one_panel(&overlay, "a fully covered divider")?;
    if !covered.ignores_mouse_events || !covered.input_shape_rects.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "a divider with no reachable pixel must not install a shape: {covered:?}"
        )));
    }

    // 2. Hover on an uncovered seam. The reachable set is placed on pixels no
    // on-screen window covers, so the WindowServer hit test is meaningful.
    let reachable = super::panel_hit::place_uncovered_handle(
        visible,
        hot.size.width,
        hot.size.height,
        &covers,
        &[],
        "Split Divider",
    )?;
    let reached = SplitHandlePlacement {
        visible_rects: vec![reachable],
        ..placement(reachable, reachable, SplitDividerState::Hover, Vec::new())
    };
    overlay.update_split_handles_for_space(space, std::slice::from_ref(&reached));
    let revealed = expect_one_panel(&overlay, "the revealed divider")?;

    let expected_shape = vec![Rect::new(
        reachable.origin.x - display.frame.origin.x,
        reachable.origin.y - display.frame.origin.y,
        reachable.size.width,
        reachable.size.height,
    )];
    if revealed.ignores_mouse_events || revealed.input_shape_rects != expected_shape {
        return Err(ProbeFailure::Failed(format!(
            "a hovering Split Divider must install exactly its reachable pixels: \
             shape={:?} expected={expected_shape:?} panel={revealed:?}",
            revealed.input_shape_rects
        )));
    }
    if revealed
        .split_dividers
        .as_ref()
        .is_none_or(|dividers| !dividers.revealed || dividers.painted != 1)
    {
        return Err(ProbeFailure::Failed(format!(
            "a hovering Split Divider must paint one strip: {revealed:?}"
        )));
    }

    // The WindowServer hit test: the revealed seam pixel is answered by the
    // Overlay panel, so a mouse-down there becomes `PointerOrigin::Local`
    // instead of landing in the neighbouring window's resize edge.
    let window_number = revealed.window_number;
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        reachable,
        primary_height,
        ExpectedHit::Panel,
        "the revealed Split Divider",
    )?;

    // 3. Idle again on the same pixel: the shape is gone and the WindowServer
    // hands the click back to whatever sits under the Overlay.
    overlay.update_split_handles_for_space(
        space,
        &[SplitHandlePlacement {
            state: SplitDividerState::Idle,
            ..reached
        }],
    );
    let re_idled = expect_one_panel(&overlay, "the re-idled divider")?;
    if !re_idled.ignores_mouse_events || !re_idled.input_shape_rects.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "re-idling the Split Divider must uninstall its shape: {re_idled:?}"
        )));
    }
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        reachable,
        primary_height,
        ExpectedHit::AnythingElse,
        "the re-idled Split Divider",
    )?;

    // Retiring the divider set drops every strip and returns the panel to
    // click-through, which is the path a Space switch takes.
    overlay.clear_slot_handle_presentation();
    let retired = expect_one_panel(&overlay, "the retired dividers")?;
    if !retired.ignores_mouse_events
        || !retired.input_shape_rects.is_empty()
        || retired.split_dividers.is_some()
        || retired.visible_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "clearing the Split Dividers must leave the Overlay idle: {retired:?}"
        )));
    }
    restore_previous_frontmost(marker, previous_frontmost)?;

    probe_log!(
        "split_divider_contract=pass window:{window_number} space:{} idle_passthrough:true \
         hover_shape:true hover_panel_hit:true covered_no_shape:true retired_idle:true",
        space.0
    );
    Ok(())
}

/// One divider on a vertical seam. `handle_rect` is the seam the line paints
/// and `hot` the (floored) hot zone around it.
fn placement(
    handle_rect: Rect,
    hot: Rect,
    state: SplitDividerState,
    visible_rects: Vec<Rect>,
) -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(1),
        left_child_index: 0,
        orientation: SplitOrientation::Vertical,
        handle_rect,
        parent_rect: hot,
        available_length: hot.size.width,
        state,
        seam_gap: handle_rect.size.width,
        visible_rects,
    }
}

/// Wait: facts are read per call, so the panel is returned by value-shaped
/// reference inside a fresh `Vec` the caller keeps alive.
fn expect_one_panel(
    overlay: &SystemInteraction,
    label: &str,
) -> Result<slat_platform_macos::OverlayPanelFacts, ProbeFailure> {
    let facts = overlay.overlay_panel_facts();
    if facts.len() != 1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} expected one resident Overlay panel, got {}",
            facts.len()
        )));
    }
    facts
        .into_iter()
        .next()
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} reported no panel")))
}
