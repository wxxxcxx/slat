//! AppKit drawing for the stand-in controls and their blur band.
//!
//! Everything in this module consumes `spool_domain::presentation` tokens; it
//! never invents sizes, colours, or timings. The band is built from the
//! stand-in's own snapshot: a downsampled copy of its top-left corner plus a
//! two-dimensional alpha ramp in a neutral veil. That is the recipe the
//! research prototype proved hides the snapshot's baked-in traffic lights
//! without a per-frame window-server filter.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CFData, CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGContext, CGImage, CGImageAlphaInfo, CGInterpolationQuality,
};
use objc2_image_io::CGImageSource;
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{
    BAND_VEIL_PLATEAU_TRANSITION, Rect, Size, StandInControl, StandInControlsPresentation,
    StandInControlsPresentationSpec, standin_control_band, standin_control_cluster,
    standin_control_plateau_size,
};

/// One control's layers: the coloured circle and its glyph.
struct ButtonLayers {
    control: StandInControl,
    circle: Retained<CALayer>,
    glyph: Retained<CALayer>,
}

pub(crate) struct StandInControlLayers {
    spec: StandInControlsPresentationSpec,
    band: Option<Retained<CALayer>>,
    /// Alpha ramp that fades the blurred copy out towards the band's right and
    /// bottom edges.
    band_mask: Option<Retained<CALayer>>,
    veil: Option<Retained<CALayer>>,
    container: Retained<CALayer>,
    buttons: Vec<ButtonLayers>,
    snapshot: Option<CFRetained<CGImage>>,
    standin_size: Size,
    /// Band size the veil and mask ramps were rasterised for. The bitmap is
    /// stretched over the band frame, so a band clamped by a small stand-in
    /// needs a ramp generated against its real size for the plateau to stay
    /// 73pt wide on screen.
    ramp_band: Option<Size>,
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
                circle.setBackgroundColor(Some(
                    &super::presentation::color(spec.color(control)).CGColor(),
                ));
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

    /// The blurred band layer is hidden until a captured frame supplies its
    /// contents. The veil layer is created with the band and stays visible, so
    /// a stand-in without a snapshot still shows the band's shape.
    pub(crate) fn band_hidden(&self) -> bool {
        self.band.as_ref().is_some_and(|layer| layer.isHidden())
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

    pub(crate) fn set_snapshot(&mut self, screenshot: &spool_domain::WindowScreenshot) {
        self.snapshot = decode_png(&screenshot.data);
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
            if enabled {
                let color = if pressed {
                    let (red, green, blue, alpha) = self.spec.color(button.control).rgba8();
                    let factor = self.spec.button_pressed_darken_factor;
                    spool_domain::PresentationColor::Rgba(
                        (f64::from(red) * factor) as u8,
                        (f64::from(green) * factor) as u8,
                        (f64::from(blue) * factor) as u8,
                        alpha,
                    )
                } else {
                    self.spec.color(button.control)
                };
                button
                    .circle
                    .setBackgroundColor(Some(&super::presentation::color(color).CGColor()));
            } else {
                // A disabled control is still an affordance, but greyed out and
                // never clickable.
                button.circle.setBackgroundColor(Some(
                    &super::presentation::color(self.spec.disabled_color).CGColor(),
                ));
            }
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
        self.container.setOpacity(if visible { 1.0 } else { 0.0 });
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
        if let Some(layer) = &self.veil {
            if let Some(image) = ramp_image(&self.spec, band, 1.0) {
                unsafe { layer.setContents(Some(image_contents(&image))) };
            }
        }
        if let Some(layer) = &self.band_mask {
            if let Some(image) = ramp_image(&self.spec, band, 1.0) {
                unsafe { layer.setContents(Some(image_contents(&image))) };
            }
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

/// The band's crop of the stretched snapshot. The stand-in stretches the
/// screenshot across its bounds, so the band's top-left rect maps linearly
/// onto the image pixels; the crop always starts at the image origin.
pub(crate) fn band_crop_pixels(
    image_width: usize,
    image_height: usize,
    standin: Size,
    band: Rect,
) -> Option<(usize, usize)> {
    if image_width == 0
        || image_height == 0
        || standin.width <= 0.0
        || standin.height <= 0.0
        || band.size.width <= 0.0
        || band.size.height <= 0.0
    {
        return None;
    }
    let width = (band.size.width / standin.width * image_width as f64).round() as usize;
    let height = (band.size.height / standin.height * image_height as f64).round() as usize;
    Some((width.clamp(1, image_width), height.clamp(1, image_height)))
}

/// The plateau's right and bottom edges as fractions of the band.
///
/// A band clamped by a small stand-in is narrower than the design band, so the
/// plateau is measured against the band's real on-screen size.
fn veil_plateau_fractions(spec: &StandInControlsPresentationSpec, band: Size) -> (f64, f64) {
    let plateau = standin_control_plateau_size(spec);
    let fraction = |extent: f64, band: f64| {
        if band > 0.0 {
            (extent / band).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    (
        fraction(plateau.width, band.width),
        fraction(plateau.height, band.height),
    )
}

fn smoothstep(value: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

/// One axis of the fade curve: full strength through the plateau, then the
/// existing exponential fade re-anchored after it.
///
/// The first `BAND_VEIL_PLATEAU_TRANSITION` of the fade is eased in with a
/// smoothstep so the fade hands off with matching value and zero slope; the
/// remaining span is the plain `(1 - progress)^exponent` curve. This is the
/// shape the veil takes *underneath* the opaque plateau; the plateau itself is
/// raised to full opacity by [`plateau_coverage`].
fn veil_axis_attenuation(value: f64, plateau: f64, exponent: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    let plateau = plateau.clamp(0.0, 1.0);
    if value <= plateau {
        return 1.0;
    }
    let span = (1.0 - plateau).max(f64::EPSILON);
    let progress = ((value - plateau) / span).clamp(0.0, 1.0);
    let fade = (1.0 - progress).max(0.0).powf(exponent);
    let transition_end = (plateau + BAND_VEIL_PLATEAU_TRANSITION).min(1.0);
    if value >= transition_end || transition_end <= plateau {
        return fade;
    }
    let blend = smoothstep((value - plateau) / (transition_end - plateau));
    1.0 - blend * (1.0 - fade)
}

/// [`veil_alpha_at`] for a spec and band size: applies the configured base
/// alpha, exponent, and the cluster-derived plateau.
fn veil_alpha(
    spec: &StandInControlsPresentationSpec,
    band: Size,
    x: f64,
    y: f64,
    base: f64,
) -> f64 {
    let (plateau_x, plateau_y) = veil_plateau_fractions(spec, band);
    veil_alpha_at(
        x,
        y,
        spec.band_veil_alpha.min(1.0) * base,
        spec.band_fade_exponent,
        plateau_x,
        plateau_y,
    )
}

/// How much of one axis still sits inside the opaque plateau.
///
/// `1.0` through the plateau and across the whole `value <= plateau` span;
/// beyond the plateau edge it eases to `0.0` over
/// [`BAND_VEIL_PLATEAU_TRANSITION`], shortened when the plateau ends close to
/// the band edge so the ramp still reaches zero at the edge. The smoothstep
/// has zero slope at both ends, so the opaque plateau and the fade join each
/// other with matching value *and* matching slope.
fn plateau_coverage(value: f64, plateau: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    let plateau = plateau.clamp(0.0, 1.0);
    if value <= plateau {
        return 1.0;
    }
    let span = (1.0 - plateau).max(f64::EPSILON);
    let width = BAND_VEIL_PLATEAU_TRANSITION.min(span);
    let progress = ((value - plateau) / width).clamp(0.0, 1.0);
    1.0 - smoothstep(progress)
}

/// Alpha at a normalized point in the band.
///
/// `x` and `y` are fractions of the band width/height in `0.0..=1.0`.
///
/// ```text
/// fade(x, y)     = base * a(x) * a(y)
/// coverage(x, y) = c(x) * c(y)
/// alpha(x, y)    = fade + (1 - fade) * coverage
/// ```
///
/// `a` is [`veil_axis_attenuation`] and `c` is [`plateau_coverage`]. Inside the
/// plateau `coverage` is `1`, so the band is fully opaque there regardless of
/// `base`; the cluster's baked-in traffic lights cannot show through. Beyond
/// the plateau the coverage eases to zero over `t` and the veil falls back
/// exactly onto the original `base * a(x) * a(y)` fade, whose strength
/// `base` (the configured `band_veil_alpha`) still controls. Both hand-overs
/// are smoothsteps with zero slope, so `alpha` is continuous with zero slope at
/// the plateau edge and continuous with the fade's own slope at the transition's
/// end.
pub(crate) fn veil_alpha_at(
    x: f64,
    y: f64,
    base: f64,
    exponent: f64,
    plateau_x: f64,
    plateau_y: f64,
) -> f64 {
    let ramp = |value: f64, plateau: f64| veil_axis_attenuation(value, plateau, exponent);
    let fade = base * ramp(x, plateau_x) * ramp(y, plateau_y);
    let coverage = plateau_coverage(x, plateau_x) * plateau_coverage(y, plateau_y);
    (fade + (1.0 - fade) * coverage).clamp(0.0, 1.0)
}

/// The 2D alpha ramp shared by the band mask and the veil bitmap.
fn ramp_image(
    spec: &StandInControlsPresentationSpec,
    band: Size,
    base: f64,
) -> Option<CFRetained<CGImage>> {
    let width = spec.veil_bitmap_width.max(2) as usize;
    let height = spec.veil_bitmap_height.max(2) as usize;
    let space = CGColorSpace::new_device_rgb()?;
    let context = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    if data.is_null() {
        return None;
    }
    let color = spec.band_veil_color;
    let (red, green, blue) = match color {
        spool_domain::PresentationColor::Rgba(red, green, blue, _) => (red, green, blue),
        _ => (28, 28, 30),
    };
    for y in 0..height {
        for x in 0..width {
            let alpha = veil_alpha(
                spec,
                band,
                x as f64 / (width - 1) as f64,
                y as f64 / (height - 1) as f64,
                base,
            );
            let offset = (y * width + x) * 4;
            // Premultiplied RGBA.
            unsafe {
                *data.add(offset) = (f64::from(red) * alpha) as u8;
                *data.add(offset + 1) = (f64::from(green) * alpha) as u8;
                *data.add(offset + 2) = (f64::from(blue) * alpha) as u8;
                *data.add(offset + 3) = (alpha * 255.0) as u8;
            }
        }
    }
    CGBitmapContextCreateImage(Some(&context))
}

fn blurred_band_image(
    snapshot: &CGImage,
    standin: Size,
    band: Rect,
    downscale: f64,
    minimum_downscale: f64,
) -> Option<CFRetained<CGImage>> {
    let image_width = CGImage::width(Some(snapshot));
    let image_height = CGImage::height(Some(snapshot));
    let (crop_width, crop_height) = band_crop_pixels(image_width, image_height, standin, band)?;
    let crop = CGImage::with_image_in_rect(
        Some(snapshot),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(crop_width as CGFloat, crop_height as CGFloat),
        ),
    )?;
    let scale = downscale.max(minimum_downscale);
    let target_width = ((crop_width as f64) / scale).round().max(1.0) as usize;
    let target_height = ((crop_height as f64) / scale).round().max(1.0) as usize;
    let space = CGColorSpace::new_device_rgb()?;
    let context = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            target_width,
            target_height,
            8,
            target_width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::Low);
    CGContext::draw_image(
        Some(&context),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(target_width as CGFloat, target_height as CGFloat),
        ),
        Some(&crop),
    );
    CGBitmapContextCreateImage(Some(&context))
}

fn decode_png(data: &[u8]) -> Option<CFRetained<CGImage>> {
    let data = unsafe { CFData::new(None, data.as_ptr(), data.len() as isize) }?;
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    unsafe { source.image_at_index(0, None) }
}

fn glyph_image(control: StandInControl) -> Option<CFRetained<CGImage>> {
    let symbol = match control {
        StandInControl::Close => "xmark",
        StandInControl::Minimize => "minus",
        StandInControl::Fullscreen => "arrow.up.left.and.arrow.down.right",
    };
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &objc2_foundation::NSString::from_str(symbol),
        None,
    )?;
    let tiff = image.TIFFRepresentation()?;
    let data = unsafe { &*(Retained::as_ptr(&tiff) as *const CFData) };
    let source = unsafe { CGImageSource::with_data(data, None) }?;
    unsafe { source.image_at_index(0, None) }
}

/// Convert a stand-in-local rect (top-left origin, points) into an AppKit
/// layer frame (bottom-left origin).
pub(crate) fn flipped_frame(rect: Rect, container_height: f64) -> CGRect {
    CGRect::new(
        CGPoint::new(
            rect.origin.x,
            container_height - rect.origin.y - rect.size.height,
        ),
        CGSize::new(rect.size.width, rect.size.height),
    )
}

/// Convert an AppKit layer frame back into stand-in-local coordinates.
pub(crate) fn unflipped_frame(frame: CGRect, container_height: f64) -> Rect {
    Rect::new(
        frame.origin.x,
        container_height - frame.origin.y - frame.size.height,
        frame.size.width,
        frame.size.height,
    )
}

/// `CALayer.contents` takes a `CGImage` on macOS.
///
/// The argument must be the image itself, never a wrapper that holds it: a
/// `CFRetained<CGImage>` is a struct whose first word is the image pointer, so
/// passing the wrapper's address makes the layer treat stack memory as an
/// object and the subsequent message send crashes in `objc_lookUpImpOrForward`.
/// The layer retains its contents, so the local handle may be dropped.
fn image_contents(image: &CFRetained<CGImage>) -> &AnyObject {
    unsafe { &*(image.as_ref() as *const CGImage).cast::<AnyObject>() }
}

#[cfg(test)]
mod tests {
    use super::{
        StandInControlLayers, band_crop_pixels, flipped_frame, ramp_image, unflipped_frame,
        veil_alpha, veil_alpha_at, veil_plateau_fractions,
    };
    use objc2_core_foundation::{CFMutableData, CFString};
    use objc2_image_io::CGImageDestination;
    use objc2_quartz_core::CALayer;
    use spool_domain::{
        Rect, Size, StandInControl, StandInControlState, StandInControlsPresentation,
        StandInControlsPresentationSpec, WindowScreenshot,
    };

    fn encode_png(image: &objc2_core_graphics::CGImage) -> WindowScreenshot {
        let data = CFMutableData::new(None, 0).expect("PNG buffer");
        let destination = unsafe {
            CGImageDestination::with_data(&data, &CFString::from_static_str("public.png"), 1, None)
        }
        .expect("PNG destination");
        unsafe { destination.add_image(image, None) };
        assert!(unsafe { destination.finalize() });
        WindowScreenshot {
            data: data.to_vec(),
            pixel_width: objc2_core_graphics::CGImage::width(Some(image)) as u32,
            pixel_height: objc2_core_graphics::CGImage::height(Some(image)) as u32,
        }
    }

    #[test]
    fn control_layers_attach_real_cgimage_contents_and_refresh_safely() {
        // Regression: `new` used to pass the address of a `CFRetained<CGImage>`
        // wrapper to `setContents`, so the layer treated stack memory as an
        // object and the daemon crashed in `objc_lookUpImpOrForward` the first
        // time a stand-in was presented.
        let spec = StandInControlsPresentationSpec::default();
        let band_layer = CALayer::new();
        let control_layer = CALayer::new();
        let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);

        let veil = layers.veil.as_ref().expect("the blur band has a veil");
        assert!(unsafe { veil.contents() }.is_some());
        let band_mask = layers.band_mask.as_ref().expect("the band has a mask");
        assert!(unsafe { band_mask.contents() }.is_some());

        layers.set_standin_size(Size::new(400.0, 300.0));
        let image = ramp_image(&spec, default_band(), 1.0).expect("ramp image");
        layers.set_snapshot(&encode_png(&image));
        let band = layers.band.as_ref().expect("the blur band exists");
        assert!(
            unsafe { band.contents() }.is_some(),
            "the band holds a real CGImage after a snapshot refresh"
        );
        assert!(!band.isHidden());

        layers.present(&StandInControlsPresentation {
            controls: vec![StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            }],
            hovered: Some(StandInControl::Close),
            pressed: Some(StandInControl::Close),
        });
        layers.set_visible(true);
        assert!(layers.controls_visible());
        assert!(layers.controls_opacity() > 0.0);
    }

    #[test]
    fn control_layers_attach_only_to_their_dedicated_overlay_layers() {
        // Regression: the band used to be added to the snapshot image view's
        // layer and the cluster straight to the effect view's layer. AppKit
        // re-inserts a view's own content layers (the picture, the
        // visual-effect backdrop) above raw sublayers, so the band was
        // composited underneath the opaque snapshot and the cluster underneath
        // the snapshot view. Both looked correct as CALayer objects but never
        // reached a pixel. The overlays own the z-order now, and the image
        // layer must stay untouched.
        let spec = StandInControlsPresentationSpec::default();
        let band_layer = CALayer::new();
        let control_layer = CALayer::new();
        let image_layer = CALayer::new();
        let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);

        let count = |layer: &CALayer| unsafe { layer.sublayers() }.map_or(0, |list| list.count());
        assert_eq!(
            count(&band_layer),
            2,
            "band and veil live on the band overlay"
        );
        assert_eq!(
            count(&control_layer),
            1,
            "the cluster container lives on the control overlay"
        );
        assert_eq!(
            count(&image_layer),
            0,
            "nothing attaches to the image layer"
        );

        layers.set_standin_size(Size::new(400.0, 300.0));
        layers.present(&StandInControlsPresentation {
            controls: vec![StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            }],
            hovered: Some(StandInControl::Close),
            pressed: None,
        });
        layers.set_visible(true);

        let frames = layers.button_frames();
        assert_eq!(frames.len(), 1, "the presented button is drawn");
        assert!((frames[0].1.size.width - spec.button_diameter).abs() < f64::EPSILON);
        assert!(layers.controls_opacity() > 0.9, "the cluster is faded in");
    }

    #[test]
    fn band_crop_maps_the_top_left_of_a_stretched_snapshot() {
        // The snapshot is stretched over the whole stand-in, so the band's
        // 120x44 pt corner is a proportional crop of the image pixels.
        assert_eq!(
            band_crop_pixels(
                800,
                600,
                Size::new(400.0, 300.0),
                Rect::new(0.0, 0.0, 120.0, 44.0)
            ),
            Some((240, 88))
        );
        assert_eq!(
            band_crop_pixels(
                800,
                600,
                Size::new(400.0, 300.0),
                Rect::new(0.0, 0.0, 800.0, 600.0)
            ),
            Some((800, 600))
        );
        assert_eq!(
            band_crop_pixels(
                0,
                600,
                Size::new(400.0, 300.0),
                Rect::new(0.0, 0.0, 120.0, 44.0)
            ),
            None
        );
    }

    fn default_spec() -> StandInControlsPresentationSpec {
        StandInControlsPresentationSpec::default()
    }

    fn default_band() -> Size {
        Size::new(120.0, 44.0)
    }

    #[test]
    fn veil_is_fully_opaque_across_the_control_cluster() {
        let spec = default_spec();
        let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
        // The plateau is the cluster hit envelope: 73 x 27 points, i.e. the
        // three buttons plus their outer hit padding.
        assert!((plateau_x * spec.band_width - 73.0).abs() < 1e-9);
        assert!((plateau_y * spec.band_height - 27.0).abs() < 1e-9);

        for (x, y) in [
            (0.0, 0.0),
            (plateau_x, 0.0),
            (0.0, plateau_y),
            (plateau_x, plateau_y),
            (plateau_x * 0.5, plateau_y * 0.5),
        ] {
            assert_eq!(
                veil_alpha(&spec, default_band(), x, y, 1.0),
                1.0,
                "({x}, {y}) must be fully opaque, not {plateau_x}-scaled"
            );
        }

        // The snapshot's baked-in lights sit at roughly x 0..69, y 0..23 pt;
        // the whole light, not just its centre, stays under the plateau.
        let lights_right = 69.0 / spec.band_width;
        let lights_bottom = 23.0 / spec.band_height;
        for (x, y) in [
            (lights_right, 0.0),
            (0.0, lights_bottom),
            (lights_right, lights_bottom),
        ] {
            assert_eq!(veil_alpha(&spec, default_band(), x, y, 1.0), 1.0);
        }

        // The veil still eases back to a translucent fade past the plateau.
        assert!(
            veil_alpha(&spec, default_band(), 0.9, plateau_y * 0.5, 1.0) < 1.0,
            "the fade must not stay opaque"
        );
    }

    #[test]
    fn veil_decays_monotonically_outside_the_plateau() {
        let spec = default_spec();
        let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
        assert_eq!(
            veil_alpha(&spec, default_band(), plateau_x, plateau_y, 1.0),
            1.0
        );

        let mut previous = 1.0;
        for step in 0..=400 {
            let x = f64::from(step) / 400.0;
            let alpha = veil_alpha(&spec, default_band(), x, plateau_y * 0.5, 1.0);
            assert!(
                alpha <= previous + 1e-12,
                "the x ramp must not rise at {x}: {previous} -> {alpha}"
            );
            previous = alpha;
        }
        assert_eq!(
            veil_alpha(&spec, default_band(), 1.0, plateau_y * 0.5, 1.0),
            0.0
        );

        let mut previous = 1.0;
        for step in 0..=400 {
            let y = f64::from(step) / 400.0;
            let alpha = veil_alpha(&spec, default_band(), plateau_x * 0.5, y, 1.0);
            assert!(
                alpha <= previous + 1e-12,
                "the y ramp must not rise at {y}: {previous} -> {alpha}"
            );
            previous = alpha;
        }
        assert_eq!(
            veil_alpha(&spec, default_band(), plateau_x * 0.5, 1.0, 1.0),
            0.0
        );
        assert_eq!(veil_alpha(&spec, default_band(), 1.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn veil_hands_off_from_the_plateau_without_an_edge() {
        let spec = default_spec();
        let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
        let y = plateau_y * 0.5;
        let epsilon = 1e-4;

        let before = veil_alpha(&spec, default_band(), plateau_x - epsilon, y, 1.0);
        let at = veil_alpha(&spec, default_band(), plateau_x, y, 1.0);
        let after = veil_alpha(&spec, default_band(), plateau_x + epsilon, y, 1.0);
        assert!((before - at).abs() < 1e-9);
        assert_eq!(at, 1.0, "the plateau edge is fully opaque");
        assert!(
            (after - at).abs() < 1e-4,
            "the fade starts with zero slope, got {at} -> {after}"
        );

        // The hand-off is continuous for any configured fade strength: the
        // plateau stays opaque and only the curve past it moves.
        for veil in [0.5, 0.85, 0.95] {
            let spec = StandInControlsPresentationSpec {
                band_veil_alpha: veil,
                ..default_spec()
            };
            let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, default_band());
            let y = plateau_y * 0.5;
            let at = veil_alpha(&spec, default_band(), plateau_x, y, 1.0);
            let after = veil_alpha(&spec, default_band(), plateau_x + epsilon, y, 1.0);
            assert_eq!(at, 1.0, "the plateau ignores band_veil_alpha={veil}");
            assert!(
                (after - at).abs() < 1e-4,
                "veil {veil}: the plateau edge jumps {at} -> {after}"
            );

            // Dense sampling across the whole axis: the opaque plateau, the
            // hand-off, and the fade never step.
            let mut previous = 1.0;
            for step in 1..=2000 {
                let x = f64::from(step) / 2000.0;
                let alpha = veil_alpha(&spec, default_band(), x, y, 1.0);
                assert!(
                    (previous - alpha).abs() < 0.02,
                    "veil {veil}: jump at {x}: {previous} -> {alpha}"
                );
                previous = alpha;
            }
        }

        // No hard edge anywhere along the axis: a 1/1000 step never jumps.
        let mut previous = veil_alpha(&spec, default_band(), 0.0, y, 1.0);
        for step in 1..=1000 {
            let x = f64::from(step) / 1000.0;
            let alpha = veil_alpha(&spec, default_band(), x, y, 1.0);
            assert!(
                (previous - alpha).abs() < 0.02,
                "jump at {x}: {previous} -> {alpha}"
            );
            previous = alpha;
        }
    }

    #[test]
    fn a_clamped_band_keeps_the_plateau_over_the_cluster() {
        let spec = default_spec();

        // A stand-in between the 84pt minimum and the 120pt design band gets a
        // clamped band whose ramp is stretched to its real width, so the
        // plateau must still measure 73 x 27 points on screen.
        let narrow = Size::new(84.0, 36.0);
        let (plateau_x, plateau_y) = veil_plateau_fractions(&spec, narrow);
        assert!((plateau_x * narrow.width - 73.0).abs() < 1e-9);
        assert!((plateau_y * narrow.height - 27.0).abs() < 1e-9);
        assert_eq!(
            veil_alpha(&spec, narrow, 69.0 / 84.0, 23.0 / 36.0, 1.0),
            1.0,
            "the baked lights still sit inside the opaque plateau after clamping"
        );

        // A band smaller than the cluster in either axis holds full alpha on
        // that whole axis.
        let tiny = Size::new(60.0, 20.0);
        assert_eq!(veil_plateau_fractions(&spec, tiny), (1.0, 1.0));

        // The rasterised ramp follows the band's real size.
        let band_layer = CALayer::new();
        let control_layer = CALayer::new();
        let mut layers = StandInControlLayers::new(spec, &band_layer, &control_layer);
        layers.set_standin_size(narrow);
        assert_eq!(layers.ramp_band, Some(narrow));
        assert!(
            unsafe { layers.veil.as_ref().expect("veil").contents() }.is_some(),
            "the veil is re-rasterised for the clamped band"
        );
    }

    #[test]
    fn the_plateau_is_opaque_while_the_fade_stays_configurable() {
        let soft = StandInControlsPresentationSpec {
            band_veil_alpha: 0.5,
            ..default_spec()
        };
        let (plateau_x, plateau_y) = veil_plateau_fractions(&soft, default_band());
        assert_eq!(
            veil_alpha(&soft, default_band(), plateau_x * 0.5, plateau_y * 0.5, 1.0),
            1.0,
            "the plateau over the cluster is a spec, not a configurable strength"
        );

        // Past the plateau (and its hand-off) the configured alpha still sets
        // the fade strength: alpha scales linearly with band_veil_alpha.
        let (fade_x, fade_y) = (0.8, 0.8);
        let default_alpha = veil_alpha(&default_spec(), default_band(), fade_x, fade_y, 1.0);
        for (veil, expected_ratio) in [(0.5, 0.5 / 0.85), (0.95, 0.95 / 0.85)] {
            let spec = StandInControlsPresentationSpec {
                band_veil_alpha: veil,
                ..default_spec()
            };
            let alpha = veil_alpha(&spec, default_band(), fade_x, fade_y, 1.0);
            assert!(alpha < 1.0, "veil {veil}: the fade is not opaque");
            assert!(
                (alpha - default_alpha * expected_ratio).abs() < 1e-9,
                "veil {veil}: {alpha} should be {expected_ratio} of {default_alpha}"
            );
        }

        // The exponent still shapes the falloff once the plateau ends.
        let steep = StandInControlsPresentationSpec {
            band_fade_exponent: 3.0,
            ..default_spec()
        };
        let x = ((plateau_x + 1.0) / 2.0).min(0.95);
        assert!(
            veil_alpha(&steep, default_band(), x, plateau_y * 0.5, 1.0)
                < veil_alpha(&default_spec(), default_band(), x, plateau_y * 0.5, 1.0)
        );

        // `veil_alpha_at` keeps its axis semantics for direct callers.
        assert_eq!(veil_alpha_at(1.0, 0.0, 0.85, 1.2, 0.0, 0.0), 0.0);
        assert_eq!(veil_alpha_at(0.0, 1.0, 0.85, 1.2, 0.0, 0.0), 0.0);
        assert_eq!(veil_alpha_at(0.5, 0.5, 0.85, 1.2, 0.75, 0.75), 1.0);
    }

    #[test]
    fn appkit_frames_flip_the_top_left_domain_origin() {
        let rect = Rect::new(10.0, 9.0, 120.0, 44.0);
        let frame = flipped_frame(rect, 300.0);
        assert_eq!(frame.origin.x, 10.0);
        assert_eq!(frame.origin.y, 300.0 - 9.0 - 44.0);
        assert_eq!(unflipped_frame(frame, 300.0), rect);
    }
}
