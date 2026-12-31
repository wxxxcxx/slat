//! Decoded and encoded capture values shared across the platform seam.
//!
//! The capture *port* (`Capture`) stays with the daemon's capability ports;
//! only the plain value types the stand-in seam passes across live here.

use slat_core::WindowId;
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

    /// Whether the pixels are well-formed and at least one pixel is not fully
    /// transparent.
    pub fn has_visible_pixels(&self) -> bool {
        self.is_well_formed() && self.bytes.chunks_exact(4).any(|pixel| pixel[3] != 0)
    }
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
    /// The sharp capture decoded on the capture thread. The presenter wraps
    /// these bytes in a `CGImage` without decoding PNG.
    pub decoded_rgba: Option<RgbaPixels>,
}

impl WindowScreenshot {
    /// Whether this capture can paint visible content: pre-decoded pixels need
    /// at least one non-transparent pixel, and an encoded-only capture needs a
    /// non-empty payload.
    pub fn has_visible_content(&self) -> bool {
        match self.decoded_rgba {
            Some(ref rgba) => rgba.has_visible_pixels(),
            None => !self.data.is_empty(),
        }
    }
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

    /// Capture already decoded on the calling (worker) thread. Fakes that only
    /// produce value screenshots keep the default, which delegates to
    /// [`Capture::capture`].
    fn capture_decoded(&self, window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
        self.capture(window_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptureFailure, RgbaPixels, WindowScreenshot};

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
            decoded_rgba: None,
        };
        let same_size_other_bytes = WindowScreenshot {
            data: vec![1, 2, 4],
            ..first.clone()
        };
        assert_ne!(first, same_size_other_bytes);
    }

    #[test]
    fn rgba_pixels_check_their_declared_dimensions() {
        let pixels = RgbaPixels::new(vec![0u8; 4 * 3 * 4], 4, 3);
        assert!(pixels.is_well_formed());
        assert!(!RgbaPixels::new(vec![0u8; 7], 4, 3).is_well_formed());
    }

    #[test]
    fn visible_pixels_require_well_formed_nonzero_alpha() {
        assert!(!RgbaPixels::new(vec![0u8; 8], 2, 1).has_visible_pixels());
        let mut visible = vec![0u8; 8];
        visible[7] = 1;
        assert!(RgbaPixels::new(visible, 2, 1).has_visible_pixels());
        assert!(!RgbaPixels::new(vec![0u8; 7], 2, 1).has_visible_pixels());
    }

    #[test]
    fn screenshot_visibility_uses_rgba_when_present_and_data_otherwise() {
        let encoded = WindowScreenshot {
            data: vec![1],
            pixel_width: 1,
            pixel_height: 1,
            decoded_rgba: None,
        };
        assert!(encoded.has_visible_content());
        let visible = WindowScreenshot {
            decoded_rgba: Some(RgbaPixels::new(vec![0, 0, 0, 1, 0, 0, 0, 0], 2, 1)),
            ..encoded.clone()
        };
        assert!(visible.has_visible_content());
        let transparent = WindowScreenshot {
            decoded_rgba: Some(RgbaPixels::new(vec![0u8; 8], 2, 1)),
            ..encoded
        };
        assert!(!transparent.has_visible_content());
        let empty = WindowScreenshot {
            data: Vec::new(),
            ..encoded
        };
        assert!(!empty.has_visible_content());
    }

    #[test]
    fn screenshots_compare_predecoded_variants() {
        let png = WindowScreenshot {
            data: vec![1, 2, 3],
            pixel_width: 2,
            pixel_height: 1,
            decoded_rgba: None,
        };
        let decoded = WindowScreenshot {
            decoded_rgba: Some(RgbaPixels::new(vec![0u8; 8], 2, 1)),
            ..png.clone()
        };
        assert_ne!(png, decoded);
    }
}
