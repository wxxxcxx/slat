//! ScreenCaptureKit implementation of the value-level Capture port.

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
            let scale = f64::from(filter.pointPixelScale()).max(1.0);
            let frame = window.frame();
            configuration.setWidth((frame.size.width * scale).round().max(1.0) as usize);
            configuration.setHeight((frame.size.height * scale).round().max(1.0) as usize);
        }
        let image = Self::capture_image(&filter, &configuration)?;
        encode_png(&image)
    }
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
