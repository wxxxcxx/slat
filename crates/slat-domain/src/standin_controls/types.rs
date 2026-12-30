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

/// The controls to draw, in left-to-right order, with their
/// per-button enabled state. A control whose attribute is missing is absent
/// from the list, so the remaining buttons stay left-aligned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlState {
    pub control: StandInControl,
    pub enabled: bool,
}

/// What the platform should draw inside one stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlsPresentation {
    pub controls: Vec<StandInControlState>,
    /// The single control under the pointer, which shows its glyph.
    pub hovered: Option<StandInControl>,
    /// The control currently held down.
    pub pressed: Option<StandInControl>,
    /// Whether the stand-in represents the focused window. Only a focused
    /// stand-in draws the three traffic-light colours; a stand-in shown merely
    /// because the pointer is over it draws the inactive grey.
    pub focused: bool,
}

impl StandInControlsPresentation {
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }

    /// Whether the cluster draws its glyphs.
    ///
    /// The system asks the button group, not each button: the pointer anywhere
    /// on the cluster (any one button's hit rect) reveals `×`, `−`, and `+`
    /// together, and leaving every button hides all three. One judgement drives
    /// all three buttons.
    pub fn glyphs_visible(&self) -> bool {
        self.hovered.is_some()
    }
}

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
