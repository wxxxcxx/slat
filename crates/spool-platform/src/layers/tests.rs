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
        layer_visible: true,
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
    let violations = layer_violations(&facts(Some(&panel), None, expected, &proxies, &presented));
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
