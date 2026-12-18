//! The decoded picture one stand-in's snapshot view shows (Item #162).
//!
//! The snapshot worker hands over the capture already decoded; the main thread
//! only wraps those pixels in a `CGImage`/`NSImage`. Pure PNG fixtures (tests,
//! legacy callers) still take the decode fallback. The picture is cached per
//! capture so a repeated present does no extra work, and it is always the
//! sharp capture: the whole-picture Gaussian blur was removed in Item 202.

use crate::snapshot_image;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;
use objc2_foundation::NSSize;
use spool_domain::WindowScreenshot;

/// A decoded capture, ready for both the picture view and the band's crop.
pub(super) struct DecodedPicture {
    /// The decoded capture; the band crops this same image.
    pub(super) image: CFRetained<CGImage>,
    /// The image installed in the picture view.
    pub(super) view_image: Retained<NSImage>,
}

#[derive(Default)]
pub(super) struct SnapshotPictureCache {
    current: Option<(WindowScreenshot, DecodedPicture)>,
    /// How many pictures were decoded and installed for this stand-in. A
    /// repeated present of one capture must not raise it.
    installed: u64,
}

impl SnapshotPictureCache {
    /// Pictures decoded for this stand-in so far.
    pub(super) const fn installed(&self) -> u64 {
        self.installed
    }

    /// Drop the picture. A blank stand-in must not keep a stale frame that a
    /// later `Snapshot(None)` could resurrect.
    pub(super) fn clear(&mut self) {
        self.current = None;
    }

    /// The decoded picture for `screenshot`, built at most once per capture,
    /// and whether it was built now.
    ///
    /// Worker captures carry pre-decoded sharp RGBA and are wrapped directly
    /// with no PNG decode on the main thread. Pure PNG fixtures fall back to
    /// the decode path. The same `CGImage` feeds the view and the band.
    ///
    /// A reused picture is not installed again: assigning a large image to the
    /// view makes AppKit re-render it for display, which cost the engine loop
    /// another 68ms for a present that had nothing new to show.
    pub(super) fn picture(
        &mut self,
        screenshot: &WindowScreenshot,
    ) -> Option<(bool, &DecodedPicture)> {
        let cached = self
            .current
            .as_ref()
            .is_some_and(|(cached, _)| cached == screenshot);
        let decoded_now = !cached;
        if decoded_now {
            let (image, view_image) = Self::build_picture(screenshot)?;
            self.current = Some((screenshot.clone(), DecodedPicture { image, view_image }));
            self.installed += 1;
        }
        self.current
            .as_ref()
            .map(|(_, picture)| (decoded_now, picture))
    }

    /// Build the picture for one capture. Pre-decoded buffers from the
    /// snapshot worker are wrapped directly; a pure PNG fixture falls back to
    /// PNG decode.
    fn build_picture(
        screenshot: &WindowScreenshot,
    ) -> Option<(CFRetained<CGImage>, Retained<NSImage>)> {
        if let Some(rgba) = &screenshot.decoded_rgba
            && let Some(image) = Self::wrap_rgba(rgba)
        {
            let view_image = Self::view_image(&image, screenshot);
            return Some((image, view_image));
        }
        let decoded = snapshot_image::decode_png(&screenshot.data)?;
        let view_image = Self::view_image_from_data(screenshot).unwrap_or_else(|| {
            NSImage::initWithCGImage_size(NSImage::alloc(), &decoded, Self::point_size(screenshot))
        });
        Some((decoded, view_image))
    }

    fn view_image(image: &CGImage, screenshot: &WindowScreenshot) -> Retained<NSImage> {
        NSImage::initWithCGImage_size(NSImage::alloc(), image, Self::point_size(screenshot))
    }

    fn wrap_rgba(pixels: &spool_domain::RgbaPixels) -> Option<CFRetained<CGImage>> {
        if !pixels.is_well_formed() {
            return None;
        }
        snapshot_image::image_from_rgba(
            &pixels.bytes,
            pixels.width as usize,
            pixels.height as usize,
        )
    }

    /// The capture's own PNG bytes as an `NSImage`, unchanged.
    fn view_image_from_data(screenshot: &WindowScreenshot) -> Option<Retained<NSImage>> {
        let data = unsafe {
            objc2_foundation::NSData::dataWithBytes_length(
                screenshot.data.as_ptr() as *const std::ffi::c_void,
                screenshot.data.len(),
            )
        };
        NSImage::initWithData(NSImage::alloc(), &data)
    }

    /// The picture spans the capture's pixel size in points; the picture view
    /// stretches it across the stand-in bounds either way.
    fn point_size(screenshot: &WindowScreenshot) -> NSSize {
        NSSize::new(
            f64::from(screenshot.pixel_width),
            f64::from(screenshot.pixel_height),
        )
    }
}
