//! Panel layer style application, split from the panel lifecycle module.

use super::super::animate::clear_cg_color;
use super::PanelLayer;
use crate::presentation;
use objc2_core_foundation::CGSize;
use objc2_quartz_core::CALayer;

impl super::UnderlayPanel {
    pub(super) fn apply_style(
        layer: &mut PanelLayer,
        fade_shadow_color: Option<&objc2_core_graphics::CGColor>,
        keep_tint_for_fade: bool,
    ) {
        let style = layer.style;
        let corner_radius = layer.surface.corner_radius;
        let glow = style.glow();
        let has_shadow = glow.is_some() || fade_shadow_color.is_some();
        layer.layer.setCornerRadius(corner_radius);
        // A soft glow is a shadow of the stroke; it only draws outside the
        // layer bounds when clipping is off (also kept off while fading out a
        // previous glow so the halo does not clip abruptly).
        layer.layer.setMasksToBounds(!has_shadow);
        match &style.border {
            Some(paint) => {
                let color = presentation::backdrop_color(*paint).CGColor();
                layer.layer.setBorderWidth(style.border_width);
                layer.layer.setBorderColor(Some(&color));
                layer.border_width = style.border_width;
                if let Some((radius, opacity)) = glow {
                    layer.layer.setShadowColor(Some(&color));
                    layer.layer.setShadowOpacity(opacity as f32);
                    layer.layer.setShadowRadius(radius);
                    layer.layer.setShadowOffset(CGSize::new(0.0, 0.0));
                } else {
                    // Retain the previous glow colour while opacity fades to 0
                    // so the halo fades cleanly instead of flashing black.
                    layer.layer.setShadowColor(fade_shadow_color);
                    layer.layer.setShadowOpacity(0.0);
                    layer.layer.setShadowRadius(0.0);
                }
            }
            None => {
                layer.layer.setBorderWidth(0.0);
                layer.layer.setBorderColor(None);
                layer.layer.setShadowColor(fade_shadow_color);
                layer.layer.setShadowOpacity(0.0);
                layer.layer.setShadowRadius(0.0);
                layer.border_width = 0.0;
            }
        }
        match &style.background {
            Some(paint) => {
                let tint = layer.tint.get_or_insert_with(|| {
                    let tint = CALayer::new();
                    layer.layer.addSublayer(&tint);
                    tint
                });
                tint.setCornerRadius(corner_radius);
                tint.setMasksToBounds(true);
                tint.setBackgroundColor(Some(&presentation::backdrop_color(*paint).CGColor()));
            }
            None if keep_tint_for_fade => {
                if let Some(tint) = &layer.tint {
                    tint.setCornerRadius(corner_radius);
                    tint.setMasksToBounds(true);
                    tint.setBackgroundColor(Some(&clear_cg_color()));
                }
            }
            None => {
                if let Some(tint) = layer.tint.take() {
                    tint.removeFromSuperlayer();
                }
            }
        }
        layer.corner_radius = corner_radius;
    }
}
