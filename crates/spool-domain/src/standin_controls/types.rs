use crate::{Point, Rect};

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
}

impl StandInControlsPresentation {
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }
}

/// A menu-only action. Pressing the green control and choosing its single v1
/// entry mean the same thing; menu entries that are not controls of their own
/// (Spool Maximize, move to next display) add variants here instead of growing
/// the button cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StandInControlMenuAction {
    Fullscreen,
}

impl StandInControlMenuAction {
    pub const ALL: [Self; 1] = [Self::Fullscreen];

    /// The product label of this entry.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Fullscreen => "进入全屏",
        }
    }

    /// The control whose action this entry dispatches.
    pub const fn control(self) -> StandInControl {
        match self {
            Self::Fullscreen => StandInControl::Fullscreen,
        }
    }
}

/// One row of the green control's menu, as the engine holds it: the action it
/// dispatches, the label to draw, and whether it may be chosen right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandInControlMenuItem {
    pub action: StandInControlMenuAction,
    pub title: &'static str,
    pub enabled: bool,
}

/// What the platform draws for one menu row. The engine owns hit testing, so
/// the platform never derives hover or press state itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlMenuPresentationItem {
    pub title: &'static str,
    pub enabled: bool,
    pub hovered: bool,
    pub pressed: bool,
}

/// The open Control Menu: a screen-coordinate rect and the rows inside it.
/// The platform only draws this; the engine hit-tests the same rect.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlMenuPresentation {
    pub rect: Rect,
    pub items: Vec<StandInControlMenuPresentationItem>,
}

/// The screen rects one open menu occupies, in points with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlMenuLayout {
    pub rect: Rect,
    pub item_rects: Vec<Rect>,
}

impl StandInControlMenuLayout {
    pub fn item_at(&self, point: Point) -> Option<usize> {
        self.item_rects.iter().position(|rect| rect.contains(point))
    }
}

/// The rects a rendered control cluster occupies, in stand-in-local points
/// with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlClusterLayout {
    pub buttons: Vec<(StandInControl, Rect)>,
    pub hit_rects: Vec<(StandInControl, Rect)>,
    pub menu_origin: Option<Point>,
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
