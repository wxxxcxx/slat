//! Cross-OS presentation colour values shared by configuration and macOS specs.

/// One user-configurable backdrop colour.
///
/// Semantic names keep the platform system colour and resolve alpha from the
/// style (`background` tints stay translucent, borders stay opaque); hex values
/// carry their own alpha so an explicit `#RRGGBBAA` is never reinterpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropColor {
    None,
    Semantic(PresentationColor),
    Rgba(u8, u8, u8, u8),
}

impl BackdropColor {
    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    pub const fn alpha(self, semantic_alpha: f64) -> f64 {
        match self {
            Self::None => 0.0,
            Self::Semantic(_) => semantic_alpha,
            Self::Rgba(_, _, _, alpha) => alpha as f64 / 255.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationColor {
    White,
    Label,
    Accent,
    /// An explicit sRGB colour with its own alpha.
    Rgba(u8, u8, u8, u8),
}

impl PresentationColor {
    /// Resolve to sRGB bytes. The semantic system colours use their standard
    /// light-appearance values; the only consumer is the raster veil, which
    /// needs pixels rather than an AppKit colour object.
    pub const fn rgba8(self) -> (u8, u8, u8, u8) {
        match self {
            Self::White => (0xFF, 0xFF, 0xFF, 0xFF),
            Self::Label => (0x00, 0x00, 0x00, 0xFF),
            Self::Accent => (0x00, 0x7A, 0xFF, 0xFF),
            Self::Rgba(red, green, blue, alpha) => (red, green, blue, alpha),
        }
    }

    /// The same sRGB colour at `alpha` (`0.0..=1.0`), for a token that is a
    /// system colour seen through a translucent fill. An explicit `Rgba`
    /// keeps its own channels and only takes the new alpha.
    pub const fn with_alpha(self, alpha: f64) -> Self {
        let (red, green, blue, _) = self.rgba8();
        let alpha = (alpha.clamp(0.0, 1.0) * 255.0).round();
        Self::Rgba(red, green, blue, alpha as u8)
    }
}
