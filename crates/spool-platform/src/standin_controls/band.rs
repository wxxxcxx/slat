use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CFData, CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGContext, CGImage, CGImageAlphaInfo, CGInterpolationQuality, CGMutablePath,
};
use objc2_image_io::CGImageSource;
use spool_domain::{
    BAND_VEIL_PLATEAU_TRANSITION, PresentationColor, Rect, Size, StandInControl,
    StandInControlsPresentationSpec, standin_control_plateau_size,
};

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
pub(super) fn veil_plateau_fractions(
    spec: &StandInControlsPresentationSpec,
    band: Size,
) -> (f64, f64) {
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
pub(super) fn veil_alpha(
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
pub(super) fn ramp_image(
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

/// Crop the stand-in's top-left band from the sharp snapshot and downsample it
/// for the overlay layer. No blur is applied: the picture and the band both
/// come from the sharp capture.
pub(super) fn band_snapshot_image(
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

/// The system's template symbol recoloured to `tint`.
///
/// The symbol is rasterised first, then its coverage (the alpha channel) is
/// rewritten as a premultiplied `tint` pixel. That keeps the template
/// semantics the old fixed-black raster lost: the same `×`/`−`/`+` can be
/// tinted towards the focused button's hue or drawn mid grey on the inactive
/// light without re-baking a different image per state.
///
/// The glyph's shape and tint are both unverified against a live hover raster
/// (see the ticket's 未核实 note); this only follows the system convention of a
/// template symbol drawn in the button's own darker colour.
pub(super) fn tinted_glyph_image(
    control: StandInControl,
    tint: PresentationColor,
) -> Option<CFRetained<CGImage>> {
    let source = glyph_image(control)?;
    let width = CGImage::width(Some(&source));
    let height = CGImage::height(Some(&source));
    if width == 0 || height == 0 {
        return None;
    }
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
    // Drawing the source into the context keeps its visual orientation and
    // leaves its coverage in the alpha channel; only the colour channels are
    // replaced below.
    CGContext::draw_image(
        Some(&context),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as CGFloat, height as CGFloat),
        ),
        Some(&source),
    );
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    if data.is_null() {
        return None;
    }
    let (red, green, blue, alpha) = tint.rgba8();
    let tint_alpha = f64::from(alpha) / 255.0;
    for pixel in 0..width * height {
        let offset = pixel * 4;
        let coverage = unsafe { f64::from(*data.add(offset + 3)) } / 255.0 * tint_alpha;
        unsafe {
            *data.add(offset) = (f64::from(red) * coverage) as u8;
            *data.add(offset + 1) = (f64::from(green) * coverage) as u8;
            *data.add(offset + 2) = (f64::from(blue) * coverage) as u8;
            *data.add(offset + 3) = (255.0 * coverage) as u8;
        }
    }
    CGBitmapContextCreateImage(Some(&context))
}

/// The stroked rounded-rectangle path for a layer in its own coordinate space.
pub(crate) fn rounded_path(rect: Rect, corner_radius: f64) -> CFRetained<CGMutablePath> {
    let cg_rect = CGRect::new(
        CGPoint::new(rect.origin.x, rect.origin.y),
        CGSize::new(rect.size.width, rect.size.height),
    );
    let radius = corner_radius.clamp(0.0, cg_rect.size.width.min(cg_rect.size.height) / 2.0);
    let path = CGMutablePath::new();
    // SAFETY: `path` is a fresh mutable path and a null transform means
    // identity; the corner radii are non-negative and clamped to the rect.
    unsafe {
        CGMutablePath::add_rounded_rect(Some(&path), std::ptr::null(), cg_rect, radius, radius);
    }
    path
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
pub(super) fn image_contents(image: &CFRetained<CGImage>) -> &AnyObject {
    unsafe { &*(image.as_ref() as *const CGImage).cast::<AnyObject>() }
}
