//! Stand-in control capabilities, actions, and pure control geometry.
//!
//! The stand-in window is plain Spool content: nothing here talks to AppKit.
//! The daemon decides capabilities and actions; the Apple adapter turns the
//! rectangles and tokens from [`crate::presentation`] into layers.

use crate::presentation::StandInControlsPresentationSpec;
use crate::{Point, Rect, Size};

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

/// A menu-only action. Pressing the green control and choosing its single v1
/// entry mean the same thing; menu entries that are not controls of their own
/// (Spool Maximize, move to next display) add variants here instead of growing
/// the button cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StandInControlMenuAction {
    Fullscreen,
}

impl StandInControlMenuAction {
    pub const ALL: [Self; 1] = [Self::Fullscreen];

    /// The product label of this entry.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Fullscreen => "进入全屏",
        }
    }

    /// The control whose action this entry dispatches.
    pub const fn control(self) -> StandInControl {
        match self {
            Self::Fullscreen => StandInControl::Fullscreen,
        }
    }
}

/// One row of the green control's menu, as the engine holds it: the action it
/// dispatches, the label to draw, and whether it may be chosen right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandInControlMenuItem {
    pub action: StandInControlMenuAction,
    pub title: &'static str,
    pub enabled: bool,
}

/// What the platform draws for one menu row. The engine owns hit testing, so
/// the platform never derives hover or press state itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlMenuPresentationItem {
    pub title: &'static str,
    pub enabled: bool,
    pub hovered: bool,
    pub pressed: bool,
}

/// The open Control Menu: a screen-coordinate rect and the rows inside it.
/// The platform only draws this; the engine hit-tests the same rect.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlMenuPresentation {
    pub rect: Rect,
    pub items: Vec<StandInControlMenuPresentationItem>,
}

/// The screen rects one open menu occupies, in points with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct StandInControlMenuLayout {
    pub rect: Rect,
    pub item_rects: Vec<Rect>,
}

impl StandInControlMenuLayout {
    pub fn item_at(&self, point: Point) -> Option<usize> {
        self.item_rects.iter().position(|rect| rect.contains(point))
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

/// The band area that must keep the veil at full strength: the three-control
/// cluster plus every button's hit padding.
///
/// The snapshot's baked-in traffic lights sit underneath the drawn cluster, so
/// the band's alpha ramp may only start fading once this whole area is
/// covered. The returned size is in stand-in-local points with a top-left
/// origin, matching the cluster layout. A control whose attribute is missing
/// still leaves the snapshot's own light in place, so the plateau is always
/// sized for the full [`StandInControl::ALL`] cluster.
pub fn standin_control_plateau_size(spec: &StandInControlsPresentationSpec) -> Size {
    let count = StandInControl::ALL.len() as f64;
    Size::new(
        spec.leading_inset
            + count * spec.button_diameter
            + (count - 1.0) * spec.button_gap
            + spec.button_hit_padding,
        spec.top_inset + spec.button_diameter + spec.button_hit_padding,
    )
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

/// Place the Control Menu in screen coordinates.
///
/// The preferred origin is the green button's lower-left corner plus
/// `menu_offset`. A menu that would run past the screen's bottom edge flips
/// above the green button, and the result is clamped into `screen` on both
/// axes. The engine hit-tests this same rect, so the platform must draw it
/// rather than repeat the clamping itself.
pub fn standin_control_menu_layout(
    cluster: &StandInControlClusterLayout,
    item_count: usize,
    screen: Rect,
    spec: &StandInControlsPresentationSpec,
) -> Option<StandInControlMenuLayout> {
    if !spec.enabled || item_count == 0 || screen.size.width <= 0.0 || screen.size.height <= 0.0 {
        return None;
    }
    let origin = cluster.menu_origin?;
    let green = cluster.button(StandInControl::Fullscreen)?;
    let width = spec.menu_width.min(screen.size.width).max(0.0);
    let height = (spec.menu_item_height * item_count as f64).min(screen.size.height);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    // The cluster already carries the stand-in's screen origin.
    let preferred_x = origin.x;
    let preferred_y = origin.y;
    let above_y = green.origin.y - spec.menu_offset - height;
    let lowest_y = screen.origin.y + screen.size.height - height;
    let y = if preferred_y + height <= screen.origin.y + screen.size.height {
        preferred_y
    } else {
        above_y
    };
    let x = preferred_x.clamp(
        screen.origin.x,
        (screen.origin.x + screen.size.width - width).max(screen.origin.x),
    );
    let y = y.clamp(screen.origin.y, lowest_y.max(screen.origin.y));
    let rect = Rect::new(x, y, width, height);
    let row_height = height / item_count as f64;
    let item_rects = (0..item_count)
        .map(|index| Rect::new(x, y + index as f64 * row_height, width, row_height))
        .collect();
    Some(StandInControlMenuLayout { rect, item_rects })
}

#[cfg(test)]
mod tests {
    use super::{
        ControlAvailability, StandInControl, StandInControlMenuAction, standin_control_band,
        standin_control_cluster, standin_control_menu_layout, standin_control_plateau_size,
    };
    use crate::presentation::StandInControlsPresentationSpec;
    use crate::{Rect, Size};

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
    fn the_veil_plateau_covers_the_cluster_hit_envelope() {
        let spec = StandInControlsPresentationSpec::default();
        // Three 14pt buttons at 9pt inset with 9pt gaps, plus the 4pt hit
        // padding on the outer edge: 9 + 3*14 + 2*9 + 4 = 73 by 9 + 14 + 4.
        assert_eq!(standin_control_plateau_size(&spec), Size::new(73.0, 27.0));

        let larger = StandInControlsPresentationSpec {
            button_diameter: 16.0,
            button_gap: 10.0,
            leading_inset: 12.0,
            top_inset: 11.0,
            button_hit_padding: 5.0,
            ..StandInControlsPresentationSpec::default()
        };
        assert_eq!(
            standin_control_plateau_size(&larger),
            Size::new(12.0 + 3.0 * 16.0 + 2.0 * 10.0 + 5.0, 11.0 + 16.0 + 5.0)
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
    fn the_menu_opens_below_the_green_control_and_flips_above_at_the_bottom_edge() {
        let spec = StandInControlsPresentationSpec::default();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standin_rect = standin(100.0, 50.0, 400.0, 300.0);
        let cluster =
            standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
        let layout = standin_control_menu_layout(&cluster, 1, screen, &spec)
            .expect("a green control anchors the menu");
        assert_eq!(layout.rect, Rect::new(155.0, 77.0, 180.0, 24.0));
        assert_eq!(layout.item_at(crate::Point::new(200.0, 90.0)), Some(0));
        assert_eq!(layout.item_at(crate::Point::new(200.0, 150.0)), None);

        // A stand-in near the bottom edge has no room below the green control,
        // so the menu flips above it instead of running off the screen.
        let low = standin(100.0, 770.0, 400.0, 300.0);
        let cluster = standin_control_cluster(low, &StandInControl::ALL, &spec).expect("cluster");
        let layout = standin_control_menu_layout(&cluster, 1, screen, &spec).expect("menu");
        assert_eq!(layout.rect, Rect::new(155.0, 751.0, 180.0, 24.0));
    }

    #[test]
    fn the_menu_clamps_into_the_screen_on_both_axes_and_stacks_its_rows() {
        let spec = StandInControlsPresentationSpec::default();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standin_rect = standin(900.0, 790.0, 400.0, 300.0);
        let cluster =
            standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
        let layout = standin_control_menu_layout(&cluster, 2, screen, &spec).expect("menu");
        assert_eq!(
            layout.rect,
            Rect::new(820.0, 747.0, 180.0, 48.0),
            "the menu stays inside the screen's right and bottom edges"
        );
        assert_eq!(layout.item_rects.len(), 2);
        assert_eq!(layout.item_rects[0], Rect::new(820.0, 747.0, 180.0, 24.0));
        assert_eq!(layout.item_rects[1], Rect::new(820.0, 771.0, 180.0, 24.0));
        assert_eq!(layout.item_at(crate::Point::new(850.0, 755.0)), Some(0));
        assert_eq!(layout.item_at(crate::Point::new(850.0, 780.0)), Some(1));
    }

    #[test]
    fn no_green_control_means_no_menu_and_an_empty_menu_has_no_layout() {
        let spec = StandInControlsPresentationSpec::default();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standin_rect = standin(0.0, 0.0, 400.0, 300.0);
        let cluster = standin_control_cluster(
            standin_rect,
            &[StandInControl::Close, StandInControl::Minimize],
            &spec,
        )
        .expect("cluster");
        assert_eq!(
            standin_control_menu_layout(&cluster, 1, screen, &spec),
            None
        );

        let cluster =
            standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
        assert_eq!(
            standin_control_menu_layout(&cluster, 0, screen, &spec),
            None
        );
    }

    #[test]
    fn the_v1_menu_has_one_fullscreen_entry() {
        assert_eq!(
            StandInControlMenuAction::ALL,
            [StandInControlMenuAction::Fullscreen]
        );
        assert_eq!(StandInControlMenuAction::Fullscreen.title(), "进入全屏");
        assert_eq!(
            StandInControlMenuAction::Fullscreen.control(),
            StandInControl::Fullscreen
        );
    }

    #[test]
    fn availability_must_be_present_and_enabled_to_be_actionable() {
        assert!(ControlAvailability::available().is_actionable());
        assert!(!ControlAvailability::disabled().is_actionable());
        assert!(!ControlAvailability::missing().is_actionable());
    }
}
