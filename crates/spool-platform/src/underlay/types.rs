use spool_domain::{BackdropState, BackdropSurfaceKey, Rect, SpaceId};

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
    /// current band set, which is empty, the focus band, or the maximized ring.
    pub layers: Vec<UnderlayLayerFacts>,
    /// Band layers whose `hidden` is false.
    pub visible_layer_count: usize,
    /// Drawn Slot Drag Handle plus Split Handle layers.
    pub handle_layer_count: usize,
    /// The installed window-local input shape in top-left points. Empty means
    /// every click passes through.
    pub input_shape_rects: Vec<Rect>,
    pub windowserver_is_onscreen: Option<bool>,
}

/// Why applying a desired state to a panel failed. A shape failure is the
/// dangerous direction (a stale or uninstallable region could eat clicks), so
/// it disables handles instead of only recording an error.
#[derive(Debug)]
pub(super) enum UnderlayError {
    Shape(String),
    Layer(String),
}
