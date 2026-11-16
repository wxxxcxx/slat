//! Value-level screen capture port.

use crate::WindowId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowScreenshot {
    pub data: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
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
        };
        let same_size_other_bytes = WindowScreenshot {
            data: vec![1, 2, 4],
            ..first.clone()
        };
        assert_ne!(first, same_size_other_bytes);
    }
}
