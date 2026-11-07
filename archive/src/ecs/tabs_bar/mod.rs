//! The Column Tabs bar: one Spool-owned overlay per Column Tabs column.
//!
//! A Column Tabs column shows one stack item filling the column's window
//! viewport at a time. The bar is Spool's own chrome, drawn in its own
//! non-activating panel inside that content, and it is the only clickable
//! surface Spool owns inside a display's usable area. The bar **floats**: it is
//! derived from the column's content rectangle and contributes nothing back to
//! it, so a bar never narrows, shortens, moves or rescales a window, never widens
//! the strip's scroll range, and is never part of a focus reveal. It may cover
//! the selected column's own window content; nothing is moved out of its way
//! ([ADR
//! 0053](../../../docs/adr/0053-column-tabs-bar-is-content-sized-inside-column.md)).
//!
//! The split follows the Bar's: this module owns the decisions — which columns
//! get a bar, which icons it shows, which item is active, and what a click means
//! — and [`appkit`] owns the panels. The ECS never receives a screen coordinate
//! from the overlay: a click arrives as [`Action::TabsSelect`] naming the Space,
//! the column, and the stack item, so admission can re-validate the target
//! against current state before anything is selected, focused, or raised.

mod appkit;
mod interaction;
pub(crate) mod layout;
use std::collections::HashMap;

use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Has;
use bevy::ecs::system::{NonSendMut, Query, Res, SystemParam};
use tracing::{Level, instrument, warn};

use crate::column_tabs::{TabsBarPlacement, place_tabs_bar};
use crate::commands::Action;
use crate::config::Config;
use crate::config::column_tabs::TabsBarPosition;
use crate::ecs::column_tabs_presentation::{
    TabsCommandWindows, TabsSelectionState, tabs_participants,
};
use crate::ecs::layout::{ColumnId, ColumnPlacement, LayoutStrip, StackItemId, WindowItem};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::topology::NativeTopology;
use crate::ecs::{
    ActiveWorkspaceMarker, DockPosition, Initializing, MissionControlActive, Position,
};
use crate::events::EventSender;
use crate::manager::Display;
use crate::platform::{Pid, WinID, WorkspaceId};
use crate::presentation::{SlotPoint, SlotRect};
use crate::util::Color;

pub(crate) use appkit::AppKitTabsBarSurface;
pub(crate) use layout::{BarOrientation, BarRect, stack_scroll_limit};

/// One icon in a Column Tabs bar: one stack item's representative window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabsBarIcon {
    /// The stack item this icon selects.
    pub item: StackItemId,
    /// The native window the item shows. A native tab group contributes exactly
    /// one icon: its selected representative's window.
    pub window: WinID,
    /// The window's process, used to resolve the application icon.
    pub pid: Pid,
    /// The application's bundle identity, the icon cache key.
    pub bundle_id: String,
    /// The window title, shown as the hover tooltip.
    pub title: String,
    /// Whether this item is the column's active one.
    pub active: bool,
}

/// One bar, ready to draw, with no geometry left to decide.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabsBarPlan {
    /// The display this bar belongs to. A bar is never drawn on another display.
    pub display_id: u32,
    /// The Space whose strip holds the column.
    pub space: WorkspaceId,
    /// The column the bar belongs to.
    pub column: ColumnId,
    /// The strip's structure revision when this plan was built. A click that
    /// carries an older revision is refused, because the column it names may
    /// hold different items now.
    pub generation: u64,
    /// The bar's rectangle in global slot points. It is inside the column's
    /// content but outside its layout, so it is not part of any frame, extent,
    /// scroll range or reveal.
    pub rect: BarRect,
    /// Which side of the column the bar floats on. It also decides whether the
    /// icons flow down the y axis (`left`/`right`) or across x (`top`/`bottom`).
    pub position: TabsBarPosition,
    /// One icon's edge length in points.
    pub icon_size: f64,
    /// Room kept on each side of an icon across the bar thickness, in points.
    pub icon_padding: f64,
    /// Gap between two adjacent icon cells, along the bar's flow axis.
    pub spacing: f64,
    /// Room between the icon band and the bar plate.
    pub bar_padding: f64,
    /// Visual corner radius in points.
    pub corner_radius: f64,
    /// The plate's fill, parsed once when the plan is built.
    pub background_color: Color,
    /// The fill behind the active item's icon.
    pub active_color: Color,
    /// The fill behind the icon under the pointer.
    pub hover_color: Color,
    /// The fill behind the icon the pointer is pressing.
    pub pressed_color: Color,
    /// Whether hovering an icon may show its window title as a tooltip.
    pub tooltip: bool,
    /// The bar's own icon scroll, already clamped into its range. The icons are
    /// stacked along the flow axis with one cell per item, so a column with more
    /// items than the bar can show scrolls this band instead of selecting another
    /// item.
    pub scroll: f64,
    /// The column's icons in stack order.
    pub icons: Vec<TabsBarIcon>,
}

impl TabsBarPlan {
    /// The axis the bar's icons flow along: y for `left`/`right`, x for
    /// `top`/`bottom`.
    pub(crate) fn orientation(&self) -> BarOrientation {
        BarOrientation::from_position(self.position)
    }

    /// The bar's icon band, in bar-local coordinates.
    ///
    /// Drawing, tooltip rectangles and click hit-testing all read this, so the
    /// three share one orientation, one cell size, one spacing and one scroll
    /// offset.
    pub(crate) fn stack(&self) -> layout::BarStack {
        let padding = self.bar_padding.max(0.0);
        let inner = BarRect::new(
            padding,
            padding,
            (self.rect.width - 2.0 * padding).max(0.0),
            (self.rect.height - 2.0 * padding).max(0.0),
        );
        layout::BarStack::new(
            inner,
            self.orientation(),
            self.icons.len(),
            self.spacing,
            self.scroll,
        )
    }
}

/// A click the user made on a bar, named by what it hit rather than where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabsBarClick {
    /// The Space whose bar was clicked.
    pub space: WorkspaceId,
    /// The column whose bar was clicked.
    pub column: ColumnId,
    /// The item the clicked icon stands for.
    pub item: StackItemId,
    /// The plan generation the drawn bar came from.
    pub generation: u64,
}

/// A raw scroll on one bar's icon band.
///
/// A bar scroll moves that bar's icons along its own flow axis; it never selects
/// another item, so this never becomes an `Action`. The planner folds the delta
/// into the bar's own clamped scroll offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabsBarScroll {
    /// The Space whose bar was scrolled.
    pub space: WorkspaceId,
    /// The column whose bar was scrolled.
    pub column: ColumnId,
    /// Signed raw delta from the gesture.
    pub delta: f64,
}

/// The seam the pure plan feeds. The ECS never sees an `AppKit` type, and the
/// surface never reads ECS state: it draws the plans it is given and reports the
/// clicks it received.
pub(crate) trait TabsBarSurface {
    /// Reconcile the drawn bars to exactly this list.
    ///
    /// A bar for a column that is no longer a Column Tabs column, on a Space that
    /// is no longer visible, or on a display that went away is removed here, so
    /// no overlay can outlive the state that justified it.
    fn present(&mut self, plans: &[TabsBarPlan]);

    /// Remove every bar and drop any click that has not been reported yet.
    fn clear(&mut self);

    /// Take the clicks made since the last call.
    fn take_clicks(&mut self) -> Vec<TabsBarClick>;

    /// Take the scrolls made since the last call.
    fn take_scrolls(&mut self) -> Vec<TabsBarScroll>;
}

/// The `NonSend` resource the ECS talks to: it holds the last published plans,
/// each bar's own icon scroll, and routes the surface's clicks to the action
/// seam.
pub(crate) struct TabsBarManager {
    surface: Box<dyn TabsBarSurface>,
    events: EventSender,
    published: Vec<TabsBarPlan>,
    /// Each bar's vertical icon scroll, keyed by the Space and column that own
    /// the bar. A bar that stops being published loses its entry, so a bar that
    /// comes back cannot reappear scrolled to a position its icons no longer
    /// have.
    scroll: HashMap<(WorkspaceId, ColumnId), f64>,
    /// Scroll deltas the surface reported since the last planning pass.
    pending_scroll: HashMap<(WorkspaceId, ColumnId), f64>,
}

impl TabsBarManager {
    /// Builds the manager on top of the real `AppKit` surface.
    pub(crate) fn new(mtm: objc2::MainThreadMarker, events: EventSender) -> Self {
        Self {
            surface: Box::new(AppKitTabsBarSurface::new(mtm)),
            events,
            published: Vec::new(),
            scroll: HashMap::new(),
            pending_scroll: HashMap::new(),
        }
    }

    /// Builds a manager over any surface, so the click path can be tested
    /// without a window server.
    #[cfg(test)]
    pub(crate) fn with_surface(surface: Box<dyn TabsBarSurface>, events: EventSender) -> Self {
        Self {
            surface,
            events,
            published: Vec::new(),
            scroll: HashMap::new(),
            pending_scroll: HashMap::new(),
        }
    }

    /// Absorbs the surface's scroll input into per-bar pending deltas.
    ///
    /// A scroll on a bar moves that bar's own icon band. It is never turned into
    /// an `Action`, so scrolling the bar cannot switch the column's Tabs item.
    pub(crate) fn begin_frame(&mut self) {
        for scroll in self.surface.take_scrolls() {
            if !scroll.delta.is_finite() {
                continue;
            }
            *self
                .pending_scroll
                .entry((scroll.space, scroll.column))
                .or_insert(0.0) += scroll.delta;
        }
    }

    /// One bar's scroll offset for this frame, after its input and the clamp.
    ///
    /// `limit` is the largest offset that still shows the band's last icon; the
    /// planner reads it from the icon stack, so a plan that gained or lost items
    /// narrows its own offset rather than drawing outside the band. The caller
    /// publishes this exact value in the plan, which is what the surface draws and
    /// hit-tests.
    pub(crate) fn scroll_offset(
        &mut self,
        space: WorkspaceId,
        column: ColumnId,
        limit: f64,
    ) -> f64 {
        let key = (space, column);
        let stored = self.scroll.get(&key).copied().unwrap_or(0.0);
        let delta = self.pending_scroll.remove(&key).unwrap_or(0.0);
        // The bar draws in a flipped (y-down) view, so a positive `AppKit` scroll
        // delta means the band moves down: the offset decreases.
        let requested = stored - delta;
        let limit = if limit.is_finite() {
            limit.max(0.0)
        } else {
            0.0
        };
        let offset = if requested.is_finite() {
            requested.clamp(0.0, limit)
        } else {
            0.0
        };
        self.scroll.insert(key, offset);
        offset
    }

    /// Publishes the current bars and dispatches whatever the user clicked.
    pub(crate) fn update(&mut self, plans: Vec<TabsBarPlan>) {
        if self.published != plans {
            self.surface.present(&plans);
            self.published = plans;
        }
        self.forget_absent_bars();
        self.dispatch_clicks();
    }

    /// Removes every bar.
    pub(crate) fn clear(&mut self) {
        if !self.published.is_empty() {
            self.published.clear();
            self.surface.clear();
        }
        self.scroll.clear();
        self.pending_scroll.clear();
        // A click on a bar that has just been taken away must not act: dropping
        // it here is the same rule as an unvalidated plan.
        self.surface.take_clicks();
        self.surface.take_scrolls();
    }

    /// Drops the scroll state of every bar this frame did not publish.
    fn forget_absent_bars(&mut self) {
        let live = self
            .published
            .iter()
            .map(|plan| (plan.space, plan.column))
            .collect::<std::collections::HashSet<_>>();
        self.scroll.retain(|key, _| live.contains(key));
        self.pending_scroll.retain(|key, _| live.contains(key));
    }

    /// Turns each unvalidated click into a [`Action::TabsSelect`].
    ///
    /// The click is validated against the plan that drew it: the bar must still
    /// exist for that Space and column, the plan generation must be unchanged,
    /// and the item must still be one of the bar's icons. An expired click is a
    /// no-op, never a guess at a nearby window.
    fn dispatch_clicks(&mut self) {
        for click in self.surface.take_clicks() {
            let Some(plan) = self
                .published
                .iter()
                .find(|plan| plan.space == click.space && plan.column == click.column)
            else {
                warn!(
                    space = click.space,
                    column = click.column.0,
                    "Column Tabs click arrived for a bar that no longer exists"
                );
                continue;
            };
            if plan.generation != click.generation
                || !plan.icons.iter().any(|icon| icon.item == click.item)
            {
                warn!(
                    space = click.space,
                    column = click.column.0,
                    generation = click.generation,
                    current = plan.generation,
                    "Column Tabs click expired before admission"
                );
                continue;
            }
            let action = Action::TabsSelect {
                space_id: click.space,
                column_id: click.column.0,
                item_id: click.item.0,
                generation: click.generation,
            };
            if let Err(error) = self.events.dispatch(action) {
                warn!(%error, "unable to dispatch Column Tabs select action");
            }
        }
    }
}

/// One Column Tabs column on one display, as the planner reads it.
#[derive(SystemParam)]
#[allow(
    clippy::type_complexity,
    reason = "the display and strip rows are read as one planner input"
)]
pub(crate) struct TabsBarDisplayParams<'w, 's> {
    displays: Query<'w, 's, (Entity, &'static Display, Option<&'static DockPosition>)>,
    strips: Query<
        'w,
        's,
        (
            Entity,
            &'static LayoutStrip,
            &'static ChildOf,
            &'static Position,
            Has<VisibleNativeSpaceMarker>,
            Has<ActiveWorkspaceMarker>,
        ),
    >,
}

/// Publishes one bar per visible Column Tabs column and dispatches its clicks.
///
/// Bars exist only where a Column Tabs column is actually shown: a column that
/// presents in Tabs mode, no system overview, a settled startup, a Space macOS is
/// showing, and windows that still participate. Anything else clears the
/// overlays, so a bar can never float over an invisible Space, another display,
/// or Mission Control.
#[instrument(level = Level::DEBUG, skip_all)]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the planner joins independent display, topology, window, selection, and overlay inputs"
)]
pub(crate) fn update_tabs_bars(
    config: Option<Res<Config>>,
    bars: Option<NonSendMut<TabsBarManager>>,
    params: TabsBarDisplayParams,
    topology: Res<NativeTopology>,
    mission_control: Option<Res<MissionControlActive>>,
    initializing: Option<Res<Initializing>>,
    windows: crate::ecs::params::Windows,
    command_windows: TabsCommandWindows,
    apps: Query<&crate::manager::Application>,
    selection: Res<TabsSelectionState>,
) {
    let Some(mut bars) = bars else {
        return;
    };
    let Some(config) = config.as_deref() else {
        bars.clear();
        return;
    };
    if mission_control.as_deref().is_some_and(|active| active.0) || initializing.is_some() {
        bars.clear();
        return;
    }

    let preferences = config.column_tabs();
    let icon_size = f64::from(preferences.icon_size_points());
    let icon_padding = f64::from(preferences.icon_padding_points());
    let spacing = f64::from(preferences.icon_spacing_points());
    let bar_padding = f64::from(preferences.bar_padding_points());
    let corner_radius = preferences.corner_radius;
    // Parsed once for every plan this frame, not once per icon drawn: the colors
    // are part of the plan, so a reload repaints and never re-parses a fill.
    let background_color = preferences.background_color;
    let active_color = preferences.active_color;
    let hover_color = preferences.hover_color;
    let pressed_color = preferences.pressed_color;
    let tooltip = preferences.tooltip;
    let bar_position = preferences.bar_position;
    let orientation = BarOrientation::from_position(bar_position);
    let focused = windows.focused().map(|(_, entity)| entity);
    let mut plans = Vec::new();
    // A bar scroll moves that bar's own icon band; it is never an Action, so it
    // is folded into the plans this frame publishes.
    bars.begin_frame();

    for (display_entity, display, dock) in &params.displays {
        let display_id = display.id();
        let Some(visible_space) = topology.visible_space(display_id) else {
            continue;
        };
        let Some((strip_entity, strip, _, strip_position, visible, _active)) =
            params.strips.iter().find(|(_, strip, parent, _, _, _)| {
                parent.parent() == display_entity && strip.id() == visible_space
            })
        else {
            continue;
        };
        if !visible {
            continue;
        }
        let Some(viewport) = display.checked_viewport(dock, config) else {
            continue;
        };
        let viewport_width = i64::from(viewport.width());
        let viewport_height = viewport.height();
        if viewport_width <= 0 || viewport_height <= 0 {
            continue;
        }
        let viewport_size = crate::tiling_core::TilingViewport {
            width: viewport_width,
            height: i64::from(viewport_height),
        };
        // One projection for every bar in this strip: the same column placement
        // window frames, column positions and reveal read. A bar's rectangle is
        // the column's, never the frame of whichever window is in front: a window
        // may be narrower than its column (a native maximum) or shorter, and
        // following that frame would put the bar in the middle of the column and
        // shorten it to a window's own height.
        let get_frame = |entity: Entity| windows.target_frame(entity);
        let get_observed = |entity: Entity| windows.observed_frame(entity);
        let placements = strip
            .column_positions_with_observed(&get_frame, &get_observed, Some(viewport_height))
            .collect::<Vec<_>>();
        for (index, layout_column) in strip.columns().enumerate() {
            let Ok((column, _participants)) =
                tabs_participants(strip, index, viewport_size, &command_windows)
            else {
                continue;
            };
            let active = active_item(strip_entity, column, &selection, focused, strip, index);
            let sources = icon_sources(layout_column.items(), focused, active);
            let Some(content_window) = sources
                .iter()
                .find(|source| source.active)
                .or_else(|| sources.first())
                .map(|source| source.window)
            else {
                continue;
            };
            // Readiness evidence only: Render has published this column's content,
            // so the column has a content edge a bar can sit beside. The frame's
            // own x, width and height are never the bar's rectangle — a window
            // narrowed by a native maximum or shortened by one must not move the
            // bar into the middle of the column or shorten it.
            if windows.target_frame(content_window).is_none() {
                continue;
            }
            let Some(placement) = placements
                .iter()
                .find(|placement| std::ptr::eq(placement.column, layout_column))
            else {
                continue;
            };
            // Resolve the final icon band before measuring the plate: entries
            // whose representative/app cannot be resolved contribute neither a
            // cell nor a gap to the content-sized bar.
            let icons = sources
                .into_iter()
                .filter_map(|source| {
                    let (window, _, app_entity) = windows.get_parent(source.window)?;
                    let app = apps.get(app_entity).ok()?;
                    Some(TabsBarIcon {
                        item: source.item,
                        window: window.id(),
                        pid: app.pid(),
                        bundle_id: app.bundle_id().unwrap_or_default(),
                        title: window.title().unwrap_or_default(),
                        active: source.active,
                    })
                })
                .collect::<Vec<_>>();
            if icons.is_empty() {
                continue;
            }
            // The bar floats inside the column's content but remains absent from
            // column layout: the same column placement that windows and reveal
            // read is passed through unchanged while the plate is sized from the
            // final icon band.
            let content_slot = bar_content_slot(strip_position.0, placement, viewport);
            let TabsBarPlacement::Placed(slot) =
                place_tabs_bar(content_slot, preferences, icons.len())
            else {
                continue;
            };
            let Some(rect) = bar_rect(slot.bar) else {
                continue;
            };
            if !rect.is_drawable() {
                continue;
            }
            // The icon band's own scroll: one square cell per item, clamped to the
            // band the bar can show along its own flow axis. A column with more
            // items than the bar can show scrolls its icons instead of selecting
            // another item.
            let scroll = bars.scroll_offset(
                strip.id(),
                column,
                stack_scroll_limit(rect, orientation, spacing, icons.len(), bar_padding),
            );
            tracing::trace!(
                display_id,
                space = strip.id(),
                column = column.0,
                bar_position = bar_position.as_str(),
                bar_thickness = preferences.bar_thickness_points(),
                bar_x = slot.bar.origin.x,
                bar_y = slot.bar.origin.y,
                content_width = slot.content.width,
                content_height = slot.content.height,
                icon_scroll = scroll,
                "column_tabs_bar_planned"
            );
            plans.push(TabsBarPlan {
                display_id,
                space: strip.id(),
                column,
                generation: strip.structure_revision(),
                rect,
                position: bar_position,
                icon_size,
                icon_padding,
                spacing,
                bar_padding,
                corner_radius,
                background_color,
                active_color,
                hover_color,
                pressed_color,
                tooltip,
                scroll,
                icons,
            });
        }
    }

    bars.update(plans);
}

/// One column's content rectangle, in the strip's own coordinate space.
///
/// This is the rectangle the floating bar is derived from, and it is the
/// *column's* whole rectangle: the column's content width and the whole viewport
/// height, offset by the strip's own position. It is deliberately not the frame of
/// the window in front, because a window can be narrower than its column (a native
/// maximum) or shorter, and a bar that followed such a frame would sit in the
/// middle of the column and stop short of its full height. It also never includes
/// anything the bar might reserve, because a floating bar reserves nothing.
fn bar_content_slot(
    strip_origin: crate::manager::Origin,
    placement: &ColumnPlacement<'_>,
    viewport: bevy::math::IRect,
) -> SlotRect {
    SlotRect {
        origin: SlotPoint {
            x: i64::from(strip_origin.x) + i64::from(placement.content_left),
            y: i64::from(viewport.min.y),
        },
        width: i64::from(placement.content_width),
        height: i64::from(viewport.height()),
    }
}

/// Converts one bar rectangle into the global points an `AppKit` panel is placed
/// with. The rectangle already carries the strip's origin, so no offset is added
/// here.
fn bar_rect(bar: SlotRect) -> Option<BarRect> {
    let point = |value: i64| i32::try_from(value).ok().map(f64::from);
    Some(BarRect::new(
        point(bar.origin.x)?,
        point(bar.origin.y)?,
        point(bar.width)?,
        point(bar.height)?,
    ))
}

/// One icon's source: the item it selects, the member that item shows, and
/// whether it is the column's active item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IconSource {
    item: StackItemId,
    window: Entity,
    active: bool,
}

/// The icons one Column Tabs bar draws, in the column's stack order.
///
/// A stack item contributes exactly one icon however many native windows it
/// holds: a native tab group shows its selected representative, not every tab in
/// the group. An item whose representative cannot be resolved contributes
/// nothing, which is the same rule the frame projection uses.
fn icon_sources(
    items: &[crate::ecs::layout::WindowItem],
    focused: Option<Entity>,
    active: Option<StackItemId>,
) -> Vec<IconSource> {
    items
        .iter()
        .filter_map(|item| {
            let window =
                item.representative(focused.filter(|focused| item.members().contains(focused)))?;
            Some(IconSource {
                item: item.id(),
                window,
                active: active == Some(item.id()),
            })
        })
        .collect()
}

/// The column's active item: the remembered selection when it is still one of
/// the column's items, otherwise the focused item, otherwise the first item.
fn active_item(
    strip_entity: Entity,
    column: ColumnId,
    selection: &TabsSelectionState,
    focused: Option<Entity>,
    strip: &LayoutStrip,
    index: usize,
) -> Option<StackItemId> {
    let items = strip.column_height_items(index)?;
    let remembered = selection
        .get(strip_entity, column)
        .filter(|item| items.iter().any(|candidate| candidate.id() == *item));
    if remembered.is_some() {
        return remembered;
    }
    focused
        .and_then(|focused| {
            items
                .iter()
                .find(|item| item.members().contains(&focused))
                .map(WindowItem::id)
        })
        .or_else(|| items.first().map(WindowItem::id))
}

#[cfg(test)]
mod tests;
