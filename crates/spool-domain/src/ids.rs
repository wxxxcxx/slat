//! Stable identifiers and WindowServer layer taxonomy shared by all read ports.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u32);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpaceId(pub u64);

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayId(pub String);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcessId(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowLayer {
    Normal,
    Floating,
    Dock,
    MainMenu,
    Desktop,
    Other(i32),
}

impl WindowLayer {
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Normal,
            3 => Self::Floating,
            20 => Self::Dock,
            24 => Self::MainMenu,
            -2_147_483_623 => Self::Desktop,
            other => Self::Other(other),
        }
    }

    pub const fn raw(self) -> i32 {
        match self {
            Self::Normal => 0,
            Self::Floating => 3,
            Self::Dock => 20,
            Self::MainMenu => 24,
            Self::Desktop => -2_147_483_623,
            Self::Other(raw) => raw,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceType {
    UserDesktop,
    FullscreenApp,
    Other(i32),
}

impl SpaceType {
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::UserDesktop,
            4 => Self::FullscreenApp,
            other => Self::Other(other),
        }
    }

    pub const fn raw(self) -> i32 {
        match self {
            Self::UserDesktop => 0,
            Self::FullscreenApp => 4,
            Self::Other(raw) => raw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayId, SpaceId, SpaceType, WindowId, WindowLayer};

    #[test]
    fn identifiers_preserve_system_reported_values() {
        assert_eq!(WindowId(42).0, 42);
        assert_eq!(SpaceId(u64::MAX).0, u64::MAX);
        assert_eq!(DisplayId("Main".into()).0, "Main");
        assert_eq!(
            DisplayId("37D8832A-2D66-02CA-B9F7-8F30A301B230".into())
                .0
                .len(),
            36
        );
    }

    #[test]
    fn known_space_types_round_trip_and_unknown_types_survive() {
        assert_eq!(SpaceType::from_raw(0), SpaceType::UserDesktop);
        assert_eq!(SpaceType::from_raw(4), SpaceType::FullscreenApp);
        assert_eq!(SpaceType::from_raw(6), SpaceType::Other(6));
        for raw in [0, 4, 6, -1] {
            assert_eq!(SpaceType::from_raw(raw).raw(), raw);
        }
    }

    #[test]
    fn known_window_layers_round_trip_and_unknown_layers_survive() {
        for layer in [
            WindowLayer::Normal,
            WindowLayer::Floating,
            WindowLayer::Dock,
            WindowLayer::MainMenu,
            WindowLayer::Desktop,
            WindowLayer::Other(-17),
        ] {
            assert_eq!(WindowLayer::from_raw(layer.raw()), layer);
        }
    }
}
