//! The capture's bitmap side: decode the PNG or wrap pre-decoded RGBA, blur
//! the pixels and hand the picture back at the capture's own size. The pixel
//! budget bounds the work; the kernel does it.

use super::kernel::gaussian_like_blur;
use super::{CHANNELS, MAX_BLUR_PIXELS};
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGBitmapInfo,
    CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_image_io::CGImageSource;

/// Extract the capture's pixels as premultiplied RGBA8888 at its own pixel
/// size. Runs on the capture thread so the presenter never decodes or draws a
/// bitmap on the engine loop.
pub(crate) fn rgba_pixels(image: &CGImage) -> Option<Vec<u8>> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0 || height == 0 {
        return None;
    }
    let space = CGColorSpace::new_device_rgb()?;
    let context = bitmap_context(width, height, &space)?;
    CGContext::draw_image(Some(&context), pixel_rect(width, height), Some(image));
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    if data.is_null() {
        return None;
    }
    let pixels = unsafe { std::slice::from_raw_parts(data, width * height * CHANNELS) };
    Some(pixels.to_vec())
}

/// The softened RGBA pixels of `image` at its own pixel size, ready to be
/// wrapped directly into a picture on the main thread. `sharp` is the same
/// image's already-extracted RGBA so an in-budget blur avoids redrawing the
/// source; past the pixel budget the downscale/upscale path still runs.
pub(crate) fn blurred_rgba_pixels_from_sharp(
    image: &CGImage,
    sharp: &[u8],
    radius: usize,
) -> Option<Vec<u8>> {
    if radius == 0 {
        return None;
    }
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0
        || height == 0
        || sharp.len() != width.checked_mul(height)?.checked_mul(CHANNELS)?
    {
        return None;
    }
    let (blur_width, blur_height) = blur_bitmap_size(width, height);
    if (blur_width, blur_height) == (width, height) {
        let mut pixels = sharp.to_vec();
        gaussian_like_blur(&mut pixels, width, height, radius);
        return Some(pixels);
    }
    let blurred = blur_image(image, radius)?;
    rgba_pixels(&blurred)
}

/// Wrap pre-decoded premultiplied RGBA8888 bytes into a `CGImage` without
/// decoding or blurring anything.
pub(crate) fn image_from_rgba(
    bytes: &[u8],
    width: usize,
    height: usize,
) -> Option<CFRetained<CGImage>> {
    let expected = width.checked_mul(height)?.checked_mul(CHANNELS)?;
    if width == 0 || height == 0 || bytes.len() != expected {
        return None;
    }
    let data = unsafe { CFData::new(None, bytes.as_ptr(), bytes.len() as isize) }?;
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0);
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            CHANNELS * 8,
            width * CHANNELS,
            Some(&space),
            info,
            Some(&provider),
            std::ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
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
/// A source past [`MAX_BLUR_PIXELS`] is downscaled for the blur and scaled back
/// up, so the returned image keeps the source's pixel size (the picture layer
/// and its point size must not change with the blur) while the work is bounded.
pub(crate) fn blur_image(image: &CGImage, radius: usize) -> Option<CFRetained<CGImage>> {
    if radius == 0 {
        return None;
    }
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0 || height == 0 {
        return None;
    }
    let (blur_width, blur_height) = blur_bitmap_size(width, height);
    let downscaled = (blur_width, blur_height) != (width, height);
    // Shrinking the bitmap shrinks the pixels a radius covers: the same radius
    // would read as a stronger blur on screen. Scale it with the bitmap.
    let radius = if downscaled {
        blur_radius_at_scale(radius, blur_width, width)
    } else {
        radius
    };
    let space = CGColorSpace::new_device_rgb()?;
    let context = bitmap_context(blur_width, blur_height, &space)?;
    CGContext::draw_image(
        Some(&context),
        pixel_rect(blur_width, blur_height),
        Some(image),
    );
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    if data.is_null() {
        return None;
    }
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(data, blur_width * blur_height * CHANNELS) };
    gaussian_like_blur(pixels, blur_width, blur_height, radius);
    let blurred = CGBitmapContextCreateImage(Some(&context))?;
    if !downscaled {
        return Some(blurred);
    }
    // The caller expects the source's pixel size: draw the bounded bitmap back
    // up to it. Upscaling a blurred picture adds no sharpness, so the result is
    // the same softness at the cost the budget allows.
    let context = bitmap_context(width, height, &space)?;
    CGContext::draw_image(Some(&context), pixel_rect(width, height), Some(&blurred));
    CGBitmapContextCreateImage(Some(&context))
}

/// Size of the bitmap one blur actually works on for a `width x height` source.
///
/// Inside the budget that is the source size itself. Past it the source shrinks
/// by one factor for both axes, so the aspect ratio is preserved.
pub(super) fn blur_bitmap_size(width: usize, height: usize) -> (usize, usize) {
    let pixels = width.saturating_mul(height);
    if width == 0 || height == 0 || pixels <= MAX_BLUR_PIXELS {
        return (width, height);
    }
    let factor = (MAX_BLUR_PIXELS as f64 / pixels as f64).sqrt();
    let mut width = ((width as f64 * factor).round() as usize).clamp(1, width);
    let mut height = ((height as f64 * factor).round() as usize).clamp(1, height);
    // Rounding can land one pixel over the budget; shave the wider axis.
    while width.saturating_mul(height) > MAX_BLUR_PIXELS {
        if width >= height {
            width -= 1;
        } else {
            height -= 1;
        }
        if width == 0 || height == 0 {
            break;
        }
    }
    (width, height)
}

/// The radius equivalent to `radius` pixels after a bitmap shrinks from
/// `source_width` to `blur_width`. A non-zero radius stays non-zero: a radius
/// that rounds to zero would silently show the capture sharp.
pub(super) fn blur_radius_at_scale(radius: usize, blur_width: usize, source_width: usize) -> usize {
    if source_width == 0 {
        return radius;
    }
    let scaled = (radius as f64 * blur_width as f64 / source_width as f64).round();
    (scaled as usize).max(1)
}

fn bitmap_context(
    width: usize,
    height: usize,
    space: &CFRetained<CGColorSpace>,
) -> Option<CFRetained<CGContext>> {
    unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            width * CHANNELS,
            Some(space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
}

fn pixel_rect(width: usize, height: usize) -> CGRect {
    CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(
            width as objc2_core_foundation::CGFloat,
            height as objc2_core_foundation::CGFloat,
        ),
    )
}
