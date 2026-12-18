//! Value-level screen capture port.

use crate::WindowId;
use std::sync::Arc;

/// One decoded capture in premultiplied RGBA8888 order, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaPixels {
    /// `width * height * 4` bytes, premultiplied `PremultipliedLast`.
    pub bytes: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
}

impl RgbaPixels {
    pub fn new(bytes: impl Into<Arc<[u8]>>, width: u32, height: u32) -> Self {
        Self {
            bytes: bytes.into(),
            width,
            height,
        }
    }

    /// Whether the byte length matches the declared pixel dimensions.
    pub fn is_well_formed(&self) -> bool {
        let expected = usize::try_from(self.width)
            .ok()
            .and_then(|w| {
                usize::try_from(self.height)
                    .ok()
                    .map(|h| w.saturating_mul(h))
            })
            .and_then(|pixels| pixels.checked_mul(4));
        expected == Some(self.bytes.len())
    }
}

/// The capture pre-softened on the snapshot worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlurredRgba {
    /// Pixel radius actually applied to `pixels`.
    pub radius_pixels: u32,
    pub pixels: RgbaPixels,
}

/// What the snapshot worker should bake into the capture for one stand-in.
///
/// `blur_radius_points` is the configured Resident blur in points (0 disables
/// the pre-baked blur); `point_width` is the parked window's width in points,
/// used to convert points to captured pixels without asking the main thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureRequest {
    pub blur_radius_points: f64,
    pub point_width: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowScreenshot {
    /// PNG bytes for callers that still need an encoded picture (the capture
    /// probe). The engine's production path leaves this empty and reads the
    /// pre-decoded RGBA buffers instead, so no PNG decode runs on the main
    /// thread.
    pub data: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// Pixel radius the PNG in `data` was already blurred with (legacy /
    /// test-fixture path). `0` means `data` is the sharp capture. Production
    /// screenshots carry the pre-baked blur in `blurred_rgba` instead.
    pub blur_radius: u32,
    /// The sharp capture decoded on the capture thread. The presenter wraps
    /// these bytes in a `CGImage` without decoding PNG.
    pub decoded_rgba: Option<RgbaPixels>,
    /// The Resident-mode picture, softened on the capture thread with the
    /// configured radius. `None` when blur is disabled or the capture could
    /// not be baked.
    pub blurred_rgba: Option<BlurredRgba>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureFailure {
    PermissionDenied,
    Unavailable(String),
}

impl std::fmt::Display for CaptureFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PermissionDenied => {
                formatter.write_str("Screen Recording permission is not granted")
            }
            Self::Unavailable(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for CaptureFailure {}

pub trait Capture {
    fn capture(&self, window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure>;

    /// Capture with the stand-in's blur request. Fakes that only produce
    /// value screenshots keep the default: the request is ignored.
    fn capture_for(
        &self,
        window_id: WindowId,
        request: CaptureRequest,
    ) -> Result<WindowScreenshot, CaptureFailure> {
        let _ = request;
        self.capture(window_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{BlurredRgba, CaptureFailure, RgbaPixels, WindowScreenshot};

    #[test]
    fn capture_failures_distinguish_permission_from_unavailability() {
        assert_ne!(
            CaptureFailure::PermissionDenied,
            CaptureFailure::Unavailable("window disappeared".into())
        );
        assert_eq!(
            CaptureFailure::PermissionDenied.to_string(),
            "Screen Recording permission is not granted"
        );
    }

    #[test]
    fn screenshots_compare_png_bytes_not_only_dimensions() {
        let first = WindowScreenshot {
            data: vec![1, 2, 3],
            pixel_width: 800,
            pixel_height: 400,
            blur_radius: 0,
            decoded_rgba: None,
            blurred_rgba: None,
        };
        let same_size_other_bytes = WindowScreenshot {
            data: vec![1, 2, 4],
            ..first.clone()
        };
        assert_ne!(first, same_size_other_bytes);
    }

    #[test]
    fn screenshots_compare_the_radius_they_were_blurred_with() {
        let raw = WindowScreenshot {
            data: vec![1, 2, 3],
            pixel_width: 800,
            pixel_height: 400,
            blur_radius: 0,
            decoded_rgba: None,
            blurred_rgba: None,
        };
        // The same bytes blurred with another radius are another picture: a
        // cache that keyed on the bytes alone would hand back the wrong one.
        assert_ne!(
            raw,
            WindowScreenshot {
                blur_radius: 12,
                ..raw.clone()
            }
        );
    }
    #[test]
    fn rgba_pixels_check_their_declared_dimensions() {
        let pixels = RgbaPixels::new(vec![0u8; 4 * 3 * 4], 4, 3);
        assert!(pixels.is_well_formed());
        assert!(!RgbaPixels::new(vec![0u8; 7], 4, 3).is_well_formed());
    }

    #[test]
    fn screenshots_compare_prebaked_blur_variants() {
        let sharp = WindowScreenshot {
            data: Vec::new(),
            pixel_width: 2,
            pixel_height: 1,
            blur_radius: 0,
            decoded_rgba: Some(RgbaPixels::new(vec![0u8; 8], 2, 1)),
            blurred_rgba: None,
        };
        let blurred = WindowScreenshot {
            blurred_rgba: Some(BlurredRgba {
                radius_pixels: 4,
                pixels: RgbaPixels::new(vec![0u8; 8], 2, 1),
            }),
            ..sharp.clone()
        };
        assert_ne!(sharp, blurred);
    }
}
