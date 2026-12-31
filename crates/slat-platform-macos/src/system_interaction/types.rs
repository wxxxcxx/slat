use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
use slat_platform_api::legacy::{Rect, WindowId};

#[derive(Debug, Clone, PartialEq)]
pub struct InteractionWindowAttributes {
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub ignores_mouse_events: bool,
    pub is_visible: bool,
    pub is_key_window: bool,
    pub is_main_window: bool,
    pub content_bounds: Rect,
    pub windowserver_is_onscreen: Option<bool>,
    pub nonactivating_panel: bool,
    pub accepts_first_mouse: bool,
    pub transient: bool,
    pub can_join_all_spaces: bool,
    pub ignores_cycle: bool,
    /// Pure-drawing transient layers (drag outlines); never clickable.
    pub decoration_layer_count: usize,
    /// Theoretical backing-store size of this full-screen surface.
    pub estimated_surface_bytes: u64,
}

pub(super) fn window_attributes(window: &NSWindow) -> InteractionWindowAttributes {
    let content_bounds = window.contentView().map_or_else(
        || Rect::new(0.0, 0.0, 0.0, 0.0),
        |content| {
            let bounds = content.bounds();
            Rect::new(
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            )
        },
    );
    let window_number = window.windowNumber();
    InteractionWindowAttributes {
        window_number,
        frame: crate::appkit::appkit_rect_to_engine(window.frame()),
        level: window.level(),
        ignores_mouse_events: window.ignoresMouseEvents(),
        is_visible: window.isVisible(),
        is_key_window: window.isKeyWindow(),
        is_main_window: window.isMainWindow(),
        content_bounds,
        windowserver_is_onscreen: (window_number > 0)
            .then(|| {
                crate::cg::window_by_id(WindowId(window_number as u32))
                    .ok()
                    .flatten()
                    .map(|window| window.is_on_screen)
            })
            .flatten(),
        nonactivating_panel: window
            .styleMask()
            .contains(NSWindowStyleMask::NonactivatingPanel),
        accepts_first_mouse: window
            .contentView()
            .is_some_and(|content| content.acceptsFirstMouse(None)),
        transient: window
            .collectionBehavior()
            .contains(NSWindowCollectionBehavior::Transient),
        can_join_all_spaces: window
            .collectionBehavior()
            .contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
        ignores_cycle: window
            .collectionBehavior()
            .contains(NSWindowCollectionBehavior::IgnoresCycle),
        decoration_layer_count: 0,
        estimated_surface_bytes: 0,
    }
}
