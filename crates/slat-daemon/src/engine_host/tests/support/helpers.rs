use super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use slat_platform_api::legacy::LogicalWindowId;

/// Slide one scripted window off its solved frame, so a layout pass that sees
/// it would have a changed rect to animate. The drift stays inside the display
/// (`dx` points inward): an off-screen live rect would settle instantly.
pub(crate) fn drift_scripted_window(
    state: &Rc<RefCell<ScriptedDesktopState>>,
    window: WindowId,
    dx: f64,
) {
    let mut state = state.borrow_mut();
    let live = state
        .windows
        .iter_mut()
        .find(|candidate| candidate.id() == window)
        .unwrap();
    let frame = live.frame.unwrap();
    live.frame = Some(Rect::new(
        frame.origin.x + dx,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
    ));
}

/// The post-command layout targets shared by the ticket-04 entry tests: the
/// spine tree's per-window frames after the command mutated the Known Space.
pub(crate) fn current_layout_targets(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) -> BTreeMap<slat_platform_api::legacy::LogicalWindowId, Rect> {
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    layouts
        .into_iter()
        .filter_map(|(node_id, frame)| {
            tree.find_node(node_id)
                .and_then(|node| node.window_id())
                .map(|window_id| (window_id, frame))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Test-only Known Space fixture
//
// An EngineHost scenario needs a representative Known Space world before it can
// exercise user-visible behaviour: specific ContainerIDs and ratios, a focused
// Container, recorded layout facts. Production offers those only through the
// behaviour operations on `KnownSpaces`, so the tests below never build a world
// inline — they declare a `KnownSpaceWorld` and import it in one call. This
// section is compiled only inside `#[cfg(test)] mod tests` and is unreachable
// from production code.
// ---------------------------------------------------------------------------

/// One focus move of an imported world.
pub(crate) enum WorldFocus {
    /// Focus the Container that holds this window in the world's Tree.
    Window(WindowId),
    /// Focus the root Container of the world's Tree, which is how a
    /// cross-Space move picks up a whole Tree.
    TreeRoot,
}

/// A complete Known Space world for one scenario.
pub(crate) struct KnownSpaceWorld {
    /// The Known Space to create and activate; `None` keeps the current one.
    pub(crate) space: Option<SpaceId>,
    pub(crate) tree: Option<slat_platform_api::legacy::ContainerNode>,
    /// Focus moves applied in order after the Tree is installed. Each one is a
    /// user focus move, so the Tree's MRU order ends up as the sequence says.
    pub(crate) focus: Vec<WorldFocus>,
    /// Drop the Space's recorded layout facts after the import.
    pub(crate) forget_layout_facts: bool,
}

impl KnownSpaceWorld {
    /// The world of the Known Space the host already activated.
    pub(crate) fn current() -> Self {
        Self {
            space: None,
            tree: None,
            focus: Vec::new(),
            forget_layout_facts: false,
        }
    }

    /// The world of `space`, created and activated by the import.
    pub(crate) fn in_space(space: SpaceId) -> Self {
        Self {
            space: Some(space),
            ..Self::current()
        }
    }

    pub(crate) fn tiled(mut self, tree: slat_platform_api::legacy::ContainerNode) -> Self {
        self.tree = Some(tree);
        self
    }

    pub(crate) fn focused_on_window(mut self, window: WindowId) -> Self {
        self.focus.push(WorldFocus::Window(window));
        self
    }

    pub(crate) fn focused_on_root(mut self) -> Self {
        self.focus.push(WorldFocus::TreeRoot);
        self
    }

    /// Scenarios that reason about the writes a layout pass makes start from a
    /// Space with no layout facts, so nothing they assert was already settled.
    pub(crate) fn without_layout_facts(mut self) -> Self {
        self.forget_layout_facts = true;
        self
    }
}

/// Imports `world` in one call.
pub(crate) fn import_world(spaces: &mut KnownSpaces, world: KnownSpaceWorld) -> Option<WindowId> {
    if let Some(space) = world.space {
        spaces.ensure_space(space);
        spaces.switch_space(space);
    }
    if let Some(tree) = world.tree {
        spaces.set_tree_root(Some(tree));
    }
    // The engine stores no focus, so a world states the focus *event* its
    // scenario models; callers that care write it with `note_focus_event`.
    let mut focused = None;
    for focus in world.focus {
        focused = Some(match focus {
            WorldFocus::Window(window) => window,
            WorldFocus::TreeRoot => current_view(spaces)
                .spine_tree()
                .root()
                .expect("a TreeRoot world imports a Tree")
                .all_leaves()
                .first()
                .map(|(_, window_id)| legacy_logical_to_surface(*window_id))
                .expect("a world rooted in a Tree holds at least one window"),
        });
    }
    if world.forget_layout_facts {
        spaces.clear_all_layout_memory();
    }
    focused
}

/// Read-only projection of the host's current Known Space.
///
/// Every scenario below builds its world before it reads, so a missing Space is
/// a broken fixture rather than an expected state.
pub(crate) fn current_view(spaces: &KnownSpaces) -> KnownSpaceView<'_> {
    spaces
        .current_view()
        .expect("the fixture left a Known Space active")
}

pub(crate) fn current_split_handles(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> Vec<slat_platform_api::legacy::SplitHandlePlacement> {
    let display = host
        .target_display()
        .expect("the fixture has a target display");
    let view = current_view(&host.spaces);
    let tree = view.spine_tree();
    slat_platform_api::legacy::split_handle_placements(&tree, display.visible_frame)
}

/// Two displays side by side, each showing its own Space. Displays and Spaces
/// stay fixed; these tests only move parked frames and the display list around
/// them.
pub(crate) fn hotplug_pair() -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(7)),
            name: "Main".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            menu_bar_height: 0.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(9)),
            name: "Second".into(),
            is_active: false,
        },
    ]
}

/// Puts the fixture on the two-display topology and parks window 2 on the
/// secondary display.
///
/// Each display shows its own Space, so startup adopts window 2 into Space 9.
/// Window 2 is then parked by an oversized minimum, exactly the way Maximize
/// parks a neighbour, which leaves it outside the secondary display's
/// bottom-right corner.
pub(crate) fn host_with_a_window_parked_on_the_secondary_display() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = hotplug_pair();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    host.start();
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(9)),
        "the secondary display's window is adopted into its own Known Space"
    );
    park_too_large(WindowId(2), &world);
    let display = world.borrow().displays[1].visible_frame;
    let report = run_settled_pass_on_engine(&mut host, Some(SpaceId(9)), display);
    assert_eq!(report.writes, 1, "the oversized window is parked offscreen");
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));
    (host, world, diagnostics)
}

pub(crate) fn layout_truth_snapshot(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> (
    Vec<slat_platform_api::legacy::LogicalWindowId>,
    Vec<f64>,
    FocusOwner,
    Vec<slat_platform_api::legacy::LogicalWindowId>,
    Vec<slat_platform_api::legacy::LogicalWindowId>,
) {
    let view = current_view(&host.spaces);
    (
        view.window_chain().window_ids(),
        view.slot_profile().ratios().to_vec(),
        view.focus_owner(host.focus_event()),
        view.floating_layer().order().to_vec(),
        view.floating_layer().recency().to_vec(),
    )
}

/// The two-leaf world every Drag to Swap scenario starts from: windows 1 and 2
/// side by side under one horizontal split.
pub(crate) fn drag_tree() -> slat_platform_api::legacy::ContainerNode {
    slat_platform_api::legacy::ContainerNode::split(
        slat_platform_api::legacy::NodeId(3),
        SplitOrientation::Horizontal,
        vec![
            slat_platform_api::legacy::ContainerNode::leaf(
                slat_platform_api::legacy::NodeId(1),
                LogicalWindowId(1),
            ),
            slat_platform_api::legacy::ContainerNode::leaf(
                slat_platform_api::legacy::NodeId(2),
                LogicalWindowId(2),
            ),
        ],
        Some(vec![0.5, 0.5]),
    )
}

/// The center of the first Split Handle of the scripted Space's current tree.
pub(crate) fn scripted_first_handle_point(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) -> Point {
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(1)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("the scripted Space exposes a split handle");
    Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    )
}

pub(crate) fn two_display_visible_spaces() -> Vec<DisplayInfo> {
    let spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: spaces.clone(),
            current_space: Some(SpaceId(1)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
            menu_bar_height: 25.0,
            spaces,
            current_space: Some(SpaceId(2)),
            name: "Right".into(),
            is_active: false,
        },
    ]
}

/// A window whose WindowServer bounds sit on `display`, so the geometry hint
/// (used only when membership is unreadable) points there.
pub(crate) fn window_on_display(display: &DisplayInfo, id: WindowId) -> LiveWindow {
    let mut live = live_window(id);
    live.window.cg_bounds = Some(display.visible_frame);
    live.frame = Some(display.visible_frame);
    live
}

pub(crate) fn record_frames(world: &Rc<RefCell<TestWorld>>, live: &LiveWindow) {
    world
        .borrow_mut()
        .frames
        .insert(live.id(), live.frame.unwrap());
}

pub(crate) fn latest_placements(
    placements: &RecordedPlacements,
    space: SpaceId,
) -> Vec<slat_platform_api::legacy::SplitHandlePlacement> {
    placements
        .borrow()
        .iter()
        .rev()
        .find(|(published, _)| *published == space)
        .map(|(_, set)| set.clone())
        .unwrap_or_default()
}

pub(crate) fn handle_center(placement: &slat_platform_api::legacy::SplitHandlePlacement) -> Point {
    Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    )
}

pub(crate) fn frame_contains_point(frame: Rect, point: Point) -> bool {
    slat_platform_api::legacy::contains_point(frame, point)
}

/// Insert one newly appeared window into the fake world: live facts, Space
/// membership and the frame the WindowServer reports before any write.
pub(crate) fn add_appeared_window(
    world: &Rc<RefCell<TestWorld>>,
    window_id: WindowId,
    frame: Rect,
    spaces: Vec<SpaceId>,
) {
    let mut live = live_window(window_id);
    live.frame = Some(frame);
    let mut world = world.borrow_mut();
    world.windows.push(live);
    world.spaces.insert(window_id, spaces);
    world.frames.insert(window_id, frame);
}

/// The frame the fast path will write for `window_id`, taken from the chain a
/// reconcile of this window would build.
pub(crate) fn expected_target_frame(
    spaces: &KnownSpaces,
    window_id: WindowId,
    display: Rect,
) -> Rect {
    let mut probe = spaces.clone();
    probe.ensure_space(SpaceId(7));
    probe.retile(
        &[
            LogicalWindowId(1),
            LogicalWindowId(2),
            legacy_surface_to_logical(window_id),
        ],
        display,
    );
    let tree = current_view(&probe).spine_tree();
    let (node, _) = tree
        .find_leaf(legacy_surface_to_logical(window_id))
        .unwrap();
    tree.compute_layout(display)[&node]
}

pub(crate) fn writes_to_window(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> usize {
    world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| *event == &format!("write:{}", window_id.0))
        .count()
}

/// A window too large for its display is parked behind a stand-in proxy, which
/// is the observable fact rescue and shutdown-restore must not mistake for a
/// foreign orphan.
pub(crate) fn park_too_large(window_id: WindowId, world: &Rc<RefCell<TestWorld>>) {
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
}

pub(crate) fn dialog_window(id: WindowId) -> LiveWindow {
    let mut window = live_window(id);
    window.subrole = Some(["AX", "Dialog"].concat());
    window
}

pub(crate) fn host_with_dialog() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
    WindowId,
) {
    let (mut host, world, diagnostics) = host_with_state();
    let id = WindowId(3);
    world.borrow_mut().windows.push(dialog_window(id));
    world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    host.start();
    let focus = host.focus_owner();
    let outcome = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Floating,
            floating_entry: None,
        },
        focus,
    );
    assert!(matches!(
        outcome,
        EngineCommandResult::Focused {
            owner: FocusOwner::Floating(owner),
            ..
        } if owner == legacy_surface_to_logical(id)
    ));
    // The command's activation makes the system report this window: model the
    // live fact and the `FocusChanged` event it produces.
    system_focused(&world, Some(id));
    host.note_focus_event(Some(id));
    assert_eq!(host.focused_window_id(), Some(id));
    (host, world, diagnostics, id)
}

/// Model the system's own focus fact.
///
/// Activating a window makes macOS report it as focused: the live read every
/// command makes, and the `FocusChanged` event the daemon keeps. The engine
/// stores no focus, so a scenario states both when it needs them.
pub(crate) fn system_focused(world: &Rc<RefCell<TestWorld>>, window: Option<WindowId>) {
    let mut world = world.borrow_mut();
    world.focused_window = window;
    world.focused_now = window;
}

pub(crate) fn install_drag_tree(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
}
