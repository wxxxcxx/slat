//! `AppKit` adapter for the Column Tabs bars.
//!
//! One borderless, non-activating `NSPanel` per (display, column). A panel covers
//! exactly the bar rectangle and nothing else, so:
//!
//! * a click on the bar lands on Spool's own view and never reaches whatever the
//!   bar covers — the bar floats outside the column's layout, so it may cover
//!   another window, a padding band, a gap, or a screen edge;
//! * a click anywhere else in the display is delivered to whatever is underneath,
//!   because no panel exists there;
//! * `NonactivatingPanel` plus `setBecomesKeyOnlyIfNeeded` keeps clicking Spool's
//!   chrome from activating Spool itself.
//!
//! The view draws the plan it was given and reports clicks by item identity, so
//! no `AppKit` value ever crosses into the ECS.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::{
    AnyThread, DefinedClass, Encode, Encoding, MainThreadMarker, MainThreadOnly, define_class,
    msg_send,
};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSCompositingOperation, NSEvent, NSImage,
    NSMainMenuWindowLevel, NSPanel, NSRunningApplication, NSToolTipTag, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::interaction::{BarCellState, BarInteraction};
use super::layout::BarRect;
use super::{TabsBarClick, TabsBarPlan, TabsBarScroll, TabsBarSurface};
use crate::util::Color;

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
    /// Which item the pointer is over and pressing. The plan owns the cells this
    /// state is interpreted through; this only stores the item indexes.
    interaction: RefCell<BarInteraction>,
    /// The tracking area that delivers moved/entered/exited events. It is
    /// replaced whenever the bar is resized, and dropped with the view.
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

/// What a tooltip owner answers with: an autoreleased `NSString`, or null for
/// "no tooltip here".
///
/// `NSViewToolTipOwner` returns an autoreleased object, and `define_class!` only
/// accepts an object return as `Retained<T>` under `#[unsafe(method_id(...))]`,
/// which promises a *+1* result instead. This transparent wrapper carries the
/// pointer without touching its ownership and reports the encoding `AppKit`
/// declares, `@`; a bare `*mut NSString` would have reported `^@`.
#[repr(transparent)]
struct AutoreleasedString(*mut NSString);

// SAFETY: `AutoreleasedString` is a transparent wrapper around one `id` — the
// type `@` encodes — and the pointer is either a live `NSString` or null.
unsafe impl Encode for AutoreleasedString {
    const ENCODING: Encoding = Encoding::Object;
}

/// One tick's expected tooltip registration for a bar.
///
/// The pure snapshot is part of the production path: `publish` renders exactly
/// these entries into `addToolTipRect:owner:userData:`. A test can therefore
/// assert enable/disable, geometry, and title replacement without pretending to
/// open an `AppKit` tooltip window on a worker thread.
#[derive(Clone, Debug, Default, PartialEq)]
struct TooltipRegistration {
    /// Visible rectangles in drawing order. Each entry carries the global icon
    /// index `BarStack::slot_at` returns, never a compact visible-cell ordinal.
    entries: Vec<(usize, BarRect)>,
    /// Titles aligned to the plan's full icon list. Hidden cells keep `None`, so
    /// a scrolled band can never shift title 7 onto title 14.
    titles: Vec<Option<String>>,
    enabled: bool,
}

impl TooltipRegistration {
    fn from_plan(plan: &TabsBarPlan) -> Self {
        if !plan.tooltip {
            return Self::default();
        }
        let entries = plan.stack().visible_slots();
        let mut titles = vec![None; plan.icons.len()];
        for (index, _) in &entries {
            if let Some(icon) = plan.icons.get(*index) {
                titles[*index] = Some(icon.title.trim().to_owned());
            }
        }
        Self {
            entries,
            titles,
            enabled: true,
        }
    }

    fn title_at(&self, plan: &TabsBarPlan, point: NSPoint) -> Option<&str> {
        if !self.enabled {
            return None;
        }
        let index = hit_slot(plan, flow_coordinate(plan, point))?;
        self.titles.get(index)?.as_deref()
    }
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

        /// The pointer entered the bar: the topmost visible cell under it gains
        /// the hover fill. Tracking is active always, so this arrives without
        /// Spool being the active application.
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.pointer_moved(self.local_point(event));
        }

        /// The pointer left the bar: the hover and any press are dropped, so a
        /// button released outside cannot select the item it started on.
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if self.ivars().interaction.borrow_mut().pointer_exited() {
                self.setNeedsDisplay(true);
            }
        }

        /// The pointer moved over the bar. Only the visible cells change, so
        /// moving over blank bar clears the hover instead of holding an icon.
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.pointer_moved(self.local_point(event));
        }

        /// A press marks the cell under the pointer, drawn with the pressed
        /// fill until the button is released or leaves the bar.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(plan) = self.current_plan() else {
                return;
            };
            let stack = plan.stack();
            let local = flow_coordinate(&plan, self.local_point(event));
            let changed = self
                .ivars()
                .interaction
                .borrow_mut()
                .pointer_pressed(&stack, local);
            if changed {
                self.setNeedsDisplay(true);
            }
        }

        /// A release clicks only the cell the press started on: a release on
        /// another cell, on blank bar, or after leaving the bar selects nothing.
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let Some(plan) = self.current_plan() else {
                return;
            };
            let stack = plan.stack();
            let local = flow_coordinate(&plan, self.local_point(event));
            let clicked = self
                .ivars()
                .interaction
                .borrow_mut()
                .pointer_released(&stack, local);
            self.setNeedsDisplay(true);
            let Some(index) = clicked else {
                return;
            };
            let Some(icon) = plan.icons.get(index) else {
                return;
            };
            // The item identity, not the index: the manager re-validates it
            // against the plan generation before anything is selected.
            self.ivars().clicks.borrow_mut().push(TabsBarClick {
                space: plan.space,
                column: plan.column,
                item: icon.item,
                generation: plan.generation,
            });
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let Some(plan) = self.ivars().plan.borrow().clone() else {
                return;
            };
            // The band has one flow axis: y for a `left`/`right` bar, x for a
            // `top`/`bottom` one. A gesture on the other axis is ignored rather
            // than reinterpreted, and the scroll never selects an item.
            let delta = if plan.position.is_vertical() {
                event.scrollingDeltaY()
            } else {
                event.scrollingDeltaX()
            };
            if delta == 0.0 || !delta.is_finite() {
                return;
            }
            self.ivars()
                .scrolls
                .borrow_mut()
                .push(TabsBarScroll {
                    space: plan.space,
                    column: plan.column,
                    delta,
                });
        }

        /// The hover tooltip: the title of the icon under the pointer.
        ///
        /// `AppKit` sends this to the tooltip's *owner*, which `publish` sets to
        /// this view, and it passes the tooltipped view, the tooltip tag, the
        /// pointer in this view's flipped coordinates, and the `userData`
        /// pointer registered with `addToolTipRect:owner:userData:`.
        ///
        /// The declared parameters are `NSViewToolTipOwner`'s:
        /// `- (NSString *)view:(NSView *)view stringForToolTip:(NSToolTipTag)tag
        ///   point:(NSPoint)point userData:(void *)data`. That is four arguments
        /// after `self` and `_cmd`, so a shorter Rust signature makes
        /// `define_class!` abort while the class is registered — on the first
        /// `TabsBarView::new`, before anything is drawn. Every parameter counts
        /// and every type counts: the selector's argument count is asserted by
        /// `objc2`, and its encodings are asserted by the tests below.
        ///
        /// Returns an autoreleased string, the ownership `AppKit` expects from a
        /// tooltip owner: the tooltip copies it while it shows. A null return is
        /// "no tooltip here".
        #[unsafe(method(view:stringForToolTip:point:userData:))]
        fn string_for_tool_tip(
            &self,
            _view: &NSView,
            _tag: NSToolTipTag,
            point: NSPoint,
            _user_data: *mut std::ffi::c_void,
        ) -> AutoreleasedString {
            let plan = self.ivars().plan.borrow();
            let Some(plan) = plan.as_ref() else {
                return AutoreleasedString(std::ptr::null_mut());
            };
            let registration = TooltipRegistration::from_plan(plan);
            let Some(title) = registration
                .title_at(plan, point)
                .filter(|title| !title.is_empty())
            else {
                return AutoreleasedString(std::ptr::null_mut());
            };
            AutoreleasedString(Retained::autorelease_return(NSString::from_str(title)))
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
            interaction: RefCell::new(BarInteraction::default()),
            tracking: RefCell::new(None),
        });
        unsafe {
            msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))]
        }
    }

    /// Adopts a new plan and re-registers the tooltip rectangles under it.
    ///
    /// The tooltip owner is this view itself, and `AppKit` stores that owner
    /// *unretained*: `addToolTipRect:owner:userData:` sends the owner no
    /// `retain`, so nothing here can over-release it and no reference cycle
    /// points back at the view. The other half of that contract is that the view
    /// must outlive the tooltips it registers — which holds by construction,
    /// because a view's tooltips belong to the view and `AppKit` drops them when
    /// the view is deallocated. The one strong reference to the view is the
    /// `PanelRecord` in the surface, and `present`/`remove`/`clear` either
    /// re-register through `&self` or drop that record, so no tooltip can
    /// outlive the view it names.
    fn publish(&self, plan: &TabsBarPlan) {
        *self.ivars().plan.borrow_mut() = Some(plan.clone());
        self.removeAllToolTips();
        let size = NSSize::new(plan.rect.width, plan.rect.height);
        self.setFrameSize(size);
        // The tooltip rectangles come from the same stack the drawing and the
        // click hit-test read, so a scrolled band cannot answer for an icon it
        // does not draw. With `tooltip = false` no rectangle is registered and
        // the owner answers nothing either, so hovering shows no title.
        let stack = plan.stack();
        let registration = TooltipRegistration::from_plan(plan);
        for (_, slot) in &registration.entries {
            let rect = NSRect::new(
                NSPoint::new(slot.x, slot.y),
                NSSize::new(slot.width, slot.height),
            );
            unsafe {
                self.addToolTipRect_owner_userData(rect, self, std::ptr::null_mut());
            }
        }
        // A republished plan can remove items or scroll cells out of the band.
        // The pointer state is checked against the new visible slots, so no
        // highlight survives the cell it belonged to.
        self.ivars().interaction.borrow_mut().reconcile(&stack);
        self.sync_tracking_area(size);
        self.setNeedsDisplay(true);
    }

    /// The plan this view last adopted.
    fn current_plan(&self) -> Option<TabsBarPlan> {
        self.ivars().plan.borrow().clone()
    }

    /// The pointer in this view's flipped, bar-local coordinates.
    fn local_point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    /// Records a pointer position and repaints when the hovered cell changed.
    fn pointer_moved(&self, point: NSPoint) {
        let Some(plan) = self.current_plan() else {
            return;
        };
        let stack = plan.stack();
        let local = flow_coordinate(&plan, point);
        let changed = self
            .ivars()
            .interaction
            .borrow_mut()
            .pointer_moved(&stack, local);
        if changed {
            self.setNeedsDisplay(true);
        }
    }

    /// Registers the one tracking area that reports pointer movement over the
    /// bar.
    ///
    /// The owner reference is unretained, like a tooltip owner's: `AppKit` keeps
    /// a view's tracking areas with the view, so the area cannot outlive the
    /// owner it names. The rectangle is the whole view, and the area is replaced
    /// whenever the bar is resized, which is the only time the view's bounds
    /// change.
    fn sync_tracking_area(&self, size: NSSize) {
        let mut tracking = self.ivars().tracking.borrow_mut();
        if let Some(previous) = tracking.take() {
            self.removeTrackingArea(&previous);
        }
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), size);
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                rect,
                tracking_area_options(),
                Some(self),
                None,
            )
        };
        self.addTrackingArea(&area);
        *tracking = Some(area);
    }

    fn draw_bar(&self) {
        let plan = self.ivars().plan.borrow().clone();
        let Some(plan) = plan else {
            return;
        };
        let bounds = self.bounds();
        let plate = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(bounds.size.width, bounds.size.height),
        );
        let radius = plan.corner_radius.max(0.0);
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(plate, radius, radius);
        ns_color(plan.background_color).setFill();
        path.fill();

        let interaction = *self.ivars().interaction.borrow();
        for (index, slot) in plan.stack().visible_slots() {
            let Some(icon) = plan.icons.get(index) else {
                continue;
            };
            // One cell fill per icon, chosen by the pure precedence rule:
            // pressed, then hovered, then the column's active item. The three
            // share the cell's own rounded geometry, so a fill can never change
            // where a cell is or what a click hits.
            let fill = match interaction.cell_state(index, icon.active) {
                BarCellState::Pressed => Some(plan.pressed_color),
                BarCellState::Hovered => Some(plan.hover_color),
                BarCellState::Active => Some(plan.active_color),
                BarCellState::Idle => None,
            };
            if let Some(fill) = fill {
                let highlight = NSRect::new(
                    NSPoint::new(slot.x + 1.0, slot.y + 1.0),
                    NSSize::new((slot.width - 2.0).max(1.0), (slot.height - 2.0).max(1.0)),
                );
                let inner = (radius - 1.0).max(0.0);
                let highlight_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    highlight, inner, inner,
                );
                ns_color(fill).setFill();
                highlight_path.fill();
            }
            // `icon_padding` is the room kept on each side across the bar's
            // thickness. Validation guarantees the icon still fits; the
            // `max(0.0)` keeps a hand-built plan from drawing a negative rect.
            let cell_edge = slot.height.min(slot.width);
            let available = (cell_edge - 2.0 * plan.icon_padding).max(0.0);
            let edge = available.min(plan.icon_size);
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
                ns_color(Color::rgba(1.0, 1.0, 1.0, 0.45)).setFill();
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
    // The bar panel is non-activating and Spool is an accessory application, so
    // hovering it normally leaves the application inactive. AppKit suppresses
    // window tooltips in that state by default; without this opt-in the tooltip
    // rectangles can be registered and still never show a bubble. Pointer
    // tracking already opts into ActiveAlways for the same reason.
    window.setAllowsToolTipsWhenApplicationIsInactive(true);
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

/// The tracking options one bar uses.
///
/// - `MouseMoved` is what lets a pointer move update the hover at all.
/// - `MouseEnteredAndExited` reports the pointer crossing the bar's edge, which
///   is the one event that can cancel a press before release.
/// - `ActiveAlways` keeps that tracking alive while Spool is not the active
///   application: the panel is non-activating, so `ActiveInKeyWindow` would
///   silently disable every hover on the bar's own windows.
/// - `EnabledDuringMouseDrag` keeps the exit event coming when a press drags out
///   of the bar, so a button released outside cannot select the item it started
///   on.
fn tracking_area_options() -> NSTrackingAreaOptions {
    NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::EnabledDuringMouseDrag
}

/// The `AppKit` color for one configured RGBA value.
///
/// The configured value is already an `sRGB` component quadruple, so this is a
/// conversion and never a color-space decision.
fn ns_color(color: Color) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(color.r, color.g, color.b, color.a)
}

/// Resolves a bar-local pointer through the exact stack arithmetic used for
/// drawing and tooltip rectangles.
fn hit_slot(plan: &TabsBarPlan, local: f64) -> Option<usize> {
    plan.stack().slot_at(local)
}

/// The pointer's coordinate on the bar's own flow axis.
///
/// A `left`/`right` bar stacks its icons down the y axis, so a click is resolved by
/// y; a `top`/`bottom` bar stacks them across x, so the same click is resolved by
/// x. One function keeps the click path, the tooltip path and the drawing in
/// agreement about which axis matters.
fn flow_coordinate(plan: &TabsBarPlan, point: NSPoint) -> f64 {
    if plan.position.is_vertical() {
        point.y
    } else {
        point.x
    }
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
    use objc2::{ClassType, sel};

    use objc2_foundation::NSPoint;

    use super::{
        BarRect, TabsBarPlan, TabsBarView, TooltipRegistration, appkit_y, flow_coordinate,
        hit_slot, tracking_area_options,
    };

    /// Compares one bar coordinate with its exact expected value without a raw
    /// float comparison.
    fn assert_same(actual: f64, expected: f64, message: &str) {
        assert!(
            (actual - expected).abs() < f64::EPSILON,
            "{message}: {actual} != {expected}"
        );
    }
    use crate::ecs::tabs_bar::TabsBarIcon;
    use crate::ecs::tabs_bar::layout::BarStack;
    use crate::util::Color;

    fn centered_plan() -> TabsBarPlan {
        TabsBarPlan {
            display_id: 1,
            space: 2,
            column: crate::ecs::layout::ColumnId(3),
            generation: 4,
            rect: BarRect::new(10.0, 20.0, 28.0, 400.0),
            position: crate::config::column_tabs::TabsBarPosition::Left,
            icon_size: 16.0,
            icon_padding: 2.0,
            spacing: 0.0,
            corner_radius: 6.0,
            background_color: Color::from_u8(0x0F, 0x0F, 0x0F, 0x8C),
            active_color: Color::from_u8(0xFF, 0xFF, 0xFF, 0x38),
            hover_color: Color::from_u8(0xFF, 0xFF, 0xFF, 0x24),
            pressed_color: Color::from_u8(0xFF, 0xFF, 0xFF, 0x40),
            tooltip: true,
            scroll: 0.0,
            icons: (0..2)
                .map(|index| TabsBarIcon {
                    item: crate::ecs::layout::StackItemId(index),
                    window: 10 + i32::try_from(index).expect("two fixture icons"),
                    pid: 1,
                    bundle_id: "test".into(),
                    title: format!("Window {index}"),
                    active: index == 0,
                })
                .collect(),
        }
    }

    /// Registration is disabled cleanly and otherwise follows the visible cells.
    #[test]
    fn tooltip_registration_covers_switch_visibility_and_geometry() {
        let plan = centered_plan();
        let enabled = TooltipRegistration::from_plan(&plan);
        assert!(enabled.enabled);
        assert_eq!(
            enabled.entries,
            plan.stack().visible_slots(),
            "one registered rectangle per visible icon, carrying its global index"
        );
        assert_eq!(
            enabled.titles,
            vec![Some("Window 0".to_owned()), Some("Window 1".to_owned())]
        );
        let first = plan.stack().visible_slots()[0].1;
        let second = plan.stack().visible_slots()[1].1;
        assert_eq!(
            enabled.title_at(
                &plan,
                NSPoint::new(first.x + first.width / 2.0, first.y + first.height / 2.0)
            ),
            Some("Window 0")
        );
        assert_eq!(
            enabled.title_at(
                &plan,
                NSPoint::new(
                    second.x + second.width / 2.0,
                    second.y + second.height / 2.0
                )
            ),
            Some("Window 1")
        );

        let disabled = TabsBarPlan {
            tooltip: false,
            ..plan
        };
        assert_eq!(
            TooltipRegistration::from_plan(&disabled),
            TooltipRegistration::default(),
            "tooltip = false must register no rectangle and answer no title"
        );
    }

    /// A scrolled plan keeps tooltip titles matched to the stack's global icon
    /// indexes, not to a compact list of only the visible cells.
    #[test]
    fn tooltip_registration_keeps_global_indices_for_a_scrolled_band() {
        let plan = centered_plan();
        let overflowing = TabsBarPlan {
            icons: (0..30)
                .map(|index| TabsBarIcon {
                    title: format!("Window {index}"),
                    ..plan.icons[0].clone()
                })
                .collect(),
            ..plan
        };
        let scrolled = TabsBarPlan {
            // Thirty 20pt cells overflow the 400pt band; the maximum scroll
            // hides the leading cells and moves the visible tooltip window.
            scroll: 200.0,
            ..overflowing
        };
        let registration = TooltipRegistration::from_plan(&scrolled);
        assert_eq!(
            registration.entries,
            scrolled.stack().visible_slots(),
            "only visible cells keep tooltip rectangles"
        );
        let slot = registration.entries[0];
        assert_eq!(slot.0, 7);
        assert_eq!(
            registration.title_at(
                &scrolled,
                NSPoint::new(
                    slot.1.x + slot.1.width / 2.0,
                    slot.1.y + slot.1.height / 2.0,
                )
            ),
            Some("Window 7"),
            "the global index must not select a later icon's title"
        );
        assert_eq!(registration.titles[6], None);
        assert_eq!(registration.titles[7].as_deref(), Some("Window 7"));
    }

    /// Republishing replaces both title text and an empty title at the same slot.
    #[test]
    fn tooltip_registration_replaces_titles_on_plan_rebuild() {
        let plan = centered_plan();
        let second = plan.stack().visible_slots()[1].1;
        let retitled = TabsBarPlan {
            icons: vec![
                TabsBarIcon {
                    title: "  Orca  ".into(),
                    window: 30,
                    ..plan.icons[0].clone()
                },
                TabsBarIcon {
                    title: "Telegram".into(),
                    window: 40,
                    ..plan.icons[1].clone()
                },
            ],
            ..plan
        };
        let rebuild = TooltipRegistration::from_plan(&retitled);
        assert_eq!(
            rebuild.titles,
            vec![Some("Orca".to_owned()), Some("Telegram".to_owned())]
        );
        let second_center = NSPoint::new(
            second.x + second.width / 2.0,
            second.y + second.height / 2.0,
        );
        assert_eq!(
            rebuild.title_at(&retitled, second_center),
            Some("Telegram"),
            "the rebuilt plan replaces the old second title"
        );

        let untitled = TabsBarPlan {
            icons: retitled
                .icons
                .iter()
                .cloned()
                .map(|mut icon| {
                    icon.title.clear();
                    icon
                })
                .collect(),
            ..retitled
        };
        let empty = TooltipRegistration::from_plan(&untitled);
        assert_eq!(
            empty.title_at(&untitled, second_center),
            Some(""),
            "an empty rebuilt title cannot fall through to a stale one"
        );
    }

    #[test]
    fn centered_stack_hit_testing_ignores_the_equal_outer_gaps() {
        let plan = centered_plan();
        let slots = BarStack::new(
            plan.rect.local(),
            plan.orientation(),
            plan.icons.len(),
            plan.spacing,
            plan.scroll,
        )
        .visible_slots();
        assert!(
            (slots[0].1.y - 172.0).abs() < f64::EPSILON,
            "a two-icon group centers inside a 400pt bar"
        );
        assert_eq!(hit_slot(&plan, 0.0), None);
        assert_eq!(hit_slot(&plan, 171.9), None);
        assert_eq!(hit_slot(&plan, 172.0), Some(0));
        assert_eq!(hit_slot(&plan, 199.9), Some(0));
        assert_eq!(hit_slot(&plan, 200.0), Some(1));
        assert_eq!(hit_slot(&plan, 227.9), Some(1));
        assert_eq!(hit_slot(&plan, 228.0), None);
    }

    /// A `top`/`bottom` bar stacks its icons across x, so the pointer's x — not
    /// its y — is what the hit test reads.
    #[test]
    fn a_horizontal_bar_hit_tests_the_pointer_x_and_ignores_the_pointer_y() {
        let mut plan = centered_plan();
        plan.position = crate::config::column_tabs::TabsBarPosition::Top;
        plan.rect = BarRect::new(10.0, 20.0, 400.0, 28.0);
        let slots = plan.stack().visible_slots();
        assert_eq!(slots.len(), 2);
        assert!(
            (slots[0].1.x - 172.0).abs() < f64::EPSILON,
            "a two-icon group centers across a 400pt bar"
        );
        // Any y inside the short band hits the same icon; only x picks it.
        assert_same(
            flow_coordinate(&plan, NSPoint::new(200.0, 34.0)),
            200.0,
            "the flow coordinate is x for a horizontal bar",
        );
        assert_eq!(hit_slot(&plan, 200.0), Some(1));
        assert_eq!(hit_slot(&plan, 172.0), Some(0));
        assert_eq!(hit_slot(&plan, 228.0), None);
        // The same numbers on a vertical bar read y instead.
        let vertical = centered_plan();
        assert_same(
            flow_coordinate(&vertical, NSPoint::new(200.0, 34.0)),
            34.0,
            "the flow coordinate is y for a vertical bar",
        );
    }

    #[test]
    fn a_single_display_maps_top_left_to_appkit_bottom_left() {
        // Anchored at the bottom of a 1000pt union, a 28pt bar whose top edge is
        // 900pt from the union top starts at y = 72 in AppKit coordinates.
        assert!((appkit_y(900.0, 28.0, 1_000.0) - 72.0).abs() < f64::EPSILON);
        assert!((appkit_y(0.0, 28.0, 1_000.0) - 972.0).abs() < f64::EPSILON);
    }

    /// The tooltip owner method's shape, checked against `AppKit`'s declaration
    /// instead of against a running window server.
    ///
    /// `NSViewToolTipOwner` declares `- (NSString *)view:(NSView *)view
    /// stringForToolTip:(NSToolTipTag)tag point:(NSPoint)point
    /// userData:(void *)data`, so the selector takes four arguments after
    /// `self` and `_cmd`. A Rust signature with one parameter too few aborts
    /// `define_class!` while the class is registered — on a real machine that
    /// happened inside the first `TabsBarView::new`, before any bar was drawn.
    ///
    /// Registering the class here fails at `cargo test` instead, with no window
    /// server, no display and no panel. `objc2` verifies a declared method's
    /// argument count itself, but it only verifies the *types* of a method that
    /// the superclass also implements, and `NSView` does not implement this
    /// tooltip owner method, so the encodings are asserted here.
    ///
    /// Creating a real `TabsBarView` cannot be tested: `AppKit` classes are
    /// main-thread only, and libtest runs every test on a worker thread — even
    /// with `--test-threads=1` — where `MainThreadMarker` does not exist.
    #[test]
    fn the_tooltip_owner_method_matches_the_appkit_declaration() {
        // Registration itself is half the check: `define_class!` asserts each
        // declared method's argument count against its selector's colons.
        let class = <TabsBarView as ClassType>::class();
        let selector = sel!(view:stringForToolTip:point:userData:);
        let method = class
            .instance_method(selector)
            .expect("the view must implement the tooltip owner method");

        assert_eq!(
            method.arguments_count(),
            6,
            "-[{selector}] takes self, _cmd and four declared parameters"
        );

        let arguments = (0..method.arguments_count())
            .map(|index| {
                method
                    .argument_type(index)
                    .unwrap_or_else(|| panic!("argument {index} must have a type"))
                    .to_str()
                    .expect("method type encodings are ASCII")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            arguments,
            ["@", ":", "@", "q", "{CGPoint=dd}", "^v"],
            "the arguments must encode as the tooltipped view, the tag, the point and the user data"
        );
        assert_eq!(
            method
                .return_type()
                .to_str()
                .expect("method type encodings are ASCII"),
            "@",
            "a tooltip owner answers with an autoreleased NSString"
        );
    }

    /// The pointer selectors and their `AppKit` responder shape.
    ///
    /// Registering the class already asserts each selector's argument count.
    /// `NSResponder`/`NSView` declare some of these, so the encodings are
    /// asserted here as well: every one takes exactly one `NSEvent` and returns
    /// nothing. A wrong return type would abort `define_class!` on the first
    /// real view, which a headless test run cannot construct.
    #[test]
    fn the_pointer_selectors_match_the_appkit_responder_shape() {
        let class = <TabsBarView as ClassType>::class();
        for selector in [
            sel!(mouseMoved:),
            sel!(mouseEntered:),
            sel!(mouseExited:),
            sel!(mouseDown:),
            sel!(mouseUp:),
        ] {
            let method = class
                .instance_method(selector)
                .unwrap_or_else(|| panic!("the view must implement -[{selector}]"));
            assert_eq!(
                method.arguments_count(),
                3,
                "-[{selector}] takes self, _cmd and one NSEvent"
            );
            let arguments = (0..method.arguments_count())
                .map(|index| {
                    method
                        .argument_type(index)
                        .unwrap_or_else(|| panic!("argument {index} must have a type"))
                        .to_str()
                        .expect("method type encodings are ASCII")
                        .to_owned()
                })
                .collect::<Vec<_>>();
            assert_eq!(arguments, ["@", ":", "@"], "-[{selector}] arguments");
            assert_eq!(
                method
                    .return_type()
                    .to_str()
                    .expect("method type encodings are ASCII"),
                "v",
                "-[{selector}] returns nothing"
            );
        }
    }

    /// The first click must land on the bar without activating Spool, and the
    /// tracking area must stay live independently of the key window.
    #[test]
    fn the_bar_accepts_the_first_mouse_with_always_active_tracking() {
        let class = <TabsBarView as ClassType>::class();
        let selector = sel!(acceptsFirstMouse:);
        let method = class
            .instance_method(selector)
            .expect("the view must accept the first mouse");
        assert_eq!(method.arguments_count(), 3);
        let first_click_argument = method
            .argument_type(2)
            .expect("the first-click event must have a type");
        assert_eq!(
            first_click_argument.to_str().ok(),
            Some("@"),
            "-[acceptsFirstMouse:] takes the NSEvent that would be the first click"
        );

        let options = tracking_area_options();
        assert!(
            options.contains(objc2_app_kit::NSTrackingAreaOptions::MouseMoved),
            "pointer movement has to reach the view"
        );
        assert!(
            options.contains(objc2_app_kit::NSTrackingAreaOptions::MouseEnteredAndExited),
            "entering and leaving the bar are the events that start and end a press"
        );
        assert!(
            options.contains(objc2_app_kit::NSTrackingAreaOptions::ActiveAlways),
            "a non-activating panel is never the key window, so the tracking must not require it"
        );
        assert!(
            options.contains(objc2_app_kit::NSTrackingAreaOptions::EnabledDuringMouseDrag),
            "a press dragged out of the bar must still report the exit"
        );
    }

    /// The hit test a pointer event uses is the plan's own stack, so the view
    /// and the pure interaction state cannot disagree about which item is under
    /// the pointer.
    #[test]
    fn the_pointer_hit_test_reads_the_same_stack_the_drawing_does() {
        let plan = centered_plan();
        let stack = plan.stack();
        for (index, slot) in stack.visible_slots() {
            let center = flow_coordinate(
                &plan,
                NSPoint::new(slot.x + slot.width / 2.0, slot.y + slot.height / 2.0),
            );
            assert_eq!(hit_slot(&plan, center), Some(index));
        }
        assert_eq!(
            hit_slot(&plan, 0.0),
            None,
            "the blank space above a centered group is nobody's cell"
        );
    }
}
