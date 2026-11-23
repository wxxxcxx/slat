//! ScreenCaptureKit implementation of the value-level Capture port.
//!
//! The capture buffer must be the window's *current* content size in pixels.
//! ScreenCaptureKit draws the window content at the top-left of the configured
//! buffer and leaves the remainder transparent when the buffer is larger, so a
//! buffer derived from stale geometry turns into a snapshot with a transparent
//! band — the stand-in then shows the picture squeezed into its upper part over
//! the frosted backdrop. `SCContentFilter::contentRect` is resolved from the
//! live window when the filter is created for this capture; the cached
//! `SCWindow::frame` is only a fallback.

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
use spool_domain::{Capture, CaptureFailure, WindowId, WindowScreenshot};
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

impl Capture for SystemCapture {
    fn capture(&self, window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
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
        unsafe {
            configuration.setIgnoreShadowsSingleWindow(true);
            configuration.setCaptureResolution(SCCaptureResolutionType::Best);
            let content = filter.contentRect();
            let live = usable_content_size(content.size.width, content.size.height);
            let cached = window.frame().size;
            let (width, height) = capture_pixel_size(
                live,
                (cached.width, cached.height),
                f64::from(filter.pointPixelScale()),
            );
            configuration.setWidth(width);
            configuration.setHeight(height);
        }
        let image = Self::capture_image(&filter, &configuration)?;
        encode_png(&image)
    }
}

/// Whether the filter reported a usable live content rect, as
/// `(width, height)` in points. A zero, negative, or non-finite rect means the
/// filter could not resolve the window and the cached frame is used instead.
fn usable_content_size(width: f64, height: f64) -> Option<(f64, f64)> {
    (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
        .then_some((width, height))
}

/// Pixel size of the capture buffer for one window.
///
/// The live content rect wins over the cached window frame: the shareable
/// content used to locate the window is cached for seconds, so its frame can
/// lag behind the size Spool just parked the window at. Sizing the buffer from
/// the stale frame makes ScreenCaptureKit place the smaller live content at the
/// top-left of a larger buffer, producing a snapshot with a transparent band.
fn capture_pixel_size(
    live: Option<(f64, f64)>,
    cached: (f64, f64),
    pixel_scale: f64,
) -> (usize, usize) {
    let (width, height) = live.unwrap_or(cached);
    let scale = pixel_scale.max(1.0);
    (
        (width * scale).round().max(1.0) as usize,
        (height * scale).round().max(1.0) as usize,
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
    Ok(WindowScreenshot {
        data: data.to_vec(),
        pixel_width: CGImage::width(Some(image)) as u32,
        pixel_height: CGImage::height(Some(image)) as u32,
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
    use super::{capture_pixel_size, usable_content_size};

    #[test]
    fn capture_buffer_follows_the_live_window_content_not_the_cached_frame() {
        // The window is parked at 725x584 points, but the shareable-content
        // cache still holds the previous, taller parking frame. The buffer
        // must come from the live content; a buffer from the cached frame
        // would leave a transparent band under the picture.
        let size = capture_pixel_size(Some((725.0, 584.0)), (805.0, 2015.0), 2.0);
        assert_eq!(size, (1450, 1168));
    }

    #[test]
    fn capture_buffer_tracks_a_container_resize_to_the_new_content_aspect() {
        // The spec captures the parked window at the container aspect and the
        // stand-in stretches that image across its bounds (ScaleAxesIndependently).
        // The buffer must therefore be the new content size, so a container
        // growing 320x180 -> 640x360 yields a 640x360 -> 1280x720 buffer.
        assert_eq!(
            capture_pixel_size(Some((320.0, 180.0)), (320.0, 180.0), 2.0),
            (640, 360)
        );
        assert_eq!(
            capture_pixel_size(Some((640.0, 360.0)), (320.0, 180.0), 2.0),
            (1280, 720)
        );
    }

    #[test]
    fn capture_buffer_falls_back_to_the_cached_frame_without_a_live_rect() {
        assert_eq!(capture_pixel_size(None, (100.0, 50.0), 2.0), (200, 100));
        assert_eq!(capture_pixel_size(None, (100.0, 50.0), 1.0), (100, 50));
    }

    #[test]
    fn capture_buffer_rounds_and_stays_at_least_one_pixel() {
        // 724.991 * 2 rounds to 1450; the real parked Telegram size is not a
        // whole number of points.
        assert_eq!(
            capture_pixel_size(Some((724.991_127_399_401_1, 584.0)), (0.0, 0.0), 2.0),
            (1450, 1168)
        );
        assert_eq!(capture_pixel_size(Some((0.1, 0.1)), (0.0, 0.0), 1.0), (1, 1));
    }

    #[test]
    fn unusable_content_rects_are_rejected() {
        assert_eq!(usable_content_size(320.0, 180.0), Some((320.0, 180.0)));
        assert_eq!(usable_content_size(0.0, 180.0), None);
        assert_eq!(usable_content_size(-1.0, 180.0), None);
        assert_eq!(usable_content_size(f64::NAN, 180.0), None);
        assert_eq!(usable_content_size(f64::INFINITY, 180.0), None);
    }
}
