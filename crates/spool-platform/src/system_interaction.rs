//! Per-Space Floating interaction overlay adapter.
//!
//! Every interactive handle (one Slot Drag Handle and every Split Handle
//! boundary) is a `CALayer` in the same resident full-screen panel. The private
//! input shape is the static union of those handle rectangles; the rest of the
//! screen passes clicks through. All Apple objects stay in this crate.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSCursor, NSWindow, NSWindowStyleMask};
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, DiagnosticEvent, DiagnosticLevel,
    DiagnosticsReporting, DisplayAndSpaceReading, InteractionPresentationSpec,
    InteractionPresenting, PointerCursor, Rect, SlotDragHandlePlacement, SpaceId,
    SplitHandlePlacement, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use super::input_shape;
use super::overlay::{
    AffinityVerdict, OverlayWindow, SpaceAffinity, visible_space_set, window_spaces,
};

#[derive(Debug, Clone, PartialEq)]
pub struct InteractionWindowAttributes {
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub ignores_mouse_events: bool,
    pub is_visible: bool,
    pub is_key_window: bool,
    pub is_main_window: bool,
    pub content_bounds: Rect,
    pub windowserver_is_onscreen: Option<bool>,
    pub nonactivating_panel: bool,
    pub accepts_first_mouse: bool,
    pub transient: bool,
    pub can_join_all_spaces: bool,
    pub ignores_cycle: bool,
    /// The installed window-local shape in top-left points. Empty means every
    /// click passes through.
    pub input_shape_rects: Vec<Rect>,
    /// Handle pills that contribute to the input shape.
    pub interactive_layer_count: usize,
    /// Pure-drawing layers (drag outlines, maximized border); never clickable.
    pub decoration_layer_count: usize,
    /// Theoretical backing-store size of this full-screen surface.
    pub estimated_surface_bytes: u64,
}

/// The private input shape capability, proven once for the process.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InputShapeCapability {
    Supported,
    Unsupported(String),
}

/// Production overlays for the Slot Drag Handle and every split handle.
pub struct SystemInteraction {
    marker: MainThreadMarker,
    /// One resident Floating overlay per Known Space. Space switches never
    /// destroy these windows; macOS hides and shows each through its Space
    /// collection affinity.
    overlays: BTreeMap<SpaceId, OverlayWindow>,
    /// Binding state per Space, kept across a rebuild so a surface that keeps
    /// landing on the wrong Space cannot recreate its window forever.
    affinity: BTreeMap<SpaceId, SpaceAffinity>,
    cursor: PointerCursor,
    presentation: InteractionPresentationSpec,
    backdrop_presentation: BackdropPresentationSpec,
    diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    capability: InputShapeCapability,
    /// A shape installed after the self-check failed. The overlay is retired
    /// and never recreated: a stale region could eat clicks.
    shape_failure: Option<String>,
    legacy_split_update_reported: bool,
}

impl SystemInteraction {
    pub fn new(presentation: InteractionPresentationSpec) -> Result<Self, String> {
        Self::create(presentation, BackdropPresentationSpec::default(), None)
    }

    /// Composition-root entry: the same probe, recorded once on the daemon's
    /// `desktop` diagnostics, and the backdrop spec the Floating surfaces use.
    pub fn new_with_diagnostics(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<Self, String> {
        Self::create(presentation, backdrop_presentation, Some(diagnostics))
    }

    fn create(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "interaction overlays must be created on the AppKit main thread".to_string()
        })?;
        let capability = match &diagnostics {
            Some(diagnostics) => capability(input_shape::ensure_supported_with_diagnostics(
                marker,
                diagnostics.as_ref(),
            )),
            None => capability(input_shape::ensure_supported(marker)),
        };
        Ok(Self {
            marker,
            overlays: BTreeMap::new(),
            affinity: BTreeMap::new(),
            cursor: PointerCursor::Arrow,
            presentation,
            backdrop_presentation,
            diagnostics,
            capability,
            shape_failure: None,
            legacy_split_update_reported: false,
        })
    }

    /// Per-Space overlay diagnostics: window, shape, and layer counts.
    pub fn overlay_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.overlays
            .values()
            .map(|overlay| {
                let mut attributes = window_attributes(overlay.window());
                attributes.input_shape_rects = overlay.shape_rects().to_vec();
                attributes.interactive_layer_count = overlay.interactive_layer_count();
                attributes.decoration_layer_count = overlay.decoration_layer_count();
                attributes.estimated_surface_bytes = overlay.estimated_surface_bytes();
                attributes
            })
            .collect()
    }

    pub const fn current_cursor(&self) -> PointerCursor {
        self.cursor
    }

    /// `(overlay count, estimated total surface bytes, process footprint)`.
    /// The estimate is what the resident model costs; the footprint is the
    /// daemon's real physical memory, which includes it.
    pub fn overlay_memory_report(&self) -> (usize, u64, Option<u64>) {
        (
            self.overlays.len(),
            self.overlays
                .values()
                .map(OverlayWindow::estimated_surface_bytes)
                .sum(),
            self.resident_memory_bytes(),
        )
    }

    /// The daemon process's physical footprint, sampled on demand. The overlay
    /// estimate is per Space; this is the real cost those estimates sit in.
    pub fn resident_memory_bytes(&self) -> Option<u64> {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
        let status = unsafe {
            libc::proc_pid_rusage(
                std::process::id() as libc::c_int,
                libc::RUSAGE_INFO_V4,
                info.as_mut_ptr().cast::<libc::rusage_info_t>(),
            )
        };
        (status == 0).then(|| unsafe { info.assume_init() }.ri_phys_footprint)
    }

    fn input_shape_ready(&self) -> bool {
        matches!(self.capability, InputShapeCapability::Supported) && self.shape_failure.is_none()
    }

    /// Fail closed: retire every overlay and never build another one. A stale
    /// input shape is the dangerous direction (it eats clicks), so the window
    /// must disappear rather than keep a region that no longer matches.
    fn fail_input_shape(&mut self, error: String) {
        if self.shape_failure.is_none() {
            self.shape_failure = Some(error.clone());
            if let Some(diagnostics) = &self.diagnostics {
                let mut fields = BTreeMap::new();
                fields.insert("reason".into(), error);
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "interaction overlay input shape failed",
                    fields,
                    BTreeMap::new(),
                ));
            }
        }
        self.overlays.clear();
    }

    fn report_overlay_memory(
        &self,
        message: &str,
        space: SpaceId,
        overlay: &OverlayWindow,
        include_overlay: bool,
    ) {
        let Some(diagnostics) = &self.diagnostics else {
            return;
        };
        let per_overlay = overlay.estimated_surface_bytes();
        let remaining = self
            .overlays
            .values()
            .map(OverlayWindow::estimated_surface_bytes)
            .sum::<u64>();
        let (count, total) = if include_overlay {
            (self.overlays.len() + 1, remaining + per_overlay)
        } else {
            (self.overlays.len(), remaining)
        };
        let mut fields = BTreeMap::new();
        fields.insert("space".into(), space.0.to_string());
        fields.insert("overlayEstimatedBytes".into(), per_overlay.to_string());
        fields.insert("overlayCount".into(), count.to_string());
        fields.insert("estimatedTotalBytes".into(), total.to_string());
        if let Some(footprint) = self.resident_memory_bytes() {
            fields.insert("residentFootprintBytes".into(), footprint.to_string());
        }
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// The Space's owner display frame and whether a display currently shows
    /// the Space.
    ///
    /// Overlay creation is a Visible Space path: a Space no display currently
    /// shows has no owner, so it never gets a window from a background
    /// reconcile. Resolving on every pass also moves the overlay and
    /// recomputes its window-local shape when the display topology or
    /// resolution changes.
    ///
    /// `None` for visibility means the inventory was unreadable: the existing
    /// frame is kept, but no new Space binding is created from doubt.
    fn overlay_context(&self, space: SpaceId) -> Option<(Rect, Option<bool>)> {
        let displays = super::system_desktop::SystemDesktop::new().displays().ok();
        let visible = displays
            .as_deref()
            .and_then(visible_space_set)
            .map(|spaces| spaces.contains(&space));
        if let Some(display) = displays
            .as_deref()
            .and_then(|displays| spool_domain::owner_display(displays, space))
            // The ownership rule also names a display for a background Space;
            // overlay creation is a Visible Space path, so the owner is only
            // used while it is actually showing this Space.
            .filter(|display| display.current_space == Some(space))
        {
            return Some((display.frame, visible));
        }
        // A transient inventory failure must not freeze an existing overlay
        // on its old shape: keep its frame and let the caller recompute.
        self.overlays
            .get(&space)
            .map(|overlay| (overlay.display_frame(), visible))
    }

    fn ensure_overlay(&mut self, space: SpaceId) -> Option<&mut OverlayWindow> {
        if !self.input_shape_ready() {
            return None;
        }
        let (display_frame, visible) = self.overlay_context(space)?;
        let now = Instant::now();
        {
            let affinity = self.affinity.entry(space).or_default();
            affinity.observe(visible);
            if affinity.is_abandoned()
                && !affinity.abandon_retry_due(now)
                && !self.overlays.contains_key(&space)
            {
                // Every binding attempt landed on another Space. Leave the
                // overlay absent instead of creating windows that must not
                // draw; the next visibility flip retries.
                return None;
            }
        }
        if !self.overlays.contains_key(&space) {
            match OverlayWindow::new(self.marker, display_frame, self.presentation) {
                Ok(overlay) => {
                    self.report_overlay_memory(
                        "interaction overlay resident",
                        space,
                        &overlay,
                        true,
                    );
                    self.overlays.insert(space, overlay);
                }
                Err(error) => {
                    self.fail_input_shape(error);
                    return None;
                }
            }
        }
        if let Some(overlay) = self.overlays.get_mut(&space)
            && overlay.display_frame() != display_frame
            && let Err(error) = overlay.set_display_frame(display_frame)
        {
            self.fail_input_shape(error);
            return None;
        }
        self.apply_overlay_affinity(space, visible, now);
        self.overlays.get_mut(&space)
    }

    /// Order the overlay in only while its own Space is visible, and verify
    /// the binding once the WindowServer has had time to commit it. A window
    /// reported on another Space is retired instead of reused, because
    /// re-ordering never rebinds it (ADR-0024).
    fn apply_overlay_affinity(&mut self, space: SpaceId, visible: Option<bool>, now: Instant) {
        let Some(overlay) = self.overlays.get_mut(&space) else {
            return;
        };
        let window_number = overlay.window_number();
        let rebind = {
            let affinity = self.affinity.entry(space).or_default();
            if affinity.must_order_out(visible) {
                overlay.order_out();
                affinity.mark_ordered_out();
            }
            if affinity.may_order_in(visible, now) {
                overlay.order_in();
                affinity.mark_ordered_in(now);
            }
            if !affinity.should_check(now) {
                return;
            }
            let Some(spaces) = window_spaces(window_number) else {
                return;
            };
            match affinity.resolve(spaces.contains(&space), now) {
                AffinityVerdict::Bound => false,
                AffinityVerdict::Misbound | AffinityVerdict::Abandoned => {
                    affinity.mark_ordered_out();
                    true
                }
            }
        };
        if rebind && let Some(retired) = self.overlays.remove(&space) {
            retired.order_out();
            self.report_overlay_memory(
                "interaction overlay rebuilt after a Space mismatch",
                space,
                &retired,
                false,
            );
        }
    }

    /// Present the Floating decorations owned by this Space's overlay. The
    /// daemon still calls one `BackdropPresenting::present`; the composition
    /// root routes the Floating surfaces here.
    pub fn present_overlay_surfaces(
        &mut self,
        space: Option<SpaceId>,
        surfaces: &[BackdropSurface],
    ) {
        let presentation = self.backdrop_presentation;
        let Some(space) = space else {
            for overlay in self.overlays.values_mut() {
                overlay.present_decorations(None, &presentation);
            }
            return;
        };
        if let Some(overlay) = self.ensure_overlay(space) {
            overlay.present_decorations(Some(surfaces), &presentation);
        }
    }
}

impl InteractionPresenting for SystemInteraction {
    fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        match placement {
            Some(placement) => {
                let space = placement.space_id;
                self.update_slot_drag_handle_for_space(space, Some(placement));
            }
            // Legacy entry point without a Space: hide every resident handle
            // without destroying any overlay. The daemon uses the per-Space
            // entry.
            None => {
                let mut error = None;
                for overlay in self.overlays.values_mut() {
                    if let Err(failure) = overlay.present_slot_handle(None) {
                        error = Some(failure);
                        break;
                    }
                }
                if let Some(error) = error {
                    self.fail_input_shape(error);
                }
            }
        }
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        let Some(placement) = placement else {
            let error = self
                .overlays
                .get_mut(&space)
                .and_then(|overlay| overlay.present_slot_handle(None).err());
            if let Some(error) = error {
                self.fail_input_shape(error);
            }
            return;
        };
        debug_assert_eq!(
            placement.space_id, space,
            "the Slot Drag Handle placement must belong to the updated Space"
        );
        let error = match self.ensure_overlay(space) {
            Some(overlay) => overlay.present_slot_handle(Some(placement)).err(),
            None => None,
        };
        if let Some(error) = error {
            self.fail_input_shape(error);
        }
    }

    /// The legacy Space-less entry cannot name a resident overlay, so it is a
    /// no-op instead of guessing a Space. The daemon always calls the per-Space
    /// method; report a one-time warning if some other caller still uses it.
    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]) {
        if placements.is_empty() || self.legacy_split_update_reported {
            return;
        }
        self.legacy_split_update_reported = true;
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("placements".into(), placements.len().to_string());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "legacy update_split_handles ignored",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        let error = match self.ensure_overlay(space) {
            Some(overlay) => overlay.present_split_handles(placements).err(),
            None => None,
        };
        if let Some(error) = error {
            self.fail_input_shape(error);
        }
    }

    fn clear_interaction_presentation(&mut self) {
        // Global pause keeps every window resident; only the layers and the
        // input shape go away so nothing stays clickable.
        let mut error = None;
        for overlay in self.overlays.values_mut() {
            if let Err(failure) = overlay.clear() {
                error = Some(failure);
                break;
            }
        }
        if let Some(error) = error {
            self.fail_input_shape(error);
        }
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        // This is the only bulk destruction path for interaction windows.
        // Callers pass the Known Space set; an empty set retires everything.
        let retired: Vec<_> = self
            .overlays
            .keys()
            .filter(|space| !spaces.contains(space))
            .copied()
            .collect();
        for space in retired {
            if let Some(overlay) = self.overlays.remove(&space) {
                self.report_overlay_memory("interaction overlay retired", space, &overlay, false);
                overlay.order_out();
            }
            self.affinity.remove(&space);
        }
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursor = cursor;
        // The daemon cancels gestures by setting the arrow cursor. That is the
        // one signal that a frozen drag shape must be released even if the
        // matching mouse up never arrived (Space switch, pause, lost display).
        if cursor == PointerCursor::Arrow {
            let mut error = None;
            for overlay in self.overlays.values_mut() {
                if let Err(failure) = overlay.release_drag_freeze() {
                    error = Some(failure);
                    break;
                }
            }
            if let Some(error) = error {
                self.fail_input_shape(error);
            }
        }
        #[allow(deprecated)]
        match cursor {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
            PointerCursor::OpenHand => NSCursor::openHandCursor().set(),
            PointerCursor::ClosedHand => NSCursor::closedHandCursor().set(),
            PointerCursor::HorizontalResize => NSCursor::resizeLeftRightCursor().set(),
            PointerCursor::VerticalResize => NSCursor::resizeUpDownCursor().set(),
        }
    }
}

fn capability(result: Result<(), String>) -> InputShapeCapability {
    match result {
        Ok(()) => InputShapeCapability::Supported,
        Err(error) => InputShapeCapability::Unsupported(error),
    }
}

pub(crate) fn window_attributes(window: &NSWindow) -> InteractionWindowAttributes {
    let content_bounds = window.contentView().map_or_else(
        || Rect::new(0.0, 0.0, 0.0, 0.0),
        |content| {
            let bounds = content.bounds();
            Rect::new(
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            )
        },
    );
    let window_number = window.windowNumber();
    InteractionWindowAttributes {
        window_number,
        frame: super::appkit::appkit_rect_to_engine(window.frame()),
        level: window.level(),
        ignores_mouse_events: window.ignoresMouseEvents(),
        is_visible: window.isVisible(),
        is_key_window: window.isKeyWindow(),
        is_main_window: window.isMainWindow(),
        content_bounds,
        windowserver_is_onscreen: (window_number > 0)
            .then(|| {
                super::cg::window_by_id(WindowId(window_number as u32))
                    .ok()
                    .flatten()
                    .map(|window| window.is_on_screen)
            })
            .flatten(),
        nonactivating_panel: window
            .styleMask()
            .contains(NSWindowStyleMask::NonactivatingPanel),
        accepts_first_mouse: window
            .contentView()
            .is_some_and(|content| content.acceptsFirstMouse(None)),
        transient: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::Transient),
        can_join_all_spaces: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces),
        ignores_cycle: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle),
        input_shape_rects: Vec::new(),
        interactive_layer_count: 0,
        decoration_layer_count: 0,
        estimated_surface_bytes: 0,
    }
}
