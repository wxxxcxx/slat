//! Space-switch transition mode shared by configuration and the Space port.

/// How a Space Switch synthesizes its system transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchAnimation {
    System,
    Stretch,
    Instant,
}

impl SpaceSwitchAnimation {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "stretch" => Some(Self::Stretch),
            "instant" => Some(Self::Instant),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Stretch => "stretch",
            Self::Instant => "instant",
        }
    }
}
