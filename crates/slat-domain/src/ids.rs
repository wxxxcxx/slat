//! Stable identifiers and WindowServer layer taxonomy shared by all read ports.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContainerId {
    Tiling(NodeId),
    Floating(LogicalWindowId),
}

impl ContainerId {
    pub const fn tiling(node_id: NodeId) -> Self {
        Self::Tiling(node_id)
    }

    pub const fn floating(window_id: LogicalWindowId) -> Self {
        Self::Floating(window_id)
    }
}

impl std::fmt::Display for ContainerId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tiling(node_id) => write!(formatter, "t:{}", node_id.0),
            Self::Floating(window_id) => write!(formatter, "f:{}", window_id.0),
        }
    }
}

impl std::str::FromStr for ContainerId {
    type Err = ContainerIdParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let Some((kind, raw_id)) = value.split_once(':') else {
            return Err(ContainerIdParseError(value.into()));
        };
        match kind {
            "t" => raw_id
                .parse::<u64>()
                .map(|id| Self::Tiling(NodeId(id)))
                .map_err(|_| ContainerIdParseError(value.into())),
            "f" => raw_id
                .parse::<u64>()
                .map(|id| Self::Floating(LogicalWindowId(id)))
                .map_err(|_| ContainerIdParseError(value.into())),
            _ => Err(ContainerIdParseError(value.into())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerIdParseError(pub String);

impl std::fmt::Display for ContainerIdParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "invalid ContainerID '{}' (expected t:<node> or f:<window>)",
            self.0
        )
    }
}

impl std::error::Error for ContainerIdParseError {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u32);

pub type SurfaceId = WindowId;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogicalWindowId(pub u64);

/// Transitional 1:1 bridge between OS surface identity and logical identity.
/// Ticket 02 replaces these with `WindowIdentityRegistry` resolution.
pub(crate) fn legacy_surface_to_logical(surface: WindowId) -> LogicalWindowId {
    LogicalWindowId(u64::from(surface.0))
}

/// Transitional 1:1 bridge, see [`legacy_surface_to_logical`].
pub(crate) fn legacy_logical_to_surface(logical: LogicalWindowId) -> WindowId {
    debug_assert!(
        logical.0 <= u64::from(u32::MAX),
        "logical window id exceeds the transitional surface range"
    );
    WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
}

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
    use super::{
        ContainerId, DisplayId, LogicalWindowId, NodeId, SpaceId, SpaceType, SurfaceId, WindowId,
        WindowLayer,
    };

    #[test]
    fn identifiers_preserve_system_reported_values() {
        assert_eq!(WindowId(42).0, 42);
        assert_eq!(NodeId(42).0, 42);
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
    fn container_ids_distinguish_tiling_and_floating_across_parse_and_display() {
        let tiling = ContainerId::tiling(NodeId(9));
        let floating = ContainerId::floating(LogicalWindowId(9));
        assert_eq!(tiling.to_string(), "t:9");
        assert_eq!(floating.to_string(), "f:9");
        assert_eq!("t:9".parse::<ContainerId>(), Ok(tiling));
        assert_eq!("f:9".parse::<ContainerId>(), Ok(floating));
        let wide = ContainerId::floating(LogicalWindowId(4_294_967_296));
        assert_eq!(wide.to_string(), "f:4294967296");
        assert_eq!("f:4294967296".parse::<ContainerId>(), Ok(wide));
        let surface: SurfaceId = WindowId(3);
        assert_eq!(surface, WindowId(3));
        assert!("9".parse::<ContainerId>().is_err());
        assert!("x:9".parse::<ContainerId>().is_err());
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
