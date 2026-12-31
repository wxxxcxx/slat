//! Resident-mode stand-in chrome: a light dim veil and a compact `Preview`
//! badge pill at the top-right corner (Item 202, Scheme 1). Every token comes from
//! [`crate::presentation_specs::StandInResidentChromeSpec`]; this adapter only maps them to
//! Core Animation layers.

use crate::presentation;
use crate::presentation_specs::{StandInResidentChromeSpec, standin_resident_chrome_layout};
use crate::standin_controls::band::flipped_frame;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_quartz_core::{CAAutoresizingMask, CALayer, CATextLayer, kCAAlignmentCenter};
use slat_platform_api::legacy::{Rect, Size};

pub(crate) struct ResidentChromeLayers {
    spec: StandInResidentChromeSpec,
    dim: Retained<CALayer>,
    badge: Retained<CALayer>,
    badge_text: Retained<CATextLayer>,
    standin_size: Size,
    badge_shown: bool,
}

impl ResidentChromeLayers {
    pub(crate) fn new(spec: StandInResidentChromeSpec, host: &CALayer) -> Self {
        let dim = CALayer::new();
        dim.setBackgroundColor(Some(&presentation::color(spec.dim_veil_color).CGColor()));
        dim.setAutoresizingMask(
            CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
        );

        let badge = CALayer::new();
        badge.setBackgroundColor(Some(&presentation::color(spec.badge_bg_color).CGColor()));
        badge.setBorderColor(Some(
            &presentation::color(spec.badge_border_color).CGColor(),
        ));
        badge.setBorderWidth(spec.badge_border_width);
        badge.setMasksToBounds(true);
        badge.setAutoresizingMask(
            CAAutoresizingMask::LayerMinXMargin | CAAutoresizingMask::LayerMinYMargin,
        );

        let badge_text = CATextLayer::new();
        // SAFETY: `NSString` is what `CATextLayer.string` accepts.
        unsafe {
            let string: Retained<AnyObject> =
                Retained::cast_unchecked::<AnyObject>(NSString::from_str(spec.badge_label));
            badge_text.setString(Some(&string));
        }
        badge_text.setFontSize(spec.badge_font_size);
        badge_text.setAlignmentMode(unsafe { kCAAlignmentCenter });
        badge_text.setWrapped(false);
        badge_text.setForegroundColor(Some(&presentation::color(spec.badge_text_color).CGColor()));
        badge_text.setContentsScale(host.contentsScale().max(1.0));
        badge.addSublayer(&badge_text);

        host.addSublayer(&dim);
        host.addSublayer(&badge);

        let mut layers = Self {
            spec,
            dim,
            badge,
            badge_text,
            standin_size: Size::new(0.0, 0.0),
            badge_shown: true,
        };
        layers.set_standin_size(Size::new(0.0, 0.0));
        layers
    }

    pub(crate) fn set_standin_size(&mut self, size: Size) {
        self.standin_size = size;
        let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(size.width, size.height));
        self.dim.setFrame(bounds);
        let layout = standin_resident_chrome_layout(
            Rect::new(0.0, 0.0, size.width, size.height),
            &self.spec,
        );
        match layout.badge_frame {
            Some(frame) => {
                self.badge_shown = true;
                self.badge.setHidden(false);
                self.badge.setCornerRadius(layout.badge_corner_radius);
                self.badge.setFrame(flipped_frame(frame, size.height));
                let text_height =
                    self.spec.badge_font_size * self.spec.badge_text_line_height_ratio;
                let y = ((self.spec.badge_size.height - text_height) / 2.0).max(0.0);
                self.badge_text.setFrame(CGRect::new(
                    CGPoint::new(0.0, y),
                    CGSize::new(self.spec.badge_size.width, text_height),
                ));
            }
            None => {
                self.badge_shown = false;
                self.badge.setHidden(true);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn dim_layer(&self) -> &CALayer {
        &self.dim
    }

    #[cfg(test)]
    pub(crate) fn badge_layer(&self) -> &CALayer {
        &self.badge
    }

    #[cfg(test)]
    pub(crate) fn badge_text_layer(&self) -> &CATextLayer {
        &self.badge_text
    }

    pub(crate) fn badge_shown(&self) -> bool {
        self.badge_shown
    }

    #[cfg(test)]
    pub(crate) fn standin_size(&self) -> Size {
        self.standin_size
    }

    #[cfg(test)]
    pub(crate) fn badge_frame_top_left(&self) -> Rect {
        let frame = self.badge.frame();
        Rect::new(
            frame.origin.x,
            self.standin_size.height - frame.origin.y - frame.size.height,
            frame.size.width,
            frame.size.height,
        )
    }
}
