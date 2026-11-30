//! Machine-checkable three-layer invariants (ADR-0038).
//!
//! The model states three facts that used to be checked by eye: at rest the
//! Overlay draws nothing, the Underlay draws exactly its current resident
//! members, and a `Hidden` proxy is absent from every presentation and click
//! fact. [`layer_violations`] takes the presenters' public facts and names every
//! rule a set breaks, so a deterministic test can feed synthetic facts and the
//! system probe can feed live ones. Nothing here reads AppKit.

use crate::{OverlayPanelFacts, UnderlayPanelAttributes};
use spool_domain::{BackdropState, BackdropSurfaceKey, ProxyInventory, SpaceId, WindowId};
use std::collections::{BTreeMap, BTreeSet};

/// One invariant a fact set can break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerRule {
    /// At rest the Overlay has no visible layer (ADR-0038 §2).
    OverlayIdleLayers,
    /// The Overlay's input shape is only the revealed handle's visible
    /// rectangles (ADR-0043 §4); empty while hidden.
    OverlayInputShape,
    /// The Overlay never intercepts a click outside the revealed handle's
    /// visible pixels.
    OverlayMouseTransparent,
    /// The Underlay band layers equal the engine's current band set.
    UnderlayBandMembers,
    /// The Underlay holds no Split Handle layer the engine did not ask for.
    UnderlayHandleMembers,
    /// With no handles the input shape is empty, so every click passes
    /// through.
    UnderlayInputShape,
    /// A `Hidden` proxy must not appear in any presented set.
    HiddenProxyNotPresented,
    /// The inventory's counts match its per-proxy states.
    ProxyCounts,
}

/// One broken rule, with the facts that broke it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerViolation {
    pub rule: LayerRule,
    pub detail: String,
}

/// One Space's expected resident members. `bands` is the set the engine
/// currently says this Space paints (empty at rest, the focus band, or the
/// maximized ring); `handles` is how many handle layers it owns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpectedMembers {
    pub bands: BTreeMap<BackdropSurfaceKey, BackdropState>,
    pub handles: usize,
}

impl ExpectedMembers {
    pub fn is_idle(&self) -> bool {
        self.bands.is_empty() && self.handles == 0
    }
}

/// Everything one Space contributes to the invariant check.
#[derive(Debug)]
pub struct SpaceLayerFacts<'a> {
    pub space: SpaceId,
    /// The resident panel for this Space, if one exists.
    pub underlay: Option<&'a UnderlayPanelAttributes>,
    /// The resident Overlay panel for this Space, if one exists.
    pub overlay: Option<&'a OverlayPanelFacts>,
    pub expected: ExpectedMembers,
    /// Whether this Space's Overlay is allowed to present a revealed Slot
    /// Drag Handle right now (ADR-0043 §5). `false` asserts the strict idle
    /// contract: zero visible layers, empty shape, fully click-through.
    pub slot_handle_revealed: bool,
}

/// The full fact set: one Space's boards plus the proxy facts shared by the
/// process.
#[derive(Debug)]
pub struct LayerFacts<'a> {
    pub space: SpaceLayerFacts<'a>,
    pub proxies: &'a ProxyInventory,
    /// Every window named by `presented_windows`, `presented_standins`,
    /// `stand_in_at` and the Space reconciliation set.
    pub presented: &'a BTreeSet<WindowId>,
}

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
                    "space {} expects {} bands and {} handles but has no resident panel",
                    space.space.0,
                    space.expected.bands.len(),
                    space.expected.handles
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
    if panel.handle_layer_count != space.expected.handles {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayHandleMembers,
            detail: format!(
                "space {} draws {} handle layers but the engine expects {}",
                space.space.0, panel.handle_layer_count, space.expected.handles
            ),
        });
    }
    if space.expected.handles == 0 && !panel.input_shape_rects.is_empty() {
        violations.push(LayerViolation {
            rule: LayerRule::UnderlayInputShape,
            detail: format!(
                "space {} has no handles but still installs shape {:?}",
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
    let revealed = space
        .slot_handle_revealed
        .then_some(overlay.slot_handle.as_ref())
        .flatten()
        .filter(|handle| handle.revealed);
    // A revealed handle is the one sanctioned exception to the idle contract:
    // its layer may be visible and its visible rectangles are the installed
    // shape, while every pixel of the full-screen panel outside them still
    // passes through (ADR-0043 §4).
    if revealed.is_none() {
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
    let handle = revealed.expect("checked above");
    if overlay.input_shape_rects.is_empty() {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayInputShape,
            detail: format!(
                "space {} reveals the Slot Drag Handle but installs no shape; \
                 a revealed handle without a shape would deliver clicks to \
                 whatever window the WindowServer picks",
                space.space.0
            ),
        });
    }
    if overlay.ignores_mouse_events {
        violations.push(LayerViolation {
            rule: LayerRule::OverlayMouseTransparent,
            detail: format!(
                "space {} reveals the Slot Drag Handle but the panel ignores \
                 the mouse, so the revealed handle cannot be clicked",
                space.space.0
            ),
        });
    }
    if handle.input_shape_rects.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::{ExpectedMembers, LayerFacts, LayerRule, SpaceLayerFacts, layer_violations};
    use crate::{
        OverlayLayerFacts, OverlayPanelFacts, OverlaySlotHandleFacts, UnderlayLayerFacts,
        UnderlayPanelAttributes,
    };
    use spool_domain::{
        BackdropState, BackdropSurfaceKey, ProxyFacts, ProxyInventory, Rect, SpaceId, WindowId,
    };
    use std::collections::BTreeSet;

    fn underlay(space: SpaceId, layers: Vec<UnderlayLayerFacts>) -> UnderlayPanelAttributes {
        UnderlayPanelAttributes {
            space,
            window_number: 42,
            frame: Rect::new(0.0, 0.0, 100.0, 100.0),
            level: 0,
            is_visible: true,
            ignores_mouse_events: false,
            nonactivating_panel: true,
            accepts_first_mouse: true,
            becomes_key_only_if_needed: true,
            transient: true,
            ignores_cycle: true,
            can_join_all_spaces: false,
            layer_count: layers.len(),
            layer_keys: layers.iter().map(|layer| layer.key).collect(),
            visible_layer_count: layers.iter().filter(|layer| !layer.hidden).count(),
            layers,
            handle_layer_count: 0,
            input_shape_rects: Vec::new(),
            windowserver_is_onscreen: Some(true),
        }
    }

    fn overlay(space: SpaceId, layers: Vec<OverlayLayerFacts>) -> OverlayPanelFacts {
        OverlayPanelFacts {
            space,
            window_number: 43,
            frame: Rect::new(0.0, 0.0, 100.0, 100.0),
            level: 3,
            is_visible: true,
            ignores_mouse_events: true,
            visible_layer_count: layers.iter().filter(|layer| !layer.hidden).count(),
            layers,
            input_shape_rects: Vec::new(),
            slot_handle: None,
            windowserver_is_onscreen: Some(true),
        }
    }

    fn band(state: BackdropState) -> UnderlayLayerFacts {
        UnderlayLayerFacts {
            key: BackdropSurfaceKey::Window(WindowId(1)),
            state,
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            hidden: false,
            z_position: 0.0,
        }
    }

    fn facts<'a>(
        underlay: Option<&'a UnderlayPanelAttributes>,
        overlay: Option<&'a OverlayPanelFacts>,
        expected: ExpectedMembers,
        proxies: &'a ProxyInventory,
        presented: &'a BTreeSet<WindowId>,
    ) -> LayerFacts<'a> {
        LayerFacts {
            space: SpaceLayerFacts {
                space: SpaceId(3),
                underlay,
                overlay,
                expected,
                slot_handle_revealed: false,
            },
            proxies,
            presented,
        }
    }

    #[test]
    fn an_idle_space_breaks_no_rule() {
        let panel = underlay(SpaceId(3), Vec::new());
        let transparent_overlay = overlay(SpaceId(3), Vec::new());
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let violations = layer_violations(&facts(
            Some(&panel),
            Some(&transparent_overlay),
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn a_visible_overlay_layer_breaks_the_idle_rule() {
        let panel = underlay(SpaceId(3), Vec::new());
        let drawing = overlay(
            SpaceId(3),
            vec![OverlayLayerFacts {
                key: BackdropSurfaceKey::Window(WindowId(9)),
                state: BackdropState::DragSource,
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                hidden: false,
            }],
        );
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let violations = layer_violations(&facts(
            Some(&panel),
            Some(&drawing),
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, LayerRule::OverlayIdleLayers);
    }

    #[test]
    fn an_overlay_shape_or_click_capture_breaks_its_rules() {
        let panel = underlay(SpaceId(3), Vec::new());
        let mut capturing = overlay(SpaceId(3), Vec::new());
        capturing.ignores_mouse_events = false;
        capturing.input_shape_rects = vec![Rect::new(0.0, 0.0, 10.0, 10.0)];
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let violations = layer_violations(&facts(
            Some(&panel),
            Some(&capturing),
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        let rules: Vec<_> = violations.iter().map(|violation| violation.rule).collect();
        assert_eq!(
            rules,
            vec![
                LayerRule::OverlayInputShape,
                LayerRule::OverlayMouseTransparent
            ]
        );
    }

    /// ADR-0043 §4: a revealed handle is the one sanctioned exception to the
    /// idle contract. With the handle revealed the shape must be installed
    /// and the panel must accept clicks; the idle rules do not apply.
    #[test]
    fn a_revealed_slot_handle_requires_a_shape_and_click_capture() {
        let panel = underlay(SpaceId(3), Vec::new());
        let mut revealed = overlay(SpaceId(3), Vec::new());
        revealed.ignores_mouse_events = false;
        revealed.input_shape_rects = vec![Rect::new(10.0, 6.0, 24.0, 18.0)];
        revealed.slot_handle = Some(OverlaySlotHandleFacts {
            rect: Rect::new(10.0, 6.0, 24.0, 18.0),
            revealed: true,
            input_shape_rects: vec![Rect::new(10.0, 6.0, 24.0, 18.0)],
        });
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let mut facts = facts(
            Some(&panel),
            Some(&revealed),
            ExpectedMembers::default(),
            &proxies,
            &presented,
        );
        facts.space.slot_handle_revealed = true;
        assert!(
            layer_violations(&facts).is_empty(),
            "a revealed handle with its shape installed breaks no rule"
        );

        // The revealed state without the shape would be a click trap or a
        // dead reveal: both directions are violations.
        let mut shapeless = revealed.clone();
        shapeless.input_shape_rects = Vec::new();
        shapeless.slot_handle.as_mut().unwrap().input_shape_rects = Vec::new();
        facts.space.overlay = Some(&shapeless);
        let violations = layer_violations(&facts);
        assert_eq!(violations[0].rule, LayerRule::OverlayInputShape);

        // A hidden handle (facts say revealed=false) falls back to the idle
        // contract even while `slot_handle_revealed` was requested.
        let mut hidden = revealed.clone();
        hidden.slot_handle.as_mut().unwrap().revealed = false;
        facts.space.overlay = Some(&hidden);
        let violations = layer_violations(&facts);
        let rules: Vec<_> = violations.iter().map(|violation| violation.rule).collect();
        assert_eq!(
            rules,
            vec![
                LayerRule::OverlayInputShape,
                LayerRule::OverlayMouseTransparent
            ]
        );
    }

    #[test]
    fn the_underlay_band_set_must_match_the_engine_members() {
        let panel = underlay(SpaceId(3), vec![band(BackdropState::Focus)]);
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let mut expected = ExpectedMembers::default();
        let violations = layer_violations(&facts(
            Some(&panel),
            None,
            expected.clone(),
            &proxies,
            &presented,
        ));
        assert_eq!(violations[0].rule, LayerRule::UnderlayBandMembers);

        // The matching member set is accepted.
        expected.bands.insert(
            BackdropSurfaceKey::Window(WindowId(1)),
            BackdropState::Focus,
        );
        let violations =
            layer_violations(&facts(Some(&panel), None, expected, &proxies, &presented));
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn missing_members_with_no_panel_are_a_violation_and_idle_is_not() {
        let proxies = ProxyInventory::default();
        let presented = BTreeSet::new();
        let idle = layer_violations(&facts(
            None,
            None,
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        assert!(idle.is_empty(), "{idle:?}");

        let expected = ExpectedMembers {
            handles: 1,
            ..ExpectedMembers::default()
        };
        let missing = layer_violations(&facts(None, None, expected, &proxies, &presented));
        assert_eq!(missing[0].rule, LayerRule::UnderlayBandMembers);
    }

    #[test]
    fn a_hidden_proxy_must_not_be_presented() {
        let proxies = ProxyInventory {
            resident: 1,
            shown: 0,
            proxies: vec![ProxyFacts {
                window_id: WindowId(7),
                shown: false,
                window_number: Some(WindowId(70)),
            }],
        };
        let presented: BTreeSet<WindowId> = BTreeSet::from([WindowId(7)]);
        let violations = layer_violations(&facts(
            None,
            None,
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].rule, LayerRule::HiddenProxyNotPresented);
    }

    #[test]
    fn proxy_counts_must_agree_with_the_states() {
        let proxies = ProxyInventory {
            resident: 2,
            shown: 2,
            proxies: vec![ProxyFacts {
                window_id: WindowId(7),
                shown: false,
                window_number: Some(WindowId(70)),
            }],
        };
        let presented = BTreeSet::new();
        let violations = layer_violations(&facts(
            None,
            None,
            ExpectedMembers::default(),
            &proxies,
            &presented,
        ));
        let rules: Vec<_> = violations.iter().map(|violation| violation.rule).collect();
        assert_eq!(rules, vec![LayerRule::ProxyCounts, LayerRule::ProxyCounts]);
    }
}
