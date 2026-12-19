use super::chrome::ResidentChromeLayers;
use super::helpers::{
    badge_owner_pid, band_is_above_snapshot, configure_effect_layer, icon_is_above_snapshot,
};
use super::picture::SnapshotPictureCache;
use super::port::standin_effect_state;
use super::types::{
    FrameTimelineTargets, SNAPSHOT_IMAGE_SCALING, StandInBadgeAttributes, StandInBandAttributes,
    StandInWindow, StandInWindowAttributes,
};
use crate::identity_bridge::legacy_surface_to_logical;
use crate::presentation;
use crate::proxy::{ProxyRegistry, ProxyState, ProxyWindow, ProxyWindowSpec};
use crate::standin_controls::StandInControlLayers;
use crate::system_desktop::SystemDesktop;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSImageView, NSRunningApplication, NSView, NSVisualEffectView,
    NSWindowCollectionBehavior,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use spool_domain::{
    DisplayAndSpaceReading, ProxyFacts, ProxyInventory, Rect, StandInControlsPresentationSpec,
    StandInMode, StandInPresentationSpec, StandInResidentChromeSpec, WindowId, WindowReading,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

pub struct SystemStandInPresenter {
    pub(super) marker: MainThreadMarker,
    pub(super) desktop: SystemDesktop,
    pub(super) presentation: StandInPresentationSpec,
    pub(super) controls: StandInControlsPresentationSpec,
    pub(super) resident_chrome: StandInResidentChromeSpec,
    /// Proxy window shell keyed by managed window id. The registry owns the
    /// `Hidden`/`Shown` state machine and the `show`/`hide`/`retire` API.
    ///
    /// Dismissal keeps the instance (`hide`); only the wrong-Space rebuild and
    /// shutdown `retire`, because a resident window cannot be re-bound to
    /// another Space by ordering it in (ADR-0024, ADR-0038 §5).
    pub(super) proxies: ProxyRegistry<ProxyWindow>,
    /// Stand-in content (views, badge owner, control layers) for the proxies
    /// that are currently shown.
    pub(super) windows: BTreeMap<WindowId, StandInWindow>,
    /// Which stand-ins the engine's frame timelines currently own and the
    /// rect each one is heading for (ADR-0046 as amended by Item #155). A
    /// `present` at an active target is the episode's own endpoint
    /// bookkeeping; anything else ends the bookkeeping.
    pub(super) frame_timeline_targets: FrameTimelineTargets,
    /// Per-stand-in visual mode, including stand-ins whose proxy window has
    /// not been created yet (the mode is applied when `ensure_standin` runs).
    pub(super) modes: BTreeMap<WindowId, StandInMode>,
    /// Per-stand-in fade generation tokens. Every fade-out captures its token
    /// and only the completion that still matches may order the window out, so
    /// an interrupted fade can never hide a proxy that has been reused.
    pub(super) fade_generations: Rc<RefCell<BTreeMap<WindowId, u64>>>,
    /// Monotonic token source for fade-outs, so a token removed on cancel is
    /// never reused while an old completion may still be in flight.
    pub(super) next_fade_generation: u64,
}

impl SystemStandInPresenter {
    pub fn new(
        desktop: SystemDesktop,
        presentation: StandInPresentationSpec,
        controls: StandInControlsPresentationSpec,
        resident_chrome: StandInResidentChromeSpec,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "SystemStandInPresenter must be constructed on the main thread".to_string()
        })?;
        Ok(Self {
            marker,
            desktop,
            presentation,
            controls,
            resident_chrome,
            proxies: ProxyRegistry::new(),
            windows: BTreeMap::new(),
            frame_timeline_targets: FrameTimelineTargets::default(),
            modes: BTreeMap::new(),
            fade_generations: Rc::new(RefCell::new(BTreeMap::new())),
            next_fade_generation: 0,
        })
    }

    pub fn window_attributes(&self, stand_in: WindowId) -> Option<StandInWindowAttributes> {
        // A hidden proxy is resident but not on screen: report it exactly as
        // the old destroy-on-dismiss presenter did (absent).
        if !self.proxies.is_shown(stand_in) {
            return None;
        }
        let standin = self.windows.get(&stand_in)?;
        let window = self.proxies.get(stand_in)?.window();
        let behavior = window.collectionBehavior();
        let layer = standin.effect_view.layer();
        let icon_frame = standin.icon_view.frame();
        let transition = standin.mode == StandInMode::Transition;
        Some(StandInWindowAttributes {
            window_id: WindowId(window.windowNumber().max(0) as u32),
            mode: standin.mode,
            level: window.level() as i64,
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            managed: behavior.contains(NSWindowCollectionBehavior::Managed),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            animation_behavior: window.animationBehavior().0 as i64,
            has_shadow: window.hasShadow(),
            corner_radius: layer.as_ref().map_or(0.0, |layer| layer.cornerRadius()),
            masks_to_bounds: layer.as_ref().is_some_and(|layer| layer.masksToBounds()),
            stretches_snapshot: standin.snapshot_view.imageScaling() == SNAPSHOT_IMAGE_SCALING,
            resident_chrome_visible: !standin.resident_chrome_view.isHidden(),
            resident_chrome_badge_visible: !transition
                && standin
                    .resident_chrome
                    .as_ref()
                    .is_some_and(|chrome| chrome.badge_shown()),
            snapshot_fills_bounds: {
                let frame = standin.snapshot_view.frame();
                let bounds = standin.effect_view.bounds();
                frame.origin.x.abs() < f64::EPSILON
                    && frame.origin.y.abs() < f64::EPSILON
                    && (frame.size.width - bounds.size.width).abs() < f64::EPSILON
                    && (frame.size.height - bounds.size.height).abs() < f64::EPSILON
            },
            band: standin.controls.as_ref().map_or(
                StandInBandAttributes {
                    enabled: false,
                    hidden: true,
                    has_contents: false,
                    frame: Rect::new(0.0, 0.0, 0.0, 0.0),
                    above_snapshot: false,
                },
                |controls| StandInBandAttributes {
                    enabled: controls.band_enabled(),
                    hidden: transition || controls.band_hidden(),
                    has_contents: controls.band_has_contents(),
                    frame: controls
                        .band_frame()
                        .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
                    above_snapshot: band_is_above_snapshot(
                        &standin.effect_view,
                        &standin.snapshot_view,
                        &standin.band_view,
                        controls.band_layer(),
                    ),
                },
            ),
            controls_visible: !transition
                && standin
                    .controls
                    .as_ref()
                    .is_some_and(StandInControlLayers::controls_visible),
            controls_opacity: if transition {
                0.0
            } else {
                standin
                    .controls
                    .as_ref()
                    .map(StandInControlLayers::controls_opacity)
                    .unwrap_or(0.0)
            },
            button_frames: standin
                .controls
                .as_ref()
                .map(StandInControlLayers::button_frames)
                .unwrap_or_default(),
            badge: StandInBadgeAttributes {
                frame: Rect::new(
                    icon_frame.origin.x,
                    icon_frame.origin.y,
                    icon_frame.size.width,
                    icon_frame.size.height,
                ),
                hidden: standin.icon_view.isHidden(),
                has_image: standin.icon_view.image().is_some(),
                owner_pid: standin.owner_pid,
                above_snapshot: icon_is_above_snapshot(
                    &standin.effect_view,
                    &standin.snapshot_view,
                    &standin.icon_view,
                ),
            },
        })
    }

    pub fn window_frame(&self, stand_in: WindowId) -> Option<Rect> {
        if !self.proxies.is_shown(stand_in) {
            return None;
        }
        let displays = self.desktop.displays().ok()?;
        let flip_height = displays
            .iter()
            .find(|candidate| candidate.frame.origin.x == 0.0 && candidate.frame.origin.y == 0.0)
            .map(|candidate| candidate.frame.origin.y + candidate.frame.size.height)
            .or_else(|| {
                displays
                    .iter()
                    .find(|display| display.is_active)
                    .or_else(|| displays.first())
                    .map(|display| display.frame.origin.y + display.frame.size.height)
            })?;
        let frame = self.proxies.get(stand_in)?.window().frame();
        Some(Rect::new(
            frame.origin.x,
            flip_height - frame.origin.y - frame.size.height,
            frame.size.width,
            frame.size.height,
        ))
    }

    /// The proxy window's current opacity, if the proxy exists.
    pub fn stand_in_window_alpha(&self, stand_in: WindowId) -> Option<f64> {
        self.proxies
            .get(stand_in)
            .map(|proxy| proxy.window().alphaValue())
    }

    /// Whether the proxy window currently ignores pointer events.
    pub fn stand_in_window_ignores_mouse_events(&self, stand_in: WindowId) -> Option<bool> {
        self.proxies
            .get(stand_in)
            .map(|proxy| proxy.window().ignoresMouseEvents())
    }

    /// How many stand-ins are on screen. A hidden-but-resident proxy is not
    /// presented (see `resident_count` for existence).
    pub fn presented_count(&self) -> usize {
        self.proxies.shown_count()
    }

    /// How many proxy windows exist, shown or hidden.
    pub fn resident_count(&self) -> usize {
        self.proxies.resident_count()
    }

    /// Every resident proxy with its presence and window number.
    ///
    /// This is the fact that separates "the proxy exists" from "the proxy is
    /// `Shown`": a `Hidden` proxy stays resident but must not appear in
    /// `presented_*`, `stand_in_at` or the Space reconciliation set. A proxy
    /// that is on screen but has no window number yet reports `None` there
    /// rather than disappearing from the inventory.
    pub fn proxy_inventory(&self) -> ProxyInventory {
        let proxies: Vec<ProxyFacts> = self
            .proxies
            .states()
            .map(|(id, state)| {
                let shown = state == ProxyState::Shown;
                ProxyFacts {
                    window_id: legacy_surface_to_logical(id),
                    shown,
                    window_number: shown
                        .then(|| {
                            self.proxies
                                .get(id)
                                .map(|proxy| proxy.window().windowNumber())
                        })
                        .flatten()
                        .filter(|number| *number > 0)
                        .map(|number| legacy_surface_to_logical(WindowId(number as u32))),
                }
            })
            .collect();
        ProxyInventory {
            resident: proxies.len(),
            shown: proxies.iter().filter(|proxy| proxy.shown).count(),
            proxies,
        }
    }

    /// Keep a settled stand-in on screen. Called by `settle` for
    /// the `KeepShown` branch, and observable so the system probe can tell a
    /// retained cover from a fresh presentation.
    ///
    /// The content and controls are exactly those of the last `present`; a
    /// proxy that is already `Shown` is not re-ordered (that would re-bind it to
    /// the front Space for a `CanJoinAllSpaces`-less proxy, ADR-0024). Returns
    /// whether the cover is on screen afterwards.
    pub fn keep_shown(&mut self, stand_in: WindowId) -> bool {
        self.proxies.is_shown(stand_in) && self.windows.contains_key(&stand_in)
    }

    /// Order every proxy out and drop it. Daemon shutdown calls this after the
    /// final dismiss pass; the runtime paths keep proxies resident (`dismiss`
    /// hides, `retire` destroys only for the wrong-Space rebuild).
    pub fn retire_all(&mut self) {
        self.windows.clear();
        self.modes.clear();
        self.fade_generations.borrow_mut().clear();
        self.proxies.retire_all();
    }

    pub(super) fn mode_of(&self, stand_in: WindowId) -> StandInMode {
        self.modes.get(&stand_in).copied().unwrap_or_default()
    }

    /// Order one resident proxy out, keeping its instance, window number and
    /// decoded picture. This is dismissal: a later `present` reuses all three,
    /// so a cover that comes back without a fresh capture still shows the last
    /// one (ADR-0038 §5, Item #170). Hiding a proxy that was never created is a
    /// no-op: a failed `present` leaves the daemon bookkeeping ahead of the
    /// platform, and dismissal must not turn that into a panic.
    pub(super) fn hide(&mut self, stand_in: WindowId) {
        self.proxies.hide(stand_in);
    }

    pub(super) fn app_kit_rect(&self, rect: Rect) -> Result<NSRect, String> {
        let displays = self
            .desktop
            .displays()
            .map_err(|error| format!("read displays for stand-in placement: {error}"))?;
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .ok_or_else(|| "no display available for stand-in placement".to_string())?;
        let flip_height = displays
            .iter()
            .find(|candidate| candidate.frame.origin.x == 0.0 && candidate.frame.origin.y == 0.0)
            .map(|candidate| candidate.frame.origin.y + candidate.frame.size.height)
            .unwrap_or(display.frame.origin.y + display.frame.size.height);
        Ok(NSRect::new(
            NSPoint::new(
                rect.origin.x,
                flip_height - rect.origin.y - rect.size.height,
            ),
            NSSize::new(rect.size.width, rect.size.height),
        ))
    }

    /// How many snapshot pictures this presenter decoded for one stand-in
    /// (Item #162).
    ///
    /// A repeated present of the same capture leaves it unchanged: the decoded
    /// picture cache answered instead of decoding again. `None` means the
    /// stand-in has no window here.
    pub fn snapshot_picture_installed(&self, stand_in: WindowId) -> Option<u64> {
        self.windows
            .get(&stand_in)
            .map(|window| window.snapshot_picture.installed())
    }

    /// Whether the stand-in's picture view is hidden. `None` means the
    /// stand-in has no window here.
    pub fn snapshot_view_hidden(&self, stand_in: WindowId) -> Option<bool> {
        self.windows
            .get(&stand_in)
            .map(|window| window.snapshot_view.isHidden())
    }

    /// Ensures the resident proxy window and the stand-in content exist.
    ///
    /// The proxy and its content are created once and kept until `retire`
    /// (wrong-Space rebuild) or `retire_all` (shutdown): a dismissed stand-in
    /// keeps its views, window number and decoded picture, so a later present
    /// reuses them instead of starting from blank glass (ADR-0038 §5). Creation
    /// order matches the old create-and-destroy path: window configuration,
    /// then views, then the content view is installed.
    pub(super) fn ensure_standin(&mut self, stand_in: WindowId) {
        if !self.proxies.contains(stand_in) {
            let marker = self.marker;
            let spec = ProxyWindowSpec {
                has_shadow: self.presentation.has_shadow,
                window_level: self.presentation.window_level,
                collection_behavior: self.presentation.collection_behavior,
            };
            self.proxies
                .ensure(stand_in, move || ProxyWindow::new(marker, spec));
        }
        if self.windows.contains_key(&stand_in) {
            return;
        }
        let mode = self.mode_of(stand_in);

        let marker = self.marker;
        let presentation = self.presentation;
        let controls_spec = self.controls;
        let resident_chrome_spec = self.resident_chrome;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let effect_view =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), frame);
        effect_view.setMaterial(presentation::material(presentation.material));
        effect_view.setBlendingMode(presentation::blending(presentation.blending));
        effect_view.setState(standin_effect_state(mode, presentation.state));
        effect_view.setAutoresizesSubviews(false);
        effect_view.setWantsLayer(true);
        if let Some(layer) = effect_view.layer() {
            configure_effect_layer(&layer, presentation.corner_radius);
        }

        let snapshot_view = NSImageView::initWithFrame(NSImageView::alloc(marker), frame);
        snapshot_view.setImageScaling(SNAPSHOT_IMAGE_SCALING);
        let icon_view = NSImageView::initWithFrame(NSImageView::alloc(marker), frame);
        // Plain transparent views, ordered by subview order: the band sits
        // above the picture and below the badge, the cluster above all.
        let band_view = NSView::initWithFrame(NSView::alloc(marker), frame);
        let controls_view = NSView::initWithFrame(NSView::alloc(marker), frame);
        let resident_chrome_view = NSView::initWithFrame(NSView::alloc(marker), frame);
        band_view.setAutoresizesSubviews(false);
        controls_view.setAutoresizesSubviews(false);
        resident_chrome_view.setAutoresizesSubviews(false);
        // During an AppKit-native flight (ADR-0044 §3) only the window frame
        // animates; the content view resizes with it and the children must
        // track it by autoresizing, or the flight shows yesterday's layout
        // stretched over the wrong rect. The snapshot, band and controls fill
        // the bounds; the badge is centered and scales with the window.
        effect_view.setAutoresizesSubviews(true);
        let fill = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;
        let centered = fill
            | NSAutoresizingMaskOptions::ViewMinXMargin
            | NSAutoresizingMaskOptions::ViewMaxXMargin
            | NSAutoresizingMaskOptions::ViewMinYMargin
            | NSAutoresizingMaskOptions::ViewMaxYMargin;
        snapshot_view.setAutoresizingMask(fill);
        icon_view.setAutoresizingMask(centered);
        band_view.setAutoresizingMask(fill);
        controls_view.setAutoresizingMask(fill);
        resident_chrome_view.setAutoresizingMask(fill);
        // No picture yet; `install_picture` unhides the view.
        snapshot_view.setHidden(true);
        let transition = mode == StandInMode::Transition;
        band_view.setHidden(transition);
        controls_view.setHidden(transition);
        resident_chrome_view.setHidden(transition);
        effect_view.addSubview(&snapshot_view);
        effect_view.addSubview(&resident_chrome_view);
        effect_view.addSubview(&band_view);
        effect_view.addSubview(&icon_view);
        effect_view.addSubview(&controls_view);
        if let Some(proxy) = self.proxies.get(stand_in) {
            proxy.window().setContentView(Some(&effect_view));
        }

        snapshot_view.setWantsLayer(true);
        band_view.setWantsLayer(true);
        controls_view.setWantsLayer(true);
        resident_chrome_view.setWantsLayer(true);
        let resident_chrome = resident_chrome_view
            .layer()
            .map(|layer| ResidentChromeLayers::new(resident_chrome_spec, &layer));
        let controls = if controls_spec.enabled {
            match (band_view.layer(), controls_view.layer()) {
                (Some(band_layer), Some(control_layer)) => Some(StandInControlLayers::new(
                    controls_spec,
                    &band_layer,
                    &control_layer,
                )),
                _ => None,
            }
        } else {
            None
        };

        let desktop = &self.desktop;
        let owner_pid = badge_owner_pid(
            stand_in,
            |stand_in| {
                desktop
                    .live_window(stand_in)
                    .map(|live| live.map(|live| live.window.pid))
            },
            |stand_in| {
                crate::cg::window_by_id(stand_in).map(|window| window.map(|window| window.pid))
            },
        );
        if let Some(pid) = owner_pid
            && let Some(application) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid.0)
            && let Some(icon) = application.icon()
        {
            icon_view.setImage(Some(&icon));
        }

        self.windows.insert(
            stand_in,
            StandInWindow {
                effect_view,
                snapshot_view,
                icon_view,
                band_view,
                controls_view,
                resident_chrome_view,
                resident_chrome,
                owner_pid,
                mode,
                snapshot_picture: SnapshotPictureCache::default(),
                controls,
            },
        );
    }
}
