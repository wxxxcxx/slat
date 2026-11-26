//! The Control Menu panel: one shared, non-activating child borderless panel.
//!
//! The engine owns the menu's rect, hit testing, and every state transition;
//! this module only draws `StandInControlMenuPresentation` and never derives
//! hover or press state itself. A panel rather than an `NSPopover` keeps the
//! menu out of the activation and Space machinery an accessory app cannot rely
//! on (ADR-0031).

use objc2::{MainThreadMarker, MainThreadOnly, Message, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSPanel, NSTextField, NSView, NSVisualEffectView,
    NSWindow, NSWindowAnimationBehavior, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use spool_domain::{StandInControlMenuPresentation, StandInControlsPresentationSpec};
use std::ptr;

/// Spool-owned surfaces never inherit AppKit's implicit orderFront animation.
const MENU_ANIMATION_BEHAVIOR: NSWindowAnimationBehavior = NSWindowAnimationBehavior::None;

struct MenuRow {
    view: Retained<NSView>,
    label: Retained<NSTextField>,
}

pub(crate) struct StandInMenuPanel {
    panel: Retained<NSPanel>,
    effect_view: Retained<NSVisualEffectView>,
    rows: Vec<MenuRow>,
    parent: Option<Retained<NSWindow>>,
}

impl StandInMenuPanel {
    pub(crate) fn new(marker: MainThreadMarker, spec: &StandInControlsPresentationSpec) -> Self {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(marker),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // A borderless non-activating panel never becomes key or main; the
        // engine still routes every click, so the menu never needs focus.
        debug_assert!(!panel.canBecomeKeyWindow());
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setAnimationBehavior(MENU_ANIMATION_BEHAVIOR);
        panel.setLevel(super::presentation::window_level(spec.menu_window_level));
        panel.setCollectionBehavior(super::presentation::behavior(spec.menu_collection_behavior));
        unsafe { panel.setReleasedWhenClosed(false) };

        let effect_view =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), frame);
        effect_view.setMaterial(super::presentation::material(spec.menu_material));
        effect_view.setBlendingMode(super::presentation::blending(spec.menu_blending));
        effect_view.setState(super::presentation::state(spec.menu_effect_state));
        effect_view.setAutoresizesSubviews(false);
        effect_view.setWantsLayer(true);
        if let Some(layer) = effect_view.layer() {
            layer.setMasksToBounds(true);
            layer.setCornerRadius(spec.menu_corner_radius);
        }
        panel.setContentView(Some(&effect_view));

        Self {
            panel,
            effect_view,
            rows: Vec::new(),
            parent: None,
        }
    }

    /// Draw `menu` at `frame` (AppKit coordinates) and order it in as a child
    /// of the stand-in window, so the menu shares the stand-in's Space.
    pub(crate) fn show(
        &mut self,
        marker: MainThreadMarker,
        menu: &StandInControlMenuPresentation,
        frame: NSRect,
        parent: &NSWindow,
        spec: &StandInControlsPresentationSpec,
    ) {
        self.panel.setFrame_display(frame, true);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(frame.size.width, frame.size.height),
        );
        self.effect_view.setFrame(bounds);
        if let Some(layer) = self.effect_view.layer() {
            layer.setCornerRadius(spec.menu_corner_radius);
        }
        self.sync_rows(marker, menu, bounds, spec);

        let already_attached = self
            .parent
            .as_ref()
            .is_some_and(|current| ptr::eq(Retained::as_ptr(current), parent));
        if !already_attached {
            if let Some(previous) = self.parent.take() {
                previous.removeChildWindow(&self.panel);
            }
            unsafe {
                parent.addChildWindow_ordered(&self.panel, NSWindowOrderingMode::Above);
            }
            self.parent = Some(parent.retain());
        }
        self.panel.orderFrontRegardless();
    }

    pub(crate) fn hide(&mut self) {
        self.panel.orderOut(None);
        if let Some(parent) = self.parent.take() {
            parent.removeChildWindow(&self.panel);
        }
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    fn sync_rows(
        &mut self,
        marker: MainThreadMarker,
        menu: &StandInControlMenuPresentation,
        bounds: NSRect,
        spec: &StandInControlsPresentationSpec,
    ) {
        while self.rows.len() < menu.items.len() {
            let view = NSView::initWithFrame(
                NSView::alloc(marker),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
            );
            view.setWantsLayer(true);
            let label = NSTextField::labelWithString(&NSString::from_str(""), marker);
            label.setDrawsBackground(false);
            label.setBordered(false);
            label.setEditable(false);
            view.addSubview(&label);
            self.effect_view.addSubview(&view);
            self.rows.push(MenuRow { view, label });
        }
        let visible_rows = menu.items.len();
        for (index, row) in self.rows.iter().enumerate() {
            row.view.setHidden(index >= visible_rows);
        }
        let row_height = if visible_rows == 0 {
            bounds.size.height
        } else {
            bounds.size.height / visible_rows as f64
        };
        for (index, item) in menu.items.iter().enumerate() {
            let row = &self.rows[index];
            // Rows are listed top to bottom; AppKit's origin is bottom left.
            let row_frame = NSRect::new(
                NSPoint::new(0.0, bounds.size.height - (index as f64 + 1.0) * row_height),
                NSSize::new(bounds.size.width, row_height),
            );
            row.view.setFrame(row_frame);
            row.label.setFrame(NSRect::new(
                NSPoint::new(spec.menu_text_inset, 0.0),
                NSSize::new(
                    (bounds.size.width - spec.menu_text_inset * 2.0).max(0.0),
                    row_height,
                ),
            ));
            row.label.setStringValue(&NSString::from_str(item.title));
            row.label
                .setFont(Some(&NSFont::systemFontOfSize(spec.menu_font_size)));
            let text_color = if item.enabled {
                spec.menu_text_color
            } else {
                spec.disabled_color
            };
            row.label
                .setTextColor(Some(&super::presentation::color(text_color)));
            let tint = if item.pressed {
                Some(spec.menu_pressed_color)
            } else if item.hovered && item.enabled {
                Some(spec.menu_highlight_color)
            } else {
                None
            };
            if let Some(layer) = row.view.layer() {
                let background = match tint {
                    Some(tint) => super::presentation::color(tint),
                    None => NSColor::clearColor(),
                };
                layer.setBackgroundColor(Some(&background.CGColor()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use spool_domain::StandInControlsPresentationSpec;

    /// The menu panel is AppKit main-thread-only, so it cannot be constructed
    /// in a unit test. This pins the spec values it consumes instead, so a spec
    /// change cannot silently fall back to a platform constant.
    #[test]
    fn menu_presentation_values_come_from_the_spec() {
        let spec = StandInControlsPresentationSpec::default();
        assert_eq!(
            spec.menu_blending,
            spool_domain::PresentationBlending::WithinWindow
        );
        assert_eq!(
            spec.menu_window_level,
            spool_domain::PresentationWindowLevel::Floating
        );
        assert!(spec.menu_collection_behavior.transient);
        assert!(spec.menu_collection_behavior.ignores_cycle);
        assert!(!spec.menu_collection_behavior.can_join_all_spaces);
        assert!(spec.menu_font_size > 0.0);
        assert!(
            (spec.menu_open_delay_seconds - 0.32).abs() < f64::EPSILON,
            "the green control's dwell is 320ms"
        );
    }
}
