use super::types::{LayerFacts, LayerRule, LayerViolation, SpaceLayerFacts};
use slat_platform_api::legacy::{BackdropState, BackdropSurfaceKey};
use std::collections::BTreeMap;

/// Name every broken invariant. An empty result means the boards are as good
/// as absent at rest and every presented window belongs to a `Shown` proxy.
pub fn layer_violations(facts: &LayerFacts<'_>) -> Vec<LayerViolation> {
    let mut violations = Vec::new();
    check_underlay(&facts.space, &mut violations);
    check_overlay(&facts.space, &mut violations);
    check_proxies(facts, &mut violations);
    violations
}

fn check_underlay(space: &SpaceLayerFacts<'_>, violations: &mut Vec<LayerViolation>) {
    let Some(panel) = space.underlay else {
        if !space.expected.is_idle() {
            violations.push(LayerViolation {
                rule: LayerRule::UnderlayBandMembers,
                detail: format!(
                    "space {} expects {} bands but has no resident panel",
                    space.space.0,
                    space.expected.bands.len()
                ),
            });
        }
        return;
    };
    if panel.space != space.space {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayBandMembers,
            detail: format!(
                "panel reports space {} but the check is for space {}",
                panel.space.0, space.space.0
            ),
        });
    }
    let drawn: BTreeMap<BackdropSurfaceKey, BackdropState> = panel
        .layers
        .iter()
        .map(|layer| (layer.key, layer.state))
        .collect();
    if drawn != space.expected.bands {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayBandMembers,
            detail: format!(
                "space {} draws bands {drawn:?} but the engine expects {:?}",
                space.space.0, space.expected.bands
            ),
        });
    }
    if panel.layer_count != panel.layers.len() || panel.layer_count != drawn.len() {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayBandMembers,
            detail: format!(
                "space {} reports layer_count {} for {} layers",
                space.space.0,
                panel.layer_count,
                panel.layers.len()
            ),
        });
    }
    if panel.visible_layer_count != panel.layer_count {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayBandMembers,
            detail: format!(
                "space {} has {} hidden band layers among {}",
                space.space.0, panel.layer_count, panel.visible_layer_count
            ),
        });
    }
    // ADR-0045: the Underlay owns no handle layer and no input shape, ever.
    // Both handle kinds live on the Floating Overlay, so a handle layer or a
    // shape here would be a second, competing hit area.
    if panel.handle_layer_count != 0 {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayHandleMembers,
            detail: format!(
                "space {} draws {} handle layers but the Underlay owns none",
                space.space.0, panel.handle_layer_count
            ),
        });
    }
    if !panel.input_shape_rects.is_empty() {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayInputShape,
            detail: format!(
                "space {} installs shape {:?} on the Underlay, which must be \
                 permanently click-through",
                space.space.0, panel.input_shape_rects
            ),
        });
    }
}

fn check_overlay(space: &SpaceLayerFacts<'_>, violations: &mut Vec<LayerViolation>) {
    let Some(overlay) = space.overlay else {
        return;
    };
    if overlay.space != space.space {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayIdleLayers,
            detail: format!(
                "overlay reports space {} but the check is for space {}",
                overlay.space.0, space.space.0
            ),
        });
    }
    let handle = space
        .slot_handle_revealed
        .then_some(overlay.slot_handle.as_ref())
        .flatten()
        .filter(|handle| handle.revealed);
    let divider = space
        .split_divider_revealed
        .then_some(overlay.split_dividers.as_ref())
        .flatten()
        .filter(|dividers| dividers.revealed);
    // A revealed member is the sanctioning exception to the idle contract: its
    // layer may be visible and its visible rectangles are the installed shape,
    // while every pixel of the full-screen panel outside them still passes
    // through (ADR-0043 §4, ADR-0045 §2).
    if handle.is_none() && divider.is_none() {
        if overlay.visible_layer_count != 0 {
            let layers: Vec<_> = overlay
                .layers
                .iter()
                .filter(|layer| !layer.hidden)
                .map(|layer| (layer.key, layer.state, layer.rect))
                .collect();
            violations.push(LayerViolation {
                rule: LayerRule::OverlayIdleLayers,
                detail: format!(
                    "space {} has {} visible transient layers at rest: {layers:?}",
                    space.space.0, overlay.visible_layer_count
                ),
            });
        }
        if !overlay.input_shape_rects.is_empty() {
            violations.push(LayerViolation {
                rule: LayerRule::OverlayInputShape,
                detail: format!(
                    "space {} overlay installs shape {:?} while no handle is revealed",
                    space.space.0, overlay.input_shape_rects
                ),
            });
        }
        if !overlay.ignores_mouse_events {
            violations.push(LayerViolation {
                rule: LayerRule::OverlayMouseTransparent,
                detail: format!(
                    "space {} overlay accepts clicks (ignores_mouse_events is false) \
                     while no handle is revealed",
                    space.space.0
                ),
            });
        }
        return;
    }
    let what = if handle.is_some() {
        "the Slot Drag Handle"
    } else {
        "a Split Divider"
    };
    if overlay.input_shape_rects.is_empty() {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayInputShape,
            detail: format!(
                "space {} reveals {what} but installs no shape; a revealed member \
                 without a shape would deliver clicks to whatever window the \
                 WindowServer picks",
                space.space.0
            ),
        });
    }
    if overlay.ignores_mouse_events {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayMouseTransparent,
            detail: format!(
                "space {} reveals {what} but the panel ignores the mouse, so the \
                 revealed member cannot be clicked",
                space.space.0
            ),
        });
    }
    if let Some(handle) = handle
        && handle.input_shape_rects.is_empty()
    {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayInputShape,
            detail: format!(
                "space {} reveals the handle but its facts carry no installed shape",
                space.space.0
            ),
        });
    }
}

fn check_proxies(facts: &LayerFacts<'_>, violations: &mut Vec<LayerViolation>) {
    let inventory = facts.proxies;
    if inventory.resident != inventory.proxies.len() {
        violations.push(LayerViolation {
            rule: LayerRule::ProxyCounts,
            detail: format!(
                "inventory says {} resident proxies but lists {}",
                inventory.resident,
                inventory.proxies.len()
            ),
        });
    }
    let shown = inventory.proxies.iter().filter(|proxy| proxy.shown).count();
    if inventory.shown != shown {
        violations.push(LayerViolation {
            rule: LayerRule::ProxyCounts,
            detail: format!(
                "inventory says {} shown proxies but lists {shown}",
                inventory.shown
            ),
        });
    }
    for proxy in inventory.proxies.iter().filter(|proxy| !proxy.shown) {
        if facts.presented.contains(&proxy.window_id) {
            violations.push(LayerViolation {
                rule: LayerRule::HiddenProxyNotPresented,
                detail: format!(
                    "hidden proxy #{} appears in the presented set",
                    proxy.window_id.0
                ),
            });
        }
    }
}
