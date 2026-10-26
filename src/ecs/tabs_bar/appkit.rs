//! `AppKit` adapter for the Column Tabs bars.
//!
//! One borderless, non-activating `NSPanel` per (display, column). A panel covers
//! exactly the bar rectangle and nothing else, so:
//!
//! * a click on the bar lands on Spool's own view and never reaches the window
//!   behind it — the bar is outside the window viewport, not an overlay on top of
//!   it;
//! * a click anywhere else in the display is delivered to the window underneath,
//!   because no panel exists there;
//! * `NonactivatingPanel` plus `setBecomesKeyOnlyIfNeeded` keeps clicking Spool's
//!   chrome from activating Spool itself.
//!
//! The view draws the plan it was given and reports clicks by item identity, so
//! no `AppKit` value ever crosses into the ECS.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSCompositingOperation, NSEvent, NSImage,
    NSMainMenuWindowLevel, NSPanel, NSRunningApplication, NSView, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::layout::{BarRect, icon_slots, slot_at};
use super::{TabsBarClick, TabsBarPlan, TabsBarScroll, TabsBarSurface};

/// The panels one Spool process runs, keyed by display and column.
pub(crate) struct AppKitTabsBarSurface {
    mtm: MainThreadMarker,
    /// Every live bar: `(display_id, column)` to its panel and view.
    panels: HashMap<(u32, u64), PanelRecord>,
}

struct PanelRecord {
    window: Retained<NSPanel>,
    view: Retained<TabsBarView>,
}

impl AppKitTabsBarSurface {
    pub(crate) fn new(mtm: MainThreadMarker) -> Self {
        Self {
            mtm,
            panels: HashMap::new(),
        }
    }

    /// Creates the panel for one plan when its display and column have none.
    fn ensure_panel(&mut self, plan: &TabsBarPlan) -> &mut PanelRecord {
        let key = (plan.display_id, plan.column.0);
        if !self.panels.contains_key(&key) {
            let view = TabsBarView::new(self.mtm);
            let window = make_panel(self.mtm, &view, plan.rect);
            self.panels.insert(key, PanelRecord { window, view });
        }
        self.panels
            .get_mut(&key)
            .expect("the panel for this key was just inserted")
    }

    /// Closes and forgets one bar.
    fn remove(&mut self, key: (u32, u64)) {
        if let Some(record) = self.panels.remove(&key) {
            record.window.orderOut(None);
            record.window.close();
        }
    }
}

impl TabsBarSurface for AppKitTabsBarSurface {
    fn present(&mut self, plans: &[TabsBarPlan]) {
        let wanted = plans
            .iter()
            .map(|plan| (plan.display_id, plan.column.0))
            .collect::<Vec<_>>();
        let stale = self
            .panels
            .keys()
            .filter(|key| !wanted.contains(key))
            .copied()
            .collect::<Vec<_>>();
        for key in stale {
            self.remove(key);
        }
        for plan in plans {
            let record = self.ensure_panel(plan);
            set_panel_frame(&record.window, plan.rect);
            record.view.publish(plan);
            record.window.orderFrontRegardless();
        }
    }

    fn clear(&mut self) {
        for (_, record) in self.panels.drain() {
            record.window.orderOut(None);
            record.window.close();
        }
    }

    fn take_clicks(&mut self) -> Vec<TabsBarClick> {
        let mut clicks = Vec::new();
        for record in self.panels.values() {
            clicks.append(&mut record.view.ivars().clicks.borrow_mut());
        }
        clicks
    }

    fn take_scrolls(&mut self) -> Vec<TabsBarScroll> {
        let mut scrolls = Vec::new();
        for record in self.panels.values() {
            scrolls.append(&mut record.view.ivars().scrolls.borrow_mut());
        }
        scrolls
    }
}

#[derive(Debug)]
struct TabsBarViewIvars {
    /// The plan this view draws. The view never decides state of its own.
    plan: RefCell<Option<TabsBarPlan>>,
    /// Clicks the selectors translated, drained by the surface.
    clicks: RefCell<Vec<TabsBarClick>>,
    /// Scroll samples the selectors translated, drained by the surface.
    scrolls: RefCell<Vec<TabsBarScroll>>,
    /// Bundle identity to application icon, resolved lazily.
    icons: RefCell<HashMap<String, Retained<NSImage>>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "SpoolColumnTabsBarView"]
    #[ivars = TabsBarViewIvars]
    #[derive(Debug)]
    struct TabsBarView;

    impl TabsBarView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            self.draw_bar();
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// Accept the first click without bringing Spool to the front: the bar
        /// is a control for another application's window, so activating Spool
        /// here would steal focus from what the click is about to focus.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            self.push_click(point.x);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let Some(plan) = self.ivars().plan.borrow().clone() else {
                return;
            };
            let delta = if event.scrollingDeltaX().abs() > event.scrollingDeltaY().abs() {
                event.scrollingDeltaX()
            } else {
                event.scrollingDeltaY()
            };
            if delta == 0.0 {
                return;
            }
            self.ivars()
                .scrolls
                .borrow_mut()
                .push(TabsBarScroll {
                    space: plan.space,
                    delta,
                });
        }

        /// The hover tooltip: the title of the icon under the pointer.
        ///
        /// Answers an autoreleased string, the ownership `AppKit` expects from a
        /// tooltip owner: the tooltip view copies it while it shows.
        #[unsafe(method(view:stringForToolTip:point:userData:))]
        fn string_for_tool_tip(
            &self,
            _view: &NSView,
            point: NSPoint,
            _user_data: *mut std::ffi::c_void,
        ) -> *mut NSString {
            let plan = self.ivars().plan.borrow();
            let title = plan
                .as_ref()
                .and_then(|plan| slot_at(point.x, plan.rect, plan.icons.len()).map(|i| (plan, i)))
                .and_then(|(plan, index)| plan.icons.get(index))
                .map(|icon| icon.title.trim().to_owned());
            let Some(title) = title.filter(|title| !title.is_empty()) else {
                return std::ptr::null_mut();
            };
            Retained::autorelease_return(NSString::from_str(&title))
        }
    }
);

impl TabsBarView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        let this = this.set_ivars(TabsBarViewIvars {
            plan: RefCell::new(None),
            clicks: RefCell::new(Vec::new()),
            scrolls: RefCell::new(Vec::new()),
            icons: RefCell::new(HashMap::new()),
        });
        unsafe {
            msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))]
        }
    }

    /// Adopts a new plan and re-registers the tooltip rectangles under it.
    fn publish(&self, plan: &TabsBarPlan) {
        *self.ivars().plan.borrow_mut() = Some(plan.clone());
        self.removeAllToolTips();
        let size = NSSize::new(plan.rect.width, plan.rect.height);
        self.setFrameSize(size);
        let local = BarRect::new(0.0, 0.0, plan.rect.width, plan.rect.height);
        for slot in icon_slots(local, plan.icons.len()) {
            let rect = NSRect::new(
                NSPoint::new(slot.x, slot.y),
                NSSize::new(slot.width, slot.height),
            );
            unsafe {
                self.addToolTipRect_owner_userData(rect, self, std::ptr::null_mut());
            }
        }
        self.setNeedsDisplay(true);
    }

    /// Records the item under a bar-local x coordinate, in the current plan's
    /// own identity terms.
    fn push_click(&self, local_x: f64) {
        let plan = self.ivars().plan.borrow().clone();
        let Some(plan) = plan else {
            return;
        };
        let Some(index) = slot_at(local_x, plan.rect, plan.icons.len()) else {
            return;
        };
        let Some(icon) = plan.icons.get(index) else {
            return;
        };
        self.ivars().clicks.borrow_mut().push(TabsBarClick {
            space: plan.space,
            column: plan.column,
            item: icon.item,
            generation: plan.generation,
        });
    }

    fn draw_bar(&self) {
        let plan = self.ivars().plan.borrow().clone();
        let Some(plan) = plan else {
            return;
        };
        let bounds = self.bounds();
        // A light translucent plate so the bar reads as Spool's chrome over
        // whatever wallpaper is behind it, without hiding it.
        let plate = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(bounds.size.width, bounds.size.height),
        );
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(plate, 6.0, 6.0);
        let background = NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.08, 0.09, 0.55);
        let _ = &path;
        background.setFill();
        path.fill();

        let local = BarRect::new(0.0, 0.0, plan.rect.width, plan.rect.height);
        for (index, slot) in icon_slots(local, plan.icons.len()).into_iter().enumerate() {
            let Some(icon) = plan.icons.get(index) else {
                continue;
            };
            if icon.active {
                let highlight = NSRect::new(
                    NSPoint::new(slot.x + 1.0, 1.0),
                    NSSize::new((slot.width - 2.0).max(1.0), (slot.height - 2.0).max(1.0)),
                );
                let active_path =
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(highlight, 5.0, 5.0);
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.22).setFill();
                active_path.fill();
            }
            let edge = slot.height.min(slot.width).min(plan.icon_size);
            if edge < 1.0 {
                continue;
            }
            let image_rect = NSRect::new(
                NSPoint::new(
                    slot.x + (slot.width - edge) / 2.0,
                    slot.y + (slot.height - edge) / 2.0,
                ),
                NSSize::new(edge, edge),
            );
            if let Some(image) = self.icon(&icon.bundle_id, icon.pid) {
                draw_image(&image, image_rect, 1.0);
            } else {
                // An application without a resolvable icon still gets a mark, so
                // the item stays clickable and its position stays visible.
                let dot = NSBezierPath::bezierPathWithOvalInRect(image_rect);
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.45).setFill();
                dot.fill();
            }
        }
    }

    /// The application icon for one bundle, resolved once and shared.
    fn icon(&self, bundle_id: &str, pid: i32) -> Option<Retained<NSImage>> {
        if bundle_id.is_empty() && pid <= 0 {
            return None;
        }
        if let Some(icon) = self.ivars().icons.borrow().get(bundle_id) {
            return Some(icon.clone());
        }
        let icon = if bundle_id.is_empty() {
            NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.icon()
        } else {
            let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(
                &NSString::from_str(bundle_id),
            );
            apps.firstObject()?.icon()
        }?;
        self.ivars()
            .icons
            .borrow_mut()
            .insert(bundle_id.to_owned(), icon.clone());
        Some(icon)
    }
}

/// A borderless, non-activating panel that covers exactly one bar.
fn make_panel(mtm: MainThreadMarker, view: &TabsBarView, rect: BarRect) -> Retained<NSPanel> {
    let frame = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(rect.width.max(1.0), rect.height.max(1.0)),
    );
    let window: Retained<NSPanel> = unsafe {
        msg_send![
            NSPanel::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setHidesOnDeactivate(false);
    window.setMovableByWindowBackground(false);
    window.setAcceptsMouseMovedEvents(true);
    window.setFloatingPanel(true);
    window.setBecomesKeyOnlyIfNeeded(true);
    window.setIgnoresMouseEvents(false);
    // Above ordinary windows, below the Bar's own band so the two never fight
    // over the same pixels.
    window.setLevel(NSMainMenuWindowLevel - 1);
    window.setCollectionBehavior(panel_collection_behavior());
    window.setContentView(Some(view));
    unsafe { window.setReleasedWhenClosed(true) };
    window
}

/// Where a bar panel may appear.
///
/// `Transient` keeps it out of Mission Control and App Exposé: the overview draws
/// its own Space thumbnails over the whole display and a bar floating above them
/// would be a control the user can see but cannot use. `FullScreenAuxiliary`
/// leaves it visible beside a native fullscreen window on another Space, which is
/// simply not shown while that Space is not the visible one.
fn panel_collection_behavior() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::Transient
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::IgnoresCycle
}

/// Moves and resizes a panel to a bar rectangle.
///
/// `AppKit` window frames are bottom-left origin and y-up; the bar rectangles are
/// top-left origin and y-down. A bar's own panel is only ever placed, never
/// animated, so a single conversion is enough — and it happens after the old
/// position has already been replaced, so no click can land on an old bar.
fn set_panel_frame(window: &NSPanel, rect: BarRect) {
    let height = rect.height.max(1.0);
    let frame = NSRect::new(
        NSPoint::new(rect.x, screen_y_to_appkit(rect.y, height)),
        NSSize::new(rect.width.max(1.0), height),
    );
    window.setFrame_display(frame, true);
}

/// Converts a top-left (y-down) global y and a height into an `AppKit`
/// bottom-left (y-up) window origin.
///
/// The two coordinate systems share one vertical axis: `AppKit` measures from the
/// bottom of the primary display, which is the top of the union of all displays
/// only when a single display exists. The surface therefore asks `NSScreen` for
/// the union height instead of assuming it.
fn screen_y_to_appkit(top_y: f64, height: f64) -> f64 {
    appkit_y(top_y, height, union_screen_height())
}

/// The conversion itself, with the union height supplied.
fn appkit_y(top_y: f64, height: f64, union_height: f64) -> f64 {
    union_height - (top_y + height)
}

/// The height of the union of every screen, in points.
fn union_screen_height() -> f64 {
    let screens = objc2_app_kit::NSScreen::screens(MainThreadMarker::new().expect("main thread"));
    screens
        .iter()
        .map(|screen| {
            let frame = screen.frame();
            frame.origin.y + frame.size.height
        })
        .fold(0.0_f64, f64::max)
}

fn draw_image(image: &NSImage, rect: NSRect, opacity: f64) {
    image.drawInRect_fromRect_operation_fraction(
        rect,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
        NSCompositingOperation::SourceOver,
        opacity,
    );
}

#[cfg(test)]
mod tests {
    use super::appkit_y;

    #[test]
    fn a_single_display_maps_top_left_to_appkit_bottom_left() {
        // Anchored at the bottom of a 1000pt union, a 28pt bar whose top edge is
        // 900pt from the union top starts at y = 72 in AppKit coordinates.
        assert!((appkit_y(900.0, 28.0, 1_000.0) - 72.0).abs() < f64::EPSILON);
        assert!((appkit_y(0.0, 28.0, 1_000.0) - 972.0).abs() < f64::EPSILON);
    }
}
