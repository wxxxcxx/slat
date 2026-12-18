//! Split Divider geometry, states and hover reveal.
//!
//! A Split Divider is the resize control on the seam between two sibling
//! containers (`.scratch/split-divider/spec.md`). Unlike the historical
//! 64pt pill, the control covers the whole usable seam: its hot zone is a band
//! `max(gap, 8pt)` wide centred on the seam and as long as the shared edge.
//! The state model is Idle (fully transparent) / Hover (immediate, half
//! transparent) / Dragging (highlighted).

use crate::{Rect, SPLIT_DIVIDER_EXIT_DELAY, SplitDividerPresentationSpec, SplitOrientation};
use std::time::Instant;

/// The gap the divider spans between two adjacent windows, in points.
///
/// Container rects tile their parent with no gap, so the visible distance
/// between two adjacent windows is twice [`LayoutConfig::container_padding`].
pub fn seam_gap(container_padding: f64) -> f64 {
    2.0 * container_padding.max(0.0)
}

/// The hot-zone thickness across the seam: the window gap, but never thinner
/// than `floor` so a zero-padding layout still has a reachable band.
pub fn divider_thickness(gap: f64, floor: f64) -> f64 {
    gap.max(floor).max(0.0)
}

/// The painted rail line's thickness in one divider state.
///
/// The rail is a token, not a clamp of the seam gap: a 1pt hover line and a
/// 2pt dragging line read as hairlines against any padding, where the old
/// `min(gap.max(4), 8)` slab grew with the gap.
pub fn divider_line_thickness(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> f64 {
    match state {
        SplitDividerState::Idle => spec.hover_line_thickness,
        SplitDividerState::Hover => spec.hover_line_thickness,
        SplitDividerState::Dragging => spec.dragging_line_thickness,
    }
    .max(0.0)
}

/// The centred grip pill's length along the seam in one divider state.
pub fn divider_pill_length(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> f64 {
    match state {
        SplitDividerState::Idle | SplitDividerState::Hover => spec.hover_pill_length,
        SplitDividerState::Dragging => spec.dragging_pill_length,
    }
    .max(0.0)
}

/// Where a divider's rail fades out at each end, as `0.0..=1.0` fractions of
/// the painted run: opaque from here to `1.0 - RAIL_FADE_INSET`, transparent
/// at `0.0` and `1.0`.
pub const RAIL_FADE_INSET: f64 = 0.15;

/// The rail's gradient stop locations: transparent, opaque plateau, opaque
/// plateau, transparent. Shared by every run so two strips of one seam fade
/// the same way.
pub const RAIL_FADE_LOCATIONS: [f64; 4] = [0.0, RAIL_FADE_INSET, 1.0 - RAIL_FADE_INSET, 1.0];

/// The full-seam rectangle for one sibling boundary.
///
/// `along_start..along_end` is the shared edge on the seam axis (y for a
/// `Horizontal` split's vertical seam, x for a `Vertical` split's horizontal
/// seam); `across_center` is the seam's coordinate on the other axis.
pub fn divider_rect(
    orientation: SplitOrientation,
    along_start: f64,
    along_end: f64,
    across_center: f64,
    thickness: f64,
) -> Rect {
    let length = (along_end - along_start).max(0.0);
    let thickness = thickness.max(0.0);
    let near = across_center - thickness / 2.0;
    match orientation {
        SplitOrientation::Horizontal => Rect::new(near, along_start, thickness, length),
        SplitOrientation::Vertical => Rect::new(along_start, near, length, thickness),
    }
}

/// The three display states of a Split Divider (`.scratch/split-divider/spec.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitDividerState {
    /// Pointer outside every visible pixel of the hot zone: painted nothing.
    #[default]
    Idle,
    /// Pointer inside an un-occluded hot-zone pixel: half transparent.
    Hover,
    /// Mouse down on the revealed divider until mouse up: highlighted.
    Dragging,
}

impl SplitDividerState {
    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// Pure reveal state machine for one Split Divider. The caller judges pointer
/// membership against the divider's visible difference and feeds the verdict
/// in; every method takes the event time, so tests drive the clock.
///
/// The reveal has no enter delay: a pointer inside an un-occluded pixel shows
/// the divider on that event. The hide is debounced by
/// [`SPLIT_DIVIDER_EXIT_DELAY`] so a crossing back inside cancels it.
#[derive(Debug, Default)]
pub struct SplitDividerHover {
    state: SplitDividerState,
    deadline: Option<Instant>,
}

impl SplitDividerHover {
    pub const fn state(&self) -> SplitDividerState {
        self.state
    }

    /// Whether the divider should currently paint anything.
    pub const fn presents(&self) -> bool {
        self.state.is_visible()
    }

    /// The pointer crossed the visible region's boundary. `Enter` is immediate;
    /// `Leave` only starts the exit clock, and re-entering inside it cancels
    /// the hide instead of restarting a transition.
    pub fn pointer_moved(&mut self, inside: bool, now: Instant) {
        if self.state == SplitDividerState::Dragging {
            // A drag owns the pointer until it ends; hover cannot override it.
            return;
        }
        if inside {
            self.state = SplitDividerState::Hover;
            self.deadline = None;
        } else if self.state == SplitDividerState::Hover {
            self.deadline = Some(now + SPLIT_DIVIDER_EXIT_DELAY);
        }
    }

    /// Advance the running exit deadline to `now`.
    pub fn advance(&mut self, now: Instant) {
        let Some(deadline) = self.deadline else {
            return;
        };
        if now < deadline {
            return;
        }
        self.state = SplitDividerState::Idle;
        self.deadline = None;
    }

    /// The drag begins (`true`) or ends (`false`). A finished drag drops to
    /// Idle; the next pointer verdict re-hovers.
    pub fn set_dragging(&mut self, dragging: bool) {
        if dragging {
            self.state = SplitDividerState::Dragging;
            self.deadline = None;
        } else if self.state == SplitDividerState::Dragging {
            self.state = SplitDividerState::Idle;
            self.deadline = None;
        }
    }

    /// Space switches, pause, tiling-off and a vanished placement reset the
    /// hover context: hover is a pointer fact about one divider.
    pub fn reset(&mut self) {
        self.state = SplitDividerState::Idle;
        self.deadline = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RAIL_FADE_LOCATIONS, SplitDividerHover, SplitDividerState, divider_line_thickness,
        divider_pill_length, divider_rect, divider_thickness, seam_gap,
    };
    use crate::{Rect, SplitDividerPresentationSpec, SplitOrientation};
    use std::time::{Duration, Instant};

    #[test]
    fn the_hot_zone_spans_the_whole_seam() {
        // A vertical seam at x=500 spanning y 0..800 with a 12pt band.
        assert_eq!(
            divider_rect(SplitOrientation::Horizontal, 0.0, 800.0, 500.0, 12.0),
            Rect::new(494.0, 0.0, 12.0, 800.0)
        );
        // A horizontal seam at y=400 spanning x 20..980 with an 8pt band.
        assert_eq!(
            divider_rect(SplitOrientation::Vertical, 20.0, 980.0, 400.0, 8.0),
            Rect::new(20.0, 396.0, 960.0, 8.0)
        );
    }

    #[test]
    fn a_degenerate_seam_produces_an_empty_rect() {
        let rect = divider_rect(SplitOrientation::Horizontal, 400.0, 400.0, 500.0, 12.0);
        assert_eq!(rect, Rect::new(494.0, 400.0, 12.0, 0.0));
        assert!(!rect.contains(crate::Point::new(500.0, 400.0)));
    }

    #[test]
    fn the_hot_zone_is_the_window_gap_but_never_thinner_than_the_floor() {
        let spec = SplitDividerPresentationSpec::default();
        // Default Container Padding is 6pt, so adjacent windows are 12pt apart.
        assert_eq!(seam_gap(6.0), 12.0);
        assert_eq!(
            divider_thickness(seam_gap(6.0), spec.min_hot_thickness),
            12.0
        );
        // Zero padding still leaves a reachable 8pt band.
        assert_eq!(seam_gap(0.0), 0.0);
        assert_eq!(divider_thickness(0.0, spec.min_hot_thickness), 8.0);
    }

    /// The rail is a hairline that does not grow with the window gap: Hover
    /// paints 1pt, Dragging 2pt, whatever the seam's padding.
    #[test]
    fn the_rail_is_a_hairline_in_every_state_whatever_the_gap() {
        let spec = SplitDividerPresentationSpec::default();
        assert_eq!(divider_line_thickness(SplitDividerState::Hover, spec), 1.0);
        assert_eq!(
            divider_line_thickness(SplitDividerState::Dragging, spec),
            2.0
        );
        assert_eq!(divider_line_thickness(SplitDividerState::Idle, spec), 1.0);
    }

    /// The grip pill stretches while the drag holds it and returns to its
    /// resting length otherwise.
    #[test]
    fn the_pill_stretches_only_while_dragging() {
        let spec = SplitDividerPresentationSpec::default();
        assert_eq!(divider_pill_length(SplitDividerState::Hover, spec), 36.0);
        assert_eq!(divider_pill_length(SplitDividerState::Dragging, spec), 48.0);
        assert_eq!(divider_pill_length(SplitDividerState::Idle, spec), 36.0);
    }

    /// The fade stops are symmetric and strictly increasing, as a gradient
    /// requires, with an opaque plateau across the middle 70% of the run.
    #[test]
    fn the_rail_fades_symmetrically_at_both_ends() {
        assert_eq!(RAIL_FADE_LOCATIONS, [0.0, 0.15, 0.85, 1.0]);
        assert!(RAIL_FADE_LOCATIONS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_pointer_inside_the_hot_zone_reveals_with_no_delay() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        assert_eq!(hover.state(), SplitDividerState::Idle);
        assert!(!hover.presents());

        hover.pointer_moved(true, now);
        assert_eq!(hover.state(), SplitDividerState::Hover);
        assert!(hover.presents());
    }

    #[test]
    fn leaving_the_hot_zone_hides_after_one_hundred_and_twenty_milliseconds() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        hover.pointer_moved(true, now);
        hover.pointer_moved(false, now);
        // The exit is debounced, not instant.
        assert_eq!(hover.state(), SplitDividerState::Hover);
        hover.advance(now + Duration::from_millis(119));
        assert_eq!(hover.state(), SplitDividerState::Hover);
        hover.advance(now + Duration::from_millis(120));
        assert_eq!(hover.state(), SplitDividerState::Idle);
    }

    #[test]
    fn re_entering_inside_the_exit_delay_cancels_the_hide() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        hover.pointer_moved(true, now);
        hover.pointer_moved(false, now);
        hover.pointer_moved(true, now + Duration::from_millis(60));
        hover.advance(now + Duration::from_millis(500));
        assert_eq!(hover.state(), SplitDividerState::Hover);
    }

    #[test]
    fn a_leave_while_idle_is_not_a_transition() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        hover.pointer_moved(false, now);
        hover.advance(now + Duration::from_secs(1));
        assert_eq!(hover.state(), SplitDividerState::Idle);
    }

    #[test]
    fn dragging_outranks_hover_and_hides_everything_on_release() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        hover.pointer_moved(true, now);
        hover.set_dragging(true);
        assert_eq!(hover.state(), SplitDividerState::Dragging);
        // Hover verdicts cannot pull a drag out of its state.
        hover.pointer_moved(false, now);
        hover.advance(now + Duration::from_secs(1));
        assert_eq!(hover.state(), SplitDividerState::Dragging);

        hover.set_dragging(false);
        assert_eq!(hover.state(), SplitDividerState::Idle);
        hover.pointer_moved(true, now);
        assert_eq!(hover.state(), SplitDividerState::Hover);
    }

    #[test]
    fn resetting_drops_every_pending_hide() {
        let now = Instant::now();
        let mut hover = SplitDividerHover::default();
        hover.pointer_moved(true, now);
        hover.pointer_moved(false, now);
        hover.reset();
        hover.advance(now + Duration::from_secs(1));
        assert_eq!(hover.state(), SplitDividerState::Idle);
    }
}
