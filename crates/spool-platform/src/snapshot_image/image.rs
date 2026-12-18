//! The capture's bitmap side: extract sharp RGBA, decode a PNG fixture, or wrap
//! pre-decoded RGBA in a `CGImage`.

use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetData, CGBitmapInfo, CGColorRenderingIntent,
    CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_image_io::CGImageSource;

/// Channels per pixel in the RGBA buffer (`PremultipliedLast`).
const CHANNELS: usize = 4;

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
