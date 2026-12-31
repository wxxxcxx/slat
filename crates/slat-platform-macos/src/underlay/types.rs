use slat_platform_api::legacy::{BackdropState, BackdropSurfaceKey, Rect, SpaceId};

/// One drawn band layer and the facts a probe may assert about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnderlayLayerFacts {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    /// Engine-space rectangle this layer covers.
    pub rect: Rect,
    pub hidden: bool,
    pub z_position: f64,
}

/// Panel-level facts for diagnostics and the system probe.
#[derive(Debug, Clone, PartialEq)]
pub struct UnderlayPanelAttributes {
    pub space: SpaceId,
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub is_visible: bool,
    pub ignores_mouse_events: bool,
    pub nonactivating_panel: bool,
    pub accepts_first_mouse: bool,
    pub becomes_key_only_if_needed: bool,
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
    /// Backdrop band layers (not handles).
    pub layer_count: usize,
    pub layer_keys: Vec<BackdropSurfaceKey>,
    /// Each band layer with its state and rectangle. This is the set the
    /// resident-member invariant is stated over: it must equal the Space's
    /// current band set, which is empty, a drag band, the resize region, or the
    /// maximized ring.
    pub layers: Vec<UnderlayLayerFacts>,
    /// Band layers whose `hidden` is false.
    pub visible_layer_count: usize,
    /// Drawn handle layers. Always zero after ADR-0045: both handle kinds live
    /// on the Floating Overlay, so any number here is a regression the layer
    /// checks fire on.
    pub handle_layer_count: usize,
    /// The installed window-local input shape in top-left points. Empty means
    /// every click passes through.
    pub input_shape_rects: Vec<Rect>,
    pub windowserver_is_onscreen: Option<bool>,
}

/// Why applying a desired band state to a panel failed.
///
/// There is no shape variant any more (ADR-0045): the Underlay installs no
/// input shape, so the only way it can fail is a layer or an empty member set.
#[derive(Debug)]
pub(super) enum UnderlayError {
    Layer(String),
}
