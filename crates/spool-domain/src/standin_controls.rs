//! Stand-in control capabilities, actions, and pure control geometry.
//!
//! The stand-in window is plain Spool content: nothing here talks to AppKit.
//! The daemon decides capabilities and actions; the Apple adapter turns the
//! rectangles and tokens from [`crate::presentation`] into layers.

use crate::presentation::StandInControlsPresentationSpec;
use crate::{Point, Rect};

/// One of the three stand-in controls Spool can mirror on a Snapshot Proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StandInControl {
    Close,
    Minimize,
    Fullscreen,
}

impl StandInControl {
    pub const ALL: [Self; 3] = [Self::Close, Self::Minimize, Self::Fullscreen];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Minimize => "minimize",
            Self::Fullscreen => "fullscreen",
        }
    }
}

/// The action a pressed control dispatches against the real window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInControlAction {
    Close,
    Minimize,
    Fullscreen,
}

impl StandInControlAction {
    pub const fn control(self) -> StandInControl {
        match self {
            Self::Close => StandInControl::Close,
            Self::Minimize => StandInControl::Minimize,
            Self::Fullscreen => StandInControl::Fullscreen,
        }
    }
}

/// Whether one stand-in control attribute exists and whether it can be pressed
/// right now. A missing attribute hides the button; a disabled one draws it
/// greyed out and refuses the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ControlAvailability {
    pub available: bool,
    pub enabled: bool,
}

impl ControlAvailability {
    pub const fn available() -> Self {
        Self {
            available: true,
            enabled: true,
        }
    }

    pub const fn disabled() -> Self {
        Self {
            available: true,
            enabled: false,
        }
    }

    pub const fn missing() -> Self {
        Self {
            available: false,
            enabled: false,
        }
    }

    /// A control may be pressed only when it is both present and enabled.
    pub const fn is_actionable(self) -> bool {
        self.available && self.enabled
    }
}

/// The controls one real window supports, as read from its Accessibility
/// window attributes. `is_full_screen` comes from the existing `AXFullScreen`
/// read, which also lets a dispatched fullscreen action be confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StandInControlCapabilities {
    pub close: ControlAvailability,
    pub minimize: ControlAvailability,
    pub fullscreen: ControlAvailability,
    pub is_full_screen: bool,
}

impl StandInControlCapabilities {
    pub const fn availability(self, control: StandInControl) -> ControlAvailability {
        match control {
            StandInControl::Close => self.close,
            StandInControl::Minimize => self.minimize,
            StandInControl::Fullscreen => self.fullscreen,
        }
    }
}

/// The controls to draw, in left-to-right order, with their
/// per-button enabled state. A control whose attribute is missing is absent
/// from the list, so the remaining buttons stay left-aligned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlState {
    pub control: StandInControl,
    pub enabled: bool,
}

/// What the platform should draw inside one stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlsPresentation {
    pub controls: Vec<StandInControlState>,
    /// The single control under the pointer, which shows its glyph.
    pub hovered: Option<StandInControl>,
    /// The control currently held down.
    pub pressed: Option<StandInControl>,
}

impl StandInControlsPresentation {
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }
}

/// The rects a rendered control cluster occupies, in stand-in-local points
/// with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlClusterLayout {
    pub buttons: Vec<(StandInControl, Rect)>,
    pub hit_rects: Vec<(StandInControl, Rect)>,
    pub menu_origin: Option<Point>,
}

impl StandInControlClusterLayout {
    pub fn button(&self, control: StandInControl) -> Option<Rect> {
        self.buttons
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, rect)| *rect)
    }

    pub fn hit_rect(&self, control: StandInControl) -> Option<Rect> {
        self.hit_rects
            .iter()
            .find(|(candidate, _)| *candidate == control)
            .map(|(_, rect)| *rect)
    }
}

/// The blur band that permanently covers the snapshot's own traffic lights.
///
/// The band is clamped to the stand-in bounds and is returned even when the
/// stand-in is too small for the control cluster: covering the snapshot's
/// lights must not depend on the buttons fitting.
pub fn standin_control_band(standin: Rect, spec: &StandInControlsPresentationSpec) -> Option<Rect> {
    if !spec.enabled || !spec.blur {
        return None;
    }
    let width = spec.band_width.min(standin.size.width).max(0.0);
    let height = spec.band_height.min(standin.size.height).max(0.0);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(Rect::new(standin.origin.x, standin.origin.y, width, height))
}

/// The control cluster inside one stand-in, or `None` when the stand-in is
/// smaller than the configured minimum (only the band is drawn then).
pub fn standin_control_cluster(
    standin: Rect,
    controls: &[StandInControl],
    spec: &StandInControlsPresentationSpec,
) -> Option<StandInControlClusterLayout> {
    if !spec.enabled || controls.is_empty() {
        return None;
    }
    if standin.size.width < spec.minimum_standin_width
        || standin.size.height < spec.minimum_standin_height
    {
        return None;
    }
    let mut buttons = Vec::with_capacity(controls.len());
    let mut hit_rects = Vec::with_capacity(controls.len());
    let mut x = standin.origin.x + spec.leading_inset;
    let y = standin.origin.y + spec.top_inset;
    for control in controls {
        let frame = Rect::new(x, y, spec.button_diameter, spec.button_diameter);
        buttons.push((*control, frame));
        hit_rects.push((
            *control,
            Rect::new(
                frame.origin.x - spec.button_hit_padding,
                frame.origin.y - spec.button_hit_padding,
                frame.size.width + spec.button_hit_padding * 2.0,
                frame.size.height + spec.button_hit_padding * 2.0,
            ),
        ));
        x += spec.button_diameter + spec.button_gap;
    }
    let menu_origin = buttons
        .iter()
        .find(|(control, _)| *control == StandInControl::Fullscreen)
        .map(|(_, button)| {
            Point::new(
                button.origin.x,
                button.origin.y + button.size.height + spec.menu_offset,
            )
        });
    Some(StandInControlClusterLayout {
        buttons,
        hit_rects,
        menu_origin,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ControlAvailability, StandInControl, standin_control_band, standin_control_cluster,
    };
    use crate::Rect;
    use crate::presentation::StandInControlsPresentationSpec;

    fn standin(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect::new(x, y, width, height)
    }

    #[test]
    fn band_starts_at_the_standin_top_left_and_clamps_to_small_bounds() {
        let spec = StandInControlsPresentationSpec::default();
        assert_eq!(
            standin_control_band(standin(100.0, 50.0, 400.0, 300.0), &spec),
            Some(Rect::new(100.0, 50.0, 120.0, 44.0))
        );
        // A stand-in narrower than the band still gets a clamped band: the
        // snapshot's own lights are at the top left, so the band must always
        // cover part of it.
        assert_eq!(
            standin_control_band(standin(0.0, 0.0, 60.0, 20.0), &spec),
            Some(Rect::new(0.0, 0.0, 60.0, 20.0))
        );
        assert_eq!(
            standin_control_band(standin(0.0, 0.0, 0.0, 20.0), &spec),
            None
        );
    }

    #[test]
    fn band_follows_the_configuration_switches() {
        let no_blur = StandInControlsPresentationSpec {
            blur: false,
            ..StandInControlsPresentationSpec::default()
        };
        assert_eq!(
            standin_control_band(standin(0.0, 0.0, 400.0, 300.0), &no_blur),
            None
        );
        let spec = StandInControlsPresentationSpec {
            enabled: false,
            ..StandInControlsPresentationSpec::default()
        };
        assert_eq!(
            standin_control_band(standin(0.0, 0.0, 400.0, 300.0), &spec),
            None
        );
    }

    #[test]
    fn cluster_lays_out_native_sized_buttons_left_aligned() {
        let spec = StandInControlsPresentationSpec::default();
        let layout = standin_control_cluster(
            standin(100.0, 50.0, 400.0, 300.0),
            &StandInControl::ALL,
            &spec,
        )
        .expect("a full-size stand-in shows controls");

        assert_eq!(
            layout.buttons,
            vec![
                (StandInControl::Close, Rect::new(109.0, 59.0, 14.0, 14.0)),
                (
                    StandInControl::Minimize,
                    Rect::new(109.0 + 23.0, 59.0, 14.0, 14.0)
                ),
                (
                    StandInControl::Fullscreen,
                    Rect::new(109.0 + 46.0, 59.0, 14.0, 14.0)
                ),
            ]
        );
        // Hit rects extend by the configured padding on every side, which also
        // keeps adjacent targets from overlapping (23pt pitch vs 22pt target).
        assert_eq!(
            layout.hit_rect(StandInControl::Close),
            Some(Rect::new(105.0, 55.0, 22.0, 22.0))
        );
        for pair in layout.hit_rects.windows(2) {
            let left = pair[0].1;
            let right = pair[1].1;
            assert!(left.origin.x + left.size.width <= right.origin.x);
        }
        assert_eq!(layout.menu_origin, Some(crate::Point::new(155.0, 77.0)));
    }

    #[test]
    fn missing_controls_do_not_leave_gaps() {
        let spec = StandInControlsPresentationSpec::default();
        let layout = standin_control_cluster(
            standin(0.0, 0.0, 400.0, 300.0),
            &[StandInControl::Close, StandInControl::Minimize],
            &spec,
        )
        .expect("controls fit");
        assert_eq!(layout.buttons.len(), 2);
        assert_eq!(
            layout.button(StandInControl::Minimize),
            Some(Rect::new(9.0 + 23.0, 9.0, 14.0, 14.0))
        );
        assert_eq!(layout.menu_origin, None, "no green button, no menu anchor");

        let only_close = standin_control_cluster(
            standin(0.0, 0.0, 400.0, 300.0),
            &[StandInControl::Close],
            &spec,
        )
        .expect("close fits");
        assert_eq!(only_close.buttons.len(), 1);
        assert_eq!(
            only_close.button(StandInControl::Close),
            Some(Rect::new(9.0, 9.0, 14.0, 14.0))
        );
    }

    #[test]
    fn tiny_standins_keep_the_band_but_lose_the_cluster() {
        let spec = StandInControlsPresentationSpec::default();
        let tiny = standin(0.0, 0.0, spec.minimum_standin_width - 1.0, 300.0);
        assert_eq!(
            standin_control_cluster(tiny, &StandInControl::ALL, &spec),
            None
        );
        assert!(standin_control_band(tiny, &spec).is_some());

        let short = standin(0.0, 0.0, 400.0, spec.minimum_standin_height - 1.0);
        assert_eq!(
            standin_control_cluster(short, &StandInControl::ALL, &spec),
            None
        );
        assert!(standin_control_band(short, &spec).is_some());
    }

    #[test]
    fn cluster_is_absent_when_controls_are_disabled() {
        let spec = StandInControlsPresentationSpec {
            enabled: false,
            ..StandInControlsPresentationSpec::default()
        };
        assert_eq!(
            standin_control_cluster(standin(0.0, 0.0, 400.0, 300.0), &StandInControl::ALL, &spec),
            None
        );
    }

    #[test]
    fn availability_must_be_present_and_enabled_to_be_actionable() {
        assert!(ControlAvailability::available().is_actionable());
        assert!(!ControlAvailability::disabled().is_actionable());
        assert!(!ControlAvailability::missing().is_actionable());
    }
}
