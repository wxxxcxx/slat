//! The Column Tabs bar: one Spool-owned overlay per Column Tabs column.
//!
//! A Column Tabs column shows one stack item filling the column's window
//! viewport at a time. The bar is Spool's own chrome, drawn in its own
//! non-activating panel beside that viewport, and it is the only clickable
//! surface Spool owns inside a display's usable area.
//!
//! The split follows the Bar's: this module owns the decisions — which columns
//! get a bar, which icons it shows, which item is active, and what a click means
//! — and [`appkit`] owns the panels. The ECS never receives a screen coordinate
//! from the overlay: a click arrives as [`Action::TabsSelect`] naming the Space,
//! the column, and the stack item, so admission can re-validate the target
//! against current state before anything is selected, focused, or raised.

mod appkit;
pub(crate) mod layout;

use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Has;
use bevy::ecs::system::{NonSendMut, Query, Res, SystemParam};
use tracing::{Level, instrument, warn};

use crate::column_tabs::{TabsBarPlacement, place_tabs_bar};
use crate::commands::Action;
use crate::config::Config;
use crate::config::column_tabs::TabsBarPosition;
use crate::ecs::layout::{ColumnId, LayoutStrip, StackItemId};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::tabs_runtime::{
    TabsCommandWindows, TabsRuntimeMode, TabsSelectionState, tabs_participants,
};
use crate::ecs::topology::NativeTopology;
use crate::ecs::{
    ActiveWorkspaceMarker, DockPosition, Initializing, MissionControlActive, StripOffset,
};
use crate::events::EventSender;
use crate::manager::Display;
use crate::platform::{Pid, WinID, WorkspaceId};
use crate::presentation::{SlotPoint, SlotRect};

pub(crate) use appkit::AppKitTabsBarSurface;
pub(crate) use layout::BarRect;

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
    /// The bar's rectangle in global slot points.
    pub rect: BarRect,
    /// Which side of the column the bar occupies.
    pub position: TabsBarPosition,
    /// One icon's edge length in points.
    pub icon_size: f64,
    /// The column's icons in stack order.
    pub icons: Vec<TabsBarIcon>,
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

/// A raw vertical scroll on a bar, forwarded to the same admission path a
/// scroll over the column's windows uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabsBarScroll {
    /// The Space whose bar was scrolled.
    pub space: WorkspaceId,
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

/// The `NonSend` resource the ECS talks to: it holds the last published plan and
/// routes the surface's clicks to the action seam.
pub(crate) struct TabsBarManager {
    surface: Box<dyn TabsBarSurface>,
    events: EventSender,
    published: Vec<TabsBarPlan>,
}

impl TabsBarManager {
    /// Builds the manager on top of the real `AppKit` surface.
    pub(crate) fn new(mtm: objc2::MainThreadMarker, events: EventSender) -> Self {
        Self {
            surface: Box::new(AppKitTabsBarSurface::new(mtm)),
            events,
            published: Vec::new(),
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
        }
    }

    /// Publishes the current bars and dispatches whatever the user clicked.
    pub(crate) fn update(&mut self, plans: Vec<TabsBarPlan>) {
        if self.published != plans {
            self.surface.present(&plans);
            self.published = plans;
        }
        self.dispatch_clicks();
        self.dispatch_scrolls();
    }

    /// Removes every bar.
    pub(crate) fn clear(&mut self) {
        if !self.published.is_empty() {
            self.published.clear();
            self.surface.clear();
        }
        // A click on a bar that has just been taken away must not act: dropping
        // it here is the same rule as an unvalidated plan.
        self.surface.take_clicks();
        self.surface.take_scrolls();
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

    fn dispatch_scrolls(&mut self) {
        for scroll in self.surface.take_scrolls() {
            // A scroll is only meaningful while that Space still has a visible
            // bar; it reuses the pointer-targeted scroll path, which resolves the
            // column under the pointer again at admission time.
            if !self.published.iter().any(|plan| plan.space == scroll.space) {
                continue;
            }
            let action = Action::TabsScroll {
                delta: scroll.delta,
                target: spool_shared_types::commands::TabsCommandTarget::Pointer,
                threshold: None,
            };
            if let Err(error) = self.events.dispatch(action) {
                warn!(%error, "unable to dispatch Column Tabs scroll action");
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
            Option<&'static StripOffset>,
            Has<VisibleNativeSpaceMarker>,
            Has<ActiveWorkspaceMarker>,
        ),
    >,
}

/// Publishes one bar per visible Column Tabs column and dispatches its clicks.
///
/// Bars exist only where a Column Tabs column is actually shown: Enabled runtime,
/// no system overview, a settled startup, a Space macOS is showing, and windows
/// that still participate. Anything else clears the overlays, so a bar can never
/// float over an invisible Space, another display, or Mission Control.
#[instrument(level = Level::DEBUG, skip_all, fields(?mode))]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the planner joins independent display, topology, window, selection, and overlay inputs"
)]
pub(crate) fn update_tabs_bars(
    mode: Res<TabsRuntimeMode>,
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
    if *mode != TabsRuntimeMode::Enabled
        || mission_control.as_deref().is_some_and(|active| active.0)
        || initializing.is_some()
    {
        bars.clear();
        return;
    }

    let preferences = config.column_tabs();
    let bar_height = i64::from(preferences.bar_height_points());
    let icon_size = f64::from(preferences.icon_size_points());
    let bar_position = preferences.bar_position;
    let focused = windows.focused().map(|(_, entity)| entity);
    let mut plans = Vec::new();

    for (display_entity, display, dock) in &params.displays {
        let display_id = display.id();
        let Some(visible_space) = topology.visible_space(display_id) else {
            continue;
        };
        let Some((strip_entity, strip, _, strip_offset, visible, _active)) =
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
        let viewport_height = i64::from(viewport.height());
        if viewport_width <= 0 || viewport_height <= 0 {
            continue;
        }
        let viewport_size = crate::tiling_core::TilingViewport {
            width: viewport_width,
            height: viewport_height,
        };
        let get_frame = |entity: Entity| windows.target_frame(entity);
        let get_observed = |entity: Entity| windows.observed_frame(entity);
        let columns = strip
            .column_positions_with_observed(&get_frame, &get_observed)
            .filter_map(|(column, left, width)| {
                let index = strip
                    .columns()
                    .position(|candidate| std::ptr::eq(candidate, column))?;
                Some((index, i64::from(left), i64::from(width)))
            })
            .collect::<Vec<_>>();
        let origin = strip_offset.map_or(viewport.min, |offset| offset.0);
        for (index, left, width) in columns {
            let Some((column, _participants)) =
                tabs_participants(strip, index, viewport_size, &command_windows)
            else {
                continue;
            };
            let Some(items) = strip.column_height_items(index) else {
                continue;
            };
            let Some(stack_items) = strip.columns().nth(index) else {
                continue;
            };
            let crate::ecs::layout::Column::Stack(stack_items) = stack_items else {
                continue;
            };
            let minimums = items
                .iter()
                .map(|item| {
                    let minimum = item
                        .native_height_constraint
                        .map_or(0, |constraint| i64::from(constraint.min));
                    (item.id, minimum)
                })
                .collect::<Vec<_>>();
            let column_slot = SlotRect {
                origin: SlotPoint { x: left, y: 0 },
                width,
                height: viewport_height,
            };
            let viewport_slot = SlotRect {
                origin: SlotPoint { x: 0, y: 0 },
                width: viewport_width,
                height: viewport_height,
            };
            let TabsBarPlacement::Placed(slot) = place_tabs_bar(
                column_slot,
                viewport_slot,
                bar_height,
                bar_position,
                &minimums,
            ) else {
                // The bar is suppressed for this column: keep the full-height
                // Column Tabs presentation and draw no bar, rather than writing a
                // frame macOS would refuse.
                continue;
            };
            let active = active_item(strip_entity, column, &selection, focused, strip, index);
            let icons = icon_sources(items, stack_items, focused, active)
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
            let Some(rect) = bar_rect(origin, slot.bar) else {
                continue;
            };
            if !rect.is_drawable() {
                continue;
            }
            tracing::trace!(
                display_id,
                space = strip.id(),
                column = column.0,
                bar_side = bar_position.as_str(),
                bar_y = slot.bar.origin.y,
                content_height = slot.content.height,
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
                icons,
            });
        }
    }

    bars.update(plans);
}

/// Converts one slot-space bar rectangle, which is viewport-relative, into the
/// global points an `AppKit` panel is placed with.
fn bar_rect(origin: crate::manager::Origin, bar: SlotRect) -> Option<BarRect> {
    let points = |value: i64| i32::try_from(value).ok().map(f64::from);
    let x = i32::try_from(bar.origin.x).ok()?.checked_add(origin.x)?;
    let y = i32::try_from(bar.origin.y).ok()?.checked_add(origin.y)?;
    Some(BarRect::new(
        f64::from(x),
        f64::from(y),
        points(bar.width)?,
        points(bar.height)?,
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
    items: &[crate::ecs::layout::StackItemState],
    stack_items: &[crate::ecs::layout::StackItem],
    focused: Option<Entity>,
    active: Option<StackItemId>,
) -> Vec<IconSource> {
    items
        .iter()
        .zip(stack_items)
        .filter_map(|(item, stack_item)| {
            let window = stack_item
                .representative(focused.filter(|focused| item.members.contains(focused)))?;
            Some(IconSource {
                item: item.id,
                window,
                active: active == Some(item.id),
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
        .filter(|item| items.iter().any(|candidate| candidate.id == *item));
    if remembered.is_some() {
        return remembered;
    }
    focused
        .and_then(|focused| {
            items
                .iter()
                .find(|item| item.members.contains(&focused))
                .map(|item| item.id)
        })
        .or_else(|| items.first().map(|item| item.id))
}

#[cfg(test)]
mod tests;
