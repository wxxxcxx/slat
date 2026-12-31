//! ScreenCaptureKit implementation of the value-level Capture port.
//!
//! The capture buffer must be the window's *current* content size in pixels.
//! ScreenCaptureKit draws the window content at its natural pixel size and only
//! ever scales it *down*: with `scalesToFit` off (the default for still
//! captures) a buffer larger than the live content is padded with transparent
//! pixels instead of scaling the content up. Those pixels survive into the
//! stand-in, whose image view stretches the padded picture across its bounds,
//! so the picture covers only part of the container and the rest reads as blank
//! frosted glass. A buffer *smaller* than the content is safe — the content
//! scales down to fit — which is why stale geometry is visible when a container
//! shrinks and invisible when it grows.
//!
//! Only the CoreGraphics window list is live. `SCShareableContent` — and every
//! `SCWindow` and `SCContentFilter` built from one, including
//! `SCContentFilter::contentRect` — is a snapshot of the window server taken
//! when the content was fetched, and this module caches that content for
//! seconds. Both `contentRect` and `SCWindow::frame` therefore describe the
//! size the window had when the cache was filled, which is exactly the previous
//! parking frame right after Slat resized it.

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::{CFMutableData, CFRetained, CFString};
use objc2_core_graphics::CGImage;
use objc2_foundation::NSError;
use objc2_image_io::CGImageDestination;
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCScreenshotManager, SCShareableContent,
    SCStreamConfiguration,
};
use slat_platform_api::legacy::{Capture, CaptureFailure, RgbaPixels, WindowId, WindowScreenshot};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(2);
const SHAREABLE_CONTENT_CACHE_TTL: Duration = Duration::from_secs(10);

thread_local! {
    static SHAREABLE_CONTENT_CACHE:
        RefCell<Option<(Instant, Retained<SCShareableContent>)>> = const { RefCell::new(None) };
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCapture;

impl SystemCapture {
    /// A capture that extracts the window pixels on the calling (worker)
    /// thread. `Capture::capture` keeps the encoded PNG for probes;
    /// `Capture::capture_decoded` returns pre-decoded sharp RGBA.
    pub const fn new() -> Self {
        Self
    }
    fn shareable_content() -> Result<Retained<SCShareableContent>, CaptureFailure> {
        SHAREABLE_CONTENT_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some((captured_at, content)) = cache.as_ref()
                && captured_at.elapsed() < SHAREABLE_CONTENT_CACHE_TTL
            {
                return Ok(content.clone());
            }
            let content = Self::fetch_shareable_content()?;
            *cache = Some((Instant::now(), content.clone()));
            Ok(content)
        })
    }

    fn invalidate_shareable_content() {
        SHAREABLE_CONTENT_CACHE.with(|cache| {
            *cache.borrow_mut() = None;
        });
    }

    fn selected_window(
        content: &SCShareableContent,
        window_id: WindowId,
    ) -> Option<Retained<objc2_screen_capture_kit::SCWindow>> {
        let windows = unsafe { content.windows() };
        for index in 0..windows.count() {
            let window = windows.objectAtIndex(index);
            if unsafe { window.windowID() } == window_id.0 {
                return Some(window);
            }
        }
        None
    }

    fn fetch_shareable_content() -> Result<Retained<SCShareableContent>, CaptureFailure> {
        let (tx, rx) = mpsc::sync_channel(1);
        let block = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| {
                let result = unsafe { Retained::retain(content) }
                    .map(Retained::into_raw)
                    .map(|pointer| pointer as usize)
                    .ok_or_else(|| error_message(error));
                let _ = tx.send(result);
            },
        );
        unsafe {
            SCShareableContent::getShareableContentWithCompletionHandler(&block);
        }
        let pointer = rx
            .recv_timeout(CALLBACK_TIMEOUT)
            .map_err(|_| {
                CaptureFailure::Unavailable("ScreenCaptureKit content request timed out".into())
            })?
            .map_err(CaptureFailure::Unavailable)?;
        let pointer = NonNull::new(pointer as *mut SCShareableContent).ok_or_else(|| {
            CaptureFailure::Unavailable("ScreenCaptureKit returned no content".into())
        })?;
        unsafe { Retained::from_raw(pointer.as_ptr()) }.ok_or_else(|| {
            CaptureFailure::Unavailable("ScreenCaptureKit returned no content".into())
        })
    }

    fn capture_image(
        filter: &SCContentFilter,
        configuration: &SCStreamConfiguration,
    ) -> Result<CFRetained<CGImage>, CaptureFailure> {
        let (tx, rx) = mpsc::sync_channel(1);
        let block = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
            let result = NonNull::new(image)
                .map(|pointer| unsafe { CFRetained::retain(pointer) })
                .map(CFRetained::into_raw)
                .map(|pointer| pointer.as_ptr() as usize)
                .ok_or_else(|| error_message(error));
            let _ = tx.send(result);
        });
        unsafe {
            SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                filter,
                configuration,
                Some(&block),
            );
        }
        let pointer = rx
            .recv_timeout(CALLBACK_TIMEOUT)
            .map_err(|_| {
                CaptureFailure::Unavailable("ScreenCaptureKit image request timed out".into())
            })?
            .map_err(CaptureFailure::Unavailable)?;
        NonNull::new(pointer as *mut CGImage)
            .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
            .ok_or_else(|| CaptureFailure::Unavailable("ScreenCaptureKit returned no image".into()))
    }
}

impl SystemCapture {
    fn capture_cg_image(&self, window_id: WindowId) -> Result<CFRetained<CGImage>, CaptureFailure> {
        if !super::cg::screen_capture_granted() {
            return Err(CaptureFailure::PermissionDenied);
        }
        let mut content = Self::shareable_content()?;
        let window = match Self::selected_window(&content, window_id) {
            Some(window) => window,
            None => {
                Self::invalidate_shareable_content();
                content = Self::shareable_content()?;
                Self::selected_window(&content, window_id).ok_or_else(|| {
                    CaptureFailure::Unavailable(format!(
                        "window #{} is not in ScreenCaptureKit shareable content",
                        window_id.0
                    ))
                })?
            }
        };
        let filter = unsafe {
            SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
        };
        let configuration = unsafe { SCStreamConfiguration::new() };
        // Read the live geometry immediately before the still capture. The
        // shareable content was located before this, but its geometry is a
        // snapshot; only the window server knows the size the window has right
        // now.
        let live = live_window_size(window_id);
        let content_points = unsafe {
            configuration.setIgnoreShadowsSingleWindow(true);
            configuration.setCaptureResolution(SCCaptureResolutionType::Best);
            let filter_rect = filter.contentRect();
            let snapshot = usable_content_size(filter_rect.size.width, filter_rect.size.height);
            let cached = window.frame().size;
            let content = capture_content_size(live, snapshot, (cached.width, cached.height));
            let (width, height) = capture_pixel_size(content, f64::from(filter.pointPixelScale()));
            configuration.setWidth(width);
            configuration.setHeight(height);
            content
        };
        let _ = content_points;
        Self::capture_image(&filter, &configuration)
    }
}

impl Capture for SystemCapture {
    fn capture(&self, window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
        let image = self.capture_cg_image(window_id)?;
        reject_blank_image(&image, window_id)?;
        encode_png(&image)
    }

    /// Production capture: extract the sharp RGBA pixels here on the snapshot
    /// worker thread. The main thread only wraps the finished buffer in a
    /// `CGImage`; the picture is never blurred.
    fn capture_decoded(&self, window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
        let image = self.capture_cg_image(window_id)?;
        let screenshot = screenshot_from_image(&image)?;
        reject_blank_screenshot(screenshot, window_id)
    }
}

/// A fully transparent capture is not a usable frame: ScreenCaptureKit returns
/// one for a window whose Space is not current (or otherwise off screen). Treat
/// it as a failed capture so the worker keeps retrying instead of caching a
/// transparent picture.
fn reject_blank_screenshot(
    screenshot: WindowScreenshot,
    window_id: WindowId,
) -> Result<WindowScreenshot, CaptureFailure> {
    if !screenshot.has_visible_content() {
        return Err(blank_frame_failure(window_id));
    }
    Ok(screenshot)
}

fn reject_blank_image(image: &CGImage, window_id: WindowId) -> Result<(), CaptureFailure> {
    let Some(sharp) = super::snapshot_image::rgba_pixels(image) else {
        return Ok(());
    };
    let width = CGImage::width(Some(image)) as u32;
    let height = CGImage::height(Some(image)) as u32;
    if !RgbaPixels::new(sharp, width, height).has_visible_pixels() {
        return Err(blank_frame_failure(window_id));
    }
    Ok(())
}

fn blank_frame_failure(window_id: WindowId) -> CaptureFailure {
    CaptureFailure::Unavailable(format!(
        "blank frame (fully transparent) for window #{}",
        window_id.0
    ))
}

/// Live size of one window in points, read from the CoreGraphics window server.
///
/// This is the only geometry source in this module that is not a snapshot:
/// `SCShareableContent`, `SCWindow`, and therefore `SCContentFilter`, all
/// describe the window as it was when the shareable content was fetched. The
/// `None` cases (window unknown to CG or no CG bounds) fall back to the
/// snapshot geometry.
fn live_window_size(window_id: WindowId) -> Option<(f64, f64)> {
    let window = super::cg::window_by_id(window_id).ok().flatten()?;
    let bounds = window.cg_bounds?;
    usable_content_size(bounds.size.width, bounds.size.height)
}

/// Whether a captured size describes a real window, as `(width, height)` in
/// points. A zero, negative, or non-finite rect means the source could not
/// resolve the window.
fn usable_content_size(width: f64, height: f64) -> Option<(f64, f64)> {
    (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
        .then_some((width, height))
}

/// Content size in points used to size the capture buffer.
///
/// Priority: live window-server geometry, then the filter's `contentRect`, then
/// the cached `SCWindow` frame. The last two come from the same
/// shareable-content snapshot and can describe the size the window had before
/// Slat resized it.
fn capture_content_size(
    live: Option<(f64, f64)>,
    snapshot: Option<(f64, f64)>,
    cached: (f64, f64),
) -> (f64, f64) {
    live.or(snapshot).unwrap_or(cached)
}

/// Pixel size of the capture buffer for one window.
///
/// The buffer must match the live content exactly: a larger buffer leaves a
/// transparent band that the stand-in stretches into visible blank glass, and a
/// smaller one makes ScreenCaptureKit scale the content down (harmless, but
/// needlessly lossy).
fn capture_pixel_size(content: (f64, f64), pixel_scale: f64) -> (usize, usize) {
    let scale = pixel_scale.max(1.0);
    (
        (content.0 * scale).round().max(1.0) as usize,
        (content.1 * scale).round().max(1.0) as usize,
    )
}

fn encode_png(image: &CGImage) -> Result<WindowScreenshot, CaptureFailure> {
    let data = CFMutableData::new(None, 0)
        .ok_or_else(|| CaptureFailure::Unavailable("could not allocate PNG data".into()))?;
    let destination = unsafe {
        CGImageDestination::with_data(&data, &CFString::from_static_str("public.png"), 1, None)
    }
    .ok_or_else(|| CaptureFailure::Unavailable("could not create PNG destination".into()))?;
    unsafe {
        destination.add_image(image, None);
    }
    if !unsafe { destination.finalize() } {
        return Err(CaptureFailure::Unavailable(
            "could not encode captured image as PNG".into(),
        ));
    }
    let width = CGImage::width(Some(image)) as u32;
    let height = CGImage::height(Some(image)) as u32;
    Ok(WindowScreenshot {
        data: data.to_vec(),
        pixel_width: width,
        pixel_height: height,
        decoded_rgba: None,
    })
}

/// Build the production screenshot from one captured `CGImage`: the sharp
/// RGBA buffer, wrapped into a `CGImage` on the main thread without decoding
/// PNG or blurring anything.
fn screenshot_from_image(image: &CGImage) -> Result<WindowScreenshot, CaptureFailure> {
    let width = CGImage::width(Some(image)) as u32;
    let height = CGImage::height(Some(image)) as u32;
    let sharp = super::snapshot_image::rgba_pixels(image)
        .ok_or_else(|| CaptureFailure::Unavailable("could not extract captured pixels".into()))?;
    Ok(WindowScreenshot {
        data: Vec::new(),
        pixel_width: width,
        pixel_height: height,
        decoded_rgba: Some(RgbaPixels::new(sharp, width, height)),
    })
}

fn error_message(error: *mut NSError) -> String {
    let Some(error) = (unsafe { error.as_ref() }) else {
        return "ScreenCaptureKit returned neither a result nor an error".into();
    };
    error.localizedDescription().to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        capture_content_size, capture_pixel_size, reject_blank_image, reject_blank_screenshot,
        screenshot_from_image, usable_content_size,
    };
    use crate::snapshot_image::fixtures::{bitmap, edge_sharpness, step_edge};
    use slat_platform_api::legacy::{CaptureFailure, WindowId, WindowScreenshot};

    #[test]
    fn capture_buffer_follows_the_live_window_after_a_shrink() {
        // A container shrank and Slat parked the window at 626x922 points, but
        // the shareable-content cache still reports the previous, taller
        // 626x992 parking frame from both `contentRect` and `SCWindow::frame`.
        // ScreenCaptureKit never scales content *up* into a larger buffer, so a
        // 626x992 buffer would hold the smaller live window at natural size
        // with a 70-point transparent band under it. The stand-in stretches
        // that padded picture, which is the blank frosted band the owner sees
        // when shrinking a container.
        let content =
            capture_content_size(Some((626.0, 922.0)), Some((626.0, 992.0)), (626.0, 992.0));
        assert_eq!(content, (626.0, 922.0));
        assert_eq!(capture_pixel_size(content, 2.0), (1252, 1844));
        assert_ne!(
            capture_pixel_size(content, 2.0),
            capture_pixel_size((626.0, 992.0), 2.0)
        );
    }

    #[test]
    fn capture_buffer_keeps_a_tall_window_whole_for_a_short_wide_standin() {
        // Telegram parks at 380x589 points (a tall portrait window) inside a
        // 218x338 stand-in (shorter and wider). Capture must hold the whole
        // live window at 760x1178 px — proportional fitting is the image
        // view's job (`ScaleAxesIndependently`), never the buffer's. Any
        // transparent padding here would survive the stretch as blank glass.
        let content = capture_content_size(Some((380.0, 589.0)), None, (380.0, 589.0));
        assert_eq!(capture_pixel_size(content, 2.0), (760, 1178));
    }

    #[test]
    fn capture_buffer_falls_back_to_the_snapshot_geometry_without_a_live_read() {
        // Live CG read unavailable: the filter rect is the next best source,
        // then the cached SCWindow frame.
        assert_eq!(
            capture_content_size(None, Some((320.0, 180.0)), (640.0, 360.0)),
            (320.0, 180.0)
        );
        assert_eq!(
            capture_content_size(None, None, (100.0, 50.0)),
            (100.0, 50.0)
        );
        assert_eq!(capture_pixel_size((100.0, 50.0), 2.0), (200, 100));
        assert_eq!(capture_pixel_size((100.0, 50.0), 1.0), (100, 50));
    }

    #[test]
    fn capture_buffer_tracks_a_container_resize_to_the_new_content_size() {
        // Growing the container re-parks the window larger; the buffer must
        // follow the new content, so 320x180 -> 640x360 points becomes
        // 640x360 -> 1280x720 pixels.
        assert_eq!(
            capture_pixel_size(
                capture_content_size(Some((320.0, 180.0)), None, (0.0, 0.0)),
                2.0
            ),
            (640, 360)
        );
        assert_eq!(
            capture_pixel_size(
                capture_content_size(Some((640.0, 360.0)), None, (0.0, 0.0)),
                2.0
            ),
            (1280, 720)
        );
    }

    #[test]
    fn capture_buffer_rounds_and_stays_at_least_one_pixel() {
        // 724.991 * 2 rounds to 1450; the real parked Telegram width is not a
        // whole number of points.
        assert_eq!(
            capture_pixel_size((724.991_127_399_401_1, 584.0), 2.0),
            (1450, 1168)
        );
        assert_eq!(capture_pixel_size((0.1, 0.1), 1.0), (1, 1));
    }

    #[test]
    fn unusable_content_sizes_are_rejected() {
        assert_eq!(usable_content_size(320.0, 180.0), Some((320.0, 180.0)));
        assert_eq!(usable_content_size(0.0, 180.0), None);
        assert_eq!(usable_content_size(-1.0, 180.0), None);
        assert_eq!(usable_content_size(f64::NAN, 180.0), None);
        assert_eq!(usable_content_size(f64::INFINITY, 180.0), None);
    }

    #[test]
    fn screenshot_from_image_carries_only_sharp_pixels() {
        let (width, height) = (40, 8);
        let rgba = step_edge(width, height);
        let image = bitmap(width, height, &rgba);
        let screenshot = screenshot_from_image(&image).expect("capture screenshot");
        assert!(screenshot.data.is_empty(), "production skips PNG encoding");
        assert_eq!((screenshot.pixel_width, screenshot.pixel_height), (40, 8));
        let decoded = screenshot.decoded_rgba.as_ref().expect("sharp RGBA");
        assert_eq!((decoded.width, decoded.height), (40, 8));
        assert_eq!(decoded.bytes.len(), width * height * 4);
        assert_eq!(
            edge_sharpness(&decoded.bytes, width, height),
            edge_sharpness(&rgba, width, height),
            "the production capture stays the sharp source pixels"
        );
    }

    #[test]
    fn a_fully_transparent_screenshot_is_rejected_as_unavailable() {
        let transparent = WindowScreenshot {
            data: Vec::new(),
            pixel_width: 2,
            pixel_height: 1,
            decoded_rgba: Some(slat_platform_api::legacy::RgbaPixels::new(
                vec![0u8; 8],
                2,
                1,
            )),
        };
        let error = reject_blank_screenshot(transparent, WindowId(42)).unwrap_err();
        assert!(matches!(
            error,
            CaptureFailure::Unavailable(ref reason)
                if reason == "blank frame (fully transparent) for window #42"
        ));

        let visible = WindowScreenshot {
            data: Vec::new(),
            pixel_width: 1,
            pixel_height: 1,
            decoded_rgba: Some(slat_platform_api::legacy::RgbaPixels::new(
                vec![0, 0, 0, 255],
                1,
                1,
            )),
        };
        assert!(reject_blank_screenshot(visible, WindowId(42)).is_ok());

        let blank_image = bitmap(2, 1, &[0u8; 8]);
        let error = reject_blank_image(&blank_image, WindowId(42)).unwrap_err();
        assert!(matches!(
            error,
            CaptureFailure::Unavailable(ref reason)
                if reason == "blank frame (fully transparent) for window #42"
        ));
        let visible_image = bitmap(1, 1, &[0, 0, 0, 255]);
        assert!(reject_blank_image(&visible_image, WindowId(42)).is_ok());
    }
}
