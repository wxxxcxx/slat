//! The decoded picture one stand-in's snapshot view shows (Item #162).
//!
//! The snapshot worker hands over the capture already decoded and, when
//! Resident blur is configured, already softened; the main thread only wraps
//! those pixels in a `CGImage`/`NSImage`. Switching between `Transition` and
//! `Resident` picks the sharp or pre-blurred variant without re-capturing or
//! blurring on the engine loop. Pure PNG fixtures (tests, legacy callers)
//! still take the decode/blur fallback, and the picture is cached per capture
//! and effective radius so a repeated present does no extra work.

use crate::snapshot_blur;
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
    /// Pixel radius actually applied; `0` when the picture is the sharp
    /// capture (blur off, or the blur could not be applied).
    pub(super) blur_radius: usize,
}

#[derive(Default)]
pub(super) struct SnapshotPictureCache {
    current: Option<(WindowScreenshot, usize, DecodedPicture)>,
    /// The newest sharp capture, kept so a mode change can re-render at another
    /// radius without asking the worker for a new frame.
    source: Option<WindowScreenshot>,
    /// How many pictures were decoded and installed for this stand-in. A
    /// repeated present of one capture and one radius must not raise it.
    installed: u64,
}

impl SnapshotPictureCache {
    /// Pictures decoded for this stand-in so far.
    pub(super) const fn installed(&self) -> u64 {
        self.installed
    }

    /// The retained sharp capture, for a mode-driven re-render.
    pub(super) fn source_screenshot(&self) -> Option<WindowScreenshot> {
        self.source.clone()
    }

    /// Drop the picture and source. A blank stand-in must not keep a stale
    /// frame that a later `Snapshot(None)` could resurrect.
    pub(super) fn clear(&mut self) {
        self.current = None;
        self.source = None;
    }

    /// The decoded picture for `screenshot` at `blur_radius`, built at most
    /// once per capture and radius, and whether it was built now.
    ///
    /// Worker captures carry pre-decoded sharp RGBA and, when blur is enabled,
    /// a pre-baked blurred variant; both are wrapped directly with no PNG
    /// decode or blur on the main thread. Pure PNG fixtures fall back to the
    /// decode/blur path. The same `CGImage` feeds the view and the band.
    ///
    /// A reused picture is not installed again: assigning a large image to the
    /// view makes AppKit re-render it for display, which cost the engine loop
    /// another 68ms for a present that had nothing new to show.
    pub(super) fn picture(
        &mut self,
        screenshot: &WindowScreenshot,
        blur_radius: usize,
    ) -> Option<(bool, &DecodedPicture)> {
        self.source = Some(screenshot.clone());
        let cached = self
            .current
            .as_ref()
            .is_some_and(|(cached, radius, _)| cached == screenshot && *radius == blur_radius);
        let decoded_now = !cached;
        if decoded_now {
            let (image, view_image, applied_radius) = Self::build_picture(screenshot, blur_radius)?;
            self.current = Some((
                screenshot.clone(),
                blur_radius,
                DecodedPicture {
                    image,
                    view_image,
                    blur_radius: applied_radius,
                },
            ));
            self.installed += 1;
        }
        self.current
            .as_ref()
            .map(|(_, _, picture)| (decoded_now, picture))
    }

    /// Build the picture for one capture and radius. Pre-decoded / pre-blurred
    /// buffers from the snapshot worker are wrapped directly; only a pure PNG
    /// fixture (no pre-decoded fields) falls back to PNG decode and CPU blur.
    fn build_picture(
        screenshot: &WindowScreenshot,
        blur_radius: usize,
    ) -> Option<(CFRetained<CGImage>, Retained<NSImage>, usize)> {
        if blur_radius > 0
            && let Some(blurred) = &screenshot.blurred_rgba
            && let Some(image) = Self::wrap_rgba(&blurred.pixels)
        {
            let view_image = NSImage::initWithCGImage_size(
                NSImage::alloc(),
                &image,
                Self::point_size(screenshot),
            );
            return Some((image, view_image, blurred.radius_pixels as usize));
        }
        if blur_radius == 0
            && let Some(rgba) = &screenshot.decoded_rgba
            && let Some(image) = Self::wrap_rgba(rgba)
        {
            let view_image = NSImage::initWithCGImage_size(
                NSImage::alloc(),
                &image,
                Self::point_size(screenshot),
            );
            return Some((image, view_image, 0));
        }
        let decoded = screenshot
            .decoded_rgba
            .as_ref()
            .and_then(Self::wrap_rgba)
            .or_else(|| snapshot_blur::decode_png(&screenshot.data))?;
        if blur_radius == 0 {
            let view_image = Self::view_image_from_data(screenshot).or_else(|| {
                Some(NSImage::initWithCGImage_size(
                    NSImage::alloc(),
                    &decoded,
                    Self::point_size(screenshot),
                ))
            })?;
            return Some((decoded, view_image, 0));
        }
        match snapshot_blur::blur_image(&decoded, blur_radius) {
            Some(blurred) => {
                let view_image = NSImage::initWithCGImage_size(
                    NSImage::alloc(),
                    &blurred,
                    Self::point_size(screenshot),
                );
                Some((blurred, view_image, blur_radius))
            }
            None => {
                let view_image = NSImage::initWithCGImage_size(
                    NSImage::alloc(),
                    &decoded,
                    Self::point_size(screenshot),
                );
                Some((decoded, view_image, 0))
            }
        }
    }

    fn wrap_rgba(pixels: &spool_domain::RgbaPixels) -> Option<CFRetained<CGImage>> {
        if !pixels.is_well_formed() {
            return None;
        }
        snapshot_blur::image_from_rgba(&pixels.bytes, pixels.width as usize, pixels.height as usize)
    }

    /// Re-render the retained sharp capture at `blur_radius`. Returns `None`
    /// when no capture has arrived yet.
    pub(super) fn rerender(&mut self, blur_radius: usize) -> Option<(bool, &DecodedPicture)> {
        let screenshot = self.source.clone()?;
        self.picture(&screenshot, blur_radius)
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
