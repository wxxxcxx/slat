//! One resident, cross-Space Toast window per active display
//! (`.scratch/toast-window/spec.md`).
//!
//! The Toast used to be a layer on every Known Space's Interaction Overlay:
//! one presentation slot per Space, a lazily built panel on first visit and a
//! Space-affinity readback between the user's keystroke and the hint. This
//! module replaces that carrier with one window per display, kept resident but
//! transparent and empty while nothing is playing:
//!
//! - `Floating` level, `Transient | IgnoresCycle | CanJoinAllSpaces |
//!   FullScreenAuxiliary` collection behavior, and unconditional
//!   `ignoresMouseEvents`: a hint follows the pointer across desktops, hides in
//!   Mission Control, may paint over another app's native full screen, and can
//!   never swallow a click.
//! - The policy values come from [`crate::presentation_specs::ToastWindowPresentationSpec`];
//!   this module only maps them to AppKit primitives.
//! - Playing a Toast attaches one layer and starts its Core Animation lifetime;
//!   the layer removes itself when the fade ends, so an idle window really is
//!   an empty transparent pane.
//!
//! [`presenter::ToastPresenter`] owns one window per display and routes every
//! request to the target display, honouring global latest-wins.

mod card;
mod facts;
mod presenter;
mod registry;
mod style;
#[cfg(test)]
mod tests;

pub use facts::ToastWindowFacts;
pub(crate) use presenter::ToastPresenter;

use crate::overlay::place_layer;
use crate::presentation;
use crate::presentation_specs::ToastWindowPresentationSpec;
use crate::presentation_specs::toast::resolved_for;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSView, NSWindowAnimationBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use registry::ToastRegistry;
use slat_platform_api::legacy::{DisplayId, Rect};
use slat_platform_api::{ToastSpec, ToastText};
use std::cell::RefCell;
use std::rc::Rc;

/// One display's resident Toast window.
pub(crate) struct ToastWindow {
    window: Retained<NSPanel>,
    content: Retained<NSView>,
    root: Retained<CALayer>,
    display_id: DisplayId,
    display_frame: Rect,
    toasts: Rc<RefCell<ToastRegistry>>,
}

impl ToastWindow {
    /// Build the resident window for `display_frame`, apply the Toast policy
    /// and order it in as an empty transparent pane.
    pub(crate) fn new(
        marker: MainThreadMarker,
        display_id: DisplayId,
        display_frame: Rect,
        spec: ToastWindowPresentationSpec,
    ) -> Result<Self, String> {
        if display_frame.size.width <= 0.0 || display_frame.size.height <= 0.0 {
            return Err("the Toast display has an empty frame".into());
        }
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(marker),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setFloatingPanel(true);
        window.setHidesOnDeactivate(false);
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setWorksWhenModal(true);
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        window.setLevel(presentation::window_level(spec.window_level));
        window.setCollectionBehavior(presentation::behavior(spec.collection_behavior));
        window.setIgnoresMouseEvents(spec.ignores_mouse_events);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        let content = NSView::initWithFrame(NSView::alloc(marker), bounds);
        content.setWantsLayer(true);
        let root = content
            .layer()
            .ok_or_else(|| "the Toast window did not create a layer".to_string())?;
        place_layer(&root, bounds);
        window.setContentView(Some(&content));
        window.setFrame_display(crate::appkit::engine_rect_to_appkit(display_frame), false);
        // Resident from the moment it exists: no order-in latency on the first
        // hint, and no order-out churn afterwards.
        window.orderFrontRegardless();
        Ok(Self {
            window,
            content,
            root,
            display_id,
            display_frame,
            toasts: Rc::new(RefCell::new(ToastRegistry::new())),
        })
    }

    /// Play one Toast against this display's visible frame. The Toast resolves
    /// caller/level duration, computes its notification card frame according to
    /// `spec.position`, and plays a native frosted-glass card (with stacking
    /// for warnings/errors and in-place replacement for high-frequency info).
    pub(crate) fn play_toast(
        &mut self,
        visible_frame: Rect,
        text: &ToastText,
        spec: &ToastSpec,
    ) -> Result<(), String> {
        let resolved = resolved_for(spec, text);
        let shared = Rc::clone(&self.toasts);
        ToastRegistry::play_card(
            &shared,
            &self.content,
            visible_frame,
            self.display_frame,
            text,
            &resolved,
        )
    }

    /// Retract the in-flight Toast; the window stays resident and empty. A
    /// global pause, a display change and another display's newer Toast all
    /// use this.
    pub(crate) fn clear_toasts(&mut self) {
        self.toasts.borrow_mut().clear();
    }

    /// Advance every card's tick-driven lifetime to `now`.
    pub(crate) fn advance(&mut self, now: std::time::Instant) {
        self.toasts.borrow_mut().advance(now);
    }

    /// Earliest instant this window needs the next tick.
    pub(crate) fn next_deadline(&self, frame: std::time::Duration) -> Option<std::time::Instant> {
        self.toasts.borrow().next_deadline(frame)
    }

    pub(crate) fn active_toast_count(&self) -> usize {
        self.toasts.borrow().active_count()
    }

    /// Move the window to a display's new frame and keep it resident. A size
    /// change retires the in-flight Toast (its box was computed against the old
    /// visible frame); a pure move keeps it, because the Toast rectangle is
    /// expressed in engine coordinates.
    pub(crate) fn set_frame(&mut self, display_frame: Rect) -> Result<(), String> {
        if self.display_frame == display_frame {
            return Ok(());
        }
        if display_frame.size.width <= 0.0 || display_frame.size.height <= 0.0 {
            return Err("the Toast display has an empty frame".into());
        }
        let size_changed = self.display_frame.size != display_frame.size;
        self.display_frame = display_frame;
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        self.window
            .setFrame_display(crate::appkit::engine_rect_to_appkit(display_frame), false);
        self.content.setFrame(bounds);
        place_layer(&self.root, bounds);
        if size_changed {
            self.clear_toasts();
        }
        Ok(())
    }

    /// The facts the invariant checks read: level, the four collection bits,
    /// click-through and the in-flight count, all read back from AppKit.
    pub(crate) fn facts(&self) -> ToastWindowFacts {
        ToastWindowFacts::from_readback(
            self.display_id.clone(),
            self.window.windowNumber(),
            self.window.level(),
            self.window.collectionBehavior(),
            self.window.ignoresMouseEvents(),
            self.active_toast_count(),
            self.display_frame,
        )
    }

    /// A display left: order the window out. The daemon never does this at
    /// runtime except for a disconnected display.
    pub(crate) fn order_out(&self) {
        self.window.orderOut(None);
    }
}
