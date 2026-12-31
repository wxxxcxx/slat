//! Value-level screen capture port.

use crate::WindowId;

pub use slat_platform_api::{RgbaPixels, WindowScreenshot};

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
