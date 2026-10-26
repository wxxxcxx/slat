use std::collections::HashMap;

use bevy::ecs::entity::Entity;
use spool_shared_types::state::{QueryState, SpaceKind};
use spool_shared_types::windowset::{ColumnKind, WindowSet};

use crate::platform::WinID;

/// A Bar window's presentation identity: which window an icon stands for.
///
/// Separate from the native id the icon's commands target. A Space handover
/// rebinds a window's native surface without the window becoming a different
/// window, so identity is never the native id and is never derived from one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresentationKey {
    /// A window the ECS tracks, identified by its full entity: index and
    /// generation, so a reused index is a different window and never inherits
    /// the dead one's icon.
    Tracked(Entity),
    /// A row the state document supplied, which carries only a native id. The
    /// runtime projection replaces every such row with `Tracked`; this variant
    /// exists so the document-only snapshot can be built at all, and is what
    /// test fixtures use.
    SnapshotNative(WinID),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarSnapshot {
    pub can_focus_spaces: bool,
    pub can_move_windows: bool,
    /// Whether a system overview (Mission Control or Show Desktop) is showing.
    ///
    /// The overview takes the whole menu-bar band for its own Spaces strip, so
    /// a Bar drawn there would be a control the user can see but cannot use.
    /// The Bar hides for as long as this holds.
    pub overview_active: bool,
    pub displays: Vec<BarDisplay>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarDisplay {
    pub id: u32,
    pub frame: spool_shared_types::state::Frame,
    pub active: bool,
    /// The authoritative menu-bar band for this display, from the ECS.
    ///
    /// `None` means the projection carried no ECS component for this display, so
    /// the Bar falls back to its own native observation. `Some(0)` is an
    /// authoritative "no reserved band" and must not fall back.
    pub band: Option<i32>,
    pub spaces: Vec<BarSpace>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarSpace {
    pub id: u64,
    pub ordinal: u32,
    pub kind: SpaceKind,
    pub visible: bool,
    pub focused: bool,
    pub columns: Vec<BarColumn>,
    pub floating: Vec<BarWindow>,
}

impl BarSpace {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.floating.is_empty()
    }

    pub fn windows(&self) -> impl Iterator<Item = &BarWindow> {
        self.columns
            .iter()
            .flat_map(|column| column.items.iter())
            .chain(self.floating.iter())
    }
}

/// One bar column: one painted icon per logical window item, top to bottom.
///
/// A native tab group is one logical item, so it paints one icon whose title and
/// id follow the currently selected tab. `kind` is derived from the item count
/// and never selects a different presentation path.
#[derive(Clone, Debug, PartialEq)]
pub struct BarColumn {
    pub kind: ColumnKind,
    pub selected: usize,
    pub items: Vec<BarWindow>,
}

impl BarColumn {
    /// The item this column presents as its anchor: the focused one, or the
    /// first. A column's identity across frames is this item's window identity,
    /// not the native id it happens to bind to.
    #[must_use]
    pub fn anchor(&self) -> Option<&BarWindow> {
        self.items.get(self.selected).or_else(|| self.items.first())
    }

    #[must_use]
    pub fn anchor_window_id(&self) -> Option<i32> {
        self.items
            .get(self.selected)
            .or_else(|| self.items.first())
            .map(|window| window.id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarWindow {
    /// Stable presentation identity. Distinct from `id`, which is the native
    /// target a command currently resolves to and changes on a handover.
    pub key: PresentationKey,
    /// The native id commands and native writes target right now.
    pub id: i32,
    pub bundle_id: String,
    pub app_name: String,
    pub title: String,
    pub focused: bool,
    pub visible: bool,
    /// Whether native operations may address this window right now.
    ///
    /// Distinct from `visible`: a window in an inactive Space is drawn and
    /// meaningful to click, while one whose native surface is unresolved — a
    /// Space handover's pending target — is still painted where it is, but must
    /// not be commanded, because the only id available for it is stale.
    pub native_operable: bool,
}

impl BarSnapshot {
    #[must_use]
    pub fn from_state(state: &QueryState, layout: &WindowSet) -> Self {
        let spaces = state
            .spaces
            .iter()
            .map(|space| (space.space_id, space))
            .collect::<HashMap<_, _>>();

        let mut displays = layout
            .displays()
            .iter()
            .map(|display| {
                let mut display_spaces = display
                    .workspaces
                    .iter()
                    .map(|workspace| {
                        let state_space = spaces.get(&workspace.space_id).copied();
                        let columns = workspace
                            .columns
                            .iter()
                            .filter_map(|column| {
                                // One icon per logical item. A native tab group is
                                // one item, so it shows only its selected tab.
                                let mut selected = None;
                                let mut offset = 0;
                                let mut items = Vec::new();
                                for item in column.items.iter() {
                                    let windows = item.windows();
                                    if windows.is_empty() {
                                        continue;
                                    }
                                    if column.selected >= offset
                                        && column.selected < offset + windows.len()
                                    {
                                        selected = Some(items.len());
                                    }
                                    // The item's representative is the selected tab
                                    // when the column's top falls inside it.
                                    let index = column
                                        .selected
                                        .saturating_sub(offset)
                                        .min(windows.len() - 1);
                                    items.push(BarWindow::from(&windows[index]));
                                    offset += windows.len();
                                }
                                if items.is_empty() {
                                    return None;
                                }
                                Some(BarColumn {
                                    kind: column.kind,
                                    selected: selected.unwrap_or(0),
                                    items,
                                })
                            })
                            .collect();
                        BarSpace {
                            id: workspace.space_id,
                            ordinal: workspace.ordinal,
                            kind: state_space.map_or(SpaceKind::User, |space| space.kind),
                            visible: state_space.is_some_and(|space| space.visible),
                            focused: state_space.is_some_and(|space| space.focused),
                            columns,
                            floating: workspace.floating.iter().map(BarWindow::from).collect(),
                        }
                    })
                    .collect::<Vec<_>>();
                display_spaces.sort_by_key(|space| space.ordinal);
                BarDisplay {
                    id: display.id,
                    frame: display.frame,
                    active: display.active,
                    band: None,
                    spaces: display_spaces,
                }
            })
            .collect::<Vec<_>>();
        displays.sort_by_key(|display| (display.frame.x, display.frame.y));

        Self {
            can_focus_spaces: state.capabilities.focus,
            can_move_windows: state.capabilities.move_windows,
            overview_active: false,
            displays,
        }
    }

    /// Records whether a system overview is showing.
    ///
    /// Kept out of [`Self::from_state`] because the overview is live application
    /// state, not part of the observed projection the document carries.
    #[must_use]
    pub fn with_overview(mut self, active: bool) -> Self {
        self.overview_active = active;
        self
    }
}

impl From<&spool_shared_types::windowset::WindowRec> for BarWindow {
    fn from(window: &spool_shared_types::windowset::WindowRec) -> Self {
        Self {
            key: PresentationKey::SnapshotNative(window.id),
            id: window.id,
            bundle_id: window.bundle_id.clone(),
            app_name: window.app_name.clone(),
            title: window.title.clone(),
            focused: window.focused,
            visible: window.visible,
            native_operable: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use spool_shared_types::state::{
        ActiveState, DisplayState, QueryState, SpaceCapabilities, SpaceState,
    };
    use spool_shared_types::windowset::{
        ColumnKind, ColumnSet, DisplaySet, StackItemSet, WindowRec, WorkspaceSet,
    };

    use super::*;

    fn window(id: i32, focused: bool) -> WindowRec {
        WindowRec {
            id,
            app_name: format!("App {id}"),
            bundle_id: format!("com.example.{id}"),
            title: format!("Window {id}"),
            frame: None,
            floating: false,
            visible: true,
            focused,
        }
    }

    #[test]
    fn snapshot_combines_native_space_state_with_structured_columns() {
        let layout = WindowSet::new(
            vec![DisplaySet {
                id: 7,
                frame: spool_shared_types::state::Frame {
                    x: 0,
                    y: 0,
                    width: 1440,
                    height: 900,
                },
                screen_area: spool_shared_types::state::Frame {
                    x: 0,
                    y: 0,
                    width: 1440,
                    height: 900,
                },
                active: true,
                workspaces: Arc::new(vec![WorkspaceSet {
                    space_id: 42,
                    ordinal: 1,
                    active: true,
                    columns: Arc::new(vec![ColumnSet {
                        kind: ColumnKind::Stack,
                        width_ratio: Some(0.5),
                        selected: 1,
                        items: Arc::new(vec![
                            StackItemSet::Single(window(10, false)),
                            StackItemSet::TabGroup(Arc::new(vec![
                                window(11, true),
                                window(12, false),
                            ])),
                        ]),
                    }]),
                    floating: Arc::new(Vec::new()),
                }]),
            }],
            Some(11),
        );
        let state = QueryState {
            version: 3,
            timestamp: 0,
            active: ActiveState {
                display_id: Some(7),
                space_id: Some(42),
                focused_window_id: Some(11),
                focused_bundle_id: None,
                focused_app_name: None,
                focused_window_title: None,
            },
            capabilities: SpaceCapabilities {
                move_windows: true,
                focus: true,
                create: false,
                delete: false,
            },
            displays: vec![DisplayState {
                display_id: 7,
                active: true,
                visible_space_id: Some(42),
            }],
            spaces: vec![SpaceState {
                space_id: 42,
                display_id: 7,
                ordinal: 1,
                kind: SpaceKind::Fullscreen,
                visible: true,
                focused: true,
                windows: Vec::new(),
            }],
        };

        let snapshot = BarSnapshot::from_state(&state, &layout);
        let space = &snapshot.displays[0].spaces[0];
        assert_eq!(space.kind, SpaceKind::Fullscreen);
        assert!(space.visible);
        assert_eq!(
            space.columns[0]
                .items
                .iter()
                .map(|w| w.id)
                .collect::<Vec<_>>(),
            vec![10, 11]
        );
        assert_eq!(space.columns[0].selected, 1);
        assert_eq!(space.columns[0].anchor_window_id(), Some(11));
    }
}
