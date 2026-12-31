use crate::presentation;
use crate::presentation_specs::PresentationCollectionBehavior;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{NSBackingStoreType, NSColor, NSPanel, NSWindowLevel, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use slat_platform_api::legacy::Rect;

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

/// The engine-space → window-local → AppKit conversion for one panel.
///
/// Every member of every overlay panel reaches `place_layer` with a frame
/// produced here: a decoration, the Slot Drag Handle, and each Split Divider
/// strip. Engine rectangles are global top-left; AppKit layer frames are the
/// panel's bottom-left origin.
pub(crate) fn engine_layer_frame(engine_rect: Rect, display_frame: Rect) -> NSRect {
    let local = crate::input_shape::window_local_rect(engine_rect, display_frame);
    let appkit = crate::input_shape::appkit_layer_rect(local, display_frame.size.height);
    NSRect::new(
        NSPoint::new(appkit.origin.x, appkit.origin.y),
        NSSize::new(appkit.size.width, appkit.size.height),
    )
}

/// The collection behavior every Floating Overlay panel carries: transient,
/// cycle-ignoring, single-Space, and never full-screen auxiliary.
const OVERLAY_COLLECTION_BEHAVIOR: PresentationCollectionBehavior =
    PresentationCollectionBehavior {
        transient: true,
        ignores_cycle: true,
        can_join_all_spaces: false,
        full_screen_auxiliary: false,
    };

pub(crate) fn overlay_collection_behavior() -> objc2_app_kit::NSWindowCollectionBehavior {
    presentation::behavior(OVERLAY_COLLECTION_BEHAVIOR)
}

pub(crate) fn interaction_panel(
    marker: MainThreadMarker,
    level: NSWindowLevel,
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
