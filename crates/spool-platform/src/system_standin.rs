//! AppKit implementation of the StandInPresenter engine port.

use block2::RcBlock;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSImage,
    NSImageScaling, NSImageView, NSRunningApplication, NSView, NSVisualEffectView,
    NSWindowCollectionBehavior,
};
use objc2_foundation::{NSData, NSDictionary, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut};
use spool_domain::{
    DisplayAndSpaceReading, ProcessId, ProxyFacts, ProxyInventory, ReadError, Rect, SnapshotTarget,
    StandIn, StandInContent, StandInControl, StandInControlMenuPresentation,
    StandInControlsPresentation, StandInControlsPresentationSpec, StandInLanding,
    StandInPresentationSpec, StandInPresenter, WindowId, WindowReading,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use super::proxy::{ProxyRegistry, ProxyState, ProxyWindow, ProxyWindowSpec};

#[derive(Debug, Clone, PartialEq)]
pub struct StandInWindowAttributes {
    pub window_id: WindowId,
    pub level: i64,
    pub transient: bool,
    pub managed: bool,
    pub can_join_all_spaces: bool,
    pub animation_behavior: i64,
    pub has_shadow: bool,
    pub corner_radius: f64,
    pub masks_to_bounds: bool,
    pub stretches_snapshot: bool,
    pub snapshot_fills_bounds: bool,
    pub badge: StandInBadgeAttributes,
    pub band: StandInBandAttributes,
    pub controls_visible: bool,
    pub controls_opacity: f64,
    /// Button frames in stand-in-local top-left points, only for drawn
    /// buttons.
    pub button_frames: Vec<(StandInControl, Rect)>,
    /// Whether this stand-in's Control Menu is on screen.
    pub menu_open: bool,
}

/// Facts about the blur band, read from the live layer tree.
///
/// The band must sit in a dedicated overlay view above the snapshot picture:
/// a raw sublayer of the snapshot image view is re-covered by AppKit's own
/// picture layer and never reaches a pixel (ef1f60e9). `above_snapshot`
/// records that arrangement so a first-present regression is observable from
/// the presenter's public facts instead of only from a screenshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInBandAttributes {
    /// The band layers exist (controls enabled and blur on).
    pub enabled: bool,
    /// The blurred layer is hidden while no captured frame supplies contents.
    pub hidden: bool,
    /// The blurred layer holds a decoded snapshot crop.
    pub has_contents: bool,
    /// Band rect in stand-in-local top-left points.
    pub frame: Rect,
    /// The blurred layer is hosted by the band overlay view, and that view is
    /// ordered above the snapshot picture.
    pub above_snapshot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInBadgeAttributes {
    pub frame: Rect,
    pub hidden: bool,
    pub has_image: bool,
    /// Owner process the badge icon was resolved from. `None` means neither the
    /// AX snapshot nor the WindowServer ownership record named a process, so no
    /// application icon could be loaded.
    pub owner_pid: Option<ProcessId>,
    pub above_snapshot: bool,
}

/// Product presentation spec for the snapshot layer: the picture is stretched
/// across the whole stand-in bounds instead of being letterboxed. A capture
/// whose aspect differs from the stand-in rect (a tall window in a short, wide
/// slot) distorts rather than cropping or leaving bars, so `system_capture`
/// must hand over an unpadded bitmap of the whole live window.
/// `StandInWindowAttributes` exposes both facts (`stretches_snapshot`,
/// `snapshot_fills_bounds`) so the system probe can assert them.
const SNAPSHOT_IMAGE_SCALING: NSImageScaling = NSImageScaling::ScaleAxesIndependently;

struct StandInWindow {
    effect_view: Retained<NSVisualEffectView>,
    snapshot_view: Retained<NSImageView>,
    icon_view: Retained<NSImageView>,
    /// Dedicated transparent overlays that own the z-order of the controls.
    ///
    /// A raw `CALayer` added to `snapshot_view.layer()` or `effect_view.layer()`
    /// does not stay where it was put: AppKit inserts the view's own content
    /// layers (the picture, the visual-effect backdrop) above it once they
    /// exist, so the band and cluster were composited underneath an opaque
    /// image. Hosting them in their own subviews makes AppKit order them by
    /// subview order instead.
    band_view: Retained<NSView>,
    controls_view: Retained<NSView>,
    owner_pid: Option<ProcessId>,
    controls: Option<super::standin_controls::StandInControlLayers>,
}

fn snapshot_frame(bounds: NSRect) -> NSRect {
    bounds
}

fn icon_frame(bounds: NSRect, presentation: StandInPresentationSpec) -> NSRect {
    let icon_side = bounds
        .size
        .width
        .min(bounds.size.height)
        .mul_add(presentation.icon_side_fraction, 0.0)
        .min(presentation.icon_max_side);
    NSRect::new(
        NSPoint::new(
            (bounds.size.width - icon_side) / 2.0,
            (bounds.size.height - icon_side) / 2.0,
        ),
        NSSize::new(icon_side, icon_side),
    )
}

fn resized_child_frames(bounds: NSRect, presentation: StandInPresentationSpec) -> (NSRect, NSRect) {
    (snapshot_frame(bounds), icon_frame(bounds, presentation))
}

fn subview_index(effect_view: &Retained<NSVisualEffectView>, view: &NSView) -> Option<usize> {
    let pointer = std::ptr::from_ref(view).cast::<c_void>();
    effect_view
        .subviews()
        .to_vec()
        .iter()
        .position(|candidate| Retained::as_ptr(candidate).cast::<c_void>() == pointer)
}

fn icon_is_above_snapshot(
    effect_view: &Retained<NSVisualEffectView>,
    snapshot_view: &Retained<NSImageView>,
    icon_view: &Retained<NSImageView>,
) -> bool {
    matches!(
        (
            subview_index(effect_view, snapshot_view),
            subview_index(effect_view, icon_view)
        ),
        (Some(snapshot), Some(icon)) if icon > snapshot
    )
}

fn layer_is_direct_sublayer(host: &CALayer, layer: &CALayer) -> bool {
    let pointer = std::ptr::from_ref(layer).cast::<c_void>();
    unsafe { host.sublayers() }.is_some_and(|sublayers| {
        sublayers
            .to_vec()
            .iter()
            .any(|candidate| Retained::as_ptr(candidate).cast::<c_void>() == pointer)
    })
}

/// The band must be a sublayer of the dedicated band overlay, and that overlay
/// must be ordered above the snapshot picture. Hosting the band on the snapshot
/// view's own layer puts it underneath AppKit's picture layer (ef1f60e9).
fn band_is_above_snapshot(
    effect_view: &Retained<NSVisualEffectView>,
    snapshot_view: &Retained<NSImageView>,
    band_view: &Retained<NSView>,
    band_layer: Option<&CALayer>,
) -> bool {
    let (Some(band_layer), Some(band_host)) = (band_layer, band_view.layer()) else {
        return false;
    };
    layer_is_direct_sublayer(&band_host, band_layer)
        && matches!(
            (
                subview_index(effect_view, snapshot_view),
                subview_index(effect_view, band_view)
            ),
            (Some(snapshot), Some(band)) if band > snapshot
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChildVisibility {
    snapshot_hidden: bool,
    icon_hidden: bool,
}

/// The badge is part of every stand-in: it marks the window as a Spool proxy
/// regardless of whether a snapshot has arrived yet.
fn child_visibility(_content: &StandInContent) -> ChildVisibility {
    ChildVisibility {
        snapshot_hidden: false,
        icon_hidden: false,
    }
}

fn configure_effect_layer(layer: &CALayer, corner_radius: f64) {
    layer.setMasksToBounds(true);
    layer.setCornerRadius(corner_radius);
}

/// Resolves the owner process whose application icon becomes the stand-in badge.
///
/// The AX window snapshot is invalidated by every observed window change, and a
/// full recapture can outlast the moment a stand-in is created. `live_window`
/// therefore routinely fails right here, and a swallowed failure used to leave
/// the badge without an image for the stand-in's whole lifetime. The
/// WindowServer still reports the owner process for the same `CGWindowID`, so
/// that record is the fallback. PID 0 is the kernel and never names a running
/// application, so it counts as unresolved.
fn badge_owner_pid(
    stand_in: WindowId,
    ax_lookup: impl FnOnce(WindowId) -> Result<Option<ProcessId>, ReadError>,
    cg_lookup: impl FnOnce(WindowId) -> Result<Option<ProcessId>, ReadError>,
) -> Option<ProcessId> {
    ax_lookup(stand_in)
        .ok()
        .flatten()
        .filter(|pid| pid.0 > 0)
        .or_else(|| cg_lookup(stand_in).ok().flatten().filter(|pid| pid.0 > 0))
}

/// Flight generation bookkeeping (ADR-0044 §2): a per-stand-in monotonic
/// counter that cancellation must never reset, plus the currently valid
/// generation per stand-in. Review finding M1: `cancel` used to remove the
/// counter's entry, so the next flight re-seeded at 1 and a canceled
/// flight's stale completion aliased the new flight's generation — the
/// drain delivered it and the engine landed a window whose stand-in was
/// still mid-air. The counter survives cancellation; only the `active`
/// entry is removed, so every stale completion misses the equality filter.
#[derive(Debug, Default)]
struct FlightGenerations {
    counters: BTreeMap<StandIn, u64>,
    active: BTreeMap<StandIn, u64>,
}

impl FlightGenerations {
    /// Start one flight: bump the stand-in's counter (never reset) and
    /// record it as the generation completions must match.
    fn begin_flight(&mut self, stand_in: StandIn) -> u64 {
        let counter = self
            .counters
            .entry(stand_in)
            .and_modify(|counter| *counter += 1)
            .or_insert(1);
        let generation = *counter;
        self.active.insert(stand_in, generation);
        generation
    }

    /// Cancel: invalidate the current generation without touching the
    /// counter. The canceled flight's completion still fires and carries
    /// its generation; it is stale because no active generation matches it.
    fn cancel_flight(&mut self, stand_in: StandIn) {
        self.active.remove(&stand_in);
    }

    /// Whether a completion's generation is the stand-in's current flight.
    fn is_current(&self, stand_in: StandIn, generation: u64) -> bool {
        self.active.get(&stand_in) == Some(&generation)
    }
}

pub struct SystemStandInPresenter {
    marker: MainThreadMarker,
    desktop: super::SystemDesktop,
    presentation: StandInPresentationSpec,
    controls: StandInControlsPresentationSpec,
    /// Proxy window shell keyed by managed window id. The registry owns the
    /// `Hidden`/`Shown` state machine and the `show`/`hide`/`retire` API.
    ///
    /// Until the residency switch (ticket 07) `dismiss` still retires the
    /// instance: the daemon's Space/rect convergence depends on rebuilding a
    /// fresh window so it binds to the target Space (ADR-0024). The registry's
    /// hide/show identity is covered by its own tests and is what 07 flips on.
    proxies: ProxyRegistry<ProxyWindow>,
    /// Stand-in content (views, badge owner, control layers) for the proxies
    /// that are currently shown.
    windows: BTreeMap<WindowId, StandInWindow>,
    /// At most one Control Menu is open at a time, and it belongs to the
    /// stand-in whose green control opened it.
    menu: Option<super::standin_menu::StandInMenuPanel>,
    menu_standin: Option<StandIn>,
    /// One generation counter per stand-in flight (ADR-0044 §3): every new
    /// animation bumps its stand-in's counter, and a completion older than
    /// the current generation is stale — it belongs to a canceled or
    /// superseded flight and is filtered out at the drain.
    flight_generations: FlightGenerations,
    /// The mailbox AppKit completion callbacks push into. The callback runs
    /// on the main run loop and only registers the fact (ADR-0014); the
    /// engine loop boundary drains it. Main-thread only, hence `Rc`.
    completed_flights: Rc<RefCell<Vec<(StandIn, u64)>>>,
}

impl SystemStandInPresenter {
    pub fn new(
        desktop: super::SystemDesktop,
        presentation: StandInPresentationSpec,
        controls: StandInControlsPresentationSpec,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "SystemStandInPresenter must be constructed on the main thread".to_string()
        })?;
        Ok(Self {
            marker,
            desktop,
            presentation,
            controls,
            proxies: ProxyRegistry::new(),
            windows: BTreeMap::new(),
            menu: None,
            menu_standin: None,
            flight_generations: FlightGenerations::default(),
            completed_flights: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub fn window_attributes(&self, stand_in: StandIn) -> Option<StandInWindowAttributes> {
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
        Some(StandInWindowAttributes {
            window_id: WindowId(window.windowNumber().max(0) as u32),
            level: window.level() as i64,
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            managed: behavior.contains(NSWindowCollectionBehavior::Managed),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            animation_behavior: window.animationBehavior().0 as i64,
            has_shadow: window.hasShadow(),
            corner_radius: layer.as_ref().map_or(0.0, |layer| layer.cornerRadius()),
            masks_to_bounds: layer.as_ref().is_some_and(|layer| layer.masksToBounds()),
            stretches_snapshot: standin.snapshot_view.imageScaling() == SNAPSHOT_IMAGE_SCALING,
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
                    hidden: controls.band_hidden(),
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
            controls_visible: standin
                .controls
                .as_ref()
                .is_some_and(super::standin_controls::StandInControlLayers::controls_visible),
            controls_opacity: standin
                .controls
                .as_ref()
                .map(super::standin_controls::StandInControlLayers::controls_opacity)
                .unwrap_or(0.0),
            button_frames: standin
                .controls
                .as_ref()
                .map(super::standin_controls::StandInControlLayers::button_frames)
                .unwrap_or_default(),
            menu_open: self.menu_standin == Some(stand_in) && self.menu_is_visible(),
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

    pub fn window_frame(&self, stand_in: StandIn) -> Option<Rect> {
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
                    window_id: id,
                    shown,
                    window_number: shown
                        .then(|| {
                            self.proxies
                                .get(id)
                                .map(|proxy| proxy.window().windowNumber())
                        })
                        .flatten()
                        .filter(|number| *number > 0)
                        .map(|number| WindowId(number as u32)),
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
    pub fn keep_shown(&mut self, stand_in: StandIn) -> bool {
        self.proxies.is_shown(stand_in) && self.windows.contains_key(&stand_in)
    }

    /// Order every proxy out and drop it. Daemon shutdown calls this after the
    /// final dismiss pass; runtime dismissal keeps its existing destroy
    /// semantics until ticket 07.
    pub fn retire_all(&mut self) {
        self.hide_control_menu();
        self.windows.clear();
        self.proxies.retire_all();
    }

    fn hide_control_menu(&mut self) {
        if let Some(panel) = self.menu.as_mut() {
            panel.hide();
        }
        self.menu_standin = None;
    }

    fn menu_is_visible(&self) -> bool {
        self.menu.as_ref().is_some_and(|panel| panel.is_visible())
    }

    fn app_kit_rect(&self, rect: Rect) -> Result<NSRect, String> {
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

    /// Ensures the resident proxy window and the stand-in content exist.
    ///
    /// The proxy is created once and kept until `retire_all`; the content is
    /// rebuilt whenever a dismissed stand-in is presented again. Creation order
    /// matches the old create-and-destroy path: window configuration, then
    /// views, then the content view is installed.
    fn ensure_standin(&mut self, stand_in: StandIn) {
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

        let marker = self.marker;
        let presentation = self.presentation;
        let controls_spec = self.controls;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let effect_view =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), frame);
        effect_view.setMaterial(super::presentation::material(presentation.material));
        effect_view.setBlendingMode(super::presentation::blending(presentation.blending));
        effect_view.setState(super::presentation::state(presentation.state));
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
        band_view.setAutoresizesSubviews(false);
        controls_view.setAutoresizesSubviews(false);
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
        snapshot_view.setHidden(true);
        effect_view.addSubview(&snapshot_view);
        effect_view.addSubview(&band_view);
        effect_view.addSubview(&icon_view);
        effect_view.addSubview(&controls_view);
        if let Some(proxy) = self.proxies.get(stand_in) {
            proxy.window().setContentView(Some(&effect_view));
        }

        snapshot_view.setWantsLayer(true);
        band_view.setWantsLayer(true);
        controls_view.setWantsLayer(true);
        let controls = if controls_spec.enabled {
            match (band_view.layer(), controls_view.layer()) {
                (Some(band_layer), Some(control_layer)) => {
                    Some(super::standin_controls::StandInControlLayers::new(
                        controls_spec,
                        &band_layer,
                        &control_layer,
                    ))
                }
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
                owner_pid,
                controls,
            },
        );
    }
}

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let presentation = self.presentation;
        let app_kit_rect = match self.app_kit_rect(rect) {
            Ok(rect) => rect,
            Err(_) => return,
        };
        // An instant present must win over a flight in progress: the frame
        // write below does not stop a running AppKit animation (spike), so
        // cancel it explicitly first (ADR-0044 §2).
        self.cancel_stand_in_animation(stand_in);
        self.ensure_standin(stand_in);
        let Some(proxy) = self.proxies.get(stand_in) else {
            return;
        };
        proxy.window().setFrame_display(app_kit_rect, true);
        let Some(window) = self.windows.get_mut(&stand_in) else {
            return;
        };
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(app_kit_rect.size.width, app_kit_rect.size.height),
        );
        window.effect_view.setFrame(bounds);
        if let Some(layer) = window.effect_view.layer() {
            configure_effect_layer(&layer, presentation.corner_radius);
        }
        let (snapshot_frame, icon_frame) = resized_child_frames(bounds, presentation);
        window.snapshot_view.setFrame(snapshot_frame);
        window.icon_view.setFrame(icon_frame);
        window.band_view.setFrame(bounds);
        window.controls_view.setFrame(bounds);

        let visibility = child_visibility(&content);
        window.snapshot_view.setHidden(visibility.snapshot_hidden);
        window.icon_view.setHidden(visibility.icon_hidden);
        if let Some(controls) = window.controls.as_mut() {
            controls.set_standin_size(spool_domain::Size::new(
                bounds.size.width,
                bounds.size.height,
            ));
        }

        match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                let data = unsafe {
                    NSData::dataWithBytes_length(
                        screenshot.data.as_ptr() as *const c_void,
                        screenshot.data.len(),
                    )
                };
                if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                    window.snapshot_view.setImage(Some(&image));
                }
                if let Some(controls) = window.controls.as_mut() {
                    controls.set_snapshot(&screenshot);
                }
            }
            StandInContent::Snapshot(None) => {
                // Keep the last frame while the worker refreshes the proxy. The
                // image is stretched to the new bounds by AppKit. With no frame
                // yet this leaves the backdrop and badge visible.
            }
        }
        // Showing a resident proxy: same order call as the old create-and-show
        // path, but the instance survives a later dismiss.
        self.proxies.show(stand_in);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        // The menu is a child of the stand-in window; hiding the parent while
        // leaving the panel ordered in would strand it on screen.
        if self.menu_standin == Some(stand_in) {
            self.hide_control_menu();
        }
        // A flight of a dismissed stand-in can never land: drop its flight
        // bookkeeping with the window.
        self.cancel_stand_in_animation(stand_in);
        // Content goes away and the proxy is retired: the daemon's Space and
        // rect convergence rebuilds a stand-in from scratch so the new window
        // binds to the target Space (ADR-0024), and that destroy path stays
        // exactly as it is today. Switching dismissal to a hide is ticket 07,
        // which also rewires the wrong-Space rebuild to retire explicitly.
        self.windows.remove(&stand_in);
        self.proxies.retire(stand_in);
    }

    /// Settle a finished presentation from the landing decision.
    ///
    /// `Hide` orders the resident proxy out and drops its stand-in content but
    /// keeps the window: the same instance (and window number) is reused the
    /// next time this window is presented (ADR-0038 §5). `KeepShown` leaves the
    /// proxy on screen exactly as the last `present` left it. Neither branch
    /// recreates a window.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        match landing {
            StandInLanding::Hide => {
                if self.menu_standin == Some(stand_in) {
                    self.hide_control_menu();
                }
                self.cancel_stand_in_animation(stand_in);
                self.windows.remove(&stand_in);
                self.proxies.hide(stand_in);
            }
            StandInLanding::KeepShown => {
                self.keep_shown(stand_in);
            }
        }
    }

    fn animate_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect, duration_ms: u64) -> bool {
        let window = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window());
        let Some(window) = window else {
            return false;
        };
        let Ok(app_kit_rect) = self.app_kit_rect(rect) else {
            return false;
        };
        // ADR-0044 §2 iron rule: cancel first. A plain frame write does not
        // interrupt a running animation (spike), so the reset of the
        // `animations` dictionary is the cancel, and it must precede the new
        // animation unconditionally.
        self.cancel_stand_in_animation(stand_in);
        let generation = self.flight_generations.begin_flight(stand_in);
        let completions = self.completed_flights.clone();
        // The completion callback only registers the fact (ADR-0014): no
        // engine work here, the engine loop boundary drains the mailbox.
        let completion = RcBlock::new(move || {
            completions.borrow_mut().push((stand_in, generation));
        });
        let changes = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
            let context = unsafe { context.as_ref() };
            context.setDuration(duration_ms as f64 / 1000.0);
            context.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
                kCAMediaTimingFunctionEaseOut
            })));
            // One animation interpolating origin and size together: the
            // stand-in flies and scales in the same motion (ADR-0044 §3).
            window.animator().setFrame_display(app_kit_rect, true);
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&completion));
        true
    }

    fn cancel_stand_in_animation(&mut self, stand_in: StandIn) {
        if let Some(proxy) = self.proxies.get(stand_in) {
            let window = proxy.window();
            // The AppKit cancel idiom: reset the window's `animations`
            // dictionary to empty. There is no removeAllAnimations on
            // NSWindow (spike research).
            unsafe { window.setAnimations(&NSDictionary::dictionary()) };
        }
        // The canceled flight's completion still fires; dropping the ACTIVE
        // generation marks it stale so the drain filters it. The counter is
        // deliberately never reset: review M1 — resetting re-seeded the
        // next flight at generation 1 and the stale completion aliased it.
        self.flight_generations.cancel_flight(stand_in);
    }

    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        let completions = std::mem::take(&mut *self.completed_flights.borrow_mut());
        completions
            .into_iter()
            .filter(|(stand_in, generation)| {
                self.flight_generations.is_current(*stand_in, *generation)
            })
            .map(|(stand_in, _)| stand_in)
            .collect()
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        if let Some(controls) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            controls.set_visible(visible);
        }
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        if let Some(layers) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            layers.present(&controls);
        }
    }

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<StandInControlMenuPresentation>,
    ) {
        let Some(menu) = menu else {
            self.hide_control_menu();
            return;
        };
        // A dismissed stand-in keeps its resident proxy but has no content on
        // screen; anchoring a menu to it would strand the panel (same outcome
        // as the old removed-window path).
        if !self.windows.contains_key(&stand_in) {
            return;
        }
        let Some(parent) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        else {
            return;
        };
        let Ok(frame) = self.app_kit_rect(menu.rect) else {
            return;
        };
        if self.menu.is_none() {
            self.menu = Some(super::standin_menu::StandInMenuPanel::new(
                self.marker,
                &self.controls,
            ));
        }
        if let Some(panel) = self.menu.as_mut() {
            panel.show(self.marker, &menu, frame, &parent, &self.controls);
        }
        self.menu_standin = Some(stand_in);
    }

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
        self.window_attributes(stand_in)
            .map(|facts| facts.window_id)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.window_frame(stand_in)
    }

    /// Order every proxy out and drop it. Daemon shutdown retires windows;
    /// pause and Stage Manager only dismiss (hide) them.
    fn retire_all(&mut self) {
        SystemStandInPresenter::retire_all(self);
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        SystemStandInPresenter::proxy_inventory(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FlightGenerations, SNAPSHOT_IMAGE_SCALING, StandInPresentationSpec, badge_owner_pid,
        child_visibility, configure_effect_layer, resized_child_frames,
    };
    use crate::proxy::PROXY_ANIMATION_BEHAVIOR;
    use objc2_app_kit::{NSImageScaling, NSWindowAnimationBehavior};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use objc2_quartz_core::CALayer;
    use spool_domain::{ProcessId, ReadError, StandInContent, WindowId, WindowScreenshot};

    fn assert_rect(actual: NSRect, expected: NSRect) {
        assert_rect_close(actual, expected, f64::EPSILON);
    }

    fn assert_rect_close(actual: NSRect, expected: NSRect, tolerance: f64) {
        assert!((actual.origin.x - expected.origin.x).abs() < tolerance);
        assert!((actual.origin.y - expected.origin.y).abs() < tolerance);
        assert!((actual.size.width - expected.size.width).abs() < tolerance);
        assert!((actual.size.height - expected.size.height).abs() < tolerance);
    }

    #[test]
    fn resized_standin_children_fill_new_content_bounds_without_new_snapshot() {
        let presentation = StandInPresentationSpec::default();
        let initial_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
        let (initial_snapshot, _) = resized_child_frames(initial_bounds, presentation);
        assert_rect(
            initial_snapshot,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0)),
        );

        let resized_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
        let (resized_snapshot, _) = resized_child_frames(resized_bounds, presentation);
        assert_rect(
            resized_snapshot,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0)),
        );
        assert_ne!(resized_snapshot.size.width, initial_snapshot.size.width);
    }

    #[test]
    fn standin_snapshot_layer_fills_and_stretches_the_container_at_any_size() {
        // Product spec: the snapshot is stretched across the stand-in bounds
        // rather than letterboxed, at every container size. The capture side
        // keeps the picture at the container aspect so the stretch stays
        // visually proportional.
        assert_eq!(
            SNAPSHOT_IMAGE_SCALING,
            NSImageScaling::ScaleAxesIndependently
        );
        let presentation = StandInPresentationSpec::default();
        for (width, height) in [(320.0, 180.0), (640.0, 360.0), (800.0, 200.0)] {
            let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
            let (snapshot, _) = resized_child_frames(bounds, presentation);
            assert_rect(snapshot, bounds);
            assert_eq!(snapshot.size.width, width);
            assert_eq!(snapshot.size.height, height);
        }
    }

    #[test]
    fn tall_snapshot_stretches_across_a_short_wide_standin_instead_of_fitting() {
        // Owner-decided presentation: a tall portrait capture (Telegram parks
        // at 380x589 points) shown in a short, wide stand-in rect is stretched
        // to fill the whole rect — it is never aspect-fit (which would leave
        // side bars) and never cropped. Only `ScaleAxesIndependently` does
        // this, and the image view covers exactly the bounds regardless of the
        // image's own aspect.
        assert_eq!(
            SNAPSHOT_IMAGE_SCALING,
            NSImageScaling::ScaleAxesIndependently
        );
        assert_ne!(
            SNAPSHOT_IMAGE_SCALING,
            NSImageScaling::ScaleProportionallyUpOrDown
        );
        let presentation = StandInPresentationSpec::default();
        let tall_snapshot_points = NSSize::new(380.0, 589.0);
        let short_wide_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 120.0));
        let (snapshot, _) = resized_child_frames(short_wide_bounds, presentation);
        assert_rect(snapshot, short_wide_bounds);
        let width_scale = snapshot.size.width / tall_snapshot_points.width;
        let height_scale = snapshot.size.height / tall_snapshot_points.height;
        assert!(
            (width_scale - height_scale).abs() > 0.5,
            "the stand-in must not fit proportionally ({width_scale} vs {height_scale})"
        );
    }

    #[test]
    fn standin_badge_centers_a_capped_icon_on_a_large_container() {
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
        let (_, badge) = resized_child_frames(bounds, StandInPresentationSpec::default());

        assert_rect(
            badge,
            NSRect::new(NSPoint::new(136.0, 66.0), NSSize::new(48.0, 48.0)),
        );
    }

    #[test]
    fn standin_badge_scales_with_the_container_short_side_and_stays_centered() {
        let presentation = StandInPresentationSpec::default();
        let small = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(120.0, 100.0));
        let (_, small_badge) = resized_child_frames(small, presentation);
        assert_rect_close(
            small_badge,
            NSRect::new(NSPoint::new(40.0, 30.0), NSSize::new(40.0, 40.0)),
            1e-9,
        );

        let wide = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
        let (_, wide_badge) = resized_child_frames(wide, presentation);
        assert_rect(
            wide_badge,
            NSRect::new(NSPoint::new(376.0, 76.0), NSSize::new(48.0, 48.0)),
        );
    }

    #[test]
    fn standin_badge_stays_visible_before_and_after_a_snapshot_arrives() {
        let without_snapshot = child_visibility(&StandInContent::Snapshot(None));
        let with_snapshot = child_visibility(&StandInContent::Snapshot(Some(WindowScreenshot {
            data: vec![0],
            pixel_width: 1,
            pixel_height: 1,
        })));

        assert!(!without_snapshot.icon_hidden);
        assert!(!with_snapshot.icon_hidden);
        assert!(!without_snapshot.snapshot_hidden);
        assert!(!with_snapshot.snapshot_hidden);
    }

    #[test]
    fn effect_layer_keeps_clip_and_corner_radius_after_resize() {
        let layer = CALayer::new();
        configure_effect_layer(&layer, 10.0);
        layer.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(800.0, 200.0),
        ));

        assert!(layer.masksToBounds());
        assert!((layer.cornerRadius() - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn badge_owner_pid_prefers_the_accessibility_snapshot() {
        let owner = badge_owner_pid(
            WindowId(7),
            |window| {
                assert_eq!(window, WindowId(7));
                Ok(Some(ProcessId(42)))
            },
            |_| panic!("the WindowServer fallback must not run when AX resolved the owner"),
        );

        assert_eq!(owner, Some(ProcessId(42)));
    }

    #[test]
    fn badge_owner_pid_falls_back_to_the_window_server_when_ax_is_invalidated() {
        let owner = badge_owner_pid(
            WindowId(7),
            |_| {
                Err(ReadError::Unavailable(
                    "AX window snapshot was invalidated".into(),
                ))
            },
            |window| {
                assert_eq!(window, WindowId(7));
                Ok(Some(ProcessId(42)))
            },
        );

        assert_eq!(owner, Some(ProcessId(42)));
    }

    #[test]
    fn badge_owner_pid_treats_kernel_pid_zero_as_unresolved() {
        // The old code turned an unavailable AX read into pid 0 and asked
        // NSRunningApplication for it, which never resolves. PID 0 must count as
        // "no owner" so the WindowServer fallback is still consulted.
        let owner = badge_owner_pid(
            WindowId(7),
            |_| Ok(Some(ProcessId(0))),
            |_| Ok(Some(ProcessId(42))),
        );

        assert_eq!(owner, Some(ProcessId(42)));
    }

    #[test]
    fn badge_owner_pid_is_none_when_neither_source_names_a_process() {
        let owner = badge_owner_pid(
            WindowId(7),
            |_| Ok(None),
            |_| Err(ReadError::Unavailable("CoreGraphics window list".into())),
        );

        assert_eq!(owner, None);
    }

    #[test]
    fn standin_collection_behavior_binds_to_single_space_without_all_spaces() {
        let behavior = super::super::presentation::behavior(
            StandInPresentationSpec::default().collection_behavior,
        );
        assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::Transient));
        assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle));
        assert!(!behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces));
    }

    #[test]
    fn standin_windows_select_the_explicit_no_animation_behavior() {
        assert_eq!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::None);
        assert_ne!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::Default);
    }

    #[test]
    fn flight_generations_mark_a_canceled_flights_completion_stale() {
        let mut generations = FlightGenerations::default();
        assert_eq!(generations.begin_flight(WindowId(1)), 1);
        assert!(generations.is_current(WindowId(1), 1));
        generations.cancel_flight(WindowId(1));
        // The canceled flight's completion (generation 1) must not match.
        assert!(!generations.is_current(WindowId(1), 1));
    }

    #[test]
    fn flight_generations_increment_across_cancel_reanimate_cycles() {
        let mut generations = FlightGenerations::default();
        assert_eq!(generations.begin_flight(WindowId(1)), 1);
        generations.cancel_flight(WindowId(1));
        // Review M1: the counter must NOT re-seed at 1 — resetting let a
        // canceled flight's stale completion alias the next flight's
        // generation and the drain delivered it mid-flight.
        assert_eq!(generations.begin_flight(WindowId(1)), 2);
        assert!(!generations.is_current(WindowId(1), 1));
        assert!(generations.is_current(WindowId(1), 2));
        // Repeat cancel→animate: generations keep growing, stale
        // completions from every earlier flight stay filtered.
        generations.cancel_flight(WindowId(1));
        assert_eq!(generations.begin_flight(WindowId(1)), 3);
        assert!(!generations.is_current(WindowId(1), 1));
        assert!(!generations.is_current(WindowId(1), 2));
        assert!(generations.is_current(WindowId(1), 3));
        // Cancellation of one stand-in leaves another's flight intact.
        assert_eq!(generations.begin_flight(WindowId(2)), 1);
        generations.cancel_flight(WindowId(1));
        assert!(generations.is_current(WindowId(2), 1));
    }
}
