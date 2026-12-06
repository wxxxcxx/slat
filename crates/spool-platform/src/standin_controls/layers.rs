use super::band::{
    blurred_band_image, flipped_frame, glyph_image, image_contents, ramp_image, unflipped_frame,
};
use crate::presentation;
use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGImage;
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{
    Rect, Size, StandInControl, StandInControlsPresentation, StandInControlsPresentationSpec,
    standin_control_band, standin_control_cluster,
};

/// One control's layers: the coloured circle and its glyph.
struct ButtonLayers {
    control: StandInControl,
    circle: Retained<CALayer>,
    glyph: Retained<CALayer>,
}

pub(crate) struct StandInControlLayers {
    spec: StandInControlsPresentationSpec,
    pub(super) band: Option<Retained<CALayer>>,
    /// Alpha ramp that fades the blurred copy out towards the band's right and
    /// bottom edges.
    pub(super) band_mask: Option<Retained<CALayer>>,
    pub(super) veil: Option<Retained<CALayer>>,
    container: Retained<CALayer>,
    buttons: Vec<ButtonLayers>,
    snapshot: Option<CFRetained<CGImage>>,
    standin_size: Size,
    /// Band size the veil and mask ramps were rasterised for. The bitmap is
    /// stretched over the band frame, so a band clamped by a small stand-in
    /// needs a ramp generated against its real size for the plateau to stay
    /// 73pt wide on screen.
    pub(super) ramp_band: Option<Size>,
    controls_visible: bool,
}

impl StandInControlLayers {
    /// Create the layers.
    ///
    /// `band_layer` and `control_layer` must be the backing layers of dedicated
    /// overlay views, not a view that also draws content. AppKit re-inserts a
    /// view's own content layers (its image, its visual-effect backdrop) when
    /// they become available, and those insertions land *above* any raw
    /// sublayer added earlier. Adding the band to the snapshot image view's
    /// layer put it under the opaque picture; adding the cluster straight to
    /// the effect view's layer put it under the snapshot view. Both were
    /// invisible on screen while looking correct as CALayer objects. Overlay
    /// views own the z-order instead, so the band sits above the picture and
    /// the cluster above everything.
    pub(crate) fn new(
        spec: StandInControlsPresentationSpec,
        band_layer: &CALayer,
        control_layer: &CALayer,
    ) -> Self {
        let (band, band_mask, veil) = if spec.enabled && spec.blur {
            let band = CALayer::new();
            band.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResize });
            band.setMagnificationFilter(unsafe { objc2_quartz_core::kCAFilterLinear });
            band.setMasksToBounds(true);
            let veil = CALayer::new();
            veil.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResize });
            veil.setMagnificationFilter(unsafe { objc2_quartz_core::kCAFilterLinear });
            veil.setCornerRadius(spec.band_corner_radius);
            veil.setMasksToBounds(true);
            // The whole title band is hidden in the resting state; it fades
            // in with the cluster on hover or focus (set_visible).
            band.setOpacity(0.0);
            veil.setOpacity(0.0);
            let band_mask = CALayer::new();
            unsafe { band.setMask(Some(&band_mask)) };
            band_layer.addSublayer(&band);
            band_layer.addSublayer(&veil);
            (Some(band), Some(band_mask), Some(veil))
        } else {
            (None, None, None)
        };

        let container = CALayer::new();
        container.setOpacity(0.0);
        control_layer.addSublayer(&container);

        let controls = if spec.enabled {
            StandInControl::ALL.to_vec()
        } else {
            Vec::new()
        };
        let buttons = controls
            .into_iter()
            .map(|control| {
                let circle = CALayer::new();
                circle.setCornerRadius(spec.button_diameter / 2.0);
                circle
                    .setBackgroundColor(Some(&presentation::color(spec.color(control)).CGColor()));
                circle.setHidden(true);
                let glyph = CALayer::new();
                if let Some(image) = glyph_image(control) {
                    unsafe { glyph.setContents(Some(image_contents(&image))) };
                }
                glyph.setHidden(true);
                circle.addSublayer(&glyph);
                container.addSublayer(&circle);
                ButtonLayers {
                    control,
                    circle,
                    glyph,
                }
            })
            .collect();

        let mut layers = Self {
            spec,
            band,
            band_mask,
            veil,
            container,
            buttons,
            snapshot: None,
            standin_size: Size::new(0.0, 0.0),
            ramp_band: None,
            controls_visible: false,
        };
        // The stand-in size is not known yet; start with the design band so
        // the veil has contents before the first layout pass.
        layers.refresh_ramp(Size::new(spec.band_width, spec.band_height));
        layers
    }

    pub(crate) fn band_enabled(&self) -> bool {
        self.band.is_some()
    }

    /// The blurred band layer is hidden while no captured frame supplies its
    /// contents. The veil layer is created with the band and stays visible, so
    /// a stand-in without a snapshot still shows the band's shape.
    pub(crate) fn band_hidden(&self) -> bool {
        // The band is transparent in the resting state (neither hovered nor
        // focused), so it counts as hidden even when it holds contents.
        self.band
            .as_ref()
            .is_none_or(|layer| layer.isHidden() || layer.opacity() <= f32::EPSILON)
    }

    pub(crate) fn band_has_contents(&self) -> bool {
        self.band
            .as_ref()
            .is_some_and(|layer| unsafe { layer.contents() }.is_some())
    }

    /// The band's frame in stand-in-local top-left points.
    pub(crate) fn band_frame(&self) -> Option<Rect> {
        self.band
            .as_ref()
            .map(|layer| unflipped_frame(layer.frame(), self.standin_size.height))
    }

    pub(crate) fn band_layer(&self) -> Option<&CALayer> {
        self.band.as_deref()
    }

    pub(crate) fn controls_visible(&self) -> bool {
        self.controls_visible
    }

    pub(crate) fn controls_opacity(&self) -> f64 {
        f64::from(self.container.opacity())
    }

    pub(crate) fn button_frames(&self) -> Vec<(StandInControl, Rect)> {
        self.buttons
            .iter()
            .filter(|button| !button.circle.isHidden())
            .map(|button| {
                let frame = button.circle.frame();
                (
                    button.control,
                    Rect::new(
                        frame.origin.x,
                        frame.origin.y,
                        frame.size.width,
                        frame.size.height,
                    ),
                )
            })
            .collect()
    }

    /// Install the decoded snapshot the band crops from. The presenter decodes
    /// the capture once and blurs it before this call, so the band's crop and
    /// the picture are the same already-blurred source (Item #159).
    pub(crate) fn set_snapshot_image(&mut self, snapshot: Option<CFRetained<CGImage>>) {
        self.snapshot = snapshot;
        self.rebuild_band();
    }

    /// Position every layer after the stand-in bounds (and therefore the
    /// snapshot's stretched size) changed.
    pub(crate) fn set_standin_size(&mut self, size: Size) {
        let resized = self.standin_size != size;
        self.standin_size = size;
        let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(size.width, size.height));
        self.container.setFrame(bounds);
        self.layout_band();
        if resized {
            self.rebuild_band();
        }
    }

    pub(crate) fn present(&mut self, presentation: &StandInControlsPresentation) {
        let standin = Rect::new(0.0, 0.0, self.standin_size.width, self.standin_size.height);
        let controls = presentation
            .controls
            .iter()
            .map(|state| state.control)
            .collect::<Vec<_>>();
        let layout = standin_control_cluster(standin, &controls, &self.spec);
        for button in &self.buttons {
            let state = presentation
                .controls
                .iter()
                .find(|state| state.control == button.control);
            let Some(state) = state else {
                button.circle.setHidden(true);
                continue;
            };
            let Some(frame) = layout
                .as_ref()
                .and_then(|layout| layout.button(button.control))
            else {
                button.circle.setHidden(true);
                continue;
            };
            button.circle.setHidden(false);
            button
                .circle
                .setFrame(flipped_frame(frame, self.standin_size.height));
            let enabled = state.enabled;
            let hovered = presentation.hovered == Some(button.control);
            let pressed = presentation.pressed == Some(button.control);
            button.circle.setOpacity(1.0);
            let color =
                self.spec
                    .button_color(button.control, presentation.focused, enabled, pressed);
            button
                .circle
                .setBackgroundColor(Some(&presentation::color(color).CGColor()));
            let inset = self.spec.button_diameter * self.spec.glyph_inset_fraction;
            let glyph_side = self.spec.button_diameter - inset * 2.0;
            let glyph_frame = CGRect::new(
                CGPoint::new(inset, inset),
                CGSize::new(glyph_side, glyph_side),
            );
            button.glyph.setFrame(glyph_frame);
            button.glyph.setHidden(!(enabled && hovered));
        }
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        if self.controls_visible == visible {
            return;
        }
        self.controls_visible = visible;
        let duration = if visible {
            self.spec.hover_fade_in_seconds
        } else {
            self.spec.hover_fade_out_seconds
        };
        CATransaction::begin();
        CATransaction::setAnimationDuration(duration);
        // The title band hides with the cluster: in the resting state the
        // stand-in shows the snapshot's own traffic lights, not a covering
        // band. Blurring still owns the band's contents; this only fades it.
        let opacity = if visible { 1.0 } else { 0.0 };
        self.container.setOpacity(opacity);
        if let Some(layer) = &self.band {
            layer.setOpacity(opacity);
        }
        if let Some(layer) = &self.veil {
            layer.setOpacity(opacity);
        }
        CATransaction::commit();
    }

    fn layout_band(&mut self) {
        let standin = Rect::new(0.0, 0.0, self.standin_size.width, self.standin_size.height);
        let Some(band) = standin_control_band(standin, &self.spec) else {
            return;
        };
        let frame = flipped_frame(band, self.standin_size.height);
        if let Some(layer) = &self.band {
            layer.setFrame(frame);
        }
        if let Some(layer) = &self.band_mask {
            layer.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(frame.size.width, frame.size.height),
            ));
        }
        if let Some(layer) = &self.veil {
            layer.setFrame(frame);
        }
        self.refresh_ramp(band.size);
    }

    /// Regenerate the veil and mask ramps when the band's real size changes.
    /// The bitmap is stretched over the band, so the plateau fractions must be
    /// computed from the size that will be on screen, not the design size.
    fn refresh_ramp(&mut self, band: Size) {
        if self.ramp_band == Some(band) {
            return;
        }
        self.ramp_band = Some(band);
        if let Some(layer) = &self.veil
            && let Some(image) = ramp_image(&self.spec, band, 1.0)
        {
            unsafe { layer.setContents(Some(image_contents(&image))) };
        }
        if let Some(layer) = &self.band_mask
            && let Some(image) = ramp_image(&self.spec, band, 1.0)
        {
            unsafe { layer.setContents(Some(image_contents(&image))) };
        }
    }

    /// Rebuild the downsampled snapshot copy for the band. Called on snapshot
    /// refreshes and on resize, never per frame.
    fn rebuild_band(&mut self) {
        let Some(layer) = &self.band else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            layer.setHidden(true);
            return;
        };
        let standin = Rect::new(0.0, 0.0, self.standin_size.width, self.standin_size.height);
        let Some(band) = standin_control_band(standin, &self.spec) else {
            layer.setHidden(true);
            return;
        };
        match blurred_band_image(
            snapshot,
            standin.size,
            band,
            self.spec.band_blur_downscale,
            self.spec.minimum_blur_downscale,
        ) {
            Some(image) => {
                unsafe { layer.setContents(Some(image_contents(&image))) };
                layer.setHidden(false);
            }
            None => layer.setHidden(true),
        }
    }
}
