use bevy::{ecs::component::Component, math::IRect};
use core::ptr::NonNull;
use objc2_core_foundation::{CFRetained, CFString, CFUUID};
use objc2_core_graphics::CGDirectDisplayID;
use stdext::function_name;
use tracing::{Level, instrument};

use super::band::{BandObservation, menu_band_points};
use super::skylight::{CGDisplayCreateUUIDFromDisplayID, CGDisplayGetDisplayIDFromUUID};
use crate::{
    config::Config,
    ecs::DockPosition,
    errors::{Error, Result},
    platform::WorkspaceId,
    util::round_px,
};

/// Physical presence is independent of whether native Space topology can be
/// read during a display reconfiguration.
#[derive(Clone, Debug)]
pub struct DisplayObservation {
    pub display: Display,
    pub spaces: Result<Vec<WorkspaceId>>,
}

/// `Display` represents a physical monitor and manages its associated workspaces and window panes.
/// Each display has a unique ID, bounds, and a collection of `LayoutStrip`s for different spaces.
#[derive(Clone, Component, Debug, PartialEq, Eq)]
pub struct Display {
    /// The unique identifier for this display provided by Core Graphics.
    id: CGDirectDisplayID,
    /// The physical bounds (origin and size) of the display.
    bounds: IRect,
    /// The height of the menubar on this display (from the system).
    menubar_height: i32,
    /// Optional config override for the menubar height.
    menubar_height_override: Option<i32>,
    notch_height: i32,
    /// The Cocoa `frame − visibleFrame` top inset, observed on the main thread.
    ///
    /// Zero until a read succeeds; a failed read keeps the last value rather
    /// than being treated as an observed zero.
    top_inset_observation: i32,
}

impl Display {
    /// Creates a new `Display` instance.
    ///
    /// # Arguments
    ///
    /// * `id` - The `CGDirectDisplayID` of the display.
    /// * `spaces` - A vector of space IDs associated with this display.
    /// * `bounds` - The `CGRect` representing the bounds of the display.
    /// * `menubar_height` - The height of the menubar on this display.
    ///
    /// # Returns
    ///
    /// A new `Display` instance.
    pub fn new(id: CGDirectDisplayID, bounds: IRect, menubar_height: i32) -> Self {
        Self {
            id,
            bounds,
            menubar_height,
            menubar_height_override: None,
            notch_height: 0,
            top_inset_observation: 0,
        }
    }

    /// Converts a `CGDirectDisplayID` to a `CFUUID` string.
    ///
    /// # Arguments
    ///
    /// * `id` - The `CGDirectDisplayID` to convert.
    ///
    /// # Returns
    ///
    /// `Ok(CFRetained<CFString>)` with the UUID string if successful, otherwise `Err(Error)`.
    pub fn uuid_from_id(id: CGDirectDisplayID) -> Result<CFRetained<CFString>> {
        unsafe {
            let uuid = NonNull::new(CGDisplayCreateUUIDFromDisplayID(id))
                .map(|ptr| CFRetained::from_raw(ptr))
                .ok_or(Error::InvalidInput(format!(
                    "{}: can not create uuid from {id}.",
                    function_name!()
                )))?;
            CFUUID::new_string(None, Some(&uuid)).ok_or(Error::InvalidInput(format!(
                "{}: can not create string from {uuid:?}.",
                function_name!()
            )))
        }
    }

    /// Converts a `CFUUID` string to a `CGDirectDisplayID`.
    ///
    /// # Arguments
    ///
    /// * `uuid` - The `CFRetained<CFString>` representing the UUID.
    ///
    /// # Returns
    ///
    /// `Ok(u32)` with the `CGDirectDisplayID` if successful, otherwise `Err(Error)`.
    pub fn id_from_uuid(uuid: &CFRetained<CFString>) -> Result<u32> {
        unsafe {
            let id = CFUUID::from_string(None, Some(uuid)).ok_or(Error::NotFound(format!(
                "{}: can not convert from {uuid}.",
                function_name!()
            )))?;
            Ok(CGDisplayGetDisplayIDFromUUID(&id))
        }
    }

    /// Returns the `CGDirectDisplayID` of the display.
    ///
    /// # Returns
    ///
    /// The `CGDirectDisplayID` of the display.
    pub fn id(&self) -> CGDirectDisplayID {
        self.id
    }

    /// Refresh OS-owned geometry without discarding configured menu/notch
    /// properties or dirtying unchanged displays on every heartbeat.
    pub fn update_geometry(&mut self, observed: &Self) -> bool {
        let changed =
            self.bounds != observed.bounds || self.menubar_height != observed.menubar_height;
        self.bounds = observed.bounds;
        self.menubar_height = observed.menubar_height;
        changed
    }

    pub fn locate_dock(&self, visible_frame: &IRect) -> DockPosition {
        if self.bounds.min.x < visible_frame.min.x {
            DockPosition::Left(visible_frame.min.x - self.bounds.min.x)
        } else if visible_frame.width() < self.bounds.width() {
            DockPosition::Right(self.bounds.max.x - visible_frame.max.x)
        } else if visible_frame.height() < self.bounds.height() - self.menubar_height() {
            DockPosition::Bottom(
                self.bounds.height() - visible_frame.height() - self.menubar_height(),
            )
        } else {
            DockPosition::Hidden
        }
    }

    /// The display's full area in the global CG coordinate space, including the
    /// menu-bar band. This is the rectangle to compare against native window
    /// frames and pointer positions, which are in that same space.
    pub fn screen_area(&self) -> IRect {
        self.bounds
    }

    /// The display's usable area: [`Self::screen_area`] with its top edge moved
    /// down by [`Self::menubar_height`], so the height shrinks by the same
    /// amount. This is the region Spool's own Bar and the layout start from.
    ///
    /// Point containment and intersection against native coordinates must use
    /// [`Self::screen_area`]; this excludes the menu-bar band by design.
    pub fn safe_area(&self) -> IRect {
        let mut frame = self.bounds;
        frame.min.y += self.menubar_height();
        frame
    }

    pub fn menubar_height(&self) -> i32 {
        round_px(menu_band_points(BandObservation {
            system: Some(f64::from(self.menubar_height)),
            top_inset: Some(f64::from(self.top_inset_observation)),
            safe_top: Some(f64::from(self.notch_height)),
            override_points: self.menubar_height_override.map(f64::from),
            unobserved_floor: None,
        }))
    }

    pub fn set_menubar_height_override(&mut self, height: Option<i32>) {
        self.menubar_height_override = height;
    }

    pub fn set_notch_height(&mut self, height: i32) {
        self.notch_height = height;
    }

    pub fn set_top_inset_observation(&mut self, height: i32) {
        self.top_inset_observation = height;
    }

    /// The usable viewport a display offers, for layout, rendering, mouse and
    /// trigger code.
    ///
    /// This is the layout-side view of [`Self::checked_viewport`]:
    /// it returns that viewport when it is representable, and otherwise degrades
    /// to the display's frame below the menu bar ([`Self::safe_area`]) — a value
    /// that ignores padding and Dock but is always a valid rectangle. Admission
    /// and validation callers use the checked form and reject instead of
    /// degrading.
    #[instrument(level = Level::TRACE, skip_all, ret)]
    pub fn viewport(&self, dock: Option<&DockPosition>, config: &Config) -> IRect {
        self.checked_viewport(dock, config)
            .unwrap_or_else(|| self.safe_area())
    }

    /// The display's usable viewport: its frame below the menu bar, inset by the
    /// configured edge padding and the Dock. Returns `None` when the viewport is
    /// not representable — an arithmetic overflow, a negative Dock size, or a
    /// non-positive resulting size.
    ///
    /// This is the single implementation of the viewport formula; the
    /// infallible [`Self::viewport`] derives from it. Command
    /// admission must reject an invalid viewport before changing layout.
    pub(crate) fn checked_viewport(
        &self,
        dock: Option<&DockPosition>,
        config: &Config,
    ) -> Option<IRect> {
        let (top, right, bottom, left) = config.edge_padding();
        let mut viewport = self.bounds;
        viewport.min.x = viewport.min.x.checked_add(left)?;
        viewport.min.y = viewport
            .min
            .y
            .checked_add(self.menubar_height())?
            .checked_add(top)?;
        viewport.max.x = viewport.max.x.checked_sub(right)?;
        viewport.max.y = viewport.max.y.checked_sub(bottom)?;
        match dock {
            Some(DockPosition::Left(size)) if *size >= 0 => {
                viewport.min.x = viewport.min.x.checked_add(*size)?;
            }
            Some(DockPosition::Right(size)) if *size >= 0 => {
                viewport.max.x = viewport.max.x.checked_sub(*size)?;
            }
            Some(DockPosition::Bottom(size)) if *size >= 0 => {
                viewport.max.y = viewport.max.y.checked_sub(*size)?;
            }
            None | Some(DockPosition::Hidden) => {}
            _ => return None,
        }
        (viewport.max.x.checked_sub(viewport.min.x)? > 0
            && viewport.max.y.checked_sub(viewport.min.y)? > 0)
            .then_some(viewport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MainOptions;

    /// A 1024x768 display with a 20px menu bar and no notch or override.
    fn display() -> Display {
        Display::new(1, IRect::new(0, 0, 1024, 768), 20)
    }

    fn config_with_padding_top(top: u16) -> Config {
        (
            MainOptions {
                padding_top: Some(top),
                ..Default::default()
            },
            vec![],
        )
            .into()
    }

    /// The two entries must answer identically whenever the viewport is valid;
    /// this is what breaks if the infallible form grows a second formula again.
    #[test]
    fn the_layout_viewport_matches_the_checked_viewport_on_valid_inputs() {
        let display = display();
        let docks = [
            None,
            Some(DockPosition::Bottom(80)),
            Some(DockPosition::Left(40)),
            Some(DockPosition::Right(40)),
            Some(DockPosition::Hidden),
        ];
        for dock in docks {
            let config = config_with_padding_top(4);
            let checked = display
                .checked_viewport(dock.as_ref(), &config)
                .expect("valid viewport");
            assert_eq!(display.viewport(dock.as_ref(), &config), checked);
        }
    }

    /// `padding_top` is an unclamped `u16`, so a legal configuration can collapse
    /// the viewport. The checked form refuses it; the layout form falls back to
    /// the menu-bar frame rather than returning an inverted rectangle.
    #[test]
    fn a_viewport_collapsed_by_padding_degrades_to_the_menu_bar_frame() {
        let display = display();
        let config = config_with_padding_top(1200);
        assert_eq!(display.checked_viewport(None, &config), None);
        assert_eq!(display.viewport(None, &config), display.safe_area());
    }

    #[test]
    fn a_negative_dock_degrades_to_the_menu_bar_frame() {
        let display = display();
        let config = config_with_padding_top(0);
        let dock = DockPosition::Bottom(-1);
        assert_eq!(display.checked_viewport(Some(&dock), &config), None);
        assert_eq!(display.viewport(Some(&dock), &config), display.safe_area());
    }

    #[test]
    fn an_overflowing_viewport_degrades_without_panicking() {
        let display = Display::new(1, IRect::new(100, i32::MAX - 1200, 2020, i32::MAX), 24);
        let config = config_with_padding_top(u16::MAX);
        assert_eq!(display.checked_viewport(None, &config), None);
        assert_eq!(display.viewport(None, &config), display.safe_area());
    }

    /// AC-5 (guard): with the top inset unobserved (the default), the composed
    /// band is bit-for-bit the old `override.unwrap_or(system).max(notch)`.
    #[test]
    fn the_composed_band_matches_the_old_rule_bit_for_bit() {
        for system in [i32::MIN, -40, 0, 17, 18, 64, 65, i32::MAX] {
            for override_height in [None, Some(0), Some(10), Some(70)] {
                for notch in [None, Some(0), Some(37), Some(38)] {
                    let mut display = Display::new(1, IRect::new(0, 0, 1200, 800), system);
                    display.set_menubar_height_override(override_height);
                    if let Some(notch) = notch {
                        display.set_notch_height(notch);
                    }
                    let expected = override_height.unwrap_or(system).max(notch.unwrap_or(0));
                    assert_eq!(
                        display.menubar_height(),
                        expected,
                        "system={system} override={override_height:?} notch={notch:?}"
                    );
                }
            }
        }
    }

    /// AC-12: the Cocoa top inset joins the composition, so a display whose SLS
    /// reading is zero but whose visible frame is inset still reserves the band.
    #[test]
    fn a_cocoa_top_inset_reserves_the_layout_band() {
        let mut display = Display::new(1, IRect::new(0, 0, 1200, 800), 0);
        display.set_top_inset_observation(24);
        assert_eq!(display.menubar_height(), 24);
        assert_eq!(display.safe_area().min.y, 24);
        // Without it the old composition answers 0.
        let plain = Display::new(1, IRect::new(0, 0, 1200, 800), 0);
        assert_eq!(plain.menubar_height(), 0);
    }

    /// AC-3: the Notch is a floor the override cannot press below.
    #[test]
    fn the_notch_is_a_floor_the_override_cannot_press_below() {
        let mut display = Display::new(1, IRect::new(0, 0, 1200, 800), 0);
        display.set_notch_height(37);
        display.set_menubar_height_override(Some(10));
        assert_eq!(display.menubar_height(), 37);
        display.set_menubar_height_override(Some(50));
        assert_eq!(display.menubar_height(), 50);
    }

    /// AC-4 (layout leg): the layout band is exact and unclamped in both
    /// directions; the `[18, 64]` envelope belongs to the Bar's drawing only.
    #[test]
    fn the_layout_band_is_exact_outside_the_drawing_envelope() {
        let below = Display::new(1, IRect::new(0, 0, 1200, 800), 12);
        assert_eq!(below.menubar_height(), 12);
        assert_eq!(below.safe_area().min.y, 12);
        let above = Display::new(1, IRect::new(0, 0, 1200, 800), 70);
        assert_eq!(above.menubar_height(), 70);
        assert_eq!(above.safe_area().min.y, 70);
    }
}
