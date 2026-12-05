use super::SplitDividerPresenter;
use crate::engine_host::hover::present::HandleFrameReading;
use spool_domain::{
    NodeId, Point, Rect, SPLIT_DIVIDER_EXIT_DELAY, SpaceId, SplitDividerState,
    SplitHandlePlacement, SplitOrientation, Window, WindowId, WindowLayer,
};
use std::time::{Duration, Instant};

/// The Space every fixture divider belongs to.
const SPACE: SpaceId = SpaceId(7);

/// The hot zone of a vertical seam at x = 500: 12pt wide, 750pt tall.
fn placement() -> SplitHandlePlacement {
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

/// A readable or unreadable window stack, standing in for the desktop port.
struct Stack {
    windows: Vec<Window>,
    unreadable: bool,
}

impl Stack {
    fn readable(windows: Vec<Window>) -> Self {
        Self {
            windows,
            unreadable: false,
        }
    }

    fn unreadable() -> Self {
        Self {
            windows: Vec::new(),
            unreadable: true,
        }
    }
}

impl HandleFrameReading for Stack {
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, spool_domain::ReadError> {
        if self.unreadable {
            return Err(spool_domain::ReadError::Unavailable("synthetic".into()));
        }
        Ok(self.windows.clone())
    }

    fn handle_pointer_location(&self) -> Result<Point, spool_domain::ReadError> {
        Ok(Point::new(0.0, 0.0))
    }
}

fn occluder(rect: Rect, layer: WindowLayer, foreign: bool) -> Window {
    Window {
        id: WindowId(9),
        pid: spool_domain::ProcessId(if foreign { 9 } else { 999 }),
        app_name: None,
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(rect),
    }
}

/// A point strictly inside the left half of the hot zone.
fn left_half_point() -> Point {
    let handle = placement().handle_rect;
    Point::new(
        handle.origin.x + handle.size.width / 4.0,
        handle.origin.y + handle.size.height / 2.0,
    )
}

/// A point strictly inside the right half of the hot zone.
fn right_half_point() -> Point {
    let handle = placement().handle_rect;
    Point::new(
        handle.origin.x + handle.size.width * 0.75,
        handle.origin.y + handle.size.height / 2.0,
    )
}

#[test]
fn a_visible_pixel_hovers_immediately_and_a_covered_one_never_does() {
    let placements = [placement()];
    let now = Instant::now();
    let mut presenter = SplitDividerPresenter::default();
    let stack = Stack::readable(Vec::new());

    let update = presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    assert!(update.changed, "the enter is immediate");
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "an un-occluded pixel reveals on the same event"
    );

    // A foreign floating panel covering the whole hot zone really occludes.
    let covered = Stack::readable(vec![occluder(
        Rect::new(0.0, 0.0, 10_000.0, 10_000.0),
        WindowLayer::Floating,
        true,
    )]);
    presenter.mark_diff_dirty();
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &covered, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "a fully covered hot zone stays Idle"
    );
    assert!(
        !presenter.reveals_at(&placements[0], left_half_point()),
        "a covered pixel may not take the cursor or a press"
    );
}

#[test]
fn a_partially_covered_divider_reveals_only_on_its_visible_segment() {
    let placements = [placement()];
    let now = Instant::now();
    let handle = placements[0].handle_rect;
    let right_half = Rect::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y,
        handle.size.width / 2.0,
        handle.size.height,
    );
    let stack = Stack::readable(vec![occluder(right_half, WindowLayer::Normal, true)]);
    let mut presenter = SplitDividerPresenter::default();

    presenter.pointer_moved(SPACE, right_half_point(), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "the covered segment never reveals"
    );
    assert!(!presenter.reveals_at(&placements[0], right_half_point()));

    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "one un-covered segment is enough"
    );
    assert!(presenter.reveals_at(&placements[0], left_half_point()));
}

#[test]
fn the_exit_waits_for_the_delay_and_a_recompute_re_judges_the_last_point() {
    let placements = [placement()];
    let start = Instant::now();
    let stack = Stack::readable(Vec::new());
    let mut presenter = SplitDividerPresenter::default();

    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, start);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover
    );

    // Leaving only starts the exit clock.
    presenter.pointer_moved(SPACE, Point::new(100.0, 100.0), &placements, &stack, start);
    presenter.tick(
        SPACE,
        Some(&placements),
        None,
        &stack,
        start + Duration::from_millis(119),
    );
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "119ms after leaving the divider still shows"
    );
    presenter.tick(
        SPACE,
        Some(&placements),
        None,
        &stack,
        start + SPLIT_DIVIDER_EXIT_DELAY,
    );
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "at the delay boundary the divider hides"
    );

    // Re-entering cancels a running hide.
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, start);
    presenter.pointer_moved(SPACE, Point::new(100.0, 100.0), &placements, &stack, start);
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, start);
    presenter.tick(
        SPACE,
        Some(&placements),
        None,
        &stack,
        start + SPLIT_DIVIDER_EXIT_DELAY,
    );
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "re-entering inside the exit delay cancels the hide"
    );

    // A window sliding over the resting pointer re-judges without motion.
    let covered = Stack::readable(vec![occluder(
        Rect::new(0.0, 0.0, 10_000.0, 10_000.0),
        WindowLayer::Normal,
        true,
    )]);
    presenter.mark_diff_dirty();
    let update = presenter.tick(SPACE, Some(&placements), None, &covered, start);
    assert!(update.changed, "the verdict flipped");
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "the last point is judged against the new stack"
    );
}

#[test]
fn a_drag_outranks_hover_until_the_release_re_judges() {
    let placements = [placement()];
    let now = Instant::now();
    let stack = Stack::readable(Vec::new());
    let mut presenter = SplitDividerPresenter::default();

    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    assert!(presenter.set_dragging(&placements[0], true));
    presenter.pointer_moved(SPACE, Point::new(100.0, 100.0), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Dragging,
        "the pointer leaving the seam cannot end a drag"
    );

    assert!(presenter.set_dragging(&placements[0], false));
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "the release drops to Idle"
    );
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "a release on the seam re-hovers on the next verdict"
    );
}

#[test]
fn an_unreadable_stack_fails_closed_and_reports_one_episode() {
    let placements = [placement()];
    let now = Instant::now();
    let readable = Stack::readable(Vec::new());
    let mut presenter = SplitDividerPresenter::default();
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &readable, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover
    );

    let blind = Stack::unreadable();
    presenter.mark_diff_dirty();
    let first = presenter.pointer_moved(SPACE, left_half_point(), &placements, &blind, now);
    assert!(first.unreadable_episode_started, "the outage reports once");
    assert!(
        first.changed,
        "the reveal clears without waiting out the delay"
    );
    assert_eq!(presenter.state_for(&placements[0]), SplitDividerState::Idle);
    assert!(
        !presenter.reveals_at(&placements[0], left_half_point()),
        "no cursor and no press while the stack is unreadable"
    );

    presenter.mark_diff_dirty();
    let again = presenter.pointer_moved(SPACE, left_half_point(), &placements, &blind, now);
    assert!(
        !again.unreadable_episode_started,
        "the same episode reports once"
    );

    // A later successful read restores the verdict ability.
    presenter.mark_diff_dirty();
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &readable, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover
    );
}

#[test]
fn a_vanished_divider_drops_its_verdict_and_reset_keeps_nothing() {
    let placements = [placement()];
    let now = Instant::now();
    let stack = Stack::readable(Vec::new());
    let mut presenter = SplitDividerPresenter::default();

    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    presenter.tick(SPACE, Some(&[]), None, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "a divider that left the placement list carries no verdict"
    );

    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    presenter.reset();
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "a Space switch carries nothing over"
    );
}

#[test]
fn a_space_switch_drops_the_previous_spaces_verdicts() {
    let placements = [placement()];
    let now = Instant::now();
    let stack = Stack::readable(Vec::new());
    let mut presenter = SplitDividerPresenter::default();
    presenter.pointer_moved(SPACE, left_half_point(), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "the pointer is on the divider of its own Space"
    );

    // The next Space has a divider with the same `(split, index)` key: a
    // carried verdict would paint it although the pointer never visited it.
    let other = SpaceId(8);
    let update = presenter.tick(other, Some(&placements), None, &stack, now);
    assert!(
        update.changed,
        "the dropped verdict asks the caller to re-present"
    );
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Idle,
        "the new Space starts with no verdict"
    );
    assert!(
        !presenter.needs_placements(),
        "no judged point carries over"
    );
}

/// A Split Handle drag moves the seam before the tiled windows are written
/// (ADR-0044 §6): the not-yet-resized Normal rectangles sit over the new seam.
/// The drag's line must survive their stale geometry, while a floating window
/// keeps clipping it.
#[test]
fn a_dragging_divider_ignores_the_unwritten_tiled_windows_but_not_floating_ones() {
    let placements = [placement()];
    let now = Instant::now();
    let handle = placements[0].handle_rect;
    // Everything left of the seam's midline is the stale left tiled window; a
    // foreign floating panel sits inside the region the seam moves into.
    let stale_tiled = Rect::new(
        0.0,
        0.0,
        handle.origin.x + handle.size.width / 2.0,
        10_000.0,
    );
    let floating = Rect::new(handle.origin.x - 40.0, 0.0, 4.0, 10_000.0);
    let stack = Stack::readable(vec![
        occluder(stale_tiled, WindowLayer::Normal, false),
        occluder(floating, WindowLayer::Floating, true),
    ]);
    let mut presenter = SplitDividerPresenter::default();
    presenter.pointer_moved(SPACE, right_half_point(), &placements, &stack, now);
    assert_eq!(
        presenter.state_for(&placements[0]),
        SplitDividerState::Hover,
        "the seam's own gap is uncovered at hover time"
    );

    presenter.set_dragging(&placements[0], true);
    // The drag moved the seam 46pt left, into the stale left window.
    let mut dragged = placements[0].clone();
    dragged.handle_rect = Rect::new(
        handle.origin.x - 46.0,
        handle.origin.y,
        handle.size.width,
        handle.size.height,
    );
    assert_eq!(
        presenter.state_for(&dragged),
        SplitDividerState::Dragging,
        "the drag owns the painted state"
    );
    let visible = presenter.visible_rects_for(&dragged);
    assert_eq!(
        visible,
        vec![
            Rect::new(
                handle.origin.x - 46.0,
                handle.origin.y,
                6.0,
                handle.size.height
            ),
            Rect::new(
                handle.origin.x - 36.0,
                handle.origin.y,
                2.0,
                handle.size.height
            ),
        ],
        "the stale tiled window subtracts nothing; the floating panel still clips"
    );
    assert!(
        !visible.is_empty(),
        "the dragged line keeps a strip instead of vanishing mid-gesture"
    );

    // A floating panel that starts covering the dragged seam repaints the line
    // without dropping the highlight the pointer holds.
    let clipped = Stack::readable(vec![
        occluder(stale_tiled, WindowLayer::Normal, false),
        occluder(
            Rect::new(0.0, 0.0, 10_000.0, 10_000.0),
            WindowLayer::Floating,
            true,
        ),
    ]);
    presenter.mark_diff_dirty();
    let update = presenter.tick(
        SPACE,
        Some(std::slice::from_ref(&dragged)),
        None,
        &clipped,
        now,
    );
    assert!(update.changed, "the clip change asks for a repaint");
    assert_eq!(
        presenter.state_for(&dragged),
        SplitDividerState::Dragging,
        "a stack fact never drops the drag's own state"
    );
    assert!(
        presenter.visible_rects_for(&dragged).is_empty(),
        "the foreign floating panel still hides the dragged line"
    );
}
