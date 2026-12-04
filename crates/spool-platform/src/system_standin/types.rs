use objc2::rc::Retained;
use objc2_app_kit::{NSImageScaling, NSImageView, NSView, NSVisualEffectView};
use spool_domain::{ProcessId, Rect, StandIn, StandInControl, WindowId};
use std::collections::BTreeMap;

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
pub(super) const SNAPSHOT_IMAGE_SCALING: NSImageScaling = NSImageScaling::ScaleAxesIndependently;

pub(super) struct StandInWindow {
    pub(super) effect_view: Retained<NSVisualEffectView>,
    pub(super) snapshot_view: Retained<NSImageView>,
    pub(super) icon_view: Retained<NSImageView>,
    /// Dedicated transparent overlays that own the z-order of the controls.
    ///
    /// A raw `CALayer` added to `snapshot_view.layer()` or `effect_view.layer()`
    /// does not stay where it was put: AppKit inserts the view's own content
    /// layers (the picture, the visual-effect backdrop) above it once they
    /// exist, so the band and cluster were composited underneath an opaque
    /// image. Hosting them in their own subviews makes AppKit order them by
    /// subview order instead.
    pub(super) band_view: Retained<NSView>,
    pub(super) controls_view: Retained<NSView>,
    pub(super) owner_pid: Option<ProcessId>,
    pub(super) controls: Option<crate::standin_controls::StandInControlLayers>,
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
pub(super) struct FlightGenerations {
    counters: BTreeMap<StandIn, u64>,
    active: BTreeMap<StandIn, u64>,
    /// The domain rect each active flight tweens toward (ADR-0044 §2,
    /// 2026-12-04 Amendment adjudication 4): a `present` whose rect is some
    /// active flight's target is that flight's own endpoint bookkeeping —
    /// re-framing it there would teleport the stand-in and cancel the
    /// animation the flight just started. Cancel and retire stay
    /// unconditional.
    targets: BTreeMap<StandIn, Rect>,
}

impl FlightGenerations {
    /// Start one flight: bump the stand-in's counter (never reset) and
    /// record it as the generation completions must match.
    pub(super) fn begin_flight(&mut self, stand_in: StandIn) -> u64 {
        let counter = self
            .counters
            .entry(stand_in)
            .and_modify(|counter| *counter += 1)
            .or_insert(1);
        let generation = *counter;
        self.active.insert(stand_in, generation);
        generation
    }

    /// Record the rect a just-started flight animates toward, so a
    /// `present` at that rect is recognized as the flight's own endpoint
    /// and does not cancel it.
    pub(super) fn set_target(&mut self, stand_in: StandIn, target: Rect) {
        self.targets.insert(stand_in, target);
    }

    /// Whether `rect` is the target of a flight currently in the air: the
    /// caller must not cancel or re-frame that flight.
    pub(super) fn targets(&self, stand_in: StandIn, rect: Rect) -> bool {
        self.targets
            .get(&stand_in)
            .is_some_and(|target| *target == rect)
    }

    /// Cancel: invalidate the current generation without touching the
    /// counter. The canceled flight's completion still fires and carries
    /// its generation; it is stale because no active generation matches it.
    pub(super) fn cancel_flight(&mut self, stand_in: StandIn) {
        self.active.remove(&stand_in);
        self.targets.remove(&stand_in);
    }

    /// Whether a completion's generation is the stand-in's current flight.
    /// A current completion also ends that flight: the target tracking goes
    /// with the `active` entry, so a later present at the same rect is a
    /// genuine frame command again, not the flight's own endpoint.
    pub(super) fn settle_if_current(&mut self, stand_in: StandIn, generation: u64) -> bool {
        if self.active.get(&stand_in) != Some(&generation) {
            return false;
        }
        self.active.remove(&stand_in);
        self.targets.remove(&stand_in);
        true
    }
}
