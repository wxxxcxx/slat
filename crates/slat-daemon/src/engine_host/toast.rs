//! The Toast scenes: when one is owed, what it says, and which panel draws it.
//!
//! The platform draws (a `CATextLayer` fade on the target display's resident
//! Toast window, `.scratch/toast-window/spec.md`). This module owns the
//! decisions, so they stay deterministic facts:
//!
//! - the state really changed — a landing, an applied edit, a committed move.
//!   A refused or failed *outcome* scene draws nothing; the one exception is
//!   the Space-switch intent, which goes out before the gesture is dispatched
//!   and cannot be recalled when the gesture is then refused. That refusal
//!   only rolls the dedupe edge back so the next landing still draws;
//! - `toast.enabled` is on and the engine owns a panel to draw on
//!   (`desktop_io_enabled`);
//! - the scene's own fact is readable: the Space strip's ordinal and length,
//!   the focused share, the pause reason, the display name.
//!
//! A scene names its anchor display explicitly:
//!
//! - global scenes (tiling switch, pause, window layer, ratio preset) draw on
//!   the current Space's owner display;
//! - the Space-switch scene draws on the new Space's owner display;
//! - the display scene draws on the *target* display.
//!
//! The Toast is no longer a member of any Space's Interaction Overlay, so the
//! contract carries a display id plus that display's full frame and visible
//! frame instead of a `SpaceId`.
//!
//! A failed or rejected command never changes the state it would describe, so
//! an outcome scene owes no Toast. The Space-switch intent is the documented
//! exception: it is announced ahead of the platform gesture, and a refusal
//! rolls the edge back instead of retracting the already-drawn hint.

use super::*;
use slat_domain::{ToastPresentationSpec, ToastText, WindowClass};

/// Translate a domain Toast scene into the platform-neutral semantic text of
/// the `Presentation` seam. The copy, level and duration override cross
/// unchanged; only the vocabulary changes crate.
fn api_toast_text(text: &ToastText) -> slat_platform_api::ToastText {
    let level = match text.level {
        slat_domain::ToastLevel::Info => slat_platform_api::ToastLevel::Info,
        slat_domain::ToastLevel::Success => slat_platform_api::ToastLevel::Success,
        slat_domain::ToastLevel::Warning => slat_platform_api::ToastLevel::Warning,
        slat_domain::ToastLevel::Error => slat_platform_api::ToastLevel::Error,
    };
    slat_platform_api::ToastText {
        primary: text.primary.clone(),
        secondary: text.secondary.clone(),
        level,
        duration_ms: text.duration_ms,
    }
}

/// Translate one semantic colour value of the Toast style.
fn api_toast_color(color: slat_domain::BackdropColor) -> slat_platform_api::ToastColor {
    use slat_domain::{BackdropColor, PresentationColor};
    match color {
        BackdropColor::None => slat_platform_api::ToastColor::None,
        BackdropColor::Semantic(PresentationColor::White) => slat_platform_api::ToastColor::White,
        BackdropColor::Semantic(PresentationColor::Label) => slat_platform_api::ToastColor::Label,
        BackdropColor::Semantic(PresentationColor::Accent) => slat_platform_api::ToastColor::Accent,
        BackdropColor::Semantic(PresentationColor::Rgba(r, g, b, a)) => {
            slat_platform_api::ToastColor::Rgba(r, g, b, a)
        }
        BackdropColor::Rgba(r, g, b, a) => slat_platform_api::ToastColor::Rgba(r, g, b, a),
    }
}

/// Translate a config-resolved `ToastPresentationSpec` into the complete
/// semantic spec of the `Presentation` seam. Every paint value crosses
/// unchanged; only the vocabulary changes crate.
fn api_toast_spec(spec: &ToastPresentationSpec) -> slat_platform_api::ToastSpec {
    use slat_domain::{ToastEasing, ToastPosition};
    let position = match spec.position {
        ToastPosition::TopLeft => slat_platform_api::ToastPosition::TopLeft,
        ToastPosition::TopCenter => slat_platform_api::ToastPosition::TopCenter,
        ToastPosition::TopRight => slat_platform_api::ToastPosition::TopRight,
        ToastPosition::Center => slat_platform_api::ToastPosition::Center,
        ToastPosition::BottomLeft => slat_platform_api::ToastPosition::BottomLeft,
        ToastPosition::BottomCenter => slat_platform_api::ToastPosition::BottomCenter,
        ToastPosition::BottomRight => slat_platform_api::ToastPosition::BottomRight,
    };
    let easing = match spec.easing {
        ToastEasing::Linear => slat_platform_api::ToastEasing::Linear,
        ToastEasing::EaseOut => slat_platform_api::ToastEasing::EaseOut,
    };
    slat_platform_api::ToastSpec {
        color: api_toast_color(spec.color),
        background: api_toast_color(spec.background),
        background_alpha: spec.background_alpha,
        corner_radius: spec.corner_radius,
        padding_x: spec.padding_x,
        padding_y: spec.padding_y,
        shadow: slat_platform_api::ToastShadowSpec {
            enabled: spec.shadow.enabled,
            opacity: spec.shadow.opacity,
            radius: spec.shadow.radius,
            offset_y: spec.shadow.offset_y,
        },
        stroke: slat_platform_api::ToastStrokeSpec {
            color: api_toast_color(spec.stroke.color),
            width: spec.stroke.width,
        },
        duration_ms: spec.duration_ms,
        fade_ms: spec.fade_ms,
        position,
        top_inset: spec.top_inset,
        edge_inset: spec.edge_inset,
        stack_gap: spec.stack_gap,
        font_size_ratio: spec.font_size_ratio,
        min_font_size: spec.min_font_size,
        line_height_ratio: spec.line_height_ratio,
        width_ratio: spec.width_ratio,
        easing,
    }
}

/// The daemon's Space-Toast state: the last Space the engine presented.
///
/// A `None` means no Space has been observed yet; the first observation is the
/// daemon's startup, not a switch, so it never draws.
pub(in crate::engine_host) struct SpaceToastEdge {
    last_space: Option<Option<SpaceId>>,
}

impl SpaceToastEdge {
    pub(in crate::engine_host) fn new() -> Self {
        Self { last_space: None }
    }

    /// Whether this observation would be a landing. Read-only, so a caller can
    /// decide whether the facts it needs are worth reading first.
    pub(in crate::engine_host) fn is_landing(&self, space: Option<SpaceId>) -> bool {
        // Losing every Space draws nothing (there is no ordinal to show), so
        // it is not a landing either.
        space.is_some() && matches!(self.last_space, Some(previous) if previous != space)
    }

    /// Record the observation. A caller that draws nothing because a live fact
    /// was unreadable deliberately skips this, so the landing stays owed for
    /// the next pass (engineering rule 5: a failed hint must not be swallowed).
    pub(in crate::engine_host) fn observe_space(&mut self, space: Option<SpaceId>) {
        self.last_space = Some(space);
    }

    /// Whether the daemon has not observed any Space yet. Startup seeds the
    /// edge from the adopted Space without drawing, so the first real switch
    /// is still a landing.
    pub(in crate::engine_host) fn is_uninitialized(&self) -> bool {
        self.last_space.is_none()
    }

    /// The edge before an intent, so a failed switch can put it back. A `None`
    /// really means "uninitialized", and restoring it keeps that distinction.
    pub(in crate::engine_host) fn snapshot(&self) -> Option<Option<SpaceId>> {
        self.last_space
    }

    /// Undo an optimistic `observe_space` after the switch it announced was
    /// refused: the next attempt at the same Space must still be a landing.
    pub(in crate::engine_host) fn restore(&mut self, previous: Option<Option<SpaceId>>) {
        self.last_space = previous;
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Seed the Space-Switch edge from the Space the first reconcile adopted.
    ///
    /// Startup is not a switch, so this never draws: it only records the
    /// starting Space. Without it the first real switch would look like the
    /// first observation and be swallowed.
    pub(in crate::engine_host) fn seed_space_toast_if_uninitialized(&mut self) {
        if !self.space_toast.is_uninitialized() {
            return;
        }
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        self.space_toast.observe_space(Some(space));
    }

    /// Announce the target of a shortcut-initiated switch *before* the system
    /// gesture is dispatched, so the hint does not wait for the ~250–600ms
    /// transition readback and the reconcile pass behind it.
    ///
    /// The edge is advanced optimistically: the `SpaceChanged` landing for the
    /// same target then finds itself already announced and stays silent. The
    /// returned snapshot is what the caller restores when the switch is refused.
    pub(in crate::engine_host) fn announce_space_switch_intent(
        &mut self,
        display: &DisplayInfo,
        target_space: SpaceId,
    ) -> Option<Option<SpaceId>> {
        let previous = match self.space_toast.snapshot() {
            Some(previous) => Some(previous),
            // A failed switch before any Space was adopted must roll back to
            // the Space the engine actually holds, not back to "uninitialized":
            // uninitialized would swallow the next real landing.
            None => Some(self.spaces.current_space()),
        };
        self.space_toast.observe_space(Some(target_space));
        self.emit_space_toast_for_display(display, target_space);
        previous
    }

    /// Announce a Space switch the system reported (native gesture or keyboard
    /// shortcut) at the event entry point.
    ///
    /// This deliberately reads only the display inventory: the AX window
    /// snapshot, the layout sync and the settling/dragging gates are all
    /// irrelevant to a strip position, and waiting for them is what delayed
    /// the hint past the transition.
    pub(in crate::engine_host) fn present_space_toast_on_space_changed(&mut self) {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("toast display inventory unreadable", error.to_string());
                return;
            }
        };
        // The inventory is in hand: keeping one resident Toast window per
        // display costs no extra system call on this path.
        self.sync_toast_windows(&displays);
        let Some(display) = self.focus_display(&displays) else {
            return;
        };
        let space = display.current_space;
        let Some(space_id) = space.filter(|space| self.space_toast.is_landing(Some(*space))) else {
            // Startup's first observation, a target the shortcut path already
            // announced, or no readable Space: record it and stay silent.
            self.space_toast.observe_space(space);
            return;
        };
        // The landing is recorded only once its facts are in hand, then drawn.
        self.space_toast.observe_space(space);
        self.emit_space_toast_for_display(&display, space_id);
    }

    /// Draw the Space-strip scene on one display's resident Toast window.
    ///
    /// The strip is the display's own Space list, never the cross-display
    /// Known Spaces order; a one-Space strip, a disabled tiling switch and an
    /// unreadable ordinal all draw nothing.
    fn emit_space_toast_for_display(&mut self, display: &DisplayInfo, space: SpaceId) {
        if !self.facts.effective_tiling_enabled() {
            return;
        }
        let Some((ordinal, total)) = slat_domain::space_strip_ordinal(display, space) else {
            return;
        };
        let Some(text) = ToastText::space(ordinal, total) else {
            return;
        };
        self.present_toast(display, &text);
    }

    /// Keep one resident Toast window per active display. Called from the
    /// refresh paths that already read the display inventory, so this adds no
    /// system call of its own.
    pub(in crate::engine_host) fn sync_toast_windows(&mut self, displays: &[DisplayInfo]) {
        let anchors: Vec<slat_platform_api::ToastDisplayAnchor> = displays
            .iter()
            .map(|display| slat_platform_api::ToastDisplayAnchor {
                display: display.id.clone(),
                display_frame: display.frame,
                visible_frame: display.visible_frame,
            })
            .collect();
        self.presentation_port.sync_toast_displays(&anchors);
    }

    /// The one funnel every scene presents through: the config switch and the
    /// desktop gate live here, so no scene can draw past a disabled Toast.
    ///
    /// The anchor is the target display, never a Space: the Toast window is
    /// independent of every Space's Interaction Overlay.
    fn present_toast(&mut self, display: &DisplayInfo, text: &ToastText) {
        if !self.desktop_io_enabled {
            return;
        }
        let Some(spec) = ToastPresentationSpec::from_config(&self.spaces.config().toast) else {
            return;
        };
        let spec = api_toast_spec(&spec);
        self.presentation_port.present_toast(
            &display.id,
            slat_platform_api::ToastFrame {
                display_frame: display.frame,
                visible_frame: display.visible_frame,
            },
            &api_toast_text(text),
            &spec,
        );
    }

    /// The display that owns `space`, read live. An unreadable inventory is
    /// reported rather than swallowed (engineering rule 5); the caller draws
    /// nothing in that case.
    fn owner_display_for_space(&mut self, space: SpaceId) -> Option<DisplayInfo> {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("toast display inventory unreadable", error.to_string());
                return None;
            }
        };
        slat_domain::owner_display(&displays, space).cloned()
    }

    /// The owner display of the current Space, falling back to the active
    /// display when no current Space is adopted yet.
    fn current_space_toast_anchor(&mut self) -> Option<DisplayInfo> {
        if let Some(space) = self.spaces.current_space()
            && let Some(display) = self.owner_display_for_space(space)
        {
            return Some(display);
        }
        let displays = self.desktop.displays().ok()?;
        self.focus_display(&displays)
    }

    /// General-purpose caller entry for emitting any [`ToastText`] (with
    /// semantic level and optional caller-specified `duration_ms`) on the
    /// active display.
    #[allow(dead_code)]
    pub(crate) fn announce_toast(&mut self, text: &ToastText) {
        let Some(display) = self.current_space_toast_anchor() else {
            return;
        };
        self.present_toast(&display, text);
    }

    /// Emit an `Info` notification with optional detail and caller duration.
    #[allow(dead_code)]
    pub(crate) fn announce_info(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        duration_ms: Option<u32>,
    ) {
        let mut text = ToastText::info(title);
        if let Some(detail) = detail {
            text = text.with_detail(detail);
        }
        if let Some(ms) = duration_ms {
            text = text.with_duration_ms(ms);
        }
        self.announce_toast(&text);
    }

    /// Emit a `Success` notification with optional detail and caller duration.
    #[allow(dead_code)]
    pub(crate) fn announce_success(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        duration_ms: Option<u32>,
    ) {
        let mut text = ToastText::success(title);
        if let Some(detail) = detail {
            text = text.with_detail(detail);
        }
        if let Some(ms) = duration_ms {
            text = text.with_duration_ms(ms);
        }
        self.announce_toast(&text);
    }

    /// Emit a `Warning` notification with optional detail and caller duration.
    #[allow(dead_code)]
    pub(crate) fn announce_warning(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        duration_ms: Option<u32>,
    ) {
        let mut text = ToastText::warning(title);
        if let Some(detail) = detail {
            text = text.with_detail(detail);
        }
        if let Some(ms) = duration_ms {
            text = text.with_duration_ms(ms);
        }
        self.announce_toast(&text);
    }

    /// Emit an `Error` notification with optional detail and caller duration.
    #[allow(dead_code)]
    pub(crate) fn announce_error(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        duration_ms: Option<u32>,
    ) {
        let mut text = ToastText::error(title);
        if let Some(detail) = detail {
            text = text.with_detail(detail);
        }
        if let Some(ms) = duration_ms {
            text = text.with_duration_ms(ms);
        }
        self.announce_toast(&text);
    }

    /// The tiling switch scene: `TILING ON` / `TILING OFF`.
    ///
    /// Callers present this only after `EngineFacts` really flipped the switch.
    pub(in crate::engine_host) fn announce_tiling_toggle(&mut self, enabled: bool) {
        self.announce_switch(ToastText::tiling(enabled));
    }

    /// The Maximize switch scene: `MAXIMIZE ON` / `MAXIMIZE OFF`.
    ///
    /// A global scene like the tiling switch: it draws on the current Space's
    /// panel. Callers present it only after Maximize really changed.
    pub(in crate::engine_host) fn announce_maximize_toggle(&mut self, enabled: bool) {
        self.announce_switch(ToastText::maximize(enabled));
    }

    /// The boolean-switch shape both switch scenes share: a global scene, so it
    /// draws on the current Space's panel against its owner display.
    fn announce_switch(&mut self, text: ToastText) {
        let Some(display) = self.current_space_toast_anchor() else {
            return;
        };
        self.present_toast(&display, &text);
    }

    /// The window layer scene: `FLOATING` / `TILING`.
    ///
    /// `Some(layer)` is the layer the toggle actually produced; `None` (nothing
    /// toggled) owes no Toast at all.
    pub(in crate::engine_host) fn announce_window_layer(&mut self, layer: Option<WindowClass>) {
        let Some(text) = layer.and_then(ToastText::window_layer) else {
            return;
        };
        let Some(display) = self.current_space_toast_anchor() else {
            return;
        };
        self.present_toast(&display, &text);
    }

    /// The ratio preset scene: the focused window's share after the cycle.
    ///
    /// The share is read back from the Slot Profile the shortcut just wrote, so
    /// the number is the split's own value; an unreadable share draws nothing
    /// instead of guessing.
    pub(in crate::engine_host) fn announce_ratio_cycle(&mut self, focus: FocusOwner) {
        let Some(share) = self.spaces.focused_layout_share(focus) else {
            return;
        };
        let Some(text) = ToastText::layout_share(share) else {
            return;
        };
        let Some(display) = self.current_space_toast_anchor() else {
            return;
        };
        self.present_toast(&display, &text);
    }

    /// The Stage Manager pause scene: `TILING PAUSED` over its reason.
    ///
    /// Presented when the pause fact starts, after the pause has cleared the
    /// interactive presentation. Resuming is not announced: the spec names no
    /// copy for it, and tiling simply continues.
    pub(in crate::engine_host) fn announce_stage_manager_pause(&mut self) {
        let Some(reason) = self.facts.pause_reason() else {
            return;
        };
        let Some(display) = self.current_space_toast_anchor() else {
            return;
        };
        let text = ToastText::pause(reason);
        self.present_toast(&display, &text);
    }

    /// The display scene: the name of the display an operation landed on.
    ///
    /// Drawn on the target Space's panel, against the target display's visible
    /// frame (spec scene 6). A single-display desktop draws nothing: the name
    /// answers a question nobody asked, which is exactly the case
    /// `other_display_present == false`.
    pub(in crate::engine_host) fn announce_display_toast(
        &mut self,
        display: &DisplayInfo,
        other_display_present: bool,
    ) {
        let display_count = usize::from(other_display_present) + 1;
        let Some(text) = ToastText::display_name(&display.name, display_count) else {
            return;
        };
        self.present_toast(display, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::SpaceToastEdge;
    use slat_domain::SpaceId;

    #[test]
    fn the_first_observation_is_not_a_landing() {
        let mut edge = SpaceToastEdge::new();
        assert!(!edge.is_landing(Some(SpaceId(1))));
        edge.observe_space(Some(SpaceId(1)));
        assert!(edge.is_landing(Some(SpaceId(2))));
        edge.observe_space(Some(SpaceId(2)));
        assert!(!edge.is_landing(Some(SpaceId(2))));
    }

    #[test]
    fn leaving_every_space_and_returning_is_a_landing() {
        let mut edge = SpaceToastEdge::new();
        edge.observe_space(Some(SpaceId(1)));
        assert!(
            !edge.is_landing(None),
            "losing every Space is not a landing: there is no ordinal to show"
        );
        edge.observe_space(None);
        assert!(
            edge.is_landing(Some(SpaceId(1))),
            "returning to a Space is a new landing"
        );
    }

    #[test]
    fn a_landing_stays_owed_until_the_caller_records_it() {
        let mut edge = SpaceToastEdge::new();
        edge.observe_space(Some(SpaceId(1)));
        // A caller that could not read the facts it needs must not consume
        // the landing: the next pass still sees it.
        assert!(edge.is_landing(Some(SpaceId(2))));
        assert!(edge.is_landing(Some(SpaceId(2))));
    }

    #[test]
    fn a_restored_snapshot_keeps_the_landing_owed() {
        let mut edge = SpaceToastEdge::new();
        assert!(edge.is_uninitialized());
        edge.observe_space(Some(SpaceId(1)));
        let previous = edge.snapshot();
        edge.observe_space(Some(SpaceId(2)));
        assert!(!edge.is_landing(Some(SpaceId(2))));
        edge.restore(previous);
        assert_eq!(previous, edge.snapshot());
        assert!(edge.is_landing(Some(SpaceId(2))));
    }
}
