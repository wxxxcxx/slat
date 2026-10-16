//! Where the Bar lives: a floating panel over the menu bar, and the sliver
//! that outlives it.
//!
//! The Bar is a content-sized pill centred over the menu bar: it never takes
//! over the menu-bar band, so the menus on either side stay usable. The panel
//! window is exactly the pill — the window frame never moves, only what is
//! drawn inside it does, which is what keeps the blur behind the Bar from
//! being recomputed every frame. Collapsing slides the pill up out of the
//! screen, leaving a 2pt sliver behind; the pointer gets a taller hit zone
//! than the eye sees, Dock-autohide style.

use super::layout::{BarSurfaceGeometry, Rect};
use super::preferences::NotchSide;
use crate::manager::{BandObservation, menu_band_points};

/// The menu-bar band's height for one screen, logical points and unclamped.
///
/// An authoritative band is passed straight through: the Bar does not second-
/// guess the one source. Otherwise the native observations — the Cocoa top
/// inset and the safe-area top — compose through the same rule the layout uses,
/// falling back to the status-bar thickness when neither is positive.
pub fn band_height(
    authoritative: Option<f64>,
    screen: Rect,
    visible: Rect,
    safe_top: f64,
    fallback: f64,
) -> f64 {
    if let Some(band) = authoritative {
        return band;
    }
    let inset = screen.y + screen.height - visible.y - visible.height;
    menu_band_points(BandObservation {
        system: None,
        top_inset: Some(inset),
        safe_top: Some(safe_top),
        override_points: None,
        unobserved_floor: Some(fallback),
    })
}

/// How much chrome sits on each side of the content: the pill is the content
/// plus this padding a side, so the centred group the layout computes never
/// touches the pill's rounded edge.
pub const PILL_SIDE_PADDING: f64 = 4.0;

/// The collapsed Bar's visible remainder: a sliver of the pill left on screen.
pub const SLIVER_HEIGHT: f64 = 2.0;

/// The Bar's panel: the content width plus chrome, centred on its display and
/// flush with the screen top, at the menu-bar height. Clamped into the screen
/// when the content is wider than the display — the layout squeezes (and the
/// lanes scroll) rather than the pill leaving the screen.
#[must_use]
pub fn panel_rect(screen: Rect, content_width: f64, menu_height: f64) -> Rect {
    let height = menu_height.clamp(1.0, screen.height.max(1.0));
    let width = (content_width + PILL_SIDE_PADDING * 2.0).clamp(1.0, screen.width.max(1.0));
    let centred = screen.x + (screen.width - width) / 2.0;
    let x = centred.clamp(screen.x, (screen.x + screen.width - width).max(screen.x));
    Rect {
        x,
        y: screen.y + screen.height - height,
        width,
        height,
    }
}

impl BarSurfaceGeometry {
    /// The gap the Bar's content must keep clear: the Notch, plus a margin on
    /// each side.
    ///
    /// The notch is a hole in the hardware, so a Space lane hugging it would
    /// draw icons on pixels that do not exist. The lanes hug this gap instead,
    /// and the content is clipped to it.
    #[must_use]
    pub fn keep_out(&self, margin: f64) -> Option<Rect> {
        let notch = self.notch?;
        let margin = margin.clamp(0.0, self.width / 2.0);
        let left = (notch.x - margin).max(0.0);
        let right = (notch.x + notch.width + margin).min(self.width);
        Some(Rect {
            x: left,
            width: (right - left).max(1.0),
            ..notch
        })
    }
}

/// The drawing surface for a panel, with the notch marked in
/// panel-local coordinates.
///
/// A display without a notch gets a single run of Spaces; one with a notch
/// gets two lanes, one on each side of `gap`.
#[must_use]
pub fn surface(panel: Rect, gap: Option<Rect>, bias: NotchSide) -> BarSurfaceGeometry {
    BarSurfaceGeometry {
        width: panel.width,
        notch: gap.filter(|gap| gap.width > 0.0).map(|gap| Rect {
            x: gap.x - panel.x,
            y: 0.0,
            width: gap.width,
            height: panel.height,
        }),
        bias,
    }
}

/// The menu-bar band at `progress` (1 = expanded), in panel-local coordinates.
///
/// Collapsing slides the band up out of the screen by its own height, so the
/// bar leaves through the screen's top edge and its bottom edge — with the
/// content riding on it — comes to rest there.
#[must_use]
pub fn band_rect(panel: (f64, f64), progress: f64) -> Rect {
    let (width, height) = (panel.0.max(1.0), panel.1.max(1.0));
    Rect {
        x: 0.0,
        y: -(1.0 - progress.clamp(0.0, 1.0)) * height,
        width,
        height,
    }
}

/// The collapsed Bar's visible remainder, in panel-local coordinates: the
/// pill's full width, [`SLIVER_HEIGHT`] tall, glued to the panel top — the
/// screen's top edge. It does not move: the pill slides up out of the screen
/// behind it, the way the old band left through the screen edge, and the sliver
/// is the one chrome the collapse path keeps drawing once the pill is gone.
#[must_use]
pub fn sliver_rect(panel_width: f64) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: panel_width.max(1.0),
        height: SLIVER_HEIGHT,
    }
}

/// The invisible catch strip, in panel-local coordinates: the display's full
/// width, exactly [`SLIVER_HEIGHT`] tall, at the screen's top edge. A pointer
/// slammed anywhere along the top edge expands the pill, while only the
/// pill-width sliver segment is ever drawn — outside the pill the strip stays
/// completely transparent and every click still belongs to the menu bar.
/// Visible and hittable coincide on purpose: the thinnest strip that never
/// leaves a visible pixel unresponsive.
#[must_use]
pub fn strip_hit_rect(panel: Rect, screen: Rect) -> Rect {
    Rect {
        x: screen.x - panel.x,
        y: 0.0,
        width: screen.width.max(1.0),
        height: SLIVER_HEIGHT,
    }
}

/// The physical notch between the two auxiliary top areas, if the
/// display has one.
#[must_use]
pub fn notch_gap(left: Rect, right: Rect, menu_height: f64) -> Option<Rect> {
    let start = left.x + left.width;
    (left.width > 0.0 && right.width > 0.0 && right.x > start).then_some(Rect {
        x: start,
        y: 0.0,
        width: right.x - start,
        height: menu_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: 1470.0,
            height: 956.0,
        }
    }

    #[test]
    fn the_panel_is_a_centred_pill_sized_by_its_content() {
        for menu_height in [22.0, 24.0, 34.0, 37.0] {
            let frame = panel_rect(screen(), 400.0, menu_height);
            assert!((frame.width - (400.0 + PILL_SIDE_PADDING * 2.0)).abs() < f64::EPSILON);
            assert!((frame.height - menu_height).abs() < f64::EPSILON);
            assert!(
                (frame.x + frame.width / 2.0 - 735.0).abs() < f64::EPSILON,
                "centred on the display"
            );
            assert!(
                (frame.y + frame.height - 956.0).abs() < f64::EPSILON,
                "flush with the screen top"
            );
        }
    }

    #[test]
    fn an_oversized_pill_clamps_into_its_screen() {
        let frame = panel_rect(screen(), 5000.0, 24.0);
        assert!((frame.width - 1470.0).abs() < f64::EPSILON);
        assert!((frame.x - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn an_offset_display_centres_on_itself() {
        // A second display above and to the right of the primary one.
        let other = Rect {
            x: 1470.0,
            y: 200.0,
            width: 1920.0,
            height: 1080.0,
        };
        let frame = panel_rect(other, 400.0, 24.0);
        assert!((frame.width - (400.0 + PILL_SIDE_PADDING * 2.0)).abs() < f64::EPSILON);
        assert!(
            (frame.x + frame.width / 2.0 - (1470.0 + 960.0)).abs() < f64::EPSILON,
            "centred on its own display, not the primary one"
        );
        assert!((frame.y + frame.height - 1280.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_sliver_is_the_pills_full_width_and_two_points_tall() {
        let sliver = sliver_rect(408.0);
        assert!((sliver.width - 408.0).abs() < f64::EPSILON);
        assert!((sliver.height - SLIVER_HEIGHT).abs() < f64::EPSILON);
        assert!(
            (sliver.y - 0.0).abs() < f64::EPSILON,
            "glued to the screen top"
        );
    }

    #[test]
    fn the_strip_spans_the_display_but_the_sliver_does_not() {
        // A centred 408pt pill on a 1470pt screen: the catch strip covers the
        // whole top edge in panel-local coordinates, while the drawn sliver
        // stays the pill's width.
        let screen = screen();
        let panel = panel_rect(screen, 400.0, 24.0);
        let strip = strip_hit_rect(panel, screen);
        assert!((strip.width - 1470.0).abs() < f64::EPSILON);
        assert!(
            (strip.height - SLIVER_HEIGHT).abs() < f64::EPSILON,
            "as thin as the visible sliver, no thicker"
        );
        assert!(strip.x < 0.0, "the strip reaches left past the pill");
        assert!(strip.x + strip.width > panel.width);
        let sliver = sliver_rect(panel.width);
        assert!(sliver.width < strip.width);
        assert!(strip.contains(sliver.x + sliver.width / 2.0, 1.0));
        // A slam to the top-left corner — far outside the pill — still lands
        // in the strip, and one point below it is already the menu bar's.
        assert!(strip.contains(strip.x + 1.0, 1.0));
        assert!(!strip.contains(strip.x + 1.0, SLIVER_HEIGHT + 0.5));
    }

    #[test]
    fn the_notch_is_reported_in_panel_local_coordinates() {
        let screen = screen();
        let panel = panel_rect(screen, 400.0, 34.0);
        // The pill is centred, so the notch gap arrives in screen coordinates
        // and leaves in pill-local ones.
        let left = Rect {
            x: 0.0,
            y: 922.0,
            width: 646.0,
            height: 34.0,
        };
        let right = Rect { x: 825.0, ..left };
        let gap = notch_gap(left, right, 34.0).expect("a notched display");
        assert!((gap.x - 646.0).abs() < f64::EPSILON);
        assert!((gap.width - 179.0).abs() < f64::EPSILON);

        let layout_surface = surface(panel, Some(gap), NotchSide::Balanced);
        assert!((layout_surface.width - panel.width).abs() < f64::EPSILON);
        let notch = layout_surface.notch.expect("the notch survives");
        assert!(
            (notch.x - (646.0 - panel.x)).abs() < f64::EPSILON,
            "shifted by the centred pill's screen x"
        );
        assert!((notch.height - 34.0).abs() < f64::EPSILON);

        // An offset panel shifts the notch with it.
        let offset_panel = Rect { x: 100.0, ..panel };
        let offset_notch = surface(offset_panel, Some(gap), NotchSide::Balanced)
            .notch
            .unwrap();
        assert!((offset_notch.x - 546.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_display_without_auxiliary_areas_has_no_notch() {
        let menu_height = 24.0;
        assert!(notch_gap(Rect::default(), Rect::default(), menu_height).is_none());
        // Overlapping auxiliary areas are not a notch either.
        let left = Rect {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: menu_height,
        };
        let overlapping = Rect { x: 400.0, ..left };
        assert!(notch_gap(left, overlapping, menu_height).is_none());
        let zero = surface(
            panel_rect(screen(), 400.0, menu_height),
            Some(Rect::default()),
            NotchSide::Balanced,
        );
        assert!(zero.notch.is_none(), "a zero-width gap is not a notch");
    }

    #[test]
    fn band_height_uses_top_inset_not_bottom_dock_and_handles_hidden_menu() {
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let visible = Rect {
            y: 80.0,
            height: 976.0,
            ..screen
        };
        assert!((band_height(None, screen, visible, 0.0, 22.0) - 24.0).abs() < f64::EPSILON);
        assert!((band_height(None, screen, screen, 37.0, 22.0) - 37.0).abs() < f64::EPSILON);
        assert!((band_height(None, screen, screen, 0.0, 22.0) - 22.0).abs() < f64::EPSILON);
    }

    /// An authoritative band bypasses the native observations entirely, and
    /// `Some(0)` is authoritative: it must not fall back to the floor.
    #[test]
    fn an_authoritative_band_bypasses_the_native_observations() {
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let visible = Rect {
            y: 37.0,
            height: 1043.0,
            ..screen
        };
        assert!((band_height(Some(24.0), screen, visible, 37.0, 22.0) - 24.0).abs() < f64::EPSILON);
        assert!((band_height(Some(0.0), screen, visible, 37.0, 22.0)).abs() < f64::EPSILON);
    }
}
