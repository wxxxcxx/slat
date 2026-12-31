use crate::Rect;

use slat_platform_api::StandInControl;

/// The action a pressed control dispatches against the real window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInControlAction {
    Close,
    Minimize,
    Fullscreen,
}

impl StandInControlAction {
    pub const fn control(self) -> StandInControl {
        match self {
            Self::Close => StandInControl::Close,
            Self::Minimize => StandInControl::Minimize,
            Self::Fullscreen => StandInControl::Fullscreen,
        }
    }
}

pub use slat_platform_api::{StandInControlState, StandInControlsPresentation};

/// The rects a rendered control cluster occupies, in stand-in-local points
/// with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlClusterLayout {
    pub buttons: Vec<(StandInControl, Rect)>,
    pub hit_rects: Vec<(StandInControl, Rect)>,
}

impl StandInControlClusterLayout {
    pub fn button(&self, control: StandInControl) -> Option<Rect> {
        self.buttons
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, rect)| *rect)
    }

    pub fn hit_rect(&self, control: StandInControl) -> Option<Rect> {
        self.hit_rects
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, rect)| *rect)
    }
}
