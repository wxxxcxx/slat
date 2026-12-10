use super::types::{InteractionWindowAttributes, window_attributes};
use crate::overlay::{OverlayPanelFacts, OverlayWindow, SpaceAffinity};
use crate::toast::{ToastPresenter, ToastWindowFacts};
use objc2::MainThreadMarker;
use objc2_app_kit::NSCursor;
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, DiagnosticEvent, DiagnosticLevel,
    DiagnosticsReporting, InteractionPresentationSpec, PointerCursor, Rect,
    SlotDragHandlePlacement, SpaceId, SplitHandlePlacement, ToastWindowPresentationSpec, WindowId,
};
use std::collections::BTreeMap;

/// Production overlays for transient feedback, plus cursor coordination.
pub struct SystemInteraction {
    pub(super) marker: MainThreadMarker,
    /// One resident Floating overlay per Known Space. Space switches never
    /// destroy these windows; macOS hides and shows each through its Space
    /// collection affinity.
    pub(super) overlays: BTreeMap<SpaceId, OverlayWindow>,
    /// Binding state per Space, kept across a rebuild so a surface that keeps
    /// landing on the wrong Space cannot recreate its window forever.
    pub(super) affinity: BTreeMap<SpaceId, SpaceAffinity>,
    cursor: PointerCursor,
    pub(super) presentation: InteractionPresentationSpec,
    backdrop_presentation: BackdropPresentationSpec,
    pub(super) diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    /// Whether the input-shape capability concluded "supported" for this
    /// process. A runtime shape failure also turns it off (fail closed).
    pub(super) handles_enabled: bool,
    /// The independent Toast windows, one resident window per active display
    /// (`.scratch/toast-window/spec.md`). They are not members of any Space's
    /// Overlay and never touch its input shape.
    pub(super) toast_presenter: ToastPresenter,
    /// The last overlay-creation failure. Drawing feedback is not allowed to
    /// fail silently, but it also cannot block the Underlay's bands, so it is
    /// reported on the daemon's `desktop` diagnostics instead of stopping the
    /// presenter.
    pub(super) last_error: Option<String>,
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
        let handles_enabled = crate::input_shape::ensure_supported_with_diagnostics_or_none(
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
            toast_presenter: ToastPresenter::new(ToastWindowPresentationSpec::default()),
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
            self.fail_overlay_shape(space, error);
        }
    }

    /// Present one Space's Split Dividers (ADR-0045) on its Overlay. The
    /// daemon decides which dividers are `Hover`/`Dragging` and which pixels
    /// of each are reachable; the Overlay paints one strip per reachable run
    /// and merges those pixels into the panel's single input shape.
    ///
    /// The same fail-closed rule as the Slot Drag Handle applies: a divider
    /// whose shape cannot be installed must not draw either, because a line
    /// without a shape would still cover the window it sits on.
    pub fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        let presentation = self.presentation;
        let Some(overlay) = self.ensure_overlay(space) else {
            return;
        };
        if let Err(error) = overlay.present_split_handles(space, placements, &presentation) {
            self.fail_overlay_shape(space, error);
        }
    }

    /// Global pause, tiling-off or rebuild: retract the handles and their
    /// shapes from every overlay. Decorations and the resident windows stay.
    pub fn clear_slot_handle_presentation(&mut self) {
        for overlay in self.overlays.values_mut() {
            overlay.clear_slot_handle();
            overlay.clear_split_handles();
            // A pause is not a focus change: every in-flight ring is retired
            // with the rest of the transient presentation.
            overlay.clear_focus_rings();
        }
        // A Toast is the same kind of transient, but it lives on its own
        // window: a pause retires every in-flight Toast and keeps the resident
        // Toast windows for the next hint.
        self.toast_presenter.clear_all();
    }

    /// Keep one resident Toast window per active display.
    ///
    /// The daemon calls this on the refresh paths that already read the
    /// display inventory, so the Toast windows follow display hot-plug and
    /// resolution changes without an extra system call of their own.
    pub fn sync_toast_displays(&mut self, displays: &[(spool_domain::DisplayId, Rect)]) {
        if let Err(error) = self.toast_presenter.sync_displays(self.marker, displays) {
            self.report_toast_failure(None, error);
        }
    }

    /// Play one Toast on `display`'s resident Toast window
    /// (`.scratch/toast-window/spec.md`).
    ///
    /// The daemon has already decided that a Toast is owed, what it says and
    /// which display it belongs to; this only forwards the declarative
    /// request. Global latest-wins retires every other display's in-flight
    /// Toast first. A drawing failure is reported once and never turns the
    /// window click-through: a Toast is pure decoration, and its window
    /// ignores mouse events unconditionally.
    pub fn present_toast(
        &mut self,
        display: &spool_domain::DisplayId,
        display_frame: Rect,
        visible_frame: Rect,
        text: &spool_domain::ToastText,
        spec: &spool_domain::ToastPresentationSpec,
    ) {
        let result = self.toast_presenter.present_toast(
            self.marker,
            display,
            display_frame,
            visible_frame,
            text,
            spec,
        );
        if let Err(error) = result {
            self.report_toast_failure(Some(display), error);
        }
    }

    /// The Toast windows' facts: level, collection behavior bits,
    /// click-through and the in-flight count, read back from AppKit.
    pub fn toast_window_facts(&self) -> Vec<ToastWindowFacts> {
        self.toast_presenter.all_facts()
    }

    /// Report one Toast failure on the existing `desktop` diagnostics sink.
    /// A Toast failure never disables the Overlay's handles: the two
    /// presenters are independent.
    fn report_toast_failure(&mut self, display: Option<&spool_domain::DisplayId>, error: String) {
        self.last_error = Some(error.clone());
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            if let Some(display) = display {
                fields.insert("display".into(), display.0.clone());
            }
            fields.insert("reason".into(), error);
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "toast draw failed",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    /// Play one focus ring on `space`'s resident Overlay (ticket 03 of the
    /// focus-truth-monocle spec).
    ///
    /// The daemon has already decided that a ring is owed; this only forwards
    /// the declarative request. A drawing failure is reported once and never
    /// turns the panel click-through: a ring is pure decoration, so the
    /// fail-closed shape rules of the Slot Drag Handle do not apply.
    pub fn play_focus_ring(
        &mut self,
        space: SpaceId,
        window: WindowId,
        frame: Rect,
        corner_radius: f64,
        spec: &spool_domain::FocusRingPresentationSpec,
    ) {
        let Some(overlay) = self.ensure_overlay(space) else {
            return;
        };
        if let Err(error) = overlay.play_focus_ring(window, frame, corner_radius, spec) {
            self.last_error = Some(error.clone());
            if let Some(diagnostics) = &self.diagnostics {
                let mut fields = BTreeMap::new();
                fields.insert("space".into(), space.0.to_string());
                fields.insert("reason".into(), error);
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "focus ring draw failed",
                    fields,
                    BTreeMap::new(),
                ));
            }
            // A ring layer that cannot be created must not linger as a
            // half-built member: drop whatever this panel admitted.
            if let Some(overlay) = self.overlays.get_mut(&space) {
                overlay.clear_focus_rings();
            }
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
            self.fail_overlay_shape(space, error);
        }
    }

    /// A stale or uninstallable input shape could eat clicks. Drop every
    /// shaped member — the Slot Drag Handle and every Split Divider — and make
    /// each overlay mouse-transparent; decorations keep drawing.
    /// Mirrors the Underlay's `fail_handles` semantics, with the `desktop`
    /// diagnostics as the sink. Each resident overlay applies the closed
    /// state; the error text is reported once here.
    fn fail_overlay_shape(&mut self, space: SpaceId, error: String) {
        self.last_error = Some(error.clone());
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), error);
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "overlay input shape failed",
                fields,
                BTreeMap::new(),
            ));
        }
        for overlay in self.overlays.values_mut() {
            overlay.fail_overlay_shape();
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
}
