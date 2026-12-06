//! Gaussian-like blur for the stand-in snapshot (Item #159).
//!
//! The snapshot Proxy shows the real window's capture, so the picture must read
//! as a *stand-in* rather than as the window itself. The capture is therefore
//! softened once, on the way from `Capture` to the presenter: the main picture
//! and the band's crop come from the same already-blurred image, so the two
//! cannot disagree about how soft the snapshot is.
//!
//! The blur is three separable box passes over the premultiplied RGBA bitmap.
//! Three box passes approximate a Gaussian closely enough to read as one, cost
//! O(width * height) per axis regardless of the radius, and need no Apple
//! imaging framework: everything below is arithmetic on `[u8]`. A future swap to
//! `CIGaussianBlur` would be an internal replacement of [`blur_image`].

use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGContext, CGImage, CGImageAlphaInfo,
};
use objc2_image_io::CGImageSource;

/// Channels per pixel in the RGBA buffer (`PremultipliedLast`).
const CHANNELS: usize = 4;

/// Box passes per blur. Three passes turn one box into a piecewise quadratic
/// kernel, which is the accepted cheap approximation of a Gaussian.
const BLUR_PASSES: usize = 3;

/// One blur request's radius in pixels, from the configured radius in points
/// and the backing scale the capture was taken at.
///
/// `radius_points = 0` is the identity: no pixel is touched. A non-positive
/// scale means the stand-in has no point width yet, which also means no blur.
pub(crate) fn blur_radius_pixels(radius_points: f64, pixel_width: u32, point_width: f64) -> usize {
    if radius_points <= 0.0 || point_width <= 0.0 || !radius_points.is_finite() {
        return 0;
    }
    let scale = f64::from(pixel_width) / point_width;
    if !scale.is_finite() || scale <= 0.0 {
        return 0;
    }
    (radius_points * scale).round().max(0.0) as usize
}

/// Blur the whole RGBA bitmap in place: three box passes along each axis.
///
/// `radius = 0` returns without touching a byte, which is the documented
/// "blur off" contract (the picture must be the decoded capture, pixel for
/// pixel). Edges clamp (the sample outside the bitmap repeats the nearest
/// inside pixel) so a uniform field stays uniform and no border darkening
/// appears. All four channels blur together: the buffer is premultiplied, so
/// blurring the alpha and the premultiplied colour channels with the same
/// kernel is what keeps a transparent edge from bleeding pure colour.
pub(crate) fn gaussian_like_blur(rgba: &mut [u8], width: usize, height: usize, radius: usize) {
    if radius == 0 || width == 0 || height == 0 {
        return;
    }
    if rgba.len() < width * height * CHANNELS {
        return;
    }
    let mut scratch = rgba.to_vec();
    for _ in 0..BLUR_PASSES {
        // Horizontal: one line per pixel row, four bytes per sample.
        box_blur_axis(
            &scratch,
            rgba,
            height,
            width * CHANNELS,
            CHANNELS,
            width,
            radius,
        );
        // Vertical: one line per pixel column, one row stride per sample.
        box_blur_axis(
            rgba,
            &mut scratch,
            width,
            CHANNELS,
            width * CHANNELS,
            height,
            radius,
        );
        rgba.copy_from_slice(&scratch);
    }
}

/// One box pass over every line of one axis.
///
/// `lines` lines of `line_length` samples each; a line starts `line_span` bytes
/// after the previous one and its samples are `sample_stride` bytes apart. The
/// window sum is maintained incrementally, so the cost does not grow with the
/// radius.
fn box_blur_axis(
    src: &[u8],
    dst: &mut [u8],
    lines: usize,
    line_span: usize,
    sample_stride: usize,
    line_length: usize,
    radius: usize,
) {
    if line_length == 0 {
        return;
    }
    let window = (radius * 2 + 1) as u32;
    let last = line_length - 1;
    for line in 0..lines {
        let base = line * line_span;
        let mut sum = [0u32; CHANNELS];
        // Window at x = 0: the samples `1..=radius` once, the clamped first
        // sample `radius + 1` times (the negative half of the window).
        for offset in 0..=radius {
            add_sample(src, base + offset.min(last) * sample_stride, &mut sum);
        }
        for _ in 0..radius {
            add_sample(src, base, &mut sum);
        }
        for x in 0..line_length {
            for (channel, value) in sum.iter().enumerate() {
                dst[base + x * sample_stride + channel] = ((value + window / 2) / window) as u8;
            }
            if x + 1 == line_length {
                continue;
            }
            // The window slides one sample right: one sample leaves on the
            // left (clamped at the first sample) and one enters on the right
            // (clamped at the last).
            remove_sample(
                src,
                base + x.saturating_sub(radius) * sample_stride,
                &mut sum,
            );
            add_sample(
                src,
                base + (x + 1 + radius).min(last) * sample_stride,
                &mut sum,
            );
        }
    }
}

fn add_sample(src: &[u8], offset: usize, sum: &mut [u32; CHANNELS]) {
    for (channel, value) in sum.iter_mut().enumerate() {
        *value += u32::from(src[offset + channel]);
    }
}

fn remove_sample(src: &[u8], offset: usize, sum: &mut [u32; CHANNELS]) {
    for (channel, value) in sum.iter_mut().enumerate() {
        *value -= u32::from(src[offset + channel]);
    }
}

/// Decode the capture bytes into a `CGImage`. One decode feeds both the
/// picture and the band's crop.
pub(crate) fn decode_png(data: &[u8]) -> Option<CFRetained<CGImage>> {
    let data = unsafe { CFData::new(None, data.as_ptr(), data.len() as isize) }?;
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    unsafe { source.image_at_index(0, None) }
}

/// The blurred copy of `image`, or `None` when the image cannot be decoded into
/// an RGBA bitmap.
///
/// The bitmap is drawn into a device-RGB `PremultipliedLast` context at the
/// image's own pixel size, blurred in place, and handed back as a new image.
pub(crate) fn blur_image(image: &CGImage, radius: usize) -> Option<CFRetained<CGImage>> {
    if radius == 0 {
        return None;
    }
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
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
            width * CHANNELS,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    CGContext::draw_image(
        Some(&context),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(
                width as objc2_core_foundation::CGFloat,
                height as objc2_core_foundation::CGFloat,
            ),
        ),
        Some(image),
    );
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    if data.is_null() {
        return None;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(data, width * height * CHANNELS) };
    gaussian_like_blur(pixels, width, height, radius);
    CGBitmapContextCreateImage(Some(&context))
}

#[cfg(test)]
mod tests {
    use super::{blur_image, blur_radius_pixels, decode_png, gaussian_like_blur};
    use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
        CGImage, CGImageAlphaInfo,
    };

    fn step_edge(width: usize, height: usize) -> Vec<u8> {
        let mut rgba = vec![0u8; width * height * 4];
        for y in 0..height {
            for x in 0..width {
                let value = if x < width / 2 { 0 } else { 255 };
                let offset = (y * width + x) * 4;
                rgba[offset] = value;
                rgba[offset + 1] = value;
                rgba[offset + 2] = value;
                rgba[offset + 3] = 255;
            }
        }
        rgba
    }

    /// Largest brightness step between neighbouring pixels of the middle row:
    /// the sharper the edge, the larger this is. (Total variation is invariant
    /// under a monotone blur — it stays 255 for any step edge — so the metric
    /// has to be the *steepest* step, not their sum.)
    fn edge_sharpness(rgba: &[u8], width: usize, height: usize) -> u32 {
        let row = height / 2;
        let mut steepest = 0;
        let mut previous = u32::from(rgba[(row * width) * 4]);
        for x in 1..width {
            let value = u32::from(rgba[(row * width + x) * 4]);
            steepest = steepest.max(previous.abs_diff(value));
            previous = value;
        }
        steepest
    }

    #[test]
    fn radius_zero_is_the_identity() {
        let mut rgba = step_edge(40, 6);
        let untouched = rgba.clone();
        gaussian_like_blur(&mut rgba, 40, 6, 0);
        assert_eq!(rgba, untouched, "a zero radius must not touch a byte");
    }

    #[test]
    fn edge_softens_more_as_the_radius_grows() {
        let width = 48;
        let height = 5;
        let mut sharpness = Vec::new();
        for radius in [0, 1, 2, 4, 8] {
            let mut rgba = step_edge(width, height);
            gaussian_like_blur(&mut rgba, width, height, radius);
            sharpness.push(edge_sharpness(&rgba, width, height));
        }
        for pair in sharpness.windows(2) {
            assert!(
                pair[1] <= pair[0],
                "a larger radius must not sharpen the edge: {sharpness:?}"
            );
        }
        assert!(
            *sharpness.last().unwrap() < *sharpness.first().unwrap(),
            "some radius must visibly soften the edge: {sharpness:?}"
        );
    }

    #[test]
    fn a_uniform_field_stays_uniform_through_the_clamped_edges() {
        let width = 17;
        let height = 9;
        let mut rgba = vec![0u8; width * height * 4];
        for offset in (0..rgba.len()).step_by(4) {
            rgba[offset] = 10;
            rgba[offset + 1] = 20;
            rgba[offset + 2] = 30;
            rgba[offset + 3] = 255;
        }
        let uniform = rgba.clone();
        gaussian_like_blur(&mut rgba, width, height, 5);
        assert_eq!(
            rgba, uniform,
            "clamped edges must not darken a uniform field at the border"
        );
    }

    #[test]
    fn alpha_softens_with_the_premultiplied_colour() {
        let width = 40;
        let height = 40;
        let mut rgba = vec![0u8; width * height * 4];
        // An opaque white square in the middle of a fully transparent field.
        for y in 16..24 {
            for x in 16..24 {
                let offset = (y * width + x) * 4;
                rgba[offset] = 255;
                rgba[offset + 1] = 255;
                rgba[offset + 2] = 255;
                rgba[offset + 3] = 255;
            }
        }
        gaussian_like_blur(&mut rgba, width, height, 3);
        let center = (20 * width + 20) * 4;
        assert!(
            rgba[center + 3] < 255,
            "the island's alpha must spread into the transparent surroundings"
        );
        for offset in (0..rgba.len()).step_by(4) {
            assert!(
                rgba[offset] <= rgba[offset + 3]
                    && rgba[offset + 1] <= rgba[offset + 3]
                    && rgba[offset + 2] <= rgba[offset + 3],
                "premultiplied colour must never exceed its own alpha"
            );
        }
        assert_eq!(
            rgba[3], 0,
            "a corner far outside the island keeps its transparent alpha"
        );
    }

    #[test]
    fn blur_radius_scales_with_the_backing_scale() {
        assert_eq!(blur_radius_pixels(6.0, 2000, 1000.0), 12);
        assert_eq!(blur_radius_pixels(6.0, 1000, 1000.0), 6);
        assert_eq!(blur_radius_pixels(0.0, 2000, 1000.0), 0, "off is off");
        assert_eq!(
            blur_radius_pixels(-1.0, 2000, 1000.0),
            0,
            "no negative radius"
        );
        assert_eq!(blur_radius_pixels(6.0, 2000, 0.0), 0, "no point width yet");
    }

    fn bitmap(width: usize, height: usize, rgba: &[u8]) -> CFRetained<CGImage> {
        let space = CGColorSpace::new_device_rgb().unwrap();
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
        }
        .unwrap();
        let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
        assert!(!data.is_null());
        unsafe { std::slice::from_raw_parts_mut(data, width * height * 4) }.copy_from_slice(rgba);
        CGBitmapContextCreateImage(Some(&context)).unwrap()
    }

    fn pixels(image: &CGImage) -> Vec<u8> {
        let width = CGImage::width(Some(image));
        let height = CGImage::height(Some(image));
        let space = CGColorSpace::new_device_rgb().unwrap();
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
        }
        .unwrap();
        objc2_core_graphics::CGContext::draw_image(
            Some(&context),
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(width as f64, height as f64),
            ),
            Some(image),
        );
        let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
        assert!(!data.is_null());
        let length = width * height * 4;
        unsafe { std::slice::from_raw_parts(data, length) }.to_vec()
    }

    #[test]
    fn blur_image_softens_a_real_bitmap_and_zero_is_none() {
        let width = 40;
        let height = 8;
        let rgba = step_edge(width, height);
        let source = bitmap(width, height, &rgba);
        assert!(
            blur_image(&source, 0).is_none(),
            "radius 0 keeps the source"
        );
        let blurred = blur_image(&source, 4).unwrap();
        assert_eq!(CGImage::width(Some(&blurred)), width);
        assert_eq!(CGImage::height(Some(&blurred)), height);
        let before = pixels(&source);
        let after = pixels(&blurred);
        assert!(
            edge_sharpness(&after, width, height) < edge_sharpness(&before, width, height),
            "the returned image must be the softened one"
        );
    }

    #[test]
    fn decode_png_answers_the_capture_dimensions() {
        // The camera capture path hands PNG bytes to the presenter, so the
        // decode helper must be the one that produced the blurred copy's size.
        let width = 12;
        let height = 6;
        let rgba = step_edge(width, height);
        let image = bitmap(width, height, &rgba);
        let png = png_bytes(&image);
        let decoded = decode_png(&png).unwrap();
        assert_eq!(CGImage::width(Some(&decoded)), width);
        assert_eq!(CGImage::height(Some(&decoded)), height);
    }

    fn png_bytes(image: &CGImage) -> Vec<u8> {
        use objc2_core_foundation::{CFMutableData, CFString};
        use objc2_image_io::CGImageDestination;
        let png = CFMutableData::new(None, 0).unwrap();
        let destination = unsafe {
            CGImageDestination::with_data(&png, &CFString::from_static_str("public.png"), 1, None)
        }
        .unwrap();
        unsafe { destination.add_image(image, None) };
        assert!(unsafe { destination.finalize() });
        png.to_vec()
    }
}
