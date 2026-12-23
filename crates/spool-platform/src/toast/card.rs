//! Native macOS notification-style Toast card (`NSVisualEffectView` + tactile
//! glass depth sheen + dual-rim bevel border + SF Symbol semantic badge +
//! title/detail `NSTextField`s).

use super::style::card_lifetime_animation;
use crate::overlay::without_implicit_animations;
use crate::presentation;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSColor, NSFont, NSImage, NSImageScaling, NSImageView, NSTextField, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CAAnimationGroup, CAGradientLayer, CALayer};
use spool_domain::{
    BackdropPaint, TOAST_DETAIL_FONT_SIZE, TOAST_ICON_BADGE_SIZE, TOAST_ICON_TEXT_GAP,
    TOAST_SHADOW_COLOR, TOAST_TITLE_FONT_SIZE, ToastLevel, ToastPresentationSpec, ToastText,
};

/// One built native notification card and its Core Animation lifetime group.
pub(super) struct ToastCard {
    pub(super) container: Retained<NSView>,
    pub(super) layer: Retained<CALayer>,
    pub(super) animation: Retained<CAAnimationGroup>,
}

/// Build one native frosted-glass notification card on the AppKit main thread.
///
/// Depth & dark-background separation come from four stacked cues:
/// 1. Deep soft ambient drop shadow on the outer unclipped container;
/// 2. `NSVisualEffectView` (`HUDWindow` material, adapts to Light/Dark Mode)
///    paired with a subtle top-lit frosted glass sheen (`CAGradientLayer`) so
///    the card lifts off dark windows instead of melting into them;
/// 3. Dual-rim glass edge: a crisp `1.0pt` bright inner highlight rim (or user
///    `toast.stroke`) plus an outer dark hairline contrast edge;
/// 4. Left circular semantic badge with a tinted border ring + SF Symbol.
pub(super) fn build_toast_card(
    marker: MainThreadMarker,
    frame: NSRect,
    text: &ToastText,
    spec: &ToastPresentationSpec,
) -> Result<ToastCard, String> {
    let local_bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);

    // Outer container owns the deep drop shadow, outer dark contrast rim, and
    // hosts the Core Animation lifetime group.
    let container = NSView::initWithFrame(NSView::alloc(marker), frame);
    container.setWantsLayer(true);
    let container_layer = container
        .layer()
        .ok_or_else(|| "the Toast card container did not create a layer".to_string())?;

    // Inner frosted-glass plate (`HUDWindow` gives stronger elevation than
    // `Popover` on dark wallpapers while still adapting to Light Mode).
    let blur = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), local_bounds);
    blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(NSVisualEffectState::Active);
    blur.setWantsLayer(true);

    let accent = level_color(text.level);
    let badge_bg = accent.colorWithAlphaComponent(0.20);
    let badge_ring = accent.colorWithAlphaComponent(0.36);

    // Left semantic icon badge (26x26 circular tint + crisp ring + SF Symbol).
    let badge_y = (frame.size.height - TOAST_ICON_BADGE_SIZE) / 2.0;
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
        &NSString::from_str(text.level.symbol_name()),
        None,
    ) {
        icon_view.setImage(Some(&image));
        icon_view.setContentTintColor(Some(&accent));
    }
    badge.addSubview(&icon_view);
    blur.addSubview(&badge);

    // Right text stack (primary title + optional secondary detail line).
    let text_x = spec.padding_x + TOAST_ICON_BADGE_SIZE + TOAST_ICON_TEXT_GAP;
    let text_w = (frame.size.width - text_x - spec.padding_x).max(0.0);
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
        let bottom_y = (frame.size.height - total_h) / 2.0;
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
        blur.addSubview(&detail_label);
    } else {
        let title_h = 19.0;
        let title_y = (frame.size.height - title_h) / 2.0;
        title_label.setFrame(NSRect::new(
            NSPoint::new(text_x, title_y),
            NSSize::new(text_w, title_h),
        ));
    }
    blur.addSubview(&title_label);
    container.addSubview(&blur);

    without_implicit_animations(|| {
        if let Some(blur_layer) = blur.layer() {
            blur_layer.setCornerRadius(spec.corner_radius);
            blur_layer.setMasksToBounds(true);

            // Top-lit glass surface sheen: lifts the card off dark backgrounds
            // and gives a tactile 3D glass thickness.
            let sheen = CAGradientLayer::layer();
            sheen.setFrame(local_bounds);
            sheen.setStartPoint(CGPoint::new(0.5, 1.0));
            sheen.setEndPoint(CGPoint::new(0.5, 0.0));
            let top_tint =
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.14).CGColor();
            let bottom_tint =
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.03).CGColor();
            let colors = NSArray::from_retained_slice(&[
                unsafe { Retained::cast_unchecked::<AnyObject>(top_tint) },
                unsafe { Retained::cast_unchecked::<AnyObject>(bottom_tint) },
            ]);
            unsafe {
                sheen.setColors(Some(&colors));
            }
            // Insert sheen underneath the icon/text sublayers.
            blur_layer.insertSublayer_atIndex(&sheen, 0);

            // Crisp inner specular glass rim (1pt white @ 24%), or user stroke.
            let stroke_width = spec.stroke.width.max(0.0);
            if stroke_width > 0.0 {
                let stroke_color = presentation::backdrop_color(BackdropPaint {
                    color: spec.stroke.color,
                    alpha: 1.0,
                })
                .CGColor();
                blur_layer.setBorderWidth(stroke_width);
                blur_layer.setBorderColor(Some(&stroke_color));
            } else {
                let inner_rim =
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.24).CGColor();
                blur_layer.setBorderWidth(1.0);
                blur_layer.setBorderColor(Some(&inner_rim));
            }
        }
        // Subtle outer dark contrast hairline + deep ambient shadow for clean
        // separation on both light and dark surfaces.
        container_layer.setCornerRadius(spec.corner_radius);
        let outer_edge = NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.36).CGColor();
        container_layer.setBorderWidth(0.5);
        container_layer.setBorderColor(Some(&outer_edge));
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

    let animation = card_lifetime_animation(spec, container_layer.position().y);
    Ok(ToastCard {
        container,
        layer: container_layer,
        animation,
    })
}

fn level_color(level: ToastLevel) -> Retained<NSColor> {
    match level {
        ToastLevel::Info => NSColor::systemBlueColor(),
        ToastLevel::Success => NSColor::systemGreenColor(),
        ToastLevel::Warning => NSColor::systemOrangeColor(),
        ToastLevel::Error => NSColor::systemRedColor(),
    }
}
