//! Split Divider hover behavior tests over the real OverlayReveal state
//! machine. These preserve the identities of the retired `SplitDividerHover`
//! tests without reintroducing that unused type.

use super::divider::key_of;
use super::read::HandleFrameReading;
use super::reveal::OverlayReveal;
use super::{Gesture, RevealChange, RevealContext, RevealUpdate};
use slat_core::SplitOrientation;
use slat_platform_api::legacy::{
    NodeId, Point, ReadError, Rect, SpaceId, SplitDividerState, SplitHandlePlacement, Window,
};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

const SPACE: SpaceId = SpaceId(7);

fn divider_placement() -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(3),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: Rect::new(494.0, 25.0, 12.0, 750.0),
        parent_rect: Rect::new(0.0, 25.0, 1000.0, 750.0),
        available_length: 1000.0,
        state: SplitDividerState::Idle,
        seam_gap: 12.0,
        visible_rects: Vec::new(),
    }
}

fn handle_point() -> Point {
    Point::new(440.0, 105.0)
}

fn seam_point() -> Point {
    Point::new(500.0, 400.0)
}

struct Stack {
    windows: RefCell<Vec<Window>>,
    pointer: Cell<Point>,
    reads: Cell<usize>,
}

impl Stack {
    fn readable(windows: Vec<Window>) -> Self {
        Self {
            windows: RefCell::new(windows),
            pointer: Cell::new(Point::new(900.0, 900.0)),
            reads: Cell::new(0),
        }
    }

    fn set_pointer(&self, point: Point) {
        self.pointer.set(point);
    }
}

impl HandleFrameReading for Stack {
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        self.reads.set(self.reads.get() + 1);
        Ok(self.windows.borrow().clone())
    }

    fn handle_pointer_location(&self) -> Result<Point, ReadError> {
        Ok(self.pointer.get())
    }
}

fn pointer(
    reveal: &mut OverlayReveal,
    stack: &Stack,
    gesture: Gesture,
    dividers: &mut [SplitHandlePlacement],
    point: Point,
    now: Instant,
) -> RevealUpdate {
    stack.set_pointer(point);
    reveal.pointer_moved(
        RevealContext {
            space: SPACE,
            gesture,
            slot: None,
            dividers: Some(dividers),
        },
        point,
        stack,
        now,
    )
}

fn advance(
    reveal: &mut OverlayReveal,
    stack: &Stack,
    gesture: Gesture,
    dividers: &mut [SplitHandlePlacement],
    now: Instant,
) -> RevealUpdate {
    reveal.advance(
        RevealContext {
            space: SPACE,
            gesture,
            slot: None,
            dividers: Some(dividers),
        },
        stack,
        now,
    )
}

#[test]
fn a_pointer_inside_the_hot_zone_reveals_with_no_delay() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let now = Instant::now();
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);

    let update = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    assert_eq!(update.divider, RevealChange::Present);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
}

#[test]
fn leaving_the_hot_zone_hides_after_one_hundred_and_twenty_milliseconds() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let now = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
    advance(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        now + Duration::from_millis(119),
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
    advance(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        now + Duration::from_millis(120),
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
}

#[test]
fn re_entering_inside_the_exit_delay_cancels_the_hide() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let now = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now + Duration::from_millis(60),
    );
    advance(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        now + Duration::from_millis(500),
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
}

#[test]
fn a_leave_while_idle_is_not_a_transition() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let now = Instant::now();
    let update = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    assert_eq!(update.divider, RevealChange::Unchanged);
    advance(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        now + Duration::from_secs(1),
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
}

#[test]
fn dragging_outranks_hover_and_hides_everything_on_release() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let key = key_of(&divider_placement());
    let now = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Dragging
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    advance(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        dividers.as_mut_slice(),
        now + Duration::from_secs(1),
    );
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Dragging
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
}

#[test]
fn resetting_drops_every_pending_hide() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let now = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        seam_point(),
        now,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        handle_point(),
        now,
    );
    reveal.reset_context();
    advance(
        &mut reveal,
        &stack,
        Gesture::None,
        dividers.as_mut_slice(),
        now + Duration::from_secs(1),
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
}
