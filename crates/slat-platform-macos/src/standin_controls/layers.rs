use super::band::{
    band_snapshot_image, flipped_frame, image_contents, ramp_image, tinted_glyph_image,
    unflipped_frame,
};
use super::geometry::StandInControlClusterLayout;
use super::layout::{standin_control_band, standin_control_cluster};
use crate::presentation;
use crate::presentation_specs::{StandInControlsPresentationSpec, StandInSheenStop};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGImage};
use objc2_foundation::{NSArray, NSNumber};
use objc2_quartz_core::{CAAutoresizingMask, CAGradientLayer, CALayer, CATransaction};
use slat_core::PresentationColor;
use slat_core::{Rect, Size};
use slat_platform_api::legacy::{StandInControl, StandInControlsPresentation};

/// One control's layers: the sheen gradient and its glyph.
struct ButtonLayers {
    control: StandInControl,
    circle: Retained<CAGradientLayer>,
    glyph: Retained<CALayer>,
    /// The tint currently baked into the glyph raster; regenerating the image
    /// only when it changes keeps a hover sweep from re-rendering every frame.
    glyph_tint: Option<PresentationColor>,
}

/// Write a domain sheen profile onto a gradient layer.
///
/// Every colour and location comes from `StandInSheenStop`; the adapter only
/// converts them to `CGColor`/`NSNumber` objects. Colours carry their own
/// alpha, so the inactive light stays the measured translucent near-white
/// rather than an opaque approximation.
fn set_sheen(layer: &CAGradientLayer, stops: &[StandInSheenStop]) {
    let colors: Vec<Retained<CGColor>> = stops
        .iter()
        .map(|stop| presentation::color(stop.color).CGColor())
        .collect();
    let objects: Vec<&AnyObject> = colors
        .iter()
        .map(|color| unsafe { &*(color.as_ref() as *const CGColor).cast::<AnyObject>() })
        .collect();
    let color_array = NSArray::from_slice(&objects);
    unsafe { layer.setColors(Some(&color_array)) };
    let locations: Vec<Retained<NSNumber>> = stops
        .iter()
        .map(|stop| NSNumber::numberWithDouble(stop.location))
        .collect();
    let location_array = NSArray::from_retained_slice(&locations);
    layer.setLocations(Some(&location_array));
}

pub(crate) struct StandInControlLayers {
    spec: StandInControlsPresentationSpec,
    pub(super) band: Option<Retained<CALayer>>,
    /// Alpha ramp that fades the snapshot crop out towards the band's right
    /// and bottom edges.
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
    /// The controls currently presented, kept so a resize can re-lay the
    /// already-drawn buttons without waiting for another `present`.
    presented_controls: Vec<StandInControl>,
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
        let (band, band_mask, veil) = if spec.enabled {
            let band = CALayer::new();
            band.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResize });
            band.setMagnificationFilter(unsafe { objc2_quartz_core::kCAFilterLinear });
            band.setMasksToBounds(true);
            band.setAutoresizingMask(CAAutoresizingMask::LayerMinYMargin);
            let veil = CALayer::new();
            veil.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResize });
            veil.setMagnificationFilter(unsafe { objc2_quartz_core::kCAFilterLinear });
            veil.setCornerRadius(spec.band_corner_radius);
            veil.setMasksToBounds(true);
            veil.setAutoresizingMask(CAAutoresizingMask::LayerMinYMargin);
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
        container.setAutoresizingMask(
            CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
        );
        control_layer.addSublayer(&container);

        let controls = if spec.enabled {
            StandInControl::ALL.to_vec()
        } else {
            Vec::new()
        };
        let buttons = controls
            .into_iter()
            .map(|control| {
                let circle = CAGradientLayer::layer();
                circle.setCornerRadius(spec.button_diameter / 2.0);
                // The gradient is vertical: stop 0 at the top of the circle,
                // stop 1 at its bottom, exactly the orientation the measured
                // profiles in `StandInSheenStop` are written in.
                circle.setStartPoint(CGPoint::new(0.5, 1.0));
                circle.setEndPoint(CGPoint::new(0.5, 0.0));
                // Without this the gradient would paint outside the rounded
                // corners instead of being clipped to the circle.
                circle.setMasksToBounds(true);
                circle.setAutoresizingMask(CAAutoresizingMask::LayerMinYMargin);
                circle.setHidden(true);
                let glyph = CALayer::new();
                glyph.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResizeAspect });
                glyph.setHidden(true);
                circle.addSublayer(&glyph);
                container.addSublayer(&circle);
                ButtonLayers {
                    control,
                    circle,
                    glyph,
                    glyph_tint: None,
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
            presented_controls: Vec::new(),
        };
        // The stand-in size is not known yet; start with the design band so
        // the veil has contents before the first layout pass.
        layers.refresh_ramp(Size::new(spec.band_width, spec.band_height));
        layers
    }

    pub(crate) fn band_enabled(&self) -> bool {
        self.band.is_some()
    }

    /// The band layer is hidden while no captured frame supplies its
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

    /// Test hook: which glyphs are hidden, one entry per control.
    #[cfg(test)]
    pub(super) fn glyph_hidden_states(&self) -> Vec<(StandInControl, bool)> {
        self.buttons
            .iter()
            .map(|button| (button.control, button.glyph.isHidden()))
            .collect()
    }

    /// Test hook: a presented button's gradient stop count and the axis its
    /// gradient runs along, read back from the layer.
    #[cfg(test)]
    pub(super) fn sheen(&self, control: StandInControl) -> Option<(usize, (f64, f64), (f64, f64))> {
        let button = self
            .buttons
            .iter()
            .find(|button| button.control == control)?;
        let colors = button.circle.colors()?;
        let start = button.circle.startPoint();
        let end = button.circle.endPoint();
        Some((colors.count(), (start.x, start.y), (end.x, end.y)))
    }

    /// Install the decoded snapshot the band crops from. The band's crop and
    /// the picture are the same sharp source.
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
        self.layout_buttons();
        if resized {
            self.rebuild_band();
        }
    }

    fn cluster_layout(&self, controls: &[StandInControl]) -> Option<StandInControlClusterLayout> {
        let standin = Rect::new(0.0, 0.0, self.standin_size.width, self.standin_size.height);
        standin_control_cluster(standin, controls, &self.spec)
    }

    /// Re-place every already-drawn button against the current stand-in size.
    ///
    /// `present` decides which buttons exist and their states; the geometry
    /// itself depends on the stand-in height, so a height change must re-run
    /// it without waiting for another `present_controls`.
    fn layout_buttons(&mut self) {
        let layout = self.cluster_layout(&self.presented_controls);
        let container_height = self.standin_size.height;
        for button in &self.buttons {
            if button.circle.isHidden() {
                continue;
            }
            let Some(frame) = layout
                .as_ref()
                .and_then(|layout| layout.button(button.control))
            else {
                button.circle.setHidden(true);
                continue;
            };
            button
                .circle
                .setFrame(flipped_frame(frame, container_height));
        }
    }

    pub(crate) fn present(&mut self, presentation: &StandInControlsPresentation) {
        let controls = presentation
            .controls
            .iter()
            .map(|state| state.control)
            .collect::<Vec<_>>();
        let layout = self.cluster_layout(&controls);
        self.presented_controls = controls;
        let spec = self.spec;
        let container_height = self.standin_size.height;
        // One hover judgement for the whole cluster: the pointer on any one
        // button reveals all three glyphs (the system's group rule).
        let glyphs_visible = presentation.glyphs_visible();
        for button in &mut self.buttons {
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
                .setFrame(flipped_frame(frame, container_height));
            let enabled = state.enabled;
            let pressed = presentation.pressed == Some(button.control);
            button.circle.setOpacity(1.0);
            let sheen = spec.button_sheen(button.control, presentation.focused, enabled, pressed);
            set_sheen(&button.circle, &sheen);
            let origin = (spec.button_diameter - spec.glyph_side) / 2.0;
            let glyph_frame = CGRect::new(
                CGPoint::new(origin, origin),
                CGSize::new(spec.glyph_side, spec.glyph_side),
            );
            button.glyph.setFrame(glyph_frame);
            let glyph_visible = enabled && glyphs_visible;
            if glyph_visible {
                let tint = spec.glyph_color(button.control, enabled, presentation.focused);
                if button.glyph_tint != Some(tint) {
                    if let Some(image) = tinted_glyph_image(button.control, tint) {
                        unsafe { button.glyph.setContents(Some(image_contents(&image))) };
                    }
                    button.glyph_tint = Some(tint);
                }
            }
            button.glyph.setHidden(!glyph_visible);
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
        // band. The band's contents are the sharp snapshot crop; this only
        // fades the overlay in and out.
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
            unsafe { layer.setContents(None) };
            layer.setHidden(true);
            return;
        };
        let standin = Rect::new(0.0, 0.0, self.standin_size.width, self.standin_size.height);
        let Some(band) = standin_control_band(standin, &self.spec) else {
            unsafe { layer.setContents(None) };
            layer.setHidden(true);
            return;
        };
        match band_snapshot_image(
            snapshot,
            standin.size,
            band,
            self.spec.band_snapshot_downscale,
            self.spec.minimum_snapshot_downscale,
        ) {
            Some(image) => {
                unsafe { layer.setContents(Some(image_contents(&image))) };
                layer.setHidden(false);
            }
            None => layer.setHidden(true),
        }
    }
}
