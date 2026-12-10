#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationMaterial {
    HudWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationBlending {
    BehindWindow,
    WithinWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationState {
    Active,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationWindowLevel {
    Normal,
    Floating,
    BelowNormal(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationCollectionBehavior {
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
    /// `NSWindowCollectionBehaviorFullScreenAuxiliary`: the window may show
    /// over another application's native full-screen Space. False for every
    /// per-Space window (Overlay, Underlay, Proxy, Stand-in).
    pub full_screen_auxiliary: bool,
}
