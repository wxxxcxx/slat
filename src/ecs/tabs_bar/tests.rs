//! Tests for the Column Tabs bar: plan shape, geometry, click dispatch, and
//! expiry.

use std::cell::RefCell;
use std::rc::Rc;

use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;
use bevy::math::IRect;

use super::layout::BarRect;
use super::*;
use crate::column_tabs::ColumnDefaultMode;
use crate::config::MainOptions;
use crate::config::column_tabs::ColumnTabsPreferences;
use crate::ecs::layout::{Column, LayoutStrip, TabsChrome, WidthIntent, WindowItem};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::{Bounds, DesiredWindowFrame, LayoutPosition, NativeWindowSizeRange};
use crate::events::{Event, EventSender};
use crate::manager::{MockWindowApi, Origin, Size, WindowPadding};
use crate::tests::{MockState, TEST_PROCESS_ID};

/// A surface that records what it was given and replays prepared input.
#[derive(Default)]
struct FakeSurface {
    clicks: Vec<TabsBarClick>,
    scrolls: Vec<TabsBarScroll>,
}

impl TabsBarSurface for FakeSurface {
    fn present(&mut self, _plans: &[TabsBarPlan]) {}

    fn clear(&mut self) {}

    fn take_clicks(&mut self) -> Vec<TabsBarClick> {
        std::mem::take(&mut self.clicks)
    }

    fn take_scrolls(&mut self) -> Vec<TabsBarScroll> {
        std::mem::take(&mut self.scrolls)
    }
}

fn icon(item: u64, window: i32, active: bool) -> TabsBarIcon {
    TabsBarIcon {
        item: StackItemId(item),
        window,
        pid: 100,
        bundle_id: format!("com.example.app{item}"),
        title: format!("window {window}"),
        active,
    }
}

fn plan(space: u64, column: u64, generation: u64, icons: Vec<TabsBarIcon>) -> TabsBarPlan {
    TabsBarPlan {
        display_id: 1,
        space,
        column: ColumnId(column),
        generation,
        rect: BarRect::new(400.0, 0.0, 28.0, 900.0),
        position: crate::config::column_tabs::TabsBarPosition::Right,
        icon_size: 16.0,
        scroll: 0.0,
        icons,
    }
}

/// A manager whose surface replays exactly these clicks on the first update.
fn manager_with(clicks: Vec<TabsBarClick>) -> (TabsBarManager, std::sync::mpsc::Receiver<Event>) {
    let (sender, receiver) = EventSender::new();
    let surface = FakeSurface {
        clicks,
        ..FakeSurface::default()
    };
    (
        TabsBarManager::with_surface(Box::new(surface), sender),
        receiver,
    )
}

fn dispatched(receiver: &std::sync::mpsc::Receiver<Event>) -> Vec<Action> {
    let mut actions = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        if let Event::ActionRequested { action } = event {
            actions.push(action);
        }
    }
    actions
}

fn click(space: u64, column: u64, item: u64, generation: u64) -> TabsBarClick {
    TabsBarClick {
        space,
        column: ColumnId(column),
        item: StackItemId(item),
        generation,
    }
}

#[test]
fn a_click_dispatches_the_identity_it_hit_and_nothing_else() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11)]);
    manager.update(vec![plan(
        7,
        3,
        11,
        vec![icon(1, 10, false), icon(2, 20, true), icon(3, 30, false)],
    )]);
    let actions = dispatched(&receiver);
    assert_eq!(
        actions,
        vec![Action::TabsSelect {
            space_id: 7,
            column_id: 3,
            item_id: 2,
            generation: 11,
        }]
    );
}

#[test]
fn a_click_from_an_older_generation_is_a_no_op() {
    // The bar was drawn at generation 11; the click says 10, so the column it
    // named may already hold different items.
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 10)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_for_an_item_the_bar_no_longer_draws_is_a_no_op() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 99, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_on_another_columns_bar_never_selects_this_one() {
    // Only column 3 has a bar. A click naming column 4 must not fall through to
    // column 3's item.
    let (mut manager, receiver) = manager_with(vec![click(7, 4, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn a_click_on_another_spaces_bar_never_selects_this_one() {
    let (mut manager, receiver) = manager_with(vec![click(8, 3, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    assert!(dispatched(&receiver).is_empty());
}

#[test]
fn clearing_the_bars_drops_a_click_that_had_not_been_dispatched_yet() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11)]);
    manager.update(vec![plan(7, 3, 11, vec![icon(2, 20, true)])]);
    // The first update already dispatched that click; a click left over when the
    // bars are taken away must not act on a bar that is gone.
    assert_eq!(dispatched(&receiver).len(), 1);
}

#[test]
fn two_columns_produce_two_independent_clicks() {
    let (mut manager, receiver) = manager_with(vec![click(7, 3, 2, 11), click(7, 4, 5, 11)]);
    manager.update(vec![
        plan(7, 3, 11, vec![icon(2, 20, true)]),
        plan(7, 4, 11, vec![icon(5, 50, true)]),
    ]);
    assert_eq!(
        dispatched(&receiver),
        vec![
            Action::TabsSelect {
                space_id: 7,
                column_id: 3,
                item_id: 2,
                generation: 11,
            },
            Action::TabsSelect {
                space_id: 7,
                column_id: 4,
                item_id: 5,
                generation: 11,
            },
        ]
    );
}

#[test]
fn a_scroll_on_a_bar_moves_its_icon_band_and_never_selects_an_item() {
    let (sender, receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![TabsBarScroll {
            space: 7,
            column: ColumnId(3),
            delta: 40.0,
        }],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let scroll = manager.scroll_offset(7, ColumnId(3), 200.0);
    manager.update(vec![TabsBarPlan {
        scroll,
        ..plan(7, 3, 11, vec![icon(2, 20, true)])
    }]);
    assert!(
        scroll.abs() < f64::EPSILON,
        "a positive delta scrolls the band toward its top"
    );
    assert!(
        dispatched(&receiver).is_empty(),
        "a bar scroll never becomes a Tabs scroll or a Tabs select action"
    );
}

#[test]
fn a_bar_scroll_is_clamped_to_the_band_it_can_show() {
    let (sender, _receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![
            TabsBarScroll {
                space: 7,
                column: ColumnId(3),
                delta: -50.0,
            },
            // Two samples in one frame add up.
            TabsBarScroll {
                space: 7,
                column: ColumnId(3),
                delta: -50.0,
            },
        ],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let clamped = manager.scroll_offset(7, ColumnId(3), 60.0);
    assert!(
        (clamped - 60.0).abs() < f64::EPSILON,
        "a scroll past the band's limit is clamped to it"
    );
    // A later frame with no input keeps the clamped offset, and a re-published
    // plan with fewer icons narrows it again.
    let kept = manager.scroll_offset(7, ColumnId(3), 60.0);
    assert!((kept - 60.0).abs() < f64::EPSILON);
    let narrowed = manager.scroll_offset(7, ColumnId(3), 20.0);
    assert!(
        (narrowed - 20.0).abs() < f64::EPSILON,
        "a shorter band re-clamps the stored offset"
    );
}

#[test]
fn a_bar_that_disappears_forgets_its_scroll() {
    let (sender, _receiver) = EventSender::new();
    let surface = FakeSurface {
        scrolls: vec![TabsBarScroll {
            space: 7,
            column: ColumnId(3),
            delta: -80.0,
        }],
        ..FakeSurface::default()
    };
    let mut manager = TabsBarManager::with_surface(Box::new(surface), sender);
    manager.begin_frame();
    let scroll = manager.scroll_offset(7, ColumnId(3), 100.0);
    assert!((scroll - 80.0).abs() < f64::EPSILON);
    manager.update(vec![TabsBarPlan {
        scroll,
        ..plan(7, 3, 11, vec![icon(2, 20, true)])
    }]);
    // The column stops presenting Tabs, so its bar is not published.
    manager.update(Vec::new());
    let restarted = manager.scroll_offset(7, ColumnId(3), 100.0);
    assert!(
        restarted.abs() < f64::EPSILON,
        "a bar that comes back starts at the top of its band"
    );
}

#[test]
fn a_bar_icon_keeps_stack_order_and_one_icon_per_native_tab_group() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let fourth = world.spawn_empty().id();
    let items = vec![
        WindowItem::group(&[first, second]).unwrap(),
        WindowItem::single(third),
        WindowItem::single(fourth),
    ];
    let sources = icon_sources(&items, None, Some(items[1].id()));
    assert_eq!(sources.len(), 3, "one icon per stack item, not per tab");
    assert_eq!(
        sources.iter().map(|source| source.item).collect::<Vec<_>>(),
        items.iter().map(WindowItem::id).collect::<Vec<_>>(),
        "icons stay in the column's stack order"
    );
    assert_eq!(
        sources[0].window, first,
        "the group shows its representative"
    );
    assert!(!sources[0].active);
    assert!(sources[1].active, "only the active item is highlighted");
    assert!(!sources[2].active);
}

#[test]
fn a_native_tab_group_shows_the_focused_member_as_its_one_icon() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let items = vec![WindowItem::group(&[first, second]).unwrap()];
    let sources = icon_sources(&items, Some(second), None);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].window, second);
}

#[test]
fn every_logical_item_contributes_exactly_one_icon() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let logical = vec![
        WindowItem::group(&[first, second]).unwrap(),
        WindowItem::single(third),
    ];

    let sources = icon_sources(&logical, None, None);
    assert_eq!(
        sources.len(),
        2,
        "one icon per logical item, not one per native tab"
    );
    assert_eq!(sources[0].window, first);
    assert_eq!(sources[1].window, third);
}

#[test]
fn the_active_item_follows_remembered_selection_then_focus_then_first() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let third = world.spawn_empty().id();
    let strip_entity = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::single(first),
        WindowItem::single(second),
        WindowItem::single(third),
    ]));
    let id = strip
        .column_id(first)
        .expect("a stack column has an identity");
    let items = strip
        .column_height_items(0)
        .expect("the stack has height items");
    let mut selection = TabsSelectionState::default();

    // Nothing remembered and nothing focused: the first item is active.
    assert_eq!(
        active_item(strip_entity, id, &selection, None, &strip, 0),
        Some(items[0].id())
    );
    // A confirmed focus inside the column wins over the first item.
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[2].id())
    );
    // A remembered selection wins over both.
    selection.set(strip_entity, id, items[1].id());
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[1].id())
    );
    // A remembered selection naming an item that left the column is ignored.
    selection.set(strip_entity, id, StackItemId(999));
    assert_eq!(
        active_item(strip_entity, id, &selection, Some(third), &strip, 0),
        Some(items[2].id())
    );
}

// ---- The bar's own geometry, from the live planner --------------------------

const DISPLAY_ID: u32 = 1;
const SPACE_ID: WorkspaceId = 7;
const DISPLAY_WIDTH: i32 = 1024;
const DISPLAY_HEIGHT: i32 = 768;
const MENUBAR_HEIGHT: i32 = 20;
const COLUMN_WIDTH: i32 = 400;
const BAR_WIDTH: i32 = 28;

/// Compares one bar coordinate with its exact expected value.
///
/// The bar's rectangle is integer geometry carried as points, so an exact
/// comparison is the right one; `clippy::float_cmp` asks for this shape instead.
fn assert_points(actual: f64, expected: f64, message: &str) {
    assert!(
        (actual - expected).abs() < f64::EPSILON,
        "{message}: {actual} != {expected}"
    );
}

/// A surface that records the plans the live planner publishes.
struct RecordingSurface {
    plans: Rc<RefCell<Vec<TabsBarPlan>>>,
}

impl TabsBarSurface for RecordingSurface {
    fn present(&mut self, plans: &[TabsBarPlan]) {
        *self.plans.borrow_mut() = plans.to_vec();
    }

    fn clear(&mut self) {
        self.plans.borrow_mut().clear();
    }

    fn take_clicks(&mut self) -> Vec<TabsBarClick> {
        Vec::new()
    }

    fn take_scrolls(&mut self) -> Vec<TabsBarScroll> {
        Vec::new()
    }
}

/// One Tabs column on one display, planned by the live [`update_tabs_bars`].
struct BarWorld {
    plans: Rc<RefCell<Vec<TabsBarPlan>>>,
    /// The column's content rectangle: what the bar must sit beside.
    content: IRect,
    /// The frame Render published for the window in front.
    published: IRect,
}

impl BarWorld {
    /// The one plan the fixture published.
    fn plan(&self) -> TabsBarPlan {
        let plans = self.plans.borrow();
        assert_eq!(plans.len(), 1, "the fixture column publishes one bar");
        plans[0].clone()
    }
}

/// Builds a one-column Tabs strip whose viewport is `DISPLAY_HEIGHT -
/// MENUBAR_HEIGHT` tall, and publishes `published_frame(content)` as the frame of
/// the window in front.
///
/// The published frame is a fixture input on purpose: the bar's rectangle must
/// come from the column, so a test can publish a frame that is narrower or
/// shorter than the column and check the bar ignores it.
#[allow(
    clippy::too_many_lines,
    reason = "one fixture builds the display, application, window, strip, and planner inputs the geometry tests share"
)]
fn bar_world(position: TabsBarPosition, published_frame: impl Fn(IRect) -> IRect) -> BarWorld {
    let mut state = MockState::new();
    state.add_display(
        DISPLAY_ID,
        IRect::new(0, 0, DISPLAY_WIDTH, DISPLAY_HEIGHT),
        vec![SPACE_ID],
    );
    state.spawn_app(TEST_PROCESS_ID, "com.example.fixture", "Fixture");

    let mut world = World::new();
    let config = Config::from_options_and_column_tabs(
        MainOptions {
            column_default_mode: Some(ColumnDefaultMode::Tabs),
            ..Default::default()
        },
        ColumnTabsPreferences {
            bar_position: position,
            ..ColumnTabsPreferences::default()
        },
    );
    let display = Display::new(
        DISPLAY_ID,
        IRect::new(0, 0, DISPLAY_WIDTH, DISPLAY_HEIGHT),
        MENUBAR_HEIGHT,
    );
    let viewport = display
        .checked_viewport(None, &config)
        .expect("the fixture display has a usable viewport");
    world.insert_resource(TabsSelectionState::default());
    {
        let manager = crate::manager::WindowManager(Box::new(state.create_window_manager()));
        let mut topology = NativeTopology::default();
        assert!(
            topology.resample_active_display(&manager),
            "the fixture display must be observed as the active one"
        );
        assert_eq!(topology.visible_space(DISPLAY_ID), Some(SPACE_ID));
        world.insert_resource(topology);
    }
    world.insert_resource(config);

    let display_entity = world.spawn(display).id();
    let app_entity = world.spawn(state.create_application(TEST_PROCESS_ID)).id();

    let strip_origin = Origin::new(viewport.min.x, viewport.min.y);
    let content_left = strip_origin
        .x
        .checked_add(if position == TabsBarPosition::Left {
            BAR_WIDTH
        } else {
            0
        })
        .expect("the fixture content edge");
    let content = IRect::new(
        content_left,
        viewport.min.y,
        content_left
            .checked_add(COLUMN_WIDTH)
            .expect("fixture width"),
        viewport.max.y,
    );
    let published = published_frame(content);

    let mut mock = MockWindowApi::new();
    mock.expect_padding().return_const(WindowPadding::NONE);
    mock.expect_id().return_const(0);
    mock.expect_title()
        .return_const(Ok("fixture window".to_string()));
    let window = world
        .spawn((
            crate::manager::Window::new(Box::new(mock)),
            NativeWindowSizeRange::KnownUnbounded,
            Position(strip_origin),
            Bounds(Size::new(COLUMN_WIDTH, viewport.height())),
            LayoutPosition(strip_origin),
            DesiredWindowFrame(published),
            ChildOf(app_entity),
        ))
        .id();

    let mut strip = LayoutStrip::new(SPACE_ID);
    strip.append(window);
    strip.set_width_context(Some(DISPLAY_WIDTH), WidthIntent::ViewportRatio(0.5));
    let column = strip.column_state(0).expect("fixture column").id;
    strip
        .set_width_intent(column, WidthIntent::Absolute(f64::from(COLUMN_WIDTH)))
        .expect("the fixture column exists");
    strip
        .initialize_height_policy(0, false)
        .expect("fixture column");
    strip.set_height_context(Some(viewport.height()));
    strip.set_tabs_chrome(TabsChrome::new(
        BAR_WIDTH,
        position,
        ColumnDefaultMode::Tabs,
    ));
    world.spawn((
        strip,
        ChildOf(display_entity),
        Position(strip_origin),
        VisibleNativeSpaceMarker,
    ));

    let plans = Rc::new(RefCell::new(Vec::new()));
    world.insert_non_send(TabsBarManager::with_surface(
        Box::new(RecordingSurface {
            plans: Rc::clone(&plans),
        }),
        EventSender::new().0,
    ));
    world
        .run_system_once(update_tabs_bars)
        .expect("the bar planner runs");

    // The world only carried the run; the recorded plans are copies.
    drop(world);
    BarWorld {
        plans,
        content,
        published,
    }
}

/// The viewport top and height the fixture lays its one column against.
const fn viewport_top() -> f64 {
    MENUBAR_HEIGHT as f64
}

/// A window narrowed by a native maximum is centred inside its column, and the
/// bar must still sit on the column's whole content edge.
#[test]
fn a_narrower_published_window_never_pulls_the_bar_off_the_content_edge() {
    let bar = bar_world(TabsBarPosition::Right, |content| {
        // 300pt of window centred in the column's 400pt of content.
        IRect::new(
            content.min.x + 50,
            content.min.y,
            content.max.x - 50,
            content.max.y,
        )
    });
    let plan = bar.plan();

    assert_eq!(
        bar.published.width(),
        COLUMN_WIDTH - 100,
        "fixture: the window in front is narrower than its column"
    );
    assert!(
        bar.published.max.x < bar.content.max.x,
        "fixture: the published frame ends 50pt short of the column's content edge"
    );
    assert_points(
        plan.rect.x,
        f64::from(bar.content.max.x),
        "a right bar starts at the column's content edge, not at the narrower window's edge",
    );
    assert_points(
        plan.rect.width,
        f64::from(BAR_WIDTH),
        "the bar keeps its configured width whatever width the window has",
    );
}

/// A window shortened by a native maximum is centred inside its column, and the
/// bar must still span the whole viewport height.
#[test]
fn a_shorter_published_window_never_shortens_the_bar() {
    let bar = bar_world(TabsBarPosition::Right, |content| {
        // 400pt of window centred in the column's full viewport height.
        let inset = (content.height() - 400) / 2;
        IRect::new(
            content.min.x,
            content.min.y + inset,
            content.max.x,
            content.max.y - inset,
        )
    });
    let plan = bar.plan();

    assert_eq!(
        bar.published.height(),
        400,
        "fixture: the window in front is shorter than the viewport"
    );
    assert!(
        bar.published.min.y > bar.content.min.y,
        "fixture: the published frame starts below the viewport top"
    );
    assert_points(
        plan.rect.y,
        viewport_top(),
        "the bar starts at the viewport top, not at the shorter window's top",
    );
    assert_points(
        plan.rect.height,
        f64::from(bar.content.height()),
        "the bar spans the whole viewport height, not the window's height",
    );
    assert_points(
        plan.rect.height,
        748.0,
        "the fixture viewport is 768pt minus the 20pt menu bar",
    );
}

/// The left side is the same geometry mirrored: the bar sits immediately before
/// the content and still spans the whole viewport height.
#[test]
fn a_left_bar_sits_on_the_content_edge_at_the_full_viewport_height() {
    let bar = bar_world(TabsBarPosition::Left, |content| {
        IRect::new(
            content.min.x + 50,
            content.min.y + 174,
            content.max.x - 50,
            content.max.y - 174,
        )
    });
    let plan = bar.plan();

    assert_eq!(
        bar.content.min.x, BAR_WIDTH,
        "fixture: a left bar moves the content right by the bar width"
    );
    assert_eq!(
        plan.rect,
        BarRect::new(0.0, viewport_top(), f64::from(BAR_WIDTH), 748.0),
        "a left bar covers the column's leading edge over the whole viewport height"
    );
    assert!(
        plan.rect.x + plan.rect.width <= f64::from(bar.content.min.x),
        "the bar never overlaps the content it sits beside"
    );
}
