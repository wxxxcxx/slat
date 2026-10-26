use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Has;
use bevy::ecs::system::{Query, Res, SystemParam};

use crate::config::Config;
use crate::ecs::display_attribution::{best_overlapping_display, shows_more_than_sliver};
use crate::ecs::layout::{Column, LayoutStrip, StackItem};
use crate::ecs::native_space::{NativeSpace, SpaceControl, VisibleNativeSpaceMarker};
use crate::ecs::params::Windows;
use crate::ecs::topology::SpaceMemberships;
use crate::ecs::{ActiveDisplayMarker, ActiveWorkspaceMarker};
use crate::manager::{Application, Display, WindowManager};
use crate::platform::{WinID, WorkspaceId};
use spool_shared_types::windowset::{ColumnSet, StackItemSet, WindowRec, WindowSet};

pub use spool_shared_types::state::{
    ActiveState as SpoolActiveState, DisplayState as SpoolDisplayState, Frame,
    QueryState as SpoolQueryState, SpaceCapabilities, SpaceState as SpoolSpaceState, StateEvent,
    StateQueryKind, WindowState as SpoolWindowState,
};

/// The world access [`QueryStateParams::extract`] needs, bundled so callers (the
/// socket query handler, the embedded Lua runtime) take one parameter instead
/// of six.
type QueryWorkspaceProjection = (
    &'static ChildOf,
    &'static LayoutStrip,
    &'static NativeSpace,
    Has<ActiveWorkspaceMarker>,
    Has<VisibleNativeSpaceMarker>,
);

#[derive(SystemParam)]
pub struct QueryStateParams<'w, 's> {
    workspaces: Query<'w, 's, QueryWorkspaceProjection>,
    displays: Query<'w, 's, (&'static Display, Entity, Has<ActiveDisplayMarker>)>,
    windows: Windows<'w, 's>,
    apps: Query<'w, 's, &'static Application>,
    declared: Query<'w, 's, &'static crate::ecs::native_space::DeclaredSpace>,
    window_manager: Res<'w, WindowManager>,
    topology: Res<'w, super::topology::NativeTopology>,
    layout_session: Res<'w, super::layout_snapshot::LayoutSession>,
    config: Res<'w, Config>,
}

impl QueryStateParams<'_, '_> {
    /// The window queries backing the extract, for callers that also need to
    /// look a window up directly rather than through the state document.
    pub fn windows(&self) -> &Windows<'_, '_> {
        &self.windows
    }

    /// The authoritative menu-bar band for each display, keyed by display id.
    ///
    /// This is the one source the Bar reads; absence means the projection has no
    /// corresponding ECS display, so the Bar falls back to its own observation.
    pub(crate) fn menu_band_by_display(&self) -> HashMap<u32, i32> {
        self.displays
            .iter()
            .map(|(display, _, _)| (display.id(), display.menubar_height()))
            .collect()
    }

    fn space_is_visible(&self, child: &ChildOf, strip: &LayoutStrip) -> bool {
        self.displays
            .get(child.parent())
            .is_ok_and(|(display, _, _)| {
                self.topology.visible_space(display.id()) == Some(strip.id())
            })
    }

    /// Membership answers for one epoch, asked a Space at a time.
    ///
    /// Use this when the caller also answers per-Space questions: it takes the
    /// scan once and reads a Space on its own when the scan could not cover it,
    /// rather than publishing nothing for every Space.
    pub(crate) fn space_memberships(&self) -> SpaceMemberships<'_> {
        self.topology.space_memberships(&self.window_manager)
    }

    /// Tracked floating windows by native window id.
    ///
    /// A native fullscreen window is included: it has left the tiling layout, so
    /// the Bar and the window set place it the same way they place a float.
    pub(crate) fn floating_windows(&self) -> HashMap<WinID, Entity> {
        self.windows
            .iter()
            .filter_map(|(window, entity)| {
                (self
                    .windows
                    .get_tracked(entity)
                    .is_some_and(|(_, _, state)| state.is_floating())
                    || self.windows.is_native_fullscreen(entity))
                .then_some((window.id(), entity))
            })
            .collect()
    }

    /// Each float's Space comes from its retained declaration, so a failing
    /// native membership scan never moves a window the Bar is already drawing.
    /// The order within a Space is the tracked-window order, which is stable
    /// frame to frame; it is not the native list's order, because reading that
    /// list is exactly the scan this path must not depend on.
    fn floating_by_space(
        &self,
        floating: &HashMap<WinID, Entity>,
    ) -> HashMap<WorkspaceId, Vec<Entity>> {
        let mut by_space: HashMap<WorkspaceId, Vec<Entity>> = HashMap::new();
        if floating.is_empty() {
            return by_space;
        }
        for (window, entity) in self.windows.iter() {
            if !floating.contains_key(&window.id()) {
                continue;
            }
            let Some(space) = self
                .declared
                .get(entity)
                .ok()
                .and_then(|declared| declared.observed)
            else {
                continue;
            };
            by_space.entry(space).or_default().push(entity);
        }
        by_space
    }
}

/// Reads the layout as the tree a script transforms. Unlike
/// [`QueryStateParams::extract`], which flattens each workspace into a list of
/// windows, this keeps the strip's column structure — needed for `ws:swap`,
/// `ws:east`, `ws:stack` and friends to know what is beside what.
impl QueryStateParams<'_, '_> {
    pub fn extract_window_set(&self) -> WindowSet {
        let floating = self.floating_windows();
        self.window_set(&floating)
    }

    /// The same read model from a float set the caller already took.
    pub(crate) fn window_set(&self, floating: &HashMap<WinID, Entity>) -> WindowSet {
        use spool_shared_types::windowset::{DisplaySet, WorkspaceSet};

        let focused_entity = self.windows.focused().map(|(_, entity)| entity);
        let sliver_width = self.config.sliver_width();
        let floating_by_space = self.floating_by_space(floating);

        // Group the workspace strips by the display entity that owns them, so
        // each display can be built with its own workspaces in one pass.
        let mut strips_by_display: HashMap<Entity, Vec<WorkspaceSet>> = HashMap::new();
        for (child, strip, native, _, _) in self.workspaces {
            let space_visible = self.space_is_visible(child, strip);
            let columns = strip
                .columns()
                .enumerate()
                .filter_map(|(index, column)| {
                    self.column_record(
                        column,
                        strip.width_ratio(index),
                        focused_entity,
                        sliver_width,
                        space_visible,
                    )
                })
                .collect();
            // Native membership, not visibility or a remembered strip, owns a float's Space.
            let floating = floating_by_space
                .get(&strip.id())
                .into_iter()
                .flatten()
                .copied()
                .filter_map(|entity| {
                    self.window_record(entity, focused_entity, sliver_width, space_visible)
                })
                .collect();

            strips_by_display
                .entry(child.parent())
                .or_default()
                .push(WorkspaceSet {
                    space_id: strip.id(),
                    ordinal: native.ordinal,
                    active: space_visible,
                    columns: std::sync::Arc::new(columns),
                    floating: std::sync::Arc::new(floating),
                });
        }

        let displays = self
            .displays
            .iter()
            .map(|(display, entity, _)| {
                let screen = display.screen_area();
                let usable = display.safe_area();
                let mut workspaces = strips_by_display.remove(&entity).unwrap_or_default();
                workspaces.sort_by_key(|workspace| workspace.ordinal);
                DisplaySet {
                    id: display.id(),
                    frame: Frame {
                        x: usable.min.x,
                        y: usable.min.y,
                        width: usable.width(),
                        height: usable.height(),
                    },
                    screen_area: Frame {
                        x: screen.min.x,
                        y: screen.min.y,
                        width: screen.width(),
                        height: screen.height(),
                    },
                    active: self.topology.active_display() == Some(display.id()),
                    workspaces: std::sync::Arc::new(workspaces),
                }
            })
            .collect();

        let focused = focused_entity
            .and_then(|entity| self.windows.get(entity))
            .map(|window| window.id());
        WindowSet::new(displays, focused).with_snapshot(
            self.layout_session
                .capture(&self.windows, self.workspaces.iter().map(|row| row.1)),
        )
    }

    fn column_record(
        &self,
        column: &Column,
        width_ratio: Option<f64>,
        focused: Option<Entity>,
        sliver_width: i32,
        space_visible: bool,
    ) -> Option<ColumnSet> {
        let project_item = |members: &[Entity]| {
            let mut tiled = Vec::new();
            for &entity in members {
                let Some(record) = self.window_record(entity, focused, sliver_width, space_visible)
                else {
                    continue;
                };
                if !record.floating {
                    tiled.push(record);
                }
            }
            StackItemSet::from_windows(tiled)
        };
        let items = match column {
            Column::Single(entity) => project_item(std::slice::from_ref(entity))
                .into_iter()
                .collect(),
            Column::NativeTabs(members) => project_item(members).into_iter().collect(),
            Column::Stack(items) => items
                .iter()
                .filter_map(|item| match item {
                    StackItem::Single(entity) => project_item(std::slice::from_ref(entity)),
                    StackItem::NativeTabs(members) => project_item(members),
                })
                .collect(),
        };
        let mut projected = ColumnSet::from_items(items, width_ratio)?;
        let selected = column
            .representative(focused)
            .and_then(|top| self.windows.get(top).map(|window| window.id()))
            .and_then(|id| projected.windows().position(|window| window.id == id))
            .unwrap_or(0);
        projected.selected = selected;
        Some(projected)
    }

    /// One window, as a script sees it. `None` for an entity that is no longer
    /// a window we know anything about.
    fn window_record(
        &self,
        entity: Entity,
        focused: Option<Entity>,
        sliver_width: i32,
        space_visible: bool,
    ) -> Option<WindowRec> {
        let window = self.window_state(entity, focused, sliver_width, space_visible)?;
        Some(WindowRec {
            id: window.window_id,
            app_name: window.app_name,
            bundle_id: window.bundle_id,
            title: window.title,
            frame: window.frame,
            floating: window.floating,
            visible: window.visible,
            focused: window.focused,
        })
    }

    fn window_state(
        &self,
        entity: Entity,
        focused: Option<Entity>,
        sliver_width: i32,
        space_visible: bool,
    ) -> Option<SpoolWindowState> {
        let (window, _, state) = self.windows.get_tracked(entity)?;
        let (_, _, app_entity) = self.windows.get_parent(entity)?;
        let app = self.apps.get(app_entity).ok()?;
        let frame = self.windows.observed_frame(entity);
        // Minimized and hidden windows are never on screen, whatever their last
        // known frame says.
        let hidden = !state.is_visible();
        let visibility = frame
            .and_then(|frame| {
                best_overlapping_display(
                    frame,
                    self.displays
                        .iter()
                        .map(|(display, _, _)| (display.id(), display.screen_area())),
                )
            })
            .map(|(display_id, overlap)| {
                (display_id, shows_more_than_sliver(overlap, sliver_width))
            })
            .map(|(display, visible)| (display, space_visible && visible && !hidden));

        // `visible` below is that geometric predicate: the window is not
        // minimized, hidden or parked, the native Space is observed visible,
        // and a display overlaps the frame by more than the sliver. It is
        // exactly the inspection row's presence `state.present` (not
        // minimized/hidden/parked) AND the Space-visible AND the sliver
        // overlap; the inspection row's geometric answer is `state.on_screen`.
        // See `docs/NATIVE_INSPECTION.md`.
        Some(SpoolWindowState {
            window_id: window.id(),
            app_name: app.name().to_string(),
            bundle_id: app.bundle_id().unwrap_or_default().clone(),
            title: window.title().unwrap_or_default(),
            frame: frame.map(|frame| Frame {
                x: frame.min.x,
                y: frame.min.y,
                width: frame.width(),
                height: frame.height(),
            }),
            floating: state.is_floating(),
            display_id: visibility.map(|(display, _)| display),
            visible: visibility.is_some_and(|(_, visible)| visible),
            focused: focused == Some(entity),
        })
    }

    /// The active Space's focus projection: the confirmed focus entity, scoped to
    /// the active Space's own row.
    ///
    /// The membership test reads the same entity list the row records were built
    /// from, so there is no third predicate. `None` covers both "no focus" and
    /// "focus is outside the active Space"; the Space document still marks the
    /// window (`spaces[].windows[].focused`), which is how the divergence stays
    /// explicit. When the entity is a member, the record is built by the same
    /// `window_state` used for the row, so the four fields share one source.
    fn active_focus_projection(
        &self,
        focused: Option<Entity>,
        row_entities: &[Entity],
    ) -> Option<SpoolWindowState> {
        let focused = focused?;
        if !row_entities.contains(&focused) {
            return None;
        }
        self.window_state(focused, Some(focused), self.config.sliver_width(), false)
    }
}

/// Builds the query/subscribe state document from the ECS world.
impl QueryStateParams<'_, '_> {
    #[allow(clippy::too_many_lines)]
    #[allow(
        clippy::unnecessary_wraps,
        reason = "preserve the query adapter Result contract; unknown observations are represented in the payload"
    )]
    pub fn extract(&self) -> crate::errors::Result<SpoolQueryState> {
        let floating = self.floating_windows();
        self.query_state(&floating)
    }

    /// The same read model from a float set the caller already took.
    #[allow(clippy::too_many_lines)]
    #[allow(
        clippy::unnecessary_wraps,
        reason = "preserve the query adapter Result contract; unknown observations are represented in the payload"
    )]
    pub(crate) fn query_state(
        &self,
        floating_by_window: &HashMap<WinID, Entity>,
    ) -> crate::errors::Result<SpoolQueryState> {
        let Self {
            workspaces,
            displays,
            windows,
            window_manager,
            config,
            ..
        } = self;
        let focused_entity = windows.focused().map(|(_, entity)| entity);
        let sliver_width = config.sliver_width();
        let floating = self.floating_by_space(floating_by_window);

        let active_display = displays
            .iter()
            .find_map(|(display, entity, active)| active.then_some((display.id(), entity)));

        let mut windows_by_space: HashMap<WorkspaceId, Vec<SpoolWindowState>> = HashMap::new();
        let mut active = SpoolActiveState {
            display_id: active_display.map(|(display_id, _)| display_id),
            ..SpoolActiveState::default()
        };

        for (child, strip, _, active_workspace, _) in workspaces {
            let space_visible = self.space_is_visible(child, strip);
            let floating = floating.get(&strip.id()).into_iter().flatten().copied();
            // The row's entity list is the one membership test the focus
            // projection uses, so it is built once here and reused rather than
            // re-derived: tiled strip members filtered to tracked tiled windows,
            // then this Space's floats — the same construction the records use.
            let row_entities = strip
                .all_windows()
                .into_iter()
                .filter(|&entity| {
                    windows
                        .get_tracked(entity)
                        .is_some_and(|(_, _, state)| state.is_tiled())
                })
                .chain(floating)
                .collect::<Vec<_>>();
            let row_windows = row_entities
                .iter()
                .filter_map(|&entity| {
                    self.window_state(entity, focused_entity, sliver_width, space_visible)
                })
                .collect::<Vec<_>>();

            if active_workspace {
                active.space_id = Some(strip.id());
                if let Some(window) = self.active_focus_projection(focused_entity, &row_entities) {
                    active.focused_window_id = Some(window.window_id);
                    active.focused_bundle_id = Some(window.bundle_id);
                    active.focused_app_name = Some(window.app_name);
                    active.focused_window_title = Some(window.title);
                }
            }

            windows_by_space
                .entry(strip.id())
                .or_default()
                .extend(row_windows);

            if active_workspace
                && let Some((display_id, display_entity)) = active_display
                && child.parent() == display_entity
            {
                active.display_id = Some(display_id);
            }
        }

        let display_ids = displays
            .iter()
            .map(|(display, entity, _)| (entity, display.id()))
            .collect::<HashMap<_, _>>();
        let visible_spaces = workspaces
            .iter()
            .filter_map(|(child, strip, _, _, _)| {
                self.space_is_visible(child, strip)
                    .then_some((child.parent(), strip.id()))
            })
            .collect::<HashMap<_, _>>();
        let mut display_states = displays
            .iter()
            .map(|(display, entity, display_active)| SpoolDisplayState {
                display_id: display.id(),
                active: display_active,
                visible_space_id: visible_spaces.get(&entity).copied(),
            })
            .collect::<Vec<_>>();
        display_states.sort_by_key(|display| display.display_id);

        let mut spaces = Vec::new();
        for (child, strip, native, _, _) in workspaces {
            let Some(display_id) = display_ids.get(&child.parent()).copied() else {
                continue;
            };
            let mut space_windows = windows_by_space.remove(&strip.id()).unwrap_or_default();
            // The vector was built by traversing LayoutStrip columns, so its
            // order is semantic. Deduplicate stably in case transient duplicate
            // strips project the same entity; sorting by ID would falsify it.
            let mut seen = HashSet::new();
            space_windows.retain(|window| seen.insert(window.window_id));
            spaces.push(SpoolSpaceState {
                space_id: strip.id(),
                display_id,
                ordinal: native.ordinal,
                kind: native.kind,
                visible: self.space_is_visible(child, strip),
                focused: active.space_id == Some(strip.id()),
                windows: space_windows,
            });
        }
        spaces.sort_by_key(|space| (space.display_id, space.ordinal));

        Ok(SpoolQueryState {
            version: 3,
            timestamp: now_timestamp(),
            active,
            capabilities: {
                let capabilities = SpaceControl::effective(config, window_manager).capabilities();
                SpaceCapabilities {
                    move_windows: capabilities.move_windows,
                    focus: capabilities.focus,
                    create: capabilities.create,
                    delete: capabilities.delete,
                }
            },
            displays: display_states,
            spaces,
        })
    }
}

fn now_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
