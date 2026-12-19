use super::affinity::{AffinityVerdict, SpaceAffinity};
use super::facts::slot_handle_layer_visible;
use super::panel::without_implicit_animations;
use super::surface::overlay_decorations;
use super::window::slot_handle_facts;
use spool_domain::{
    BackdropPresentationSpec, BackdropState, BackdropSurface, BackdropSurfaceKey, LogicalWindowId,
    Rect, SlotDragHandlePlacement, SpaceId,
};
use std::time::{Duration, Instant};

/// Long enough for the deferred affinity read to be due.
const SETTLED: Duration = Duration::from_secs(1);

fn surface(key: BackdropSurfaceKey, state: BackdropState) -> BackdropSurface {
    BackdropSurface {
        key,
        state,
        rect: Rect::new(10.0, 20.0, 100.0, 50.0),
        corner_radius: 12.0,
    }
}

/// Every production line of this module, one entry per file, with each file's
/// own test module removed.
///
/// The files are stripped **before** concatenation: joining them first and
/// splitting once would truncate at the first file that has tests, silently
/// dropping every later file from the guard.
fn module_sources() -> [(&'static str, &'static str); 13] {
    [
        ("affinity", include_str!("affinity.rs")),
        ("divider", include_str!("divider.rs")),
        ("divider_paint", include_str!("divider_paint.rs")),
        ("facts", include_str!("facts.rs")),
        ("focus_ring", include_str!("focus_ring.rs")),
        ("layout", include_str!("layout.rs")),
        ("feedback", include_str!("feedback.rs")),
        ("mod", include_str!("mod.rs")),
        ("panel", include_str!("panel.rs")),
        ("split", include_str!("split/mod.rs")),
        ("surface", include_str!("surface.rs")),
        ("swap_badge", include_str!("swap_badge.rs")),
        ("window", include_str!("window.rs")),
    ]
}

/// One file's production lines: everything above its `#[cfg(test)]` module.
fn production_of(source: &'static str) -> &'static str {
    source
        .split("#[cfg(test)]")
        .next()
        .expect("split always yields the first part")
}

fn module_production() -> String {
    module_sources()
        .iter()
        .map(|(_, source)| production_of(source))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The idle invariant as data: with no surfaces there is nothing to draw,
/// so a resident Overlay panel owns zero decoration layers.
#[test]
fn no_surfaces_means_no_overlay_layers() {
    let presentation = BackdropPresentationSpec::default();
    assert!(overlay_decorations(&presentation, &[]).is_empty());
}

/// Focus rings are transient, pure-drawing members (ticket 03 of the
/// focus-truth-monocle spec): the idle facts must count them separately
/// and never count them as visible layers or as an input shape.
#[test]
fn focus_rings_are_counted_separately_from_visible_layers_and_the_shape() {
    use super::facts::{OverlayPanelFacts, OverlayPanelWindowFacts};

    for rings in [0_usize, 1, 3] {
        let facts = OverlayPanelFacts::from_parts(
            OverlayPanelWindowFacts {
                space: SpaceId(1),
                // Zero skips the WindowServer lookup; these facts are about
                // the in-flight ring count, not the window itself.
                number: 0,
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                level: 3,
                is_visible: true,
                ignores_mouse_events: true,
            },
            Vec::new(),
            None,
            None,
            Vec::new(),
            rings,
        );
        assert_eq!(
            facts.visible_layer_count, 0,
            "a ring must never count as a visible layer"
        );
        assert_eq!(
            facts.active_focus_ring_count, rings,
            "the panel must report every in-flight ring"
        );
        assert!(
            facts.input_shape_rects.is_empty(),
            "a ring must never install an input shape"
        );
    }
}

/// The ring's halo must come from the stroke itself, never from a filled
/// silhouette. Apple documents that a supplied `shadowPath` is filled with the
/// non-zero winding rule; pointing it at the ring's own outline makes Core
/// Animation cast the shadow of a *solid rectangle* the size of the ring, which
/// is the blue mask this ticket removes (ticket 06). Core Animation's shadow is
/// not reachable from a deterministic test, so the rule is structural.
#[test]
fn the_ring_casts_its_halo_from_the_stroke_not_a_filled_shadow() {
    let production = module_production();
    assert!(
        !production.contains(".setShadowPath("),
        "`shadowPath` must stay nil so the shadow is derived from the stroke's \
         alpha channel instead of a filled rectangle"
    );
}

/// The ring enters at full strength: the layer's model opacity is its *end*
/// state, so the frames around the fade's begin time must be filled from the
/// fade's start value (`fillMode = backwards`), and the layer must already be
/// in the panel before its fade is attached. Otherwise the first visible frame
/// presents the model opacity and the ring pops from invisible to full
/// strength (ticket 06's "闪一下").
#[test]
fn the_ring_enters_at_full_strength_without_a_first_frame_step() {
    let production = module_production();
    assert!(
        production.contains("setFillMode("),
        "the fade must fill the frames before its begin time from the plan's start"
    );
    let fill_mode = production
        .find("kCAFillModeBackwards")
        .expect("the fade fills backwards");
    let layer_inserted = production
        .find("root.addSublayer(&layer)")
        .expect("the ring layer is inserted through the panel's root");
    let fade_attached = production
        .find(".addAnimation_forKey(")
        .expect("the fade is attached to the ring layer");
    assert!(
        layer_inserted < fade_attached,
        "the layer must join the panel before its fade starts"
    );
    assert!(
        fill_mode < layer_inserted,
        "the fill mode is part of the fade the layer then starts"
    );
}

/// A focus ring is a layer, never a decoration: the focus state produces no
/// Overlay decoration at all (the Focus Backdrop was removed in ticket 02).
#[test]
fn no_decoration_state_is_a_focus_surface() {
    let presentation = BackdropPresentationSpec::default();
    let surfaces: Vec<_> = BackdropState::ALL
        .iter()
        .enumerate()
        .map(|(index, state)| {
            surface(
                BackdropSurfaceKey::Window(LogicalWindowId(index as u64 + 1)),
                *state,
            )
        })
        .collect();
    let plan = overlay_decorations(&presentation, &surfaces);
    assert!(
        plan.values().all(|decoration| decoration.state.is_drag()),
        "only direct-manipulation states draw on the transient Overlay: {plan:?}"
    );
    assert!(
        !plan
            .values()
            .any(|decoration| decoration.state == BackdropState::SplitResize
                || decoration.state == BackdropState::Maximized),
        "resident band states belong to the Underlay"
    );
}

/// The split resize highlight and the maximized border are resident members
/// of the Underlay (ADR-0038 §2/§6). Presenting them to the Overlay must not
/// produce a single decoration, or the "zero visible layers at rest"
/// invariant could not hold while one of them is on screen.
#[test]
fn resident_band_states_never_reach_the_overlay() {
    let presentation = BackdropPresentationSpec::default();
    let surfaces = [
        surface(BackdropSurfaceKey::SplitResize, BackdropState::SplitResize),
        surface(
            BackdropSurfaceKey::Window(LogicalWindowId(2)),
            BackdropState::Maximized,
        ),
    ];
    let plan = overlay_decorations(&presentation, &surfaces);
    assert!(
        plan.is_empty(),
        "resident members must not draw on the transient Overlay: {plan:?}"
    );
}

/// A gesture is the only thing the Overlay draws, and it stops drawing the
/// moment the gesture's surfaces are gone.
#[test]
fn drag_states_draw_their_paint_and_their_removal_leaves_none() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(LogicalWindowId(3));
    let source = [surface(key, BackdropState::DragSource)];
    let plan = overlay_decorations(&presentation, &source);
    let spec = plan
        .get(&key)
        .expect("the drag source draws its placeholder");
    assert_eq!(spec.rect, Rect::new(10.0, 20.0, 100.0, 50.0));

    let after = overlay_decorations(&presentation, &[]);
    assert!(after.is_empty(), "the gesture ended; nothing is left");
}

/// Scheme A (`.scratch/window-drag-redesign/` §2.3): the source Slot is a
/// pale rounded placeholder with a hairline border — never the retired 3pt
/// white outline.
#[test]
fn the_drag_source_is_a_pale_placeholder_with_a_hairline_border() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(LogicalWindowId(3));
    let plan = overlay_decorations(&presentation, &[surface(key, BackdropState::DragSource)]);
    let spec = plan.get(&key).expect("the source draws a placeholder");
    let style = presentation.style(BackdropState::DragSource);
    assert_eq!(spec.paint.border_width, 1.0, "the 3pt white line is gone");
    assert!(
        style.border_alpha < 0.5,
        "the placeholder border stays faint"
    );
    assert!(spec.paint.background.is_some(), "the empty slot has a fill");
    assert!(
        spec.paint.swap_badge.is_none(),
        "only the active target swaps"
    );
}

/// Scheme A §2.3: a candidate nobody hovers paints nothing, so the screen
/// keeps only the source placeholder and the hovered target.
#[test]
fn an_unhovered_drag_target_draws_nothing() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(LogicalWindowId(3));
    let plan = overlay_decorations(&presentation, &[surface(key, BackdropState::DragTarget)]);
    assert!(
        !plan.contains_key(&key),
        "a non-hovered candidate must not draw an outline: {plan:?}"
    );
}

/// Scheme A §2.3: the hovered target is a soft dark veil with a 2pt accent
/// hairline and the centred swap badge — never the retired 4pt white outline.
#[test]
fn the_active_drag_target_is_a_veil_with_an_accent_hairline_and_a_swap_badge() {
    let presentation = BackdropPresentationSpec::default();
    let key = BackdropSurfaceKey::Window(LogicalWindowId(3));
    let plan = overlay_decorations(
        &presentation,
        &[surface(key, BackdropState::DragTargetActive)],
    );
    let spec = plan.get(&key).expect("the hovered target draws its veil");
    assert_eq!(spec.paint.border_width, 2.0, "the 4pt white line is gone");
    assert!(
        spec.paint.background.is_some(),
        "the target is dimmed by a veil"
    );
    assert!(
        spec.paint.swap_badge.is_some(),
        "the hovered target shows ⇄"
    );
    let style = presentation.style(BackdropState::DragTargetActive);
    assert_eq!(
        style.border,
        spool_domain::BackdropColor::Semantic(spool_domain::PresentationColor::Accent)
    );
}

#[test]
fn a_window_orders_in_only_while_its_own_space_is_visible() {
    let now = Instant::now();
    let mut affinity = SpaceAffinity::default();
    assert!(
        !affinity.may_order_in(None, now),
        "unreadable is not visible"
    );
    assert!(!affinity.may_order_in(Some(false), now));
    assert!(affinity.may_order_in(Some(true), now));

    affinity.mark_ordered_in(now);
    assert!(
        !affinity.may_order_in(Some(true), now),
        "an ordered-in window is not ordered in twice"
    );
}

#[test]
fn a_window_whose_space_is_hidden_is_ordered_out() {
    let mut affinity = SpaceAffinity::default();
    affinity.mark_ordered_in(Instant::now());
    assert!(affinity.must_order_out(Some(false)));
    assert!(!affinity.must_order_out(Some(true)));
    assert!(!affinity.must_order_out(None));
    affinity.mark_ordered_out();
    assert!(!affinity.must_order_out(Some(false)));
}

#[test]
fn a_settled_order_in_is_checked_once_and_a_space_flip_resets_it() {
    let mut affinity = SpaceAffinity::default();
    // Never checked before an order-in.
    assert!(!affinity.should_check(Instant::now()));
    let ordered_at = Instant::now();
    affinity.mark_ordered_in(ordered_at);
    assert!(
        !affinity.should_check(ordered_at),
        "settle time not elapsed"
    );
    assert!(affinity.should_check(ordered_at + SETTLED));
    assert_eq!(
        affinity.resolve(true, ordered_at + SETTLED),
        AffinityVerdict::Bound
    );
    assert!(
        !affinity.should_check(ordered_at + SETTLED * 4),
        "a confirmed binding is not read again"
    );
}

#[test]
fn a_misbound_window_is_rebuilt_and_three_failures_abandon_it() {
    let mut affinity = SpaceAffinity::default();
    let now = Instant::now();
    affinity.mark_ordered_in(now);
    assert_eq!(affinity.resolve(false, now), AffinityVerdict::Misbound);
    assert!(!affinity.is_abandoned());

    affinity.mark_ordered_in(now);
    assert_eq!(affinity.resolve(false, now), AffinityVerdict::Misbound);
    affinity.mark_ordered_in(now);
    assert_eq!(affinity.resolve(false, now), AffinityVerdict::Abandoned);
    affinity.mark_ordered_out();
    assert!(affinity.is_abandoned());
    assert!(
        !affinity.may_order_in(Some(true), now),
        "an abandoned surface stays hidden while its Space stays visible"
    );
    assert!(
        affinity.may_order_in(Some(true), now + SETTLED * 20),
        "an abandoned surface still retries after the retry interval"
    );

    // A visibility flip clears the round immediately.
    affinity.observe(Some(false));
    affinity.observe(Some(true));
    assert!(!affinity.is_abandoned());
    assert!(affinity.may_order_in(Some(true), now));
}

#[test]
fn an_unreadable_visibility_read_never_starts_or_stops_a_binding() {
    let now = Instant::now();
    let mut affinity = SpaceAffinity::default();
    affinity.observe(None);
    assert!(!affinity.may_order_in(None, now));
    assert!(!affinity.must_order_out(None));
    affinity.mark_ordered_in(Instant::now());
    assert!(!affinity.must_order_out(None));
}

#[test]
fn surface_estimates_match_the_research_values() {
    let laptop = super::surface::estimated_surface_bytes(Rect::new(0.0, 0.0, 1470.0, 956.0), 2.0);
    assert_eq!(laptop, 22_485_120);
    assert!((laptop as f64 / (1024.0 * 1024.0) - 21.44).abs() < 0.01);
    let six_k = super::surface::estimated_surface_bytes(Rect::new(0.0, 0.0, 3008.0, 1692.0), 2.0);
    assert!((six_k as f64 / (1024.0 * 1024.0) - 77.7).abs() < 0.1);
}

#[test]
fn without_implicit_animations_disables_actions_for_its_body_only() {
    let observed = without_implicit_animations(|| {
        let outer = objc2_quartz_core::CATransaction::disableActions();
        let nested = without_implicit_animations(objc2_quartz_core::CATransaction::disableActions);
        (outer, nested)
    });
    assert!(observed.0, "the body must run with actions disabled");
    assert!(observed.1, "a nested scope must disable actions as well");
    assert_eq!(
        without_implicit_animations(|| 7),
        7,
        "the scope must return the body's value"
    );
}

/// Core Animation's implicit animation is not reachable from a
/// deterministic test, so the rule is enforced structurally instead: no
/// production line in this module may write layer geometry outside
/// `place_layer`. A new handle or decoration that calls `setFrame`
/// directly would start trailing the pointer again.
#[test]
fn every_layer_geometry_write_goes_through_the_funnel() {
    let production = module_production();
    let needles = [".setFrame(", ".setBounds(", ".setPosition("];
    let mut unexplained = Vec::new();
    for (index, line) in production.lines().enumerate() {
        if !needles.iter().any(|needle| line.contains(needle)) {
            continue;
        }
        // The funnel is the one allowed layer write; `content` is an
        // NSView, whose own frame is not implicitly animated (its layer is
        // `root`, moved through the funnel).
        let allowed = line.contains("layer.setFrame(frame)") || line.contains("content.setFrame(");
        if !allowed {
            unexplained.push(format!("{}: {}", index + 1, line.trim()));
        }
    }
    assert!(
        unexplained.is_empty(),
        "layer geometry must go through `place_layer` so it lands in the \
         current frame instead of animating; raw writes found: {unexplained:?}"
    );
}

/// The Overlay installs the private input shape only through its single
/// merged funnel, and only over the revealed members' visible rectangles
/// (ADR-0043 §4, ADR-0045 §2). This guard is structural: the raw SkyLight
/// call stays behind `input_shape`'s wrappers, every install goes through
/// `ShapeState`, and the panel is created mouse-transparent so a shape that
/// never arrives cannot eat clicks.
#[test]
fn the_overlay_installs_a_shape_only_through_its_merged_funnel() {
    let production = module_production();
    for needle in [
        "input_shape::apply",
        "apply_to_window",
        "set_window_event_shape",
        "SLSSetWindowEventShape",
    ] {
        assert!(
            !production.contains(needle),
            "the Overlay must reach the private shape only through `ShapeState`; \
             found `{needle}`"
        );
    }
    // The reveal region's Slot half must never reach the input shape: a
    // panel shaped over `slot_rect` would eat every click inside the Slot.
    // The Overlay knows only the members' visible rectangles, so the reveal
    // judgement stays a daemon-side fact.
    assert!(
        !production.contains("slot_rect"),
        "the Overlay must shape clicks from `visible_rects` only; `slot_rect` \
         belongs to the daemon's reveal judgement, not the input shape"
    );
    assert!(
        production.contains("window.setIgnoresMouseEvents(true)"),
        "the Overlay panel must be mouse-transparent at creation"
    );
    // Every install and every uninstall flows through one funnel, so the
    // fail-closed path and the reveal path cannot drift apart: one install
    // site, one uninstall site, and one helper-level default that the panel
    // overrides at creation. A second install path for dividers would let the
    // merged region disagree with the layers drawn above it.
    assert_eq!(
        production.matches("set_handles(").count(),
        2,
        "shape installs must stay inside install_input_shape / hide_input_shape"
    );
    assert_eq!(
        production.matches("setIgnoresMouseEvents(").count(),
        4,
        "only the creation default, the creation override, the merged install \
         and the retract may touch mouse events"
    );
    assert_eq!(
        production.matches("setIgnoresMouseEvents(false)").count(),
        1,
        "`panel.rs` is the single pre-creation default; the install site passes \
         a computed flag instead, so it cannot enable clicks unconditionally"
    );
}

/// A `RefCell` borrow taken in a conditional scrutinee stays alive for the
/// whole body, so any `borrow_mut()` inside it panics with "RefCell already
/// borrowed" — the shape that aborted the daemon on the second Toast. The
/// runtime regression test lives on the layer-free half
/// (`crate::toast::tests::retiring_an_in_flight_toast_does_not_double_borrow`); this
/// keeps the same shape out of every overlay file, including the ones whose
/// AppKit panels cannot be built off the main thread. Line-based on purpose:
/// a borrow moved onto its own line is covered by that runtime test instead.
#[test]
fn no_overlay_refcell_borrow_is_taken_in_a_conditional_scrutinee() {
    let mut unexplained = Vec::new();
    for (name, source) in module_sources() {
        for (index, line) in production_of(source).lines().enumerate() {
            let trimmed = line.trim_start();
            let conditional = trimmed.starts_with("if let ")
                || trimmed.starts_with("while let ")
                || trimmed.starts_with("match ");
            if conditional && (line.contains(".borrow()") || line.contains(".borrow_mut()")) {
                unexplained.push(format!("{name}.rs:{}: {trimmed}", index + 1));
            }
        }
    }
    assert!(
        unexplained.is_empty(),
        "a `RefCell` borrow in a conditional scrutinee outlives the body; read \
         the state in its own statement (block-scoped, as `focus_ring` and \
         `feedback` do) and only then mutate; found: {unexplained:?}"
    );
}

/// Ticket 142, D2: an unrevealed placement draws nothing. The handle layer
/// used to draw its `rest` color from the moment a placement existed, which
/// read as a permanently visible grip on every tiled window.
#[test]
fn an_unrevealed_placement_never_draws_the_handle_layer() {
    let rect = Rect::new(10.0, 6.0, 36.0, 10.0);
    assert!(
        !slot_handle_layer_visible(true, false, &[rect]),
        "the rest state must hide the layer while the capability is on"
    );
}

/// The three gates on the layer, one at a time: the capability, the reveal
/// verdict, and the existence of at least one uncovered pixel.
#[test]
fn the_handle_layer_draws_only_with_capability_reveal_and_an_uncovered_pixel() {
    let rect = Rect::new(10.0, 6.0, 36.0, 10.0);
    assert!(slot_handle_layer_visible(true, true, &[rect]));
    assert!(
        !slot_handle_layer_visible(false, true, &[rect]),
        "a presenter without the input-shape capability never draws the grip"
    );
    assert!(
        !slot_handle_layer_visible(true, true, &[]),
        "a fully covered handle has no uncovered pixel to draw on"
    );
}

/// The panel facts expose the layer's own visibility, so the contract probe
/// can tell "the daemon did not reveal" apart from "the layer drew anyway".
///
/// The reported `revealed` is the effective verdict — capability, daemon
/// verdict and layer visibility together — because a layer that drew without
/// the daemon's verdict is exactly the D2 defect, and the probe must be able
/// to see it as an unrevealed handle with a visible layer.
#[test]
fn panel_facts_report_the_handle_layer_visibility_separately_from_the_verdict() {
    let placement = SlotDragHandlePlacement {
        space_id: spool_domain::SpaceId(1),
        source_slot: 0,
        source_window: LogicalWindowId(1),
        slot_rect: Rect::new(0.0, 40.0, 400.0, 300.0),
        handle_rect: Rect::new(10.0, 6.0, 36.0, 10.0),
        visible_rects: vec![Rect::new(10.0, 6.0, 36.0, 10.0)],
        revealed: false,
    };
    let hidden = slot_handle_facts(&placement, true, false, Vec::new());
    assert!(!hidden.layer_visible && !hidden.revealed);

    let revealed = slot_handle_facts(&placement, true, true, vec![placement.handle_rect]);
    assert!(!revealed.revealed, "the daemon's verdict is still off");

    let mut revealed_placement = placement.clone();
    revealed_placement.revealed = true;
    let shown = slot_handle_facts(&revealed_placement, true, true, vec![placement.handle_rect]);
    assert!(shown.layer_visible && shown.revealed);

    let without_capability = slot_handle_facts(&revealed_placement, false, true, Vec::new());
    assert!(
        without_capability.layer_visible && !without_capability.revealed,
        "a presenter without the input-shape capability never reports a reveal"
    );
}

/// Ticket 142, D2, end to end through the presenter: an idle placement leaves
/// the layer hidden and the panel click-through, and the same placement with
/// the reveal verdict on installs the shape. The pure-function test above
/// cannot catch a caller that ignores the verdict; this one fails if
/// `present_slot_handle` stops routing its layer visibility through it.
#[test]
fn the_overlay_presenter_hides_the_layer_until_the_verdict_arrives() {
    let production = include_str!("window.rs");
    assert!(
        production.contains("slot_handle_layer_visible(\n            self.effective_handles(),"),
        "the presenter must gate the layer on the shared verdict function"
    );
    assert!(
        production.contains("layer.setHidden(!visible)"),
        "the layer is hidden exactly when the verdict function says so"
    );
    assert_eq!(
        production.matches("slot_handle_layer_visible(").count(),
        1,
        "exactly one call site, so the layer and the shape cannot disagree about \
         the verdict"
    );
}
