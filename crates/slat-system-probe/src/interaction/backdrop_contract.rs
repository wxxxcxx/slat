use crate::*;
use slat_platform_api::legacy::{
    BackdropColor, BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec, ProxyInventory,
};
use slat_platform_macos::{
    ExpectedMembers, LayerFacts, SpaceLayerFacts, SystemInteraction, layer_violations,
};

pub(super) fn verify_slot_drag_backdrop_contract() -> Result<(), ProbeFailure> {
    // Drag outlines belong to the Floating overlay; the band paints a
    // configured padding-band tint only.
    let mut presentation = BackdropPresentationSpec::default();
    for state in [
        &mut presentation.drag_source,
        &mut presentation.drag_target,
        &mut presentation.drag_target_active,
    ] {
        state.background = BackdropColor::Rgba(255, 255, 255, 32);
    }
    // A band-only presenter is the explicit "input shape unavailable" form.
    // `SystemUnderlay::new` probes the live capability and enables handles when
    // it is supported, so it does not model this fail-closed path: the panel
    // would take clicks and this contract would never hold on a host where the
    // private shape works. The handle-bearing presenter is covered by
    // `verify_underlay_contract`.
    let mut underlay =
        slat_platform_macos::SystemUnderlay::new_with_handles(presentation, false, None)
            .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag probe: {error}")))?;
    // A per-Space panel only orders in while its own Space is visible, and
    // that is what binds it to the Space; the probe must present for the Space
    // a display actually shows, not a synthetic ID.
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
    let [panel] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay probe expected one panel, got {}",
            attributes.len()
        )));
    };
    if panel.layer_count != surfaces.len() {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay probe expected {} layers, got {}",
            surfaces.len(),
            panel.layer_count
        )));
    }
    // A band-only presenter (no input-shape capability conclusion) must take no
    // clicks at all; the handle-bearing presenter is covered by
    // `verify_underlay_contract`.
    if !panel.is_visible
        || !panel.ignores_mouse_events
        || panel.handle_layer_count != 0
        || !panel.transient
        || panel.can_join_all_spaces
        || !panel.ignores_cycle
    {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay panel contract mismatch: {panel:?}"
        )));
    }
    let window_number = panel.window_number;
    let layer_keys = panel.layer_keys.clone();
    // Hover moves the active state between two existing targets. Stable keys
    // must reuse the same layers and the same panel window instead of
    // creating a new panel or new AppKit objects.
    let mut hovered = surfaces;
    hovered[1].state = BackdropState::DragTargetActive;
    hovered[2].state = BackdropState::DragTarget;
    underlay.present(Some(space), &hovered);
    let hovered_panels = underlay.panel_attributes();
    let [hovered_panel] = hovered_panels.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "hovering a different target changed the panel count: {}",
            hovered_panels.len()
        )));
    };
    if hovered_panel.window_number != window_number || hovered_panel.layer_keys != layer_keys {
        return Err(ProbeFailure::Failed(format!(
            "hovering a different target rebuilt the panel: window {window_number} -> {}, \
             layers {layer_keys:?} -> {:?}",
            hovered_panel.window_number, hovered_panel.layer_keys
        )));
    }
    underlay.present(Some(space), &[]);
    // An empty surface set hides the panel but keeps the window resident, so
    // the panel count stays and no layer is left drawing.
    let cleared = underlay.panel_attributes();
    if cleared
        .iter()
        .any(|panel| panel.is_visible || panel.layer_count != 0)
    {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay panel kept drawing after cancellation: {cleared:?}"
        )));
    }
    // Idle invariant on the live facts: a resident panel with no members draws
    // zero layers, installs an empty input shape, and stays mouse-inert. The
    // panel window is still present, which is the part a screenshot cannot
    // distinguish from absence.
    let idle_proxies = ProxyInventory::default();
    let idle_presented = BTreeSet::new();
    for panel in &cleared {
        let violations = layer_violations(&LayerFacts {
            space: SpaceLayerFacts {
                space,
                underlay: Some(panel),
                overlay: None,
                expected: ExpectedMembers::default(),
                slot_handle_revealed: false,
                split_divider_revealed: false,
            },
            proxies: &idle_proxies,
            presented: &idle_presented,
        });
        if !violations.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "the resident Underlay panel is not idle after cancellation: {violations:?}"
            )));
        }
    }
    probe_log!(
        "idle_underlay=pass space:{} panels:{} zero_visible_layers:true empty_input_shape:true resident_window:true",
        space.0,
        cleared.len()
    );
    // A border-only drag state belongs to the Floating overlay; the band must
    // not open an outline layer for it.
    let mut outline_only =
        slat_platform_macos::SystemUnderlay::new(BackdropPresentationSpec::default())
            .map_err(|error| ProbeFailure::Failed(format!("create band outline probe: {error}")))?;
    outline_only.present(
        Some(space),
        &[BackdropSurface {
            key: BackdropSurfaceKey::Window(LogicalWindowId(4)),
            state: slat_platform_api::legacy::BackdropState::DragSource,
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            corner_radius: 16.0,
        }],
    );
    if outline_only.layer_count() != 0 {
        return Err(ProbeFailure::Failed(
            "the BelowNormal band painted a drag outline".into(),
        ));
    }
    probe_log!(
        "slot_drag_backdrop_contract=pass panels:1 layers:{} reused_on_hover:true \
         mouse_ignored:true transient:true ignores_cycle:true",
        layer_keys.len()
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
