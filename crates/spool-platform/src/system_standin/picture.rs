//! The decoded picture one stand-in's snapshot view shows (Item #162).
//!
//! Captures arrive sharp: the blur is decided by the stand-in's current
//! [`StandInMode`](spool_domain::StandInMode) and the controls presentation
//! spec, so switching between `Transition` and `Resident` needs no re-capture.
//! The decode (and, when needed, blur) happens at most once per capture and
//! effective radius: a layout episode presents the same capture many times,
//! and re-decoding a 2286x2050 PNG on the engine thread for each of those is
//! the remaining synchronous cost. The cache is keyed by the capture and the
//! effective radius, so handing back a picture at the wrong softness is
//! impossible.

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

    /// The decoded picture for `screenshot` at `blur_radius`, decoding and
    /// blurring at most once per capture and radius, and whether it was
    /// decoded now.
    ///
    /// Blur off keeps the capture's own PNG byte for byte: the capture's own
    /// bytes are handed to `NSImage` unchanged, so the picture is the capture's
    /// pixels and not a re-encode of them. With blur on, the decoded capture is
    /// softened once and the same `CGImage` feeds the view and the band.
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
            let decoded = snapshot_blur::decode_png(&screenshot.data)?;
            let (image, view_image, applied_radius) = if blur_radius == 0 {
                let view_image = Self::view_image_from_data(screenshot).or_else(|| {
                    Some(NSImage::initWithCGImage_size(
                        NSImage::alloc(),
                        &decoded,
                        Self::point_size(screenshot),
                    ))
                })?;
                (decoded, view_image, 0)
            } else {
                match snapshot_blur::blur_image(&decoded, blur_radius) {
                    Some(blurred) => {
                        let view_image = NSImage::initWithCGImage_size(
                            NSImage::alloc(),
                            &blurred,
                            Self::point_size(screenshot),
                        );
                        (blurred, view_image, blur_radius)
                    }
                    None => {
                        let view_image = NSImage::initWithCGImage_size(
                            NSImage::alloc(),
                            &decoded,
                            Self::point_size(screenshot),
                        );
                        (decoded, view_image, 0)
                    }
                }
            };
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
