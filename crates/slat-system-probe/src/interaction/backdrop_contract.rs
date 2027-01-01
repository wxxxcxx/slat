use crate::*;
use slat_core::BackdropColor;
use slat_platform_api::legacy::{
    BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec, ProxyInventory,
};
use slat_platform_macos::{
    ExpectedMembers, LayerFacts, SpaceLayerFacts, SystemInteraction, layer_violations,
};

pub(super) fn verify_slot_drag_backdrop_contract() -> Result<(), ProbeFailure> {
    // ADR-0045: drag outlines belong to the Floating Overlay; the Underlay
    // band must not open or retain any layer for drag states, even if a
    // payload carries configured drag colours.
    let mut presentation = BackdropPresentationSpec::default();
    for state in [
        &mut presentation.drag_source,
        &mut presentation.drag_target,
        &mut presentation.drag_target_active,
    ] {
        state.background = BackdropColor::Rgba(255, 255, 255, 32);
    }
    let mut underlay =
        slat_platform_macos::SystemUnderlay::new_with_handles(presentation, false, None)
            .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag probe: {error}")))?;
    let space = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read Slot Drag probe displays: {error}")))?
        .iter()
        .find_map(|display| display.current_space)
        .ok_or_else(|| {
            ProbeFailure::Failed("Slot Drag probe found no display showing a Space".into())
        })?;
    let surfaces = [
        BackdropSurface {
            key: BackdropSurfaceKey::Window(LogicalWindowId(1)),
            state: BackdropState::DragSource,
            rect: Rect::new(20.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
        BackdropSurface {
            key: BackdropSurfaceKey::Window(LogicalWindowId(2)),
            state: BackdropState::DragTarget,
            rect: Rect::new(280.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
        BackdropSurface {
            key: BackdropSurfaceKey::Window(LogicalWindowId(3)),
            state: BackdropState::DragTargetActive,
            rect: Rect::new(540.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
    ];
    underlay.present(Some(space), &surfaces);
    let attributes = underlay.panel_attributes();
    if attributes
        .iter()
        .any(|panel| panel.is_visible || panel.layer_count != 0)
    {
        return Err(ProbeFailure::Failed(format!(
            "the Underlay painted drag states that belong to the Floating overlay: {attributes:?}"
        )));
    }
    let mut hovered = surfaces;
    hovered[1].state = BackdropState::DragTargetActive;
    hovered[2].state = BackdropState::DragTarget;
    underlay.present(Some(space), &hovered);
    if underlay
        .panel_attributes()
        .iter()
        .any(|panel| panel.is_visible || panel.layer_count != 0)
    {
        return Err(ProbeFailure::Failed(
            "hovering a different drag target painted a band layer".into(),
        ));
    }
    underlay.present(Some(space), &[]);
    probe_log!(
        "slot_drag_backdrop_contract=pass underlay_drag_layers:0 panels:{} resident_window:true",
        underlay.panel_count()
    );
    Ok(())
}

/// `ADR-0038 §2` at rest, on the real desktop: the resident Floating Overlay
/// draws zero layers, installs an empty input shape, and is mouse-transparent.
/// The probe drives the same empty presentation pass the daemon makes when no
/// gesture is active, so the assertion covers the production presenter, not a
/// synthetic fact set.
pub(super) fn verify_idle_layer_contract() -> Result<(), ProbeFailure> {
    MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("the idle layer probe needs the main thread".into()))?;
    let space = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read idle layer probe displays: {error}")))?
        .iter()
        .find_map(|display| display.current_space)
        .ok_or_else(|| {
            ProbeFailure::Failed("the idle layer probe found no display showing a Space".into())
        })?;
    let mut overlay = SystemInteraction::new(InteractionPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create idle overlay probe: {error}")))?;
    overlay.present_overlay_surfaces(Some(space), &[]);
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "the idle overlay probe expected one resident panel, got {}",
            facts.len()
        )));
    };
    let proxies = ProxyInventory::default();
    let presented = BTreeSet::new();
    let violations = layer_violations(&LayerFacts {
        space: SpaceLayerFacts {
            space,
            underlay: None,
            overlay: Some(panel),
            expected: ExpectedMembers::default(),
            slot_handle_revealed: false,
            split_divider_revealed: false,
        },
        proxies: &proxies,
        presented: &presented,
    });
    if !violations.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "the Overlay is not idle after an empty presentation: {violations:?}"
        )));
    }
    probe_log!(
        concat!(
            "idle_overlay=pass space:{} window:{} visible_layers:{} ",
            "input_shape:empty mouse_transparent:true resident_window:true"
        ),
        space.0,
        panel.window_number,
        panel.visible_layer_count
    );
    overlay.retain_overlay_spaces(&BTreeSet::new());
    Ok(())
}
