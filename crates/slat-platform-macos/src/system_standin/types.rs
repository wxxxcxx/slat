use objc2::rc::Retained;
use objc2_app_kit::{NSImageScaling, NSImageView, NSView, NSVisualEffectView};
use slat_platform_api::legacy::{ProcessId, Rect, StandInControl, StandInMode, WindowId};
use std::collections::BTreeMap;

use super::chrome::ResidentChromeLayers;
use super::picture::SnapshotPictureCache;
use super::snapshot_buffer::SnapshotImageBuffer;

#[derive(Debug, Clone, PartialEq)]
pub struct StandInWindowAttributes {
    pub window_id: WindowId,
    pub mode: StandInMode,
    pub level: i64,
    pub transient: bool,
    pub managed: bool,
    pub can_join_all_spaces: bool,
    pub animation_behavior: i64,
    pub has_shadow: bool,
    pub corner_radius: f64,
    pub masks_to_bounds: bool,
    pub stretches_snapshot: bool,
    pub resident_chrome_visible: bool,
    pub resident_chrome_badge_visible: bool,
    pub snapshot_fills_bounds: bool,
    pub badge: StandInBadgeAttributes,
    pub band: StandInBandAttributes,
    pub controls_visible: bool,
    pub controls_opacity: f64,
    /// Button frames in stand-in-local top-left points, only for drawn
    /// buttons.
    pub button_frames: Vec<(StandInControl, Rect)>,
}

/// Facts about the hover band that covers the snapshot's baked-in traffic
/// lights, read from the live layer tree.
///
/// The band must sit in a dedicated overlay view above the snapshot picture:
/// a raw sublayer of the snapshot image view is re-covered by AppKit's own
/// picture layer and never reaches a pixel (ef1f60e9). `above_snapshot`
/// records that arrangement so a first-present regression is observable from
/// the presenter's public facts instead of only from a screenshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInBandAttributes {
    /// The band layers exist (controls enabled).
    pub enabled: bool,
    /// The band layer is hidden while no captured frame supplies contents.
    pub hidden: bool,
    /// The band layer holds a decoded snapshot crop.
    pub has_contents: bool,
    /// Band rect in stand-in-local top-left points.
    pub frame: Rect,
    /// The band layer is hosted by the band overlay view, and that view is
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
    pub(super) snapshot_buffer: SnapshotImageBuffer,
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
    /// Transparent overlay for the Resident-mode distinction chrome (dim veil,
    /// top-right Preview pill), ordered above the picture and below the band
    /// and controls.
    pub(super) resident_chrome_view: Retained<NSView>,
    pub(super) resident_chrome: Option<ResidentChromeLayers>,
    /// The visual mode currently applied to this proxy. Mode changes update
    /// visibility and resident chrome in place; they never retire the window.
    pub(super) mode: StandInMode,
    pub(super) owner_pid: Option<ProcessId>,
    /// The decoded picture the view shows, so a repeated present of one capture
    /// decodes no further (Item #162).
    pub(super) snapshot_picture: SnapshotPictureCache,
    pub(super) controls: Option<crate::standin_controls::StandInControlLayers>,
}

/// Frame-timeline target bookkeeping (ADR-0046 as amended by Item #155).
///
/// The engine owns each stand-in's frame for the length of its timeline, so
/// the platform only needs to remember *which rect that timeline is heading
/// for*. A `present` whose rect is an active timeline's target is that
/// episode's own endpoint bookkeeping (for example a snapshot worker `Ready`
/// arriving mid-flight): re-framing the cover there would teleport it away
/// from the frame the next tick writes. Any other `present` is a genuine
/// frame command and ends the bookkeeping (ADR-0044 §2, 2026-12-04 Amendment
/// adjudication 4 — the guarantee survives without AppKit animation).
#[derive(Debug, Default)]
pub(super) struct FrameTimelineTargets {
    targets: BTreeMap<WindowId, Rect>,
}

impl FrameTimelineTargets {
    /// The timeline a stand-in just started, heading for `target`.
    pub(super) fn begin(&mut self, stand_in: WindowId, target: Rect) {
        self.targets.insert(stand_in, target);
    }

    /// Whether `rect` is the target of a timeline currently in flight: the
    /// caller must not re-frame that stand-in, only apply its content.
    pub(super) fn targets(&self, stand_in: WindowId, rect: Rect) -> bool {
        self.targets
            .get(&stand_in)
            .is_some_and(|target| *target == rect)
    }

    /// The timeline ended (landed, cancelled or interrupted): a later present
    /// at the same rect is a genuine frame command again.
    pub(super) fn end(&mut self, stand_in: WindowId) {
        self.targets.remove(&stand_in);
    }
}
