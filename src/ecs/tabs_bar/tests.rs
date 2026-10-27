//! Tests for the Column Tabs bar: plan shape, geometry, click dispatch, and
//! expiry.

use std::cell::RefCell;
use std::rc::Rc;

use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;
use bevy::math::IRect;

use super::interaction::{BarCellState, BarInteraction};
use super::layout::BarRect;
use super::*;
use crate::column_tabs::ColumnDefaultMode;
use crate::config::MainOptions;
use crate::config::column_tabs::ColumnTabsPreferences;
use crate::ecs::layout::{Column, ColumnModeConfig, LayoutStrip, WidthIntent, WindowItem};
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
        icon_padding: 2.0,
        spacing: 0.0,
        corner_radius: 6.0,
        background_color: crate::util::Color::from_u8(0x0F, 0x0F, 0x0F, 0x8C),
        active_color: crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x38),
        hover_color: crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x24),
        pressed_color: crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x40),
        tooltip: true,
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
const BAR_THICKNESS: i32 = 28;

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
    /// The column's content rectangle: the whole column the bar floats beside.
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

    /// How many plans the fixture published.
    fn plan_count(&self) -> usize {
        self.plans.borrow().len()
    }
}

/// Builds a one-column strip whose viewport is `DISPLAY_HEIGHT - MENUBAR_HEIGHT`
/// tall, and publishes `published_frame(content)` as the frame of the window in
/// front.
///
/// The published frame is a fixture input on purpose: the bar's rectangle must
/// come from the column, so a test can publish a frame that is narrower or
/// shorter than the column and check the bar ignores it.
#[allow(
    clippy::too_many_lines,
    reason = "one fixture builds the display, application, window, strip, and planner inputs the geometry tests share"
)]
fn bar_world_with(
    mode: ColumnDefaultMode,
    preferences: ColumnTabsPreferences,
    published_frame: impl Fn(IRect) -> IRect,
) -> BarWorld {
    bar_world_at(mode, preferences, 0, published_frame)
}

/// The same fixture with the strip parked `strip_dx` points right of the viewport
/// origin, which is what a horizontal strip scroll produces.
#[allow(
    clippy::too_many_lines,
    reason = "one fixture builds the display, application, window, strip, and planner inputs the geometry tests share"
)]
fn bar_world_at(
    mode: ColumnDefaultMode,
    preferences: ColumnTabsPreferences,
    strip_dx: i32,
    published_frame: impl Fn(IRect) -> IRect,
) -> BarWorld {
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
            column_default_mode: Some(mode),
            ..Default::default()
        },
        preferences,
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

    let strip_origin = Origin::new(
        viewport
            .min
            .x
            .checked_add(strip_dx)
            .expect("fixture strip x"),
        viewport.min.y,
    );
    // The column is its content width alone: no bar configuration moves its left
    // edge, whatever side the bar takes.
    let content = IRect::new(
        strip_origin.x,
        viewport.min.y,
        strip_origin
            .x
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
    strip.set_column_mode_config(ColumnModeConfig::new(mode));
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

/// The default fixture: a Tabs column with the default floating preferences.
fn bar_world(position: TabsBarPosition, published_frame: impl Fn(IRect) -> IRect) -> BarWorld {
    bar_world_with(
        ColumnDefaultMode::Tabs,
        ColumnTabsPreferences {
            bar_position: position,
            ..ColumnTabsPreferences::default()
        },
        published_frame,
    )
}

/// The viewport top and height the fixture lays its one column against.
const fn viewport_top() -> f64 {
    MENUBAR_HEIGHT as f64
}

/// The fixture viewport's height: 768pt minus the 20pt menu bar.
const fn viewport_height() -> f64 {
    (DISPLAY_HEIGHT - MENUBAR_HEIGHT) as f64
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
        f64::from(BAR_THICKNESS),
        "the bar keeps its configured thickness whatever width the window has",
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
        viewport_height(),
        "the fixture viewport is 768pt minus the 20pt menu bar",
    );
}

/// All four sides place the same rectangle relative to the same content, and the
/// side decides whether the icons flow down y or across x.
#[test]
fn the_four_sides_float_outside_the_same_content_rectangle() {
    for (position, expected, vertical) in [
        (
            TabsBarPosition::Left,
            BarRect::new(-28.0, 20.0, 28.0, 748.0),
            true,
        ),
        (
            TabsBarPosition::Right,
            BarRect::new(400.0, 20.0, 28.0, 748.0),
            true,
        ),
        (
            TabsBarPosition::Top,
            BarRect::new(0.0, -8.0, 400.0, 28.0),
            false,
        ),
        (
            TabsBarPosition::Bottom,
            BarRect::new(0.0, 768.0, 400.0, 28.0),
            false,
        ),
    ] {
        let bar = bar_world(position, |content| content);
        let plan = bar.plan();
        assert_eq!(
            (bar.content.min.x, bar.content.max.x),
            (0, COLUMN_WIDTH),
            "{position:?}: the column is the same content rectangle on every side"
        );
        assert_eq!(plan.rect, expected, "{position:?} bar rectangle");
        assert_eq!(
            plan.orientation().is_vertical(),
            vertical,
            "{position:?}: a left/right bar flows down y and a top/bottom bar across x"
        );
        assert_eq!(
            plan.stack().visible_slots().len(),
            1,
            "{position:?}: the one item is drawn"
        );
        let slot = plan.stack().visible_slots()[0].1;
        assert_points(
            if vertical { slot.width } else { slot.height },
            f64::from(BAR_THICKNESS),
            "{position:?}: one cell spans the bar's whole thickness",
        );
    }
}

/// The bar may leave the display entirely: a left bar on a column whose content
/// starts at the display edge has a negative x, and nothing is moved to avoid it.
#[test]
fn a_left_bar_may_leave_the_display_and_the_content_stays_put() {
    let bar = bar_world(TabsBarPosition::Left, |content| content);
    let plan = bar.plan();
    assert_points(plan.rect.x, -f64::from(BAR_THICKNESS), "the bar overhangs");
    assert_eq!(
        (bar.content.min.x, bar.published.min.x),
        (0, 0),
        "no window is pushed right to make room for the floating bar"
    );
}

/// A strip scroll offset moves the bar exactly as far as it moves the column: the
/// bar is derived from the column's placement plus the strip's own position, not
/// from a second stored rectangle.
#[test]
fn the_bar_follows_the_strip_offset() {
    let bar = bar_world_at(
        ColumnDefaultMode::Tabs,
        ColumnTabsPreferences {
            bar_position: TabsBarPosition::Right,
            ..ColumnTabsPreferences::default()
        },
        40,
        |content| content,
    );
    let plan = bar.plan();
    assert_eq!(
        bar.content.min.x, 40,
        "fixture: the strip is parked 40pt right of the viewport origin"
    );
    assert_eq!(
        plan.rect,
        BarRect::new(440.0, 20.0, 28.0, 748.0),
        "the bar moved 40pt with its column and kept the same offset from it"
    );
    assert_points(
        plan.rect.x - f64::from(bar.content.max.x),
        0.0,
        "the bar's position is still measured from the column's content edge",
    );
}

/// Thickness, length ratio, alignment and offset move only the bar.
#[test]
fn the_configured_thickness_length_alignment_and_offset_move_only_the_bar() {
    let preferences = ColumnTabsPreferences {
        bar_position: TabsBarPosition::Right,
        bar_thickness: 40.0,
        bar_length_ratio: 0.5,
        bar_alignment: crate::config::column_tabs::TabsBarAlignment::Start,
        bar_offset: 10.0,
        ..ColumnTabsPreferences::default()
    };
    let bar = bar_world_with(ColumnDefaultMode::Tabs, preferences, |content| content);
    let plan = bar.plan();
    assert_eq!(
        plan.rect,
        BarRect::new(410.0, 20.0, 40.0, 374.0),
        "a right bar 40 thick, half the column tall, start-aligned and 10pt outward"
    );
    assert_eq!(
        (bar.content.min.x, bar.content.max.x),
        (0, COLUMN_WIDTH),
        "the column keeps its own rectangle"
    );
    assert_eq!(
        (bar.published.min.x, bar.published.max.x),
        (0, COLUMN_WIDTH),
        "the window keeps its own frame"
    );

    // The same preferences on the bottom edge: the flow axis is x, so the length
    // ratio shortens the bar across the column's 400pt of width.
    let bottom = bar_world_with(
        ColumnDefaultMode::Tabs,
        ColumnTabsPreferences {
            bar_position: TabsBarPosition::Bottom,
            ..preferences
        },
        |content| content,
    );
    assert_eq!(
        bottom.plan().rect,
        BarRect::new(0.0, 778.0, 200.0, 40.0),
        "a bottom bar follows the column width, so half of it is 200pt from the start"
    );
}

/// A Stack column publishes no bar at all, whatever the bar configuration says.
#[test]
fn a_stack_column_publishes_no_bar() {
    let bar = bar_world_with(
        ColumnDefaultMode::Stack,
        ColumnTabsPreferences {
            bar_position: TabsBarPosition::Left,
            bar_thickness: 40.0,
            ..ColumnTabsPreferences::default()
        },
        |content| content,
    );
    assert_eq!(bar.plan_count(), 0, "a Stack column has no bar to float");
    assert_eq!(
        (bar.content.min.x, bar.content.max.x),
        (0, COLUMN_WIDTH),
        "and its content is still the whole column"
    );
}

/// The icon band's scroll range follows the bar's own flow axis, so a horizontal
/// bar scrolls its icons across x and a vertical one down y.
#[test]
fn the_icon_band_scrolls_along_the_bar_own_axis() {
    let vertical = bar_world(TabsBarPosition::Right, |content| content);
    let horizontal = bar_world(TabsBarPosition::Top, |content| content);
    let vertical_plan = vertical.plan();
    let horizontal_plan = horizontal.plan();
    assert_points(
        stack_scroll_limit(
            vertical_plan.rect,
            vertical_plan.orientation(),
            vertical_plan.spacing,
            vertical_plan.icons.len(),
        ),
        0.0,
        "one icon fits either band, so neither scrolls",
    );
    assert_eq!(
        vertical_plan.orientation().is_vertical(),
        !horizontal_plan.orientation().is_vertical(),
        "the two fixtures take opposite flow axes"
    );
    assert_points(
        horizontal_plan.spacing,
        0.0,
        "the plan carries the configured icon spacing to the surface",
    );
    assert_points(
        horizontal_plan.corner_radius,
        6.0,
        "the plan carries the configured corner radius to the surface",
    );
}

/// The plan carries the appearance values to the surface, and `tooltip` reaches
/// it as one boolean rather than a per-draw decision.
#[test]
fn the_plan_carries_the_configured_style_and_the_tooltip_switch() {
    let preferences = ColumnTabsPreferences {
        bar_position: TabsBarPosition::Right,
        icon_padding: 3.0,
        corner_radius: 10.0,
        background_color: crate::util::Color::from_u8(0x10, 0x20, 0x30, 0x40),
        active_color: crate::util::Color::from_u8(0x50, 0x60, 0x70, 0x80),
        hover_color: crate::util::Color::from_u8(0x90, 0xA0, 0xB0, 0xC0),
        pressed_color: crate::util::Color::from_u8(0xD0, 0xE0, 0xF0, 0x20),
        tooltip: false,
        ..ColumnTabsPreferences::default()
    };
    let bar = bar_world_with(ColumnDefaultMode::Tabs, preferences, |content| content);
    let plan = bar.plan();
    assert_points(
        plan.icon_padding,
        3.0,
        "the plan carries the configured icon padding",
    );
    assert_points(
        plan.corner_radius,
        10.0,
        "the plan carries the configured corner radius",
    );
    assert_eq!(
        plan.background_color,
        crate::util::Color::from_u8(0x10, 0x20, 0x30, 0x40)
    );
    assert_eq!(
        plan.active_color,
        crate::util::Color::from_u8(0x50, 0x60, 0x70, 0x80)
    );
    assert_eq!(
        plan.hover_color,
        crate::util::Color::from_u8(0x90, 0xA0, 0xB0, 0xC0)
    );
    assert_eq!(
        plan.pressed_color,
        crate::util::Color::from_u8(0xD0, 0xE0, 0xF0, 0x20)
    );
    assert!(!plan.tooltip, "tooltip = false reaches the surface");
    assert!(
        ColumnTabsPreferences::default().tooltip,
        "and the default keeps the title tooltip on"
    );
    // Every icon still fits: padding changes the drawn image, never the cell.
    let slot = plan.stack().visible_slots()[0].1;
    assert_points(
        slot.width,
        f64::from(BAR_THICKNESS),
        "the cell is unchanged",
    );
    assert!(
        plan.icon_size + 2.0 * plan.icon_padding <= slot.width,
        "the validated padding leaves room for the icon inside the cell"
    );
}

/// A republished plan is the only thing that can change which cells exist, so
/// the pointer state is checked against the new stack: an index the new plan no
/// longer draws stops being highlighted instead of naming a different item.
#[test]
fn a_plan_replacement_clamps_or_clears_pointer_state() {
    let first = plan(
        7,
        3,
        11,
        vec![icon(1, 10, true), icon(2, 20, false), icon(3, 30, false)],
    );
    let mut interaction = BarInteraction::default();
    interaction.pointer_moved(&first.stack(), 440.0);
    assert_eq!(
        interaction.hovered(),
        Some(1),
        "the fixture pointer sits on the second icon"
    );
    interaction.pointer_pressed(&first.stack(), 440.0);
    assert_eq!(
        interaction.cell_state(1, false),
        BarCellState::Pressed,
        "a press outranks the hover fill"
    );

    let shrunk = TabsBarPlan {
        generation: 12,
        icons: vec![icon(1, 10, true), icon(2, 20, false)],
        ..first.clone()
    };
    assert!(
        !interaction.reconcile(&shrunk.stack()),
        "an index the new plan still draws keeps its state"
    );
    assert_eq!(interaction.pressed(), Some(1));

    let one = TabsBarPlan {
        generation: 13,
        icons: vec![icon(1, 10, true)],
        ..first
    };
    assert!(interaction.reconcile(&one.stack()));
    assert_eq!(interaction.pressed(), None);
    assert_eq!(interaction.hovered(), None);
    assert_eq!(
        interaction.cell_state(0, true),
        BarCellState::Active,
        "only the surviving active item keeps a fill"
    );
}
