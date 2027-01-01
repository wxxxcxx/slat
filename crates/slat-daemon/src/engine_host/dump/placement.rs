use super::*;
use slat_platform_api::legacy::LayoutMemoryExt;

type LayoutMemory = slat_core::LayoutMemory<
    slat_platform_api::legacy::LayoutEffect,
    slat_platform_api::legacy::WindowLimits,
>;

pub(in crate::engine_host) struct DumpWindowPlacement<'a> {
    pub(in crate::engine_host) slot: Option<usize>,
    pub(in crate::engine_host) layer: slat_ipc::DumpLayer,
    pub(in crate::engine_host) layout: Option<Rect>,
    /// WindowServer bounds for the real window, read in the same dump call so
    /// the frame does not trail Slat's own writes behind the AX snapshot.
    pub(in crate::engine_host) real_bounds: Option<Rect>,
    pub(in crate::engine_host) memory: &'a LayoutMemory,
    pub(in crate::engine_host) focus_owner: &'a FocusOwner,
    /// The owning display of the Known Space, and the rule tier that named it.
    /// Both are `None` for an unowned Space.
    pub(in crate::engine_host) display_id: Option<&'a str>,
    pub(in crate::engine_host) owner_rule: Option<slat_ipc::DumpOwnerRule>,
}

fn container_json(
    node: &slat_platform_api::legacy::ContainerNode,
    focus_owner: FocusOwner,
    resolve_surface: &impl Fn(LogicalWindowId) -> Option<u32>,
) -> serde_json::Value {
    let container_id = ContainerId::tiling(node.id()).to_string();
    match node {
        slat_platform_api::legacy::ContainerNode::Leaf { window_id, .. } => serde_json::json!({
            "containerId": container_id,
            "kind": "leaf",
            "windowId": resolve_surface(*window_id).map(|id| id.to_string()),
            "focused": focus_owner == FocusOwner::Tiling(*window_id),
        }),
        slat_platform_api::legacy::ContainerNode::Split {
            orientation,
            children,
            ratios,
            ..
        } => serde_json::json!({
            "containerId": container_id,
            "kind": "split",
            "orientation": match orientation {
                slat_platform_api::legacy::SplitOrientation::Horizontal => "horizontal",
                slat_platform_api::legacy::SplitOrientation::Vertical => "vertical",
            },
            "ratios": ratios,
            "focused": false,
            "children": children.iter().map(|child| {
                container_json(child, focus_owner, resolve_surface)
            }).collect::<Vec<_>>(),
        }),
    }
}

pub(in crate::engine_host) fn dump_space_kind(
    kind: slat_platform_api::legacy::SpaceType,
) -> slat_ipc::DumpSpaceKind {
    match kind {
        slat_platform_api::legacy::SpaceType::UserDesktop => slat_ipc::DumpSpaceKind::UserDesktop,
        slat_platform_api::legacy::SpaceType::FullscreenApp => {
            slat_ipc::DumpSpaceKind::FullscreenApp
        }
        slat_platform_api::legacy::SpaceType::Other(_) => slat_ipc::DumpSpaceKind::Other,
    }
}

pub(in crate::engine_host) fn dump_owner_rule(
    rule: slat_platform_api::legacy::OwnerRule,
) -> slat_ipc::DumpOwnerRule {
    match rule {
        slat_platform_api::legacy::OwnerRule::Showing => slat_ipc::DumpOwnerRule::Showing,
        slat_platform_api::legacy::OwnerRule::ActiveShowing => {
            slat_ipc::DumpOwnerRule::ActiveShowing
        }
        slat_platform_api::legacy::OwnerRule::ListedOnly => slat_ipc::DumpOwnerRule::ListedOnly,
    }
}

pub(in crate::engine_host) fn dump_rect(rect: Rect) -> slat_ipc::DumpRect {
    slat_ipc::DumpRect::new(
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn tree_payload(&self) -> serde_json::Value {
        let displays = self.desktop.displays().unwrap_or_default();
        let spaces = self
            .spaces
            .known_spaces()
            .into_iter()
            .map(|space| {
                let owner = slat_platform_api::legacy::owner_display(&displays, space);
                let tree = self.spaces.tree_for_space(space);
                let floating = self.spaces.floating_layer_for_space(space);
                let focus_owner = self.spaces.focus_in_space(space, self.focus_event());
                let resolve_surface = |logical: LogicalWindowId| {
                    self.active_surface(logical).map(|surface| surface.0)
                };
                serde_json::json!({
                    "spaceId": space.0.to_string(),
                    "displayId": owner.map(|display| display.id.0.clone()).unwrap_or_default(),
                    "current": self.spaces.current_space() == Some(space),
                    "tree": tree.as_ref().and_then(|tree| tree.root()).map(|root| {
                        container_json(root, focus_owner, &resolve_surface)
                    }),
                    "floating": floating.map(|layer| layer.order().iter().map(|window_id| {
                        serde_json::json!({
                            "containerId": ContainerId::floating(*window_id).to_string(),
                            "windowId": resolve_surface(*window_id).map(|id| id.to_string()),
                            "focused": focus_owner == FocusOwner::Floating(*window_id),
                        })
                    }).collect::<Vec<_>>()).unwrap_or_default(),
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({"spaces": spaces})
    }

    /// Read-only debug snapshot assembled from cached layout state.
    ///
    /// This intentionally avoids `live_window`, `windows`, `size_limits`,
    /// snapshot preparation/commit, and reconcile scheduling. A `dump` must
    /// never turn a diagnostics command into an AX read or a layout write.
    pub(crate) fn dump_snapshot(&self) -> slat_ipc::DumpSnapshot {
        let (displays, displays_readable) = match self.desktop.displays() {
            Ok(displays) => (displays, true),
            Err(error) => {
                self.report_error("dump display inventory unreadable", error.to_string());
                (Vec::new(), false)
            }
        };
        let initialized_spaces = self.spaces.known_spaces();
        let mut spaces_by_display = BTreeMap::<
            String,
            Vec<(
                SpaceId,
                slat_platform_api::legacy::OwnerRule,
                Option<slat_ipc::DumpSpaceKind>,
            )>,
        >::new();
        let mut unowned_spaces = Vec::<SpaceId>::new();
        let mut placed = BTreeSet::<SpaceId>::new();

        for display in &displays {
            let Some(listed) = &display.spaces else {
                continue;
            };
            for space in listed {
                if !placed.insert(space.id) {
                    continue;
                }
                // A Space shared by several displays is grouped under the one
                // that owns it, the same answer presentation and restore use
                // (ADR-0035). The rule tier travels with the group so the dump
                // can say why this display was chosen.
                match slat_platform_api::legacy::owner_display_with_rule(&displays, space.id) {
                    Some(owned) => spaces_by_display
                        .entry(owned.display.id.0.clone())
                        .or_default()
                        .push((space.id, owned.rule, Some(dump_space_kind(space.kind)))),
                    None => unowned_spaces.push(space.id),
                }
            }
        }
        // A Known Space can outlive the display inventory that listed it (a
        // full-screen Space exiting, an unreadable inventory). Group it by the
        // same rule; when no display owns it, report it as unowned instead of
        // silently attaching it to the active display.
        for space in &initialized_spaces {
            if !placed.insert(*space) {
                continue;
            }
            match slat_platform_api::legacy::owner_display_with_rule(&displays, *space) {
                Some(owned) => spaces_by_display
                    .entry(owned.display.id.0.clone())
                    .or_default()
                    .push((*space, owned.rule, None)),
                None => unowned_spaces.push(*space),
            }
        }
        for spaces in spaces_by_display.values_mut() {
            spaces.sort_by_key(|(space, _, _)| *space);
            spaces.dedup_by_key(|(space, _, _)| *space);
        }
        unowned_spaces.sort_unstable();
        unowned_spaces.dedup();

        // The AX facts trail Slat's own window writes until the next snapshot
        // generation publishes. A dump is a diagnostic, so prefer the immediate
        // WindowServer bounds for the real frame and keep AX facts for titles.
        let mut window_bounds = self
            .desktop
            .window_rects(None)
            .map(|windows| {
                windows
                    .into_iter()
                    .filter_map(|window| Some((window.id, window.cg_bounds?)))
                    .collect::<HashMap<WindowId, Rect>>()
            })
            .unwrap_or_default();
        // `window_rects` enumerates on-screen windows only, so a window in a
        // background Space is absent even though WindowServer still knows its
        // live frame. Ask WindowServer by id for the managed windows that were
        // missing, instead of letting the dump fall back to an old AX snapshot.
        let missing_surfaces = self
            .spaces
            .managed_window_ids()
            .into_iter()
            .filter_map(|logical| self.active_surface(logical))
            .filter(|surface| !window_bounds.contains_key(surface))
            .collect::<Vec<_>>();
        if !missing_surfaces.is_empty() {
            match self.desktop.window_server_windows(&missing_surfaces) {
                Ok(windows) => {
                    for window in windows {
                        if let Some(bounds) = window.cg_bounds {
                            window_bounds.insert(window.id, bounds);
                        }
                    }
                }
                Err(error) => self.report_error(
                    "dump background window bounds unreadable",
                    error.to_string(),
                ),
            }
        }
        // `kCGWindowIsOnscreen` is not Space-scoped, so the dump's `visible`
        // column cannot come from it alone. Membership in a Visible Space is
        // the Space-scoped fact; when either read is unavailable the answer is
        // unknown rather than a misleading default.
        let visible_spaces: Option<BTreeSet<SpaceId>> = match self.visible_spaces() {
            Ok(spaces) if !spaces.is_empty() => {
                Some(spaces.into_iter().map(|(space, _)| space).collect())
            }
            Ok(_) => {
                self.report_error(
                    "dump Visible Space unreadable",
                    "no display reported a current Space and no active Space was readable".into(),
                );
                None
            }
            Err(error) => {
                self.report_error("dump Visible Space unreadable", error);
                None
            }
        };
        let mut unreadable_membership = Vec::new();
        let mut dump_displays = Vec::with_capacity(displays.len());
        for display in &displays {
            let mut dump_spaces = Vec::new();
            if let Some(spaces) = spaces_by_display.remove(&display.id.0) {
                for (space, rule, kind) in spaces {
                    dump_spaces.push(self.dump_space(
                        space,
                        Some((display, rule)),
                        kind,
                        &window_bounds,
                        visible_spaces.as_ref(),
                        &mut unreadable_membership,
                    ));
                }
            }
            dump_displays.push(slat_ipc::DumpDisplay {
                display_id: display.id.0.clone(),
                name: display.name.clone(),
                frame: dump_rect(display.frame),
                active: display.is_active,
                main: display.is_active,
                spaces_readable: display.spaces.is_some(),
                spaces: dump_spaces,
            });
        }
        let mut dump_unowned_spaces = Vec::with_capacity(unowned_spaces.len());
        for space in unowned_spaces {
            dump_unowned_spaces.push(self.dump_space(
                space,
                None,
                None,
                &window_bounds,
                visible_spaces.as_ref(),
                &mut unreadable_membership,
            ));
        }
        if !unreadable_membership.is_empty() {
            self.report_error(
                "dump window Space membership unreadable",
                format!("{unreadable_membership:?}"),
            );
        }

        slat_ipc::DumpSnapshot {
            schema: slat_ipc::RPC_SCHEMA.into(),
            displays_readable,
            displays: dump_displays,
            unowned_spaces: dump_unowned_spaces,
        }
    }

    fn dump_space(
        &self,
        space: SpaceId,
        owner: Option<(&DisplayInfo, slat_platform_api::legacy::OwnerRule)>,
        kind: Option<slat_ipc::DumpSpaceKind>,
        window_bounds: &HashMap<WindowId, Rect>,
        visible_spaces: Option<&BTreeSet<SpaceId>>,
        unreadable_membership: &mut Vec<WindowId>,
    ) -> slat_ipc::DumpSpace {
        let (display_id, owner_rule, current) = match owner {
            Some((display, rule)) => (
                Some(display.id.0.clone()),
                Some(dump_owner_rule(rule)),
                display.current_space == Some(space),
            ),
            None => (None, None, false),
        };
        let focus_owner = self.spaces.focus_in_space(space, self.focus_event());
        let view = self.spaces.view(space);
        let mut windows = Vec::new();

        if let Some(view) = view {
            let tree = view.spine_tree();
            // Layout is computed against the owning display's visible frame.
            // An unowned Space has no display to clamp against, so it reports
            // no computed layout rather than borrowing a guessed one.
            let layouts = owner.map(|(display, _)| tree.compute_layout(display.visible_frame));
            let chain = view.window_chain();
            for (slot, entry) in chain.entries().iter().enumerate() {
                let Some(surface) = self.active_surface(entry.window_id) else {
                    continue;
                };
                let node_id = tree
                    .root()
                    .and_then(|root| root.find_leaf(entry.window_id))
                    .map(|(node_id, _)| node_id);
                windows.push(self.dump_window(
                    space,
                    entry.window_id,
                    surface,
                    DumpWindowPlacement {
                        slot: Some(slot),
                        layer: slat_ipc::DumpLayer::Tiling,
                        layout: node_id.and_then(|node_id| {
                            layouts
                                .as_ref()
                                .and_then(|layouts| layouts.get(&node_id).copied())
                        }),
                        real_bounds: window_bounds.get(&surface).copied(),
                        memory: view.layout_memory(),
                        focus_owner: &focus_owner,
                        display_id: display_id.as_deref(),
                        owner_rule,
                    },
                    visible_spaces,
                    unreadable_membership,
                ));
            }
            for window_id in view.floating_layer().order() {
                let Some(surface) = self.active_surface(*window_id) else {
                    continue;
                };
                windows.push(
                    self.dump_window(
                        space,
                        *window_id,
                        surface,
                        DumpWindowPlacement {
                            slot: None,
                            layer: slat_ipc::DumpLayer::Floating,
                            layout: view.layout_memory().state_for_window(*window_id).map(
                                |state| match state {
                                    slat_platform_api::legacy::WindowTileState::Normal {
                                        frame,
                                    }
                                    | slat_platform_api::legacy::WindowTileState::Centered {
                                        frame,
                                        ..
                                    } => frame,
                                    slat_platform_api::legacy::WindowTileState::SnapshotProxy {
                                        proxy_rect,
                                        ..
                                    } => proxy_rect,
                                },
                            ),
                            real_bounds: window_bounds.get(&surface).copied(),
                            memory: view.layout_memory(),
                            focus_owner: &focus_owner,
                            display_id: display_id.as_deref(),
                            owner_rule,
                        },
                        visible_spaces,
                        unreadable_membership,
                    ),
                );
            }
        }

        let mut dump_space = slat_ipc::DumpSpace {
            id: space.0,
            current,
            engine_current: self.spaces.current_space() == Some(space),
            display_id,
            kind,
            owner_rule,
            windows,
        };
        dump_space.sort_windows();
        dump_space
    }

    /// Whether a window's rule verdict came from startup adoption or from
    /// appearing after the daemon started.
    ///
    /// `None` when window rules are off (disabled or no rules configured):
    /// there is no verdict whose origin could be labelled.
    pub(in crate::engine_host) fn rule_source_label(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<String> {
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return None;
        }
        Some(
            if self.rule_ledgers.is_startup_window(window_id) {
                "startup"
            } else {
                "new"
            }
            .to_owned(),
        )
    }
}
