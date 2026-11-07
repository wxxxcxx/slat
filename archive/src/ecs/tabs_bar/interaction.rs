//! Pure pointer state for one Column Tabs bar: hovered and pressed item.
//!
//! `BarStack` remains the one owner of the drawn cells and of hit testing. This
//! module stores only which item index the pointer is over and which one it is
//! pressing, then answers what a drawn cell should look like. It never decides
//! geometry, never touches `AppKit`, and never selects a column item: a press
//! becomes a click only when the release lands on the pressed cell, and the
//! click path still validates the plan generation.

use super::layout::BarStack;

/// What one drawn icon cell should be filled with.
///
/// The precedence is fixed: `Pressed` outranks `Hovered`, which outranks
/// `Active`. A pointer over the active item therefore shows the hover fill, and
/// a press on it shows the pressed fill, so the feedback for the pointer is
/// never hidden by the persistent active highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarCellState {
    /// No fill.
    Idle,
    /// The column's active item.
    Active,
    /// The icon under the pointer.
    Hovered,
    /// The icon the pointer is pressing.
    Pressed,
}

/// One bar's pointer state.
///
/// Two optional item indexes, both interpreted through the plan's own
/// [`BarStack`]. An index names a stack item, not a screen position, so it stays
/// meaningful while the bar is stationary; [`Self::reconcile`] drops it when the
/// stack no longer draws that item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BarInteraction {
    hovered: Option<usize>,
    pressed: Option<usize>,
}

impl BarInteraction {
    /// The item the pointer is over, if any.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn hovered(self) -> Option<usize> {
        self.hovered
    }

    /// The item the pointer is pressing, if any.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn pressed(self) -> Option<usize> {
        self.pressed
    }

    /// Records a pointer position on the bar's flow axis. Returns whether the
    /// hovered item changed, so the caller repaints only on a real change.
    pub(crate) fn pointer_moved(&mut self, stack: &BarStack, local: f64) -> bool {
        let hovered = stack.slot_at(local);
        if self.hovered == hovered {
            return false;
        }
        self.hovered = hovered;
        true
    }

    /// Records the pointer leaving the bar. A press is cancelled as well: a
    /// button released after leaving the bar is not a click on anything.
    pub(crate) fn pointer_exited(&mut self) -> bool {
        let changed = self.hovered.is_some() || self.pressed.is_some();
        self.hovered = None;
        self.pressed = None;
        changed
    }

    /// Records a mouse-down on the bar's flow axis. Returns whether anything
    /// changed, so the caller repaints only on a real change.
    pub(crate) fn pointer_pressed(&mut self, stack: &BarStack, local: f64) -> bool {
        let pressed = stack.slot_at(local);
        let changed = self.pressed != pressed || self.hovered != pressed;
        self.pressed = pressed;
        self.hovered = pressed;
        changed
    }

    /// Records a mouse-up, returning the item to click when the release landed
    /// on the pressed cell.
    ///
    /// A release on another cell, past the bar, or without a press first is a
    /// no-op for the click path. The hovered item follows the release, so the
    /// highlight is already correct before the next pointer move arrives.
    pub(crate) fn pointer_released(&mut self, stack: &BarStack, local: f64) -> Option<usize> {
        let released = stack.slot_at(local);
        let clicked = self.pressed.filter(|pressed| Some(*pressed) == released);
        self.pressed = None;
        self.hovered = released;
        clicked
    }

    /// Drops any hovered or pressed item the stack no longer draws.
    ///
    /// A new plan can remove items, and a scroll can move a cell out of the
    /// band. Either way the stored index is checked against the same visible
    /// slots drawing and hit testing read, so no highlight can outlive the cell
    /// it belongs to. An index that is still drawn is kept.
    pub(crate) fn reconcile(&mut self, stack: &BarStack) -> bool {
        let before = *self;
        self.hovered = self.hovered.filter(|index| stack.contains_visible(*index));
        self.pressed = self.pressed.filter(|index| stack.contains_visible(*index));
        *self != before
    }

    /// The fill one visible cell should use.
    #[must_use]
    pub(crate) fn cell_state(&self, index: usize, active: bool) -> BarCellState {
        if self.pressed == Some(index) {
            BarCellState::Pressed
        } else if self.hovered == Some(index) {
            BarCellState::Hovered
        } else if active {
            BarCellState::Active
        } else {
            BarCellState::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::tabs_bar::layout::{BarOrientation, BarRect};

    fn stack(count: usize, scroll: f64) -> BarStack {
        BarStack::new(
            BarRect::new(0.0, 0.0, 28.0, 400.0).local(),
            BarOrientation::Vertical,
            count,
            0.0,
            scroll,
        )
    }

    #[test]
    fn a_new_bar_has_no_pointer_state() {
        let interaction = BarInteraction::default();
        assert_eq!(interaction.hovered(), None);
        assert_eq!(interaction.pressed(), None);
        assert_eq!(interaction.cell_state(0, true), BarCellState::Active);
        assert_eq!(interaction.cell_state(0, false), BarCellState::Idle);
    }

    #[test]
    fn hover_follows_the_pointer_and_leaves_empty_bar_alone() {
        let bar = stack(3, 0.0);
        let mut interaction = BarInteraction::default();
        assert!(interaction.pointer_moved(&bar, 158.0));
        assert_eq!(interaction.hovered(), Some(0));
        assert_eq!(interaction.cell_state(0, false), BarCellState::Hovered);
        assert_eq!(interaction.cell_state(1, false), BarCellState::Idle);
        assert!(
            !interaction.pointer_moved(&bar, 160.0),
            "a move inside the same cell changes nothing"
        );
        assert!(interaction.pointer_moved(&bar, 186.0));
        assert_eq!(interaction.hovered(), Some(1));
        assert!(
            interaction.pointer_moved(&bar, 100.0),
            "the blank space above a centered group clears the hover"
        );
        assert_eq!(interaction.hovered(), None);
        assert!(!interaction.pointer_moved(&bar, 100.0));
    }

    #[test]
    fn pressed_outranks_hovered_and_hovered_outranks_active() {
        let bar = stack(3, 0.0);
        let mut interaction = BarInteraction::default();
        interaction.pointer_moved(&bar, 158.0);
        assert_eq!(
            interaction.cell_state(0, true),
            BarCellState::Hovered,
            "hover is visible on the active item too"
        );
        interaction.pointer_pressed(&bar, 158.0);
        assert_eq!(interaction.cell_state(0, true), BarCellState::Pressed);
        assert_eq!(
            interaction.cell_state(1, true),
            BarCellState::Active,
            "another active item keeps its own fill"
        );
        assert_eq!(interaction.cell_state(2, false), BarCellState::Idle);
    }

    #[test]
    fn a_release_on_the_pressed_cell_clicks_and_a_release_elsewhere_does_not() {
        let bar = stack(3, 0.0);
        let mut interaction = BarInteraction::default();
        assert_eq!(
            interaction.pointer_released(&bar, 158.0),
            None,
            "a release without a press on the bar is not a click"
        );

        interaction.pointer_pressed(&bar, 186.0);
        assert_eq!(interaction.pressed(), Some(1));
        assert_eq!(interaction.pointer_released(&bar, 186.0), Some(1));
        assert_eq!(interaction.pressed(), None, "the press is consumed");
        assert_eq!(interaction.hovered(), Some(1));

        interaction.pointer_pressed(&bar, 158.0);
        assert_eq!(
            interaction.pointer_released(&bar, 214.0),
            None,
            "releasing on another icon is not a click"
        );
        assert_eq!(interaction.hovered(), Some(2), "hover follows the release");

        interaction.pointer_pressed(&bar, 158.0);
        assert_eq!(
            interaction.pointer_released(&bar, 10.0),
            None,
            "releasing on empty bar is not a click"
        );
        assert_eq!(interaction.hovered(), None);
        assert_eq!(interaction.pressed(), None);
    }

    #[test]
    fn leaving_the_bar_cancels_a_press_and_the_hover() {
        let bar = stack(3, 0.0);
        let mut interaction = BarInteraction::default();
        interaction.pointer_pressed(&bar, 158.0);
        assert!(interaction.pointer_exited());
        assert_eq!(interaction.pressed(), None);
        assert_eq!(interaction.hovered(), None);
        assert!(
            !interaction.pointer_exited(),
            "leaving twice changes nothing"
        );
        assert_eq!(
            interaction.pointer_released(&bar, 158.0),
            None,
            "a button released after leaving cannot click"
        );
    }

    #[test]
    fn a_plan_or_scroll_that_hides_an_item_drops_its_state() {
        let mut interaction = BarInteraction::default();
        let full = stack(20, 0.0);
        interaction.pointer_pressed(&full, 5.0);
        assert_eq!(interaction.hovered(), Some(0));
        interaction.pointer_moved(&full, 30.0);
        assert_eq!(interaction.hovered(), Some(1));
        assert!(
            !interaction.reconcile(&full),
            "the same plan keeps a visible item's state"
        );
        assert_eq!(interaction.hovered(), Some(1));

        // Scroll the band until item 1 is above the visible area: item 0 is no
        // longer drawn either, so both states are dropped.
        let scrolled = stack(20, 100.0);
        assert!(!scrolled.contains_visible(0));
        assert!(!scrolled.contains_visible(1));
        assert!(interaction.reconcile(&scrolled));
        assert_eq!(interaction.pressed(), None);
        assert_eq!(interaction.hovered(), None);

        // A plan with fewer items drops an index beyond the new count.
        let mut interaction = BarInteraction::default();
        interaction.pointer_moved(&stack(3, 0.0), 214.0);
        assert_eq!(interaction.hovered(), Some(2));
        assert!(interaction.reconcile(&stack(2, 0.0)));
        assert_eq!(interaction.hovered(), None);
    }

    #[test]
    fn a_pressed_item_that_stays_drawn_survives_a_reconcile() {
        let bar = stack(3, 0.0);
        let mut interaction = BarInteraction::default();
        interaction.pointer_pressed(&bar, 186.0);
        assert!(!interaction.reconcile(&bar));
        assert_eq!(interaction.pressed(), Some(1));
        assert_eq!(
            interaction.pointer_released(&bar, 186.0),
            Some(1),
            "a republish during the press does not swallow the click"
        );
    }
}
