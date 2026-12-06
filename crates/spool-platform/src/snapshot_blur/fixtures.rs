//! Pixels and `CGImage`s the blur tests build by hand.

use objc2_core_foundation::{CFMutableData, CFRetained, CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGImage, CGImageAlphaInfo,
};
use objc2_image_io::CGImageDestination;

pub(super) fn step_edge(width: usize, height: usize) -> Vec<u8> {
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
pub(super) fn edge_sharpness(rgba: &[u8], width: usize, height: usize) -> u32 {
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

pub(super) fn bitmap(width: usize, height: usize, rgba: &[u8]) -> CFRetained<CGImage> {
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

pub(super) fn pixels(image: &CGImage) -> Vec<u8> {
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

pub(super) fn png_bytes(image: &CGImage) -> Vec<u8> {
    let png = CFMutableData::new(None, 0).unwrap();
    let destination = unsafe {
        CGImageDestination::with_data(&png, &CFString::from_static_str("public.png"), 1, None)
    }
    .unwrap();
    unsafe { destination.add_image(image, None) };
    assert!(unsafe { destination.finalize() });
    png.to_vec()
}
