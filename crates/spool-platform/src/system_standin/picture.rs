//! The decoded picture one stand-in's snapshot view shows (Item #162).
//!
//! The capture arrives already blurred: the pass that softens it runs once on
//! the snapshot worker's thread, where the decoded `CGImage` already exists.
//! What is left for the engine loop is a decode, and a layout episode presents
//! the *same* capture many times (the first frame, then the episode's endpoint
//! bookkeeping, then every settle that re-applies content). Decoding a
//! 2286x2050 PNG on the engine thread for each of those is the remaining
//! synchronous cost, so the decode is cached here and keyed by the capture
//! itself: same picture bytes and same blur radius answers the picture already
//! decoded, a different capture decodes once.
//!
//! The radius is part of the key and not only of the bytes: the same bytes
//! blurred with another radius are another picture (Item #159's configured
//! radius can change between runs), and handing back the wrong one would show
//! a stale softness.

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
}

#[derive(Default)]
pub(super) struct SnapshotPictureCache {
    current: Option<(WindowScreenshot, DecodedPicture)>,
    /// How many pictures were decoded and installed for this stand-in. A
    /// repeated present of one capture must not raise it: this is the
    /// observable half of "the same capture is only prepared once".
    installed: u64,
}

impl SnapshotPictureCache {
    /// Pictures decoded for this stand-in so far.
    pub(super) const fn installed(&self) -> u64 {
        self.installed
    }

    /// The decoded picture for `screenshot`, decoding at most once per
    /// capture, and whether it was decoded now.
    ///
    /// Blur off keeps today's path byte for byte: the capture's own PNG is
    /// handed to `NSImage` unchanged, so the picture is the capture's pixels
    /// and not a re-encode of them. With blur on, the already-blurred capture
    /// is decoded into the `CGImage` the view and the band share.
    ///
    /// A reused picture is not installed again: assigning a 2286x2050 image to
    /// the view makes AppKit re-render it for display, which cost the engine
    /// loop another 68ms for a present that had nothing new to show. Only a
    /// freshly decoded picture touches the views.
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
            let image = snapshot_blur::decode_png(&screenshot.data)?;
            let view_image = if screenshot.blur_radius == 0 {
                Self::view_image_from_data(screenshot).or_else(|| {
                    Some(NSImage::initWithCGImage_size(
                        NSImage::alloc(),
                        &image,
                        Self::point_size(screenshot),
                    ))
                })?
            } else {
                NSImage::initWithCGImage_size(
                    NSImage::alloc(),
                    &image,
                    Self::point_size(screenshot),
                )
            };
            self.current = Some((screenshot.clone(), DecodedPicture { image, view_image }));
            self.installed += 1;
        }
        self.current
            .as_ref()
            .map(|(_, picture)| (decoded_now, picture))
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
