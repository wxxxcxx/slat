//! Per-Space Floating Overlay adapter: transient feedback, the Slot Drag
//! Handle and the cursor.
//!
//! The Overlay panel carries pure-drawing transient feedback (drag outlines,
//! the split resize highlight) plus the resident Slot Drag Handle (ADR-0043,
//! ticket 02): the daemon's reveal state machine decides when the handle
//! shows, and while it shows the panel installs the private input shape over
//! the handle's visible rectangles. It installs no shape at any other time,
//! so idle is fully click-through. Split Handles and the resident bands stay
//! in the Underlay panel (ADR-0038). All Apple objects stay in this crate.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSCursor, NSWindow, NSWindowStyleMask};
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, DiagnosticEvent, DiagnosticLevel,
    DiagnosticsReporting, DisplayAndSpaceReading, InteractionPresentationSpec, PointerCursor, Rect,
    SlotDragHandlePlacement, SpaceId, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use super::overlay::{
    AffinityVerdict, OverlayPanelFacts, OverlayWindow, SpaceAffinity, visible_space_set,
    window_spaces,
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
    /// Pure-drawing transient layers (drag outlines); never clickable.
    pub decoration_layer_count: usize,
    /// Theoretical backing-store size of this full-screen surface.
    pub estimated_surface_bytes: u64,
}

/// Production overlays for transient feedback, plus cursor coordination.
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
    /// Whether the input-shape capability concluded "supported" for this
    /// process. A runtime shape failure also turns it off (fail closed).
    handles_enabled: bool,
    /// The last overlay-creation failure. Drawing feedback is not allowed to
    /// fail silently, but it also cannot block the Underlay's bands, so it is
    /// reported on the daemon's `desktop` diagnostics instead of stopping the
    /// presenter.
    last_error: Option<String>,
    legacy_split_update_reported: bool,
}

impl SystemInteraction {
    pub fn new(presentation: InteractionPresentationSpec) -> Result<Self, String> {
        Self::create(presentation, BackdropPresentationSpec::default(), None)
    }

    pub fn new_with_diagnostics(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<Self, String> {
        Self::create(presentation, backdrop_presentation, Some(diagnostics))
    }

    /// The explicit form, used by the probes to exercise both capability
    /// outcomes deterministically. `handles_enabled` is the input-shape
    /// conclusion; `false` keeps the overlay drawing decorations but never
    /// shows the handle or installs a shape (fail closed: no invisible hit
    /// area, no second presenter).
    pub fn new_with_handles(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        handles_enabled: bool,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        Self::create_with_handles(
            presentation,
            backdrop_presentation,
            handles_enabled,
            diagnostics,
        )
    }

    fn create(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "interaction overlays must be created on the AppKit main thread".to_string()
        })?;
        let handles_enabled = super::input_shape::ensure_supported_with_diagnostics_or_none(
            marker,
            diagnostics.as_deref(),
        );
        Self::create_with_handles(
            presentation,
            backdrop_presentation,
            handles_enabled,
            diagnostics,
        )
    }

    fn create_with_handles(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        handles_enabled: bool,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "interaction overlays must be created on the AppKit main thread".to_string()
        })?;
        Ok(Self {
            marker,
            overlays: BTreeMap::new(),
            affinity: BTreeMap::new(),
            cursor: PointerCursor::Arrow,
            presentation,
            backdrop_presentation,
            diagnostics,
            handles_enabled,
            last_error: None,
            legacy_split_update_reported: false,
        })
    }

    /// Per-Space overlay diagnostics: window facts and pure-drawing count.
    pub fn overlay_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.overlays
            .values()
            .map(|overlay| {
                let mut attributes = window_attributes(overlay.window());
                attributes.decoration_layer_count = overlay.decoration_layer_count();
                attributes.estimated_surface_bytes = overlay.estimated_surface_bytes();
                attributes
            })
            .collect()
    }

    pub const fn current_cursor(&self) -> PointerCursor {
        self.cursor
    }

    /// One entry per resident Overlay panel with its layer and shape facts.
    ///
    /// This is the diagnostic side of ADR-0038 §2: at idle every entry reports
    /// `visible_layer_count == 0`, an empty `input_shape_rects`, and
    /// `ignores_mouse_events == true`. The panel itself may stay resident
    /// (ADR-0028), which is why presence and visibility are separate facts.
    pub fn overlay_panel_facts(&self) -> Vec<OverlayPanelFacts> {
        self.overlays
            .iter()
            .map(|(space, overlay)| overlay.panel_facts(*space))
            .collect()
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

    /// The daemon process's physical footprint, sampled on demand.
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

    /// A failed feedback window must be visible in diagnostics instead of
    /// silently leaving the Outlines out of the picture.
    fn record_overlay_failure(&mut self, space: SpaceId, error: String) {
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), error.clone());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "interaction overlay unavailable",
                fields,
                BTreeMap::new(),
            ));
        }
        self.last_error = Some(error);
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
    /// recomputes its decoration frames when the display topology or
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
        // on its old frame: keep its frame and let the caller re-layout.
        self.overlays
            .get(&space)
            .map(|overlay| (overlay.display_frame(), visible))
    }

    fn ensure_overlay(&mut self, space: SpaceId) -> Option<&mut OverlayWindow> {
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
            match OverlayWindow::new_with_handles(
                self.marker,
                display_frame,
                self.presentation,
                self.handles_enabled,
            ) {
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
                    self.record_overlay_failure(space, error);
                    return None;
                }
            }
        }
        if let Some(overlay) = self.overlays.get_mut(&space)
            && overlay.display_frame() != display_frame
            && let Err(error) = overlay.set_display_frame(display_frame)
        {
            self.record_overlay_failure(space, error);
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

    /// Present the resident Slot Drag Handle for one Space (ADR-0043, ticket
    /// 02). `None` hides the handle; the overlay stays resident.
    ///
    /// A shape failure fails closed (ADR-0029's dangerous direction): the
    /// handle hides, the panel goes click-through, and the `desktop`
    /// diagnostics record the episode once. No second presenter is created.
    pub fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        let presentation = self.presentation;
        let Some(overlay) = self.ensure_overlay(space) else {
            return;
        };
        if let Err(error) = overlay.present_slot_handle(placement, &presentation) {
            self.fail_slot_handle(space, error);
        }
    }

    /// Global pause, tiling-off or rebuild: retract the handle and its shape
    /// from every overlay. Decorations and the resident windows stay.
    pub fn clear_slot_handle_presentation(&mut self) {
        for overlay in self.overlays.values_mut() {
            overlay.clear_slot_handle();
        }
    }

    /// Forget a frozen Slot Drag shape on every overlay. The daemon calls
    /// this when it cancels pointer interactions (Space switch, pause, lost
    /// display).
    pub fn release_slot_drag_freeze(&mut self) {
        let mut failure = None;
        for (space, overlay) in self.overlays.iter_mut() {
            if let Err(error) = overlay.release_slot_drag_freeze() {
                failure = Some((*space, error));
                break;
            }
        }
        if let Some((space, error)) = failure {
            self.fail_slot_handle(space, error);
        }
    }

    /// A stale or uninstallable input shape could eat clicks. Drop the handle
    /// and make every overlay mouse-transparent; decorations keep drawing.
    /// Mirrors the Underlay's `fail_handles` semantics, with the `desktop`
    /// diagnostics as the sink. Each resident overlay applies the closed
    /// state; the error text is reported once here.
    fn fail_slot_handle(&mut self, space: SpaceId, error: String) {
        self.last_error = Some(error.clone());
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), error);
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "overlay slot handle input shape failed",
                fields,
                BTreeMap::new(),
            ));
        }
        for overlay in self.overlays.values_mut() {
            overlay.fail_slot_handle();
        }
    }

    /// The legacy Space-less Split Handle entry cannot name a resident
    /// overlay, so it is a no-op instead of guessing a Space. The daemon always
    /// calls the per-Space method; report a one-time warning if some other
    /// caller still uses it.
    pub fn report_legacy_split_update(&mut self, placements: usize) {
        if placements == 0 || self.legacy_split_update_reported {
            return;
        }
        self.legacy_split_update_reported = true;
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("placements".into(), placements.to_string());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "legacy update_split_handles ignored",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    /// Cursor coordination. Handle visibility is decided by the daemon's
    /// pointer hit test against the Underlay's handle rectangles; this only
    /// installs the resulting cursor.
    pub fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursor = cursor;
        #[allow(deprecated)]
        match cursor {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
            PointerCursor::OpenHand => NSCursor::openHandCursor().set(),
            PointerCursor::ClosedHand => NSCursor::closedHandCursor().set(),
            PointerCursor::HorizontalResize => NSCursor::resizeLeftRightCursor().set(),
            PointerCursor::VerticalResize => NSCursor::resizeUpDownCursor().set(),
        }
    }

    /// Retire every overlay whose Space is not in `spaces`. The Underlay owns
    /// the resident handle panels; this only drops the transient feedback
    /// window.
    pub fn retain_overlay_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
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
        decoration_layer_count: 0,
        estimated_surface_bytes: 0,
    }
}
