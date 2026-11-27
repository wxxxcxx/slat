//! The transient feedback overlay for one Space.
//!
//! One borderless non-activating panel covers the Space's owner display. It
//! carries only pure-drawing, transient feedback: drag outlines, the
//! maximized border and the split resize highlight. It carries no handles and
//! never installs an input shape — every click falls through to the
//! application below. Resident members (bands, handles) live in the Underlay
//! panel (ADR-0038); `overlay::place_layer` and `SpaceAffinity` stay here
//! because both presenters share the same geometry funnel and Space-binding
//! rules.
//!
//! Decorations track the pointer, so every layer frame is written through
//! `place_layer`, which disables Core Animation's implicit animation. A bare
//! `setFrame` would make each outline trail the pointer by a quarter second
//! instead of landing in the current frame.

use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{NSBackingStoreType, NSColor, NSPanel, NSView, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, BackdropSurfaceKey, DisplayAndSpaceReading,
    DisplayInfo, InteractionPresentationSpec, Rect, SpaceId, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// A per-Space window's Space affinity is fixed by the Space that is frontmost
/// the first time it orders in; ordering the same window in again never
/// rebinds it (ADR-0024). This state machine makes that moment deliberate:
///
/// * a window orders in only while its own Space is positively visible;
/// * a window the WindowServer reports on another Space is hidden and rebuilt,
///   never reused;
/// * a Space that disappears and reappears starts a fresh binding round.
#[derive(Debug, Default)]
pub(crate) struct SpaceAffinity {
    ordered_in: bool,
    ordered_at: Option<Instant>,
    awaiting_check: bool,
    last_check: Option<Instant>,
    last_visible: Option<bool>,
    consecutive_failures: u32,
    abandoned: bool,
    abandoned_at: Option<Instant>,
}

/// Enough time for the WindowServer to commit an order-in before its Space
/// membership is read back.
const AFFINITY_SETTLE: Duration = Duration::from_millis(250);
/// A second read is attempted at most this often after an unreadable one.
const AFFINITY_RETRY: Duration = Duration::from_millis(500);
/// Consecutive misbound rebuilds before a surface stays hidden.
const MAX_AFFINITY_FAILURES: u32 = 3;
/// An abandoned surface gets one new binding attempt this often, so a Space
/// whose visibility flip was never observed still heals.
const AFFINITY_ABANDON_RETRY: Duration = Duration::from_secs(10);

/// What a deferred affinity read concluded for one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AffinityVerdict {
    /// The WindowServer confirms the window sits on its target Space.
    Bound,
    /// The window is on another Space: destroy it and present it again.
    Misbound,
    /// Too many rebuilds; leave the surface hidden until the Space flips or
    /// the abandon retry interval elapses.
    Abandoned,
}

impl SpaceAffinity {
    pub(crate) const fn is_abandoned(&self) -> bool {
        self.abandoned
    }

    /// Record the target Space's current visibility. A hidden→visible flip
    /// starts a fresh binding round for an abandoned surface immediately.
    pub(crate) fn observe(&mut self, visible: Option<bool>) {
        let Some(visible) = visible else {
            return;
        };
        if visible && self.last_visible == Some(false) {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
        }
        self.last_visible = Some(visible);
    }

    /// An abandoned surface may make one new binding attempt.
    pub(crate) fn abandon_retry_due(&self, now: Instant) -> bool {
        self.abandoned
            && self
                .abandoned_at
                .is_some_and(|at| now.saturating_duration_since(at) >= AFFINITY_ABANDON_RETRY)
    }

    /// The window may order in now: its own Space is visible, it is not
    /// ordered in yet, and no earlier binding round was abandoned (or the
    /// retry interval has elapsed).
    pub(crate) fn may_order_in(&self, visible: Option<bool>, now: Instant) -> bool {
        matches!(visible, Some(true))
            && !self.ordered_in
            && (!self.abandoned || self.abandon_retry_due(now))
    }

    /// The window must leave the screen: its own Space is not visible.
    pub(crate) fn must_order_out(&self, visible: Option<bool>) -> bool {
        matches!(visible, Some(false)) && self.ordered_in
    }

    pub(crate) fn mark_ordered_in(&mut self, now: Instant) {
        self.ordered_in = true;
        self.ordered_at = Some(now);
        self.awaiting_check = true;
        self.last_check = None;
    }

    pub(crate) fn mark_ordered_out(&mut self) {
        self.ordered_in = false;
        self.ordered_at = None;
        self.awaiting_check = false;
        self.last_check = None;
    }

    /// A deferred read of the window's actual Space membership is due.
    pub(crate) fn should_check(&mut self, now: Instant) -> bool {
        if !self.awaiting_check || !self.ordered_in {
            return false;
        }
        let Some(ordered_at) = self.ordered_at else {
            return false;
        };
        if now.saturating_duration_since(ordered_at) < AFFINITY_SETTLE {
            return false;
        }
        if self
            .last_check
            .is_some_and(|last| now.saturating_duration_since(last) < AFFINITY_RETRY)
        {
            return false;
        }
        self.last_check = Some(now);
        true
    }

    pub(crate) fn resolve(&mut self, bound: bool, now: Instant) -> AffinityVerdict {
        self.awaiting_check = false;
        if bound {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
            return AffinityVerdict::Bound;
        }
        self.consecutive_failures += 1;
        if self.consecutive_failures >= MAX_AFFINITY_FAILURES {
            self.abandoned = true;
            self.abandoned_at = Some(now);
            return AffinityVerdict::Abandoned;
        }
        AffinityVerdict::Misbound
    }
}

/// The Spaces some display currently shows. `None` means the inventory could
/// not be read: callers may keep existing windows but must never create a new
/// Space binding from it.
pub(crate) fn visible_spaces() -> Option<BTreeSet<SpaceId>> {
    super::system_desktop::SystemDesktop::new()
        .displays()
        .ok()
        .as_deref()
        .and_then(visible_space_set)
}

/// An inventory in which no display reports a current Space is unreadable, not
/// "every Space is hidden": the SkyLight half can fail while AppKit's screen
/// inventory still succeeds.
pub(crate) fn visible_space_set(displays: &[DisplayInfo]) -> Option<BTreeSet<SpaceId>> {
    let spaces: BTreeSet<SpaceId> = displays
        .iter()
        .filter_map(|display| display.current_space)
        .collect();
    (!spaces.is_empty()).then_some(spaces)
}

/// The Spaces the WindowServer reports for one Spool-owned window. `None` when
/// the read failed or reported nothing, so callers never rebuild on doubt.
pub(crate) fn window_spaces(window_number: isize) -> Option<Vec<SpaceId>> {
    let number = u32::try_from(window_number)
        .ok()
        .filter(|number| *number > 0)?;
    super::skylight::spaces_for_window(WindowId(number))
        .ok()
        .filter(|spaces| !spaces.is_empty())
}

/// One resident overlay panel and its pure-drawing layer registry.
pub(crate) struct OverlayWindow {
    window: Retained<NSPanel>,
    root: Retained<CALayer>,
    display_frame: Rect,
    presentation: InteractionPresentationSpec,
    decorations: BTreeMap<BackdropSurfaceKey, DecorationLayer>,
}

impl OverlayWindow {
    pub(crate) fn new(
        marker: MainThreadMarker,
        display_frame: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Result<Self, String> {
        if display_frame.size.width <= 0.0 || display_frame.size.height <= 0.0 {
            return Err("the owner display has an empty frame".into());
        }
        let window = interaction_panel(
            marker,
            super::presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
        // The Overlay only draws. With no input shape to install, the window
        // itself must be mouse-transparent or its full-screen frame would eat
        // every click; the Underlay below owns handle hit testing.
        window.setIgnoresMouseEvents(true);
        window.setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), false);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        let content = NSView::initWithFrame(NSView::alloc(marker), bounds);
        content.setWantsLayer(true);
        let root = content
            .layer()
            .ok_or_else(|| "the overlay content view did not create a layer".to_string())?;
        place_layer(&root, bounds);
        window.setContentView(Some(&content));

        Ok(Self {
            window,
            root,
            display_frame,
            presentation,
            decorations: BTreeMap::new(),
        })
    }

    pub(crate) const fn display_frame(&self) -> Rect {
        self.display_frame
    }

    pub(crate) fn set_display_frame(&mut self, display_frame: Rect) -> Result<(), String> {
        if self.display_frame == display_frame {
            return Ok(());
        }
        self.display_frame = display_frame;
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        self.window
            .setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), true);
        place_layer(&self.root, bounds);
        self.layout_layers();
        Ok(())
    }
}

struct DecorationLayer {
    layer: Retained<CALayer>,
    rect: Rect,
}

impl OverlayWindow {
    /// Present the pure-drawing backdrop surfaces owned by the Floating layer.
    /// `None` hides every decoration for a global pause; the overlays stay
    /// resident. These layers never contribute to the input shape.
    pub(crate) fn present_decorations(
        &mut self,
        surfaces: Option<&[BackdropSurface]>,
        presentation: &BackdropPresentationSpec,
    ) {
        let Some(surfaces) = surfaces else {
            // A global pause drops the layers instead of hiding them: the
            // diagnostics count and the "no residual layer" contract should
            // both be true without a later clear.
            for (_, decoration) in std::mem::take(&mut self.decorations) {
                decoration.layer.removeFromSuperlayer();
            }
            return;
        };
        let mut active = Vec::with_capacity(surfaces.len());
        for surface in surfaces {
            let Some(paint) = presentation.overlay_paint(surface.state) else {
                continue;
            };
            let layer = match self.decorations.get(&surface.key) {
                Some(decoration) => Retained::clone(&decoration.layer),
                None => {
                    let layer = CALayer::new();
                    layer.setBackgroundColor(None);
                    layer.setMasksToBounds(true);
                    self.root.addSublayer(&layer);
                    layer.setZPosition(self.presentation.decoration_layer_z);
                    layer
                }
            };
            let frame = self.layer_frame(surface.rect);
            place_layer(&layer, frame);
            layer.setCornerRadius(surface.corner_radius);
            layer.setBorderWidth(paint.border_width);
            layer.setBorderColor(Some(
                &super::presentation::backdrop_color(paint.border).CGColor(),
            ));
            layer.setHidden(false);
            active.push((
                surface.key,
                DecorationLayer {
                    layer,
                    rect: surface.rect,
                },
            ));
        }
        let active_keys: Vec<_> = active.iter().map(|(key, _)| *key).collect();
        for (key, decoration) in std::mem::take(&mut self.decorations) {
            if !active_keys.contains(&key) {
                decoration.layer.removeFromSuperlayer();
            }
        }
        for (key, decoration) in active {
            self.decorations.insert(key, decoration);
        }
    }

    pub(crate) fn estimated_surface_bytes(&self) -> u64 {
        estimated_surface_bytes(self.display_frame, self.window.backingScaleFactor())
    }

    pub(crate) fn order_out(&self) {
        self.window.orderOut(None);
    }

    /// The binding moment: only called when this Space is visible.
    pub(crate) fn order_in(&self) {
        self.window.orderFrontRegardless();
    }

    pub(crate) fn window_number(&self) -> isize {
        self.window.windowNumber()
    }

    pub(crate) fn window(&self) -> &NSPanel {
        &self.window
    }

    pub(crate) fn decoration_layer_count(&self) -> usize {
        self.decorations.len()
    }

    fn layout_layers(&mut self) {
        for decoration in self.decorations.values() {
            let frame = self.layer_frame(decoration.rect);
            place_layer(&decoration.layer, frame);
        }
    }

    fn layer_frame(&self, engine_rect: Rect) -> NSRect {
        let local = super::input_shape::window_local_rect(engine_rect, self.display_frame);
        let appkit = super::input_shape::appkit_layer_rect(local, self.display_frame.size.height);
        NSRect::new(
            NSPoint::new(appkit.origin.x, appkit.origin.y),
            NSSize::new(appkit.size.width, appkit.size.height),
        )
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}

/// Theoretical backing-store size of one full-screen overlay surface.
///
/// 1470x956 at 2x is about 21 MiB, 3008x1692 at 2x (6K) about 78 MiB. The
/// resident model costs that much per Space, so the number is reported next to
/// the process footprint instead of being estimated after the fact.
fn estimated_surface_bytes(frame: Rect, backing_scale: f64) -> u64 {
    let width = (frame.size.width * backing_scale).max(0.0);
    let height = (frame.size.height * backing_scale).max(0.0);
    (width * height * 4.0) as u64
}

/// Run a layer mutation with Core Animation's implicit animation turned off.
///
/// A bare `CALayer` geometry write picks up an implicit action (roughly 0.25s)
/// as soon as the layer is in a window's layer tree, which is what made the
/// Split Handle trail the pointer once it moved from its own window onto this
/// overlay. `CATransaction::begin` pushes a fresh transaction, so nesting is
/// safe and an outer scope never inherits the flag.
///
/// Only geometry belongs here. Visual-only changes (fill color, border, hiding)
/// may keep their implicit animation.
pub(crate) fn without_implicit_animations<T>(body: impl FnOnce() -> T) -> T {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let value = body();
    CATransaction::commit();
    value
}

/// The single funnel for layer geometry.
///
/// Every handle pill, resize outline and layout pass writes its frame through
/// here; the source guard in `tests` fails on any other `setFrame` / `setBounds`
/// / `setPosition` write in this module, because one stray write is enough to
/// bring the trailing-handle bug back.
pub(crate) fn place_layer(layer: &CALayer, frame: NSRect) {
    without_implicit_animations(|| layer.setFrame(frame));
}

pub(crate) fn interaction_panel(
    marker: MainThreadMarker,
    level: objc2_app_kit::NSWindowLevel,
) -> Retained<NSPanel> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(marker),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setFloatingPanel(true);
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setWorksWhenModal(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(false);
    panel.setLevel(level);
    panel
}

#[cfg(test)]
mod tests {
    use super::{AffinityVerdict, SpaceAffinity, without_implicit_animations};
    use spool_domain::Rect;
    use std::time::{Duration, Instant};

    /// Long enough for the deferred affinity read to be due.
    const SETTLED: Duration = Duration::from_secs(1);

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
        let laptop = super::estimated_surface_bytes(Rect::new(0.0, 0.0, 1470.0, 956.0), 2.0);
        assert_eq!(laptop, 22_485_120);
        assert!((laptop as f64 / (1024.0 * 1024.0) - 21.44).abs() < 0.01);
        let six_k = super::estimated_surface_bytes(Rect::new(0.0, 0.0, 3008.0, 1692.0), 2.0);
        assert!((six_k as f64 / (1024.0 * 1024.0) - 77.7).abs() < 0.1);
    }

    #[test]
    fn without_implicit_animations_disables_actions_for_its_body_only() {
        let observed = without_implicit_animations(|| {
            let outer = objc2_quartz_core::CATransaction::disableActions();
            let nested =
                without_implicit_animations(objc2_quartz_core::CATransaction::disableActions);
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
        let source = include_str!("overlay.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("the module has a production part");
        let needles = [".setFrame(", ".setBounds(", ".setPosition("];
        let mut unexplained = Vec::new();
        for (index, line) in production.lines().enumerate() {
            if !needles.iter().any(|needle| line.contains(needle)) {
                continue;
            }
            // The funnel is the one allowed layer write; `content` is an
            // NSView, whose own frame is not implicitly animated (its layer is
            // `root`, moved through the funnel).
            let allowed =
                line.contains("layer.setFrame(frame)") || line.contains("content.setFrame(");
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
}
