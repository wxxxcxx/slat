//! Native macOS Liquid Glass (`NSGlassEffectView` on macOS 26+, falling back to
//! `NSVisualEffectView` on older macOS) notification-style Toast card with
//! crisp border, soft shadow, SF Symbol semantic badge, and title/detail text.

use crate::overlay::without_implicit_animations;
use crate::presentation;
use crate::presentation_specs::{
    BackdropPaint, TOAST_DETAIL_FONT_SIZE, TOAST_ICON_BADGE_SIZE, TOAST_ICON_TEXT_GAP,
    TOAST_SHADOW_COLOR, TOAST_TITLE_FONT_SIZE, ToastPresentationSpec,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
use objc2_app_kit::{
    NSColor, NSFont, NSImage, NSImageScaling, NSImageView, NSTextField, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;
use slat_platform_api::legacy::{ToastLevel, ToastText};

fn level_symbol_name(level: ToastLevel) -> &'static str {
    match level {
        ToastLevel::Info => "info.circle.fill",
        ToastLevel::Success => "checkmark.circle.fill",
        ToastLevel::Warning => "exclamationmark.triangle.fill",
        ToastLevel::Error => "xmark.circle.fill",
    }
}

/// One built native notification card. Its lifetime is sampled per tick by
/// `ToastRegistry::advance`.
pub(super) struct ToastCard {
    pub(super) container: Retained<NSView>,
    pub(super) layer: Retained<CALayer>,
}

/// Build one native Liquid Glass notification card on the AppKit main thread.
pub(super) fn build_toast_card(
    marker: MainThreadMarker,
    frame: NSRect,
    text: &ToastText,
    spec: &ToastPresentationSpec,
) -> Result<ToastCard, String> {
    let local_bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);

    // Outer container owns the rounded perimeter border, soft drop shadow, and
    // hosts the Core Animation lifetime group.
    let container = NSView::initWithFrame(NSView::alloc(marker), frame);
    container.setWantsLayer(true);
    let container_layer = container
        .layer()
        .ok_or_else(|| "the Toast card container did not create a layer".to_string())?;

    let content_view = build_card_content(marker, local_bounds, text, spec);
    let glass_view =
        build_glass_background(marker, local_bounds, spec.corner_radius, &content_view);
    container.addSubview(&glass_view);

    without_implicit_animations(|| {
        container_layer.setCornerRadius(spec.corner_radius);
        let stroke_width = spec.stroke.width.max(0.0);
        if stroke_width > 0.0 {
            let stroke_color = presentation::backdrop_color(BackdropPaint {
                color: spec.stroke.color,
                alpha: 1.0,
            })
            .CGColor();
            container_layer.setBorderWidth(stroke_width);
            container_layer.setBorderColor(Some(&stroke_color));
        } else {
            let border = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.22).CGColor();
            container_layer.setBorderWidth(1.0);
            container_layer.setBorderColor(Some(&border));
        }
        container_layer.setShadowColor(Some(
            &presentation::backdrop_color(BackdropPaint {
                color: TOAST_SHADOW_COLOR,
                alpha: 1.0,
            })
            .CGColor(),
        ));
        container_layer.setShadowOpacity(if spec.shadow.enabled {
            spec.shadow.opacity as f32
        } else {
            0.0
        });
        container_layer.setShadowRadius(spec.shadow.radius);
        container_layer.setShadowOffset(CGSize::new(0.0, spec.shadow.offset_y));
        container_layer.setOpacity(0.0);
    });

    Ok(ToastCard {
        container,
        layer: container_layer,
    })
}

/// Create a native macOS 26+ `NSGlassEffectView` (Liquid Glass, Regular style)
/// hosting `content_view`, falling back to `NSVisualEffectView` on older macOS.
fn build_glass_background(
    marker: MainThreadMarker,
    bounds: NSRect,
    corner_radius: f64,
    content_view: &NSView,
) -> Retained<NSView> {
    if let Some(glass_class) = AnyClass::get(c"NSGlassEffectView") {
        // SAFETY: `NSGlassEffectView` is a public `NSView` subclass on macOS 26+
        // with `-initWithFrame:`, `-setCornerRadius:(CGFloat)`,
        // `-setStyle:(NSInteger)` (`0` = Regular), and `-setContentView:(NSView *)`.
        let glass: Option<Retained<NSView>> = unsafe {
            let alloc: *mut AnyObject = msg_send![glass_class, alloc];
            let raw: *mut NSView = msg_send![alloc, initWithFrame: bounds];
            let init = Retained::from_raw(raw);
            if let Some(ref view) = init {
                let _: () = msg_send![view, setCornerRadius: corner_radius];
                let _: () = msg_send![view, setStyle: 0_isize];
                let _: () = msg_send![view, setContentView: content_view];
            }
            init
        };
        if let Some(view) = glass {
            return view;
        }
    }

    let blur = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), bounds);
    blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(NSVisualEffectState::Active);
    blur.setWantsLayer(true);
    without_implicit_animations(|| {
        if let Some(layer) = blur.layer() {
            layer.setCornerRadius(corner_radius);
            layer.setMasksToBounds(true);
        }
    });
    blur.addSubview(content_view);
    // SAFETY: `NSVisualEffectView` is a direct `NSView` subclass.
    unsafe { Retained::cast_unchecked::<NSView>(blur) }
}

fn build_card_content(
    marker: MainThreadMarker,
    bounds: NSRect,
    text: &ToastText,
    spec: &ToastPresentationSpec,
) -> Retained<NSView> {
    let content = NSView::initWithFrame(NSView::alloc(marker), bounds);
    let accent = level_color(text.level);
    let badge_bg = accent.colorWithAlphaComponent(0.20);
    let badge_ring = accent.colorWithAlphaComponent(0.36);

    let badge_y = (bounds.size.height - TOAST_ICON_BADGE_SIZE) / 2.0;
    let badge_frame = NSRect::new(
        NSPoint::new(spec.padding_x, badge_y),
        NSSize::new(TOAST_ICON_BADGE_SIZE, TOAST_ICON_BADGE_SIZE),
    );
    let badge = NSView::initWithFrame(NSView::alloc(marker), badge_frame);
    badge.setWantsLayer(true);
    if let Some(badge_layer) = badge.layer() {
        badge_layer.setCornerRadius(TOAST_ICON_BADGE_SIZE / 2.0);
        badge_layer.setBackgroundColor(Some(&badge_bg.CGColor()));
        badge_layer.setBorderWidth(1.0);
        badge_layer.setBorderColor(Some(&badge_ring.CGColor()));
    }

    let glyph_side = 15.0;
    let glyph_inset = (TOAST_ICON_BADGE_SIZE - glyph_side) / 2.0;
    let glyph_frame = NSRect::new(
        NSPoint::new(glyph_inset, glyph_inset),
        NSSize::new(glyph_side, glyph_side),
    );
    let icon_view = NSImageView::initWithFrame(NSImageView::alloc(marker), glyph_frame);
    icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(level_symbol_name(text.level)),
        None,
    ) {
        icon_view.setImage(Some(&image));
        icon_view.setContentTintColor(Some(&accent));
    }
    badge.addSubview(&icon_view);
    content.addSubview(&badge);

    let text_x = spec.padding_x + TOAST_ICON_BADGE_SIZE + TOAST_ICON_TEXT_GAP;
    let text_w = (bounds.size.width - text_x - spec.padding_x).max(0.0);
    let title_font = NSFont::boldSystemFontOfSize(TOAST_TITLE_FONT_SIZE);
    let title_label = NSTextField::labelWithString(&NSString::from_str(&text.primary), marker);
    title_label.setFont(Some(&title_font));
    title_label.setTextColor(Some(&NSColor::labelColor()));
    title_label.setMaximumNumberOfLines(1);

    if let Some(secondary) = &text.secondary {
        let title_h = 18.0;
        let detail_h = 16.0;
        let line_gap = 2.0;
        let total_h = title_h + line_gap + detail_h;
        let bottom_y = (bounds.size.height - total_h) / 2.0;
        title_label.setFrame(NSRect::new(
            NSPoint::new(text_x, bottom_y + detail_h + line_gap),
            NSSize::new(text_w, title_h),
        ));

        let detail_font = NSFont::systemFontOfSize(TOAST_DETAIL_FONT_SIZE);
        let detail_label = NSTextField::labelWithString(&NSString::from_str(secondary), marker);
        detail_label.setFont(Some(&detail_font));
        detail_label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        detail_label.setMaximumNumberOfLines(1);
        detail_label.setFrame(NSRect::new(
            NSPoint::new(text_x, bottom_y),
            NSSize::new(text_w, detail_h),
        ));
        content.addSubview(&detail_label);
    } else {
        let title_h = 19.0;
        let title_y = (bounds.size.height - title_h) / 2.0;
        title_label.setFrame(NSRect::new(
            NSPoint::new(text_x, title_y),
            NSSize::new(text_w, title_h),
        ));
    }
    content.addSubview(&title_label);
    content
}

fn level_color(level: ToastLevel) -> Retained<NSColor> {
    match level {
        ToastLevel::Info => NSColor::systemBlueColor(),
        ToastLevel::Success => NSColor::systemGreenColor(),
        ToastLevel::Warning => NSColor::systemOrangeColor(),
        ToastLevel::Error => NSColor::systemRedColor(),
    }
}
