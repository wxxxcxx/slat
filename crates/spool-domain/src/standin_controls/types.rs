use crate::Rect;

/// One of the three stand-in controls Spool can mirror on a Snapshot Proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StandInControl {
    Close,
    Minimize,
    Fullscreen,
}

impl StandInControl {
    pub const ALL: [Self; 3] = [Self::Close, Self::Minimize, Self::Fullscreen];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Minimize => "minimize",
            Self::Fullscreen => "fullscreen",
        }
    }
}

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

/// Whether one stand-in control attribute exists and whether it can be pressed
/// right now. A missing attribute hides the button; a disabled one draws it
/// greyed out and refuses the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ControlAvailability {
    pub available: bool,
    pub enabled: bool,
}

impl ControlAvailability {
    pub const fn available() -> Self {
        Self {
            available: true,
            enabled: true,
        }
    }

    pub const fn disabled() -> Self {
        Self {
            available: true,
            enabled: false,
        }
    }

    pub const fn missing() -> Self {
        Self {
            available: false,
            enabled: false,
        }
    }

    /// A control may be pressed only when it is both present and enabled.
    pub const fn is_actionable(self) -> bool {
        self.available && self.enabled
    }
}

/// The controls one real window supports, as read from its Accessibility
/// window attributes. `is_full_screen` comes from the existing `AXFullScreen`
/// read, which also lets a dispatched fullscreen action be confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StandInControlCapabilities {
    pub close: ControlAvailability,
    pub minimize: ControlAvailability,
    pub fullscreen: ControlAvailability,
    pub is_full_screen: bool,
}

impl StandInControlCapabilities {
    pub const fn availability(self, control: StandInControl) -> ControlAvailability {
        match control {
            StandInControl::Close => self.close,
            StandInControl::Minimize => self.minimize,
            StandInControl::Fullscreen => self.fullscreen,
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
