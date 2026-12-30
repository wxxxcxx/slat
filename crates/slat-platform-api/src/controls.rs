//! Stand-in control capability values read through the window port.

/// One of the three stand-in controls Slat can mirror on a Snapshot Proxy.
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
