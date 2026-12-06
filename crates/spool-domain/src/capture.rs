//! Value-level screen capture port.

use crate::WindowId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowScreenshot {
    pub data: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// Pixel radius the picture in `data` was already blurred with on its way
    /// out of the capture port (Item #162). `0` means the bytes are the decoded
    /// capture, pixel for pixel.
    ///
    /// The blur runs once where the capture is decoded — on the snapshot worker
    /// thread, never on the engine loop — so the presenter receives a finished
    /// picture and only has to decode it. The radius travels with the picture
    /// instead of being recomputed from the stand-in's geometry later: the only
    /// place that knows which pixels were softened is the place that softened
    /// them.
    pub blur_radius: u32,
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
}

#[cfg(test)]
mod tests {
    use super::{CaptureFailure, WindowScreenshot};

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
}
