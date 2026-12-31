use crate::{OverlayPanelFacts, UnderlayPanelAttributes};
use slat_platform_api::legacy::{
    BackdropState, BackdropSurfaceKey, LogicalWindowId, ProxyInventory, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};

/// One invariant a fact set can break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerRule {
    /// At rest the Overlay has no visible layer (ADR-0038 §2).
    OverlayIdleLayers,
    /// The Overlay's input shape is only the revealed members' visible
    /// rectangles (ADR-0043 §4, ADR-0045 §2); empty while nothing is revealed.
    OverlayInputShape,
    /// The Overlay never intercepts a click outside the revealed handle's
    /// visible pixels.
    OverlayMouseTransparent,
    /// The Underlay band layers equal the engine's current band set.
    UnderlayBandMembers,
    /// The Underlay holds no handle layer at all (ADR-0045).
    UnderlayHandleMembers,
    /// The Underlay installs no input shape, so every click passes through.
    UnderlayInputShape,
    /// A `Hidden` proxy must not appear in any presented set.
    HiddenProxyNotPresented,
    /// The inventory's counts match its per-proxy states.
    ProxyCounts,
}

/// One broken rule, with the facts that broke it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerViolation {
    pub rule: LayerRule,
    pub detail: String,
}

/// One Space's expected resident members. `bands` is the set the engine
/// currently says this Space paints (empty at rest, a drag band, the resize
/// region, or the maximized ring).
///
/// There is no handle count any more: since ADR-0045 both handle kinds live on
/// the Floating Overlay, and the Underlay owns bands only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpectedMembers {
    pub bands: BTreeMap<BackdropSurfaceKey, BackdropState>,
}

impl ExpectedMembers {
    pub fn is_idle(&self) -> bool {
        self.bands.is_empty()
    }
}

/// Everything one Space contributes to the invariant check.
#[derive(Debug)]
pub struct SpaceLayerFacts<'a> {
    pub space: SpaceId,
    /// The resident panel for this Space, if one exists.
    pub underlay: Option<&'a UnderlayPanelAttributes>,
    /// The resident Overlay panel for this Space, if one exists.
    pub overlay: Option<&'a OverlayPanelFacts>,
    pub expected: ExpectedMembers,
    /// Whether this Space's Overlay is allowed to present a revealed Slot
    /// Drag Handle right now (ADR-0043 §5). `false` asserts the strict idle
    /// contract: zero visible layers, empty shape, fully click-through.
    pub slot_handle_revealed: bool,
    /// Whether this Space's Overlay is allowed to present a revealed Split
    /// Divider right now (ADR-0045 §2). It is the same sanctioned exception as
    /// a revealed Slot Drag Handle.
    pub split_divider_revealed: bool,
}

/// The full fact set: one Space's boards plus the proxy facts shared by the
/// process.
#[derive(Debug)]
pub struct LayerFacts<'a> {
    pub space: SpaceLayerFacts<'a>,
    pub proxies: &'a ProxyInventory,
    /// Every window named by `presented_windows`, `presented_standins`,
    /// `stand_in_at` and the Space reconciliation set.
    pub presented: &'a BTreeSet<LogicalWindowId>,
}
