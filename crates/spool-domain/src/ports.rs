//! Capability ports for read-only desktop facts.

use crate::{
    DisplayId, DisplayInfo, LiveWindow, Point, SpaceId, SpaceSwitchOutcome, Window,
    WindowFilterOptions, WindowId, WindowLimits,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionStatus {
    pub accessibility_granted: bool,
    pub screen_capture_granted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    AccessibilityDenied,
    ScreenCaptureDenied,
    Timeout(String),
    Unavailable(String),
    Platform(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessibilityDenied => {
                write!(formatter, "Accessibility permission is not granted")
            }
            Self::ScreenCaptureDenied => {
                write!(formatter, "Screen Recording permission is not granted")
            }
            Self::Timeout(operation) => write!(formatter, "{operation} timed out"),
            Self::Unavailable(operation) => write!(formatter, "{operation} is unavailable"),
            Self::Platform(message) => formatter.write_str(message),
        }
    }
}

pub trait PermissionReading {
    fn permissions(&self) -> PermissionStatus;
}

pub trait WindowReading {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError>;

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError>;

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError>;

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError>;

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError>;
}

pub trait DisplayAndSpaceReading {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError>;
    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError>;
    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError>;
    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError>;
    fn active_space(&self) -> Result<Option<SpaceId>, ReadError>;
    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError>;
}

pub trait PointerReading {
    fn pointer_location(&self) -> Result<Point, ReadError>;
}

pub trait SpaceSwitching {
    fn switch_space(&self, space: SpaceId, display: &DisplayId) -> SpaceSwitchOutcome;
}

#[cfg(test)]
mod tests {
    use super::ReadError;

    #[test]
    fn read_failures_have_distinguishable_messages() {
        assert_eq!(
            ReadError::AccessibilityDenied.to_string(),
            "Accessibility permission is not granted"
        );
        assert_eq!(
            ReadError::Timeout("window read".into()).to_string(),
            "window read timed out"
        );
        assert_eq!(
            ReadError::Unavailable("window constraints".into()).to_string(),
            "window constraints is unavailable"
        );
    }
}
