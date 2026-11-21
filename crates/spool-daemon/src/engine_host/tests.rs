use super::{EngineHost, EngineHostDependencies, EngineUiPorts};
use crate::standin_host::EngineStandIns;
use spool_domain::SystemEvent;
use spool_domain::{
    ContainerId, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayFocusOutcome, DisplayId, DisplayInfo, DragSwapPlacement, EngineCommand,
    EngineCommandResult, EngineState, FocusBackdropPlacement, FocusBackdropPresenting,
    FocusCommand, FocusDirection, FocusOwner, GeometryOutcome, InteractionPresenting,
    KnownSpaceView, LayoutConfig, LiveWindow, ManualReconcileOutcome, Point, PointerCursor,
    PointerEvent, PointerOrigin, PointerReading, PointerWriting, ProcessId, ReadError,
    ReconcileGate, Rect, Rect as DomainRect, RescueOutcome, SnapshotTarget, SpaceId, SpaceInfo,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching, SpaceType, SplitOrientation,
    StandIn, StandInContent, StandInPresenter, Window, WindowFactChange, WindowFilterOptions,
    WindowId, WindowLayer, WindowLimits, WindowObservationFailure, WindowObserving, WindowReading,
    WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting, frame_is_visible,
};
use spool_testkit::{FakePointerInput, FakeSystemEvents};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

#[derive(Clone)]
struct TestDesktop(Rc<RefCell<TestWorld>>);

struct TestWorld {
    windows: Vec<LiveWindow>,
    limits: HashMap<WindowId, WindowLimits>,
    frames: HashMap<WindowId, Rect>,
    spaces: HashMap<WindowId, Vec<SpaceId>>,
    space: SpaceId,
    reads: usize,
    live_read_ids: Vec<WindowId>,
    limits_reads: usize,
    writes: usize,
    interactive_writes: usize,
    fail_spaces_for: Option<WindowId>,
    fail_live_window_for: Option<WindowId>,
    clamp_frames_to: Option<Rect>,
    reject_writes_for: Option<WindowId>,
    reject_activation_for: Option<WindowId>,
    vanish_activation_for: Option<WindowId>,
    vanish_all_activations: bool,
    reject_pointer_writes: bool,
    ignore_space_filter_for_display_enumeration: bool,
    activated: Vec<WindowId>,
    raised: Vec<WindowId>,
    backdrop: Vec<Option<FocusBackdropPlacement>>,
    pointer: Point,
    layer_order: Vec<WindowId>,
    displays: Vec<DisplayInfo>,
    focused_window: Option<WindowId>,
    fail_focused_window: bool,
    window_move_outcome: WindowSpaceMoveOutcome,
    move_window_limit: Option<usize>,
    window_move_memberships: Option<HashMap<WindowId, Vec<SpaceId>>>,
    window_move_requests: Vec<(Vec<WindowId>, SpaceId)>,
    switch_space_outcome: SpaceSwitchOutcome,
}

impl WindowReading for TestDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.reads += 1;
        let current_space = display
            .and_then(|display_id| {
                world
                    .displays
                    .iter()
                    .find(|candidate| &candidate.id == display_id)
                    .and_then(|display| display.current_space)
            })
            .unwrap_or(world.space);
        Ok(world
            .windows
            .iter()
            .filter(|live| {
                filter.allows_metadata(&live.window, ProcessId(999))
                    && (display.is_none()
                        || world.ignore_space_filter_for_display_enumeration
                        || world
                            .spaces
                            .get(&live.id())
                            .is_some_and(|spaces| spaces.contains(&current_space)))
            })
            .map(|live| live.window.clone())
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_read_ids.push(window_id);
        if world.fail_live_window_for == Some(window_id) {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        Ok(world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
            .map(|mut live| {
                live.frame = world.frames.get(&window_id).copied();
                live
            }))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let mut world = self.0.borrow_mut();
        world.limits_reads += 1;
        Ok(world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or(WindowLimits::unconstrained()))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let world = self.0.borrow();
        if world.fail_focused_window {
            return Err(ReadError::Unavailable(
                "synthetic focused-window refusal".into(),
            ));
        }
        let Some(window_id) = world.focused_window else {
            return Ok(None);
        };
        let mut live = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned();
        if let Some(live) = live.as_mut() {
            live.frame = world.frames.get(&window_id).copied();
        }
        Ok(live)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(self.0.borrow().layer_order.clone())
    }
}

impl PointerReading for TestDesktop {
    fn pointer_location(&self) -> Result<Point, ReadError> {
        Ok(self.0.borrow().pointer)
    }
}

impl PointerWriting for TestDesktop {
    fn warp_pointer(&self, point: Point) -> Result<(), ReadError> {
        let mut world = self.0.borrow_mut();
        if world.reject_pointer_writes {
            return Err(ReadError::Unavailable("synthetic pointer refusal".into()));
        }
        world.pointer = point;
        Ok(())
    }
}

impl SpaceSwitching for TestDesktop {
    fn switch_space(&self, space: SpaceId, display: &DisplayId) -> SpaceSwitchOutcome {
        let mut world = self.0.borrow_mut();
        let outcome = world.switch_space_outcome;
        if matches!(
            outcome,
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop
        ) {
            if let Some(target) = world
                .displays
                .iter_mut()
                .find(|candidate| &candidate.id == display)
            {
                target.current_space = Some(space);
            }
            world.space = space;
        }
        outcome
    }
}

impl WindowSpaceMoving for TestDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let mut world = self.0.borrow_mut();
        world
            .window_move_requests
            .push((window_ids.to_vec(), space));
        let outcome = world.window_move_outcome;
        if !matches!(
            outcome,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate
        ) {
            return outcome;
        }
        let limit = world.move_window_limit.unwrap_or(window_ids.len());
        if let Some(memberships) = world.window_move_memberships.clone() {
            for window_id in window_ids {
                if let Some(spaces) = memberships.get(window_id) {
                    world.spaces.insert(*window_id, spaces.clone());
                }
            }
        } else {
            for window_id in window_ids.iter().take(limit) {
                world.spaces.insert(*window_id, vec![space]);
            }
        }
        outcome
    }
}

impl DisplayAndSpaceReading for TestDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let world = self.0.borrow();
        if !world.displays.is_empty() {
            return Ok(world.displays.clone());
        }
        Ok(vec![DisplayInfo {
            id: DisplayId("test".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: world.space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(world.space),
            name: "Test".into(),
            is_active: true,
        }])
    }

    fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(Some(vec![self.0.borrow().space]))
    }

    fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().space))
    }

    fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(Some(25.0))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().space))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let world = self.0.borrow();
        if world.fail_spaces_for == Some(window_id) {
            return Err(ReadError::Unavailable("synthetic Space read".into()));
        }
        Ok(world.spaces.get(&window_id).cloned())
    }
}

#[derive(Clone)]
struct TestWriter(Rc<RefCell<TestWorld>>);

impl WindowWriting for TestWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        let stored_frame = world.clamp_frames_to.unwrap_or(frame);
        world.frames.insert(window_id, stored_frame);
        Ok(())
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.interactive_writes += 1;
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        let stored_frame = world.clamp_frames_to.unwrap_or(frame);
        world.frames.insert(window_id, stored_frame);
        Ok(())
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.borrow_mut().raised.push(window_id);
        Ok(())
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        if world.vanish_all_activations || world.vanish_activation_for == Some(window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        if world.reject_activation_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic activation refusal".into(),
            ));
        }
        world.activated.push(window_id);
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

#[derive(Clone)]
struct TestBackdrop(Rc<RefCell<TestWorld>>);

impl FocusBackdropPresenting for TestBackdrop {
    fn present(&mut self, _space: Option<SpaceId>, placement: Option<FocusBackdropPlacement>) {
        self.0.borrow_mut().backdrop.push(placement);
    }
}

#[derive(Default)]
struct TestInteraction;

impl InteractionPresenting for TestInteraction {
    fn present_drag_target(&mut self, _target: Option<DragSwapPlacement>) {}
    fn update_split_handles(&mut self, _placements: &[spool_domain::SplitHandlePlacement]) {}
    fn set_cursor(&mut self, _cursor: PointerCursor) {}
}

#[derive(Clone, Default)]
struct RecordingDragInteraction {
    targets: Rc<RefCell<Vec<Option<DragSwapPlacement>>>>,
    cursors: Rc<RefCell<Vec<PointerCursor>>>,
}

impl InteractionPresenting for RecordingDragInteraction {
    fn present_drag_target(&mut self, target: Option<DragSwapPlacement>) {
        self.targets.borrow_mut().push(target);
    }

    fn update_split_handles(&mut self, _placements: &[spool_domain::SplitHandlePlacement]) {}
    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursors.borrow_mut().push(cursor);
    }
}

#[derive(Clone, Default)]
struct RecordingInteraction {
    calls: Rc<RefCell<Vec<(SpaceId, usize)>>>,
}

impl InteractionPresenting for RecordingInteraction {
    fn present_drag_target(&mut self, _target: Option<DragSwapPlacement>) {}
    fn update_split_handles(&mut self, placements: &[spool_domain::SplitHandlePlacement]) {
        self.calls.borrow_mut().push((SpaceId(0), placements.len()));
    }
    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[spool_domain::SplitHandlePlacement],
    ) {
        self.calls.borrow_mut().push((space, placements.len()));
    }
    fn set_cursor(&mut self, _cursor: PointerCursor) {}
}

#[derive(Clone, Default)]
struct TestObserver {
    calls: Rc<RefCell<Vec<Vec<ProcessId>>>>,
    starts: Rc<RefCell<usize>>,
    stops: Rc<RefCell<usize>>,
}

impl WindowObserving for TestObserver {
    fn set_on_change(&mut self, _on_change: Option<Box<dyn FnMut(WindowFactChange)>>) {}

    fn start(&mut self) -> Vec<WindowObservationFailure> {
        *self.starts.borrow_mut() += 1;
        Vec::new()
    }

    fn stop(&mut self) {
        *self.stops.borrow_mut() += 1;
    }

    fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        self.calls.borrow_mut().push(pids.to_vec());
        Vec::new()
    }

    fn remove_application(&mut self, _pid: ProcessId) {}

    fn observed_application_count(&self) -> usize {
        0
    }
}

#[derive(Clone, Default)]
struct TestDiagnostics(Rc<RefCell<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for TestDiagnostics {
    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.borrow_mut().push(event);
    }
}

#[derive(Default)]
struct TestStandIns {
    stand_in: Option<(WindowId, Rect)>,
}

impl StandInPresenter for TestStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

impl EngineStandIns for TestStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {}
    fn retain_presented(&mut self, _keep: &BTreeSet<WindowId>) {}
    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.stand_in
            .filter(|(_, rect)| rect.contains(point))
            .map(|(window_id, _)| window_id)
    }
}

#[derive(Clone, Default)]
struct RecordingEngineStandIns {
    events: Rc<RefCell<Vec<String>>>,
    presented: BTreeSet<WindowId>,
}

impl StandInPresenter for RecordingEngineStandIns {
    fn present(&mut self, stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {
        if self.presented.insert(stand_in) {
            self.events
                .borrow_mut()
                .push(format!("present:{}", stand_in.0));
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        if self.presented.remove(&stand_in) {
            self.events
                .borrow_mut()
                .push(format!("dismiss:{}", stand_in.0));
        }
    }
}

impl EngineStandIns for RecordingEngineStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {
        let ids = self.presented.iter().copied().collect::<Vec<_>>();
        for window_id in ids {
            self.dismiss(window_id);
        }
    }
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        let remove = self.presented.difference(keep).copied().collect::<Vec<_>>();
        for window_id in remove {
            self.dismiss(window_id);
        }
    }
}

fn live_window(id: WindowId) -> LiveWindow {
    LiveWindow {
        window: Window {
            id,
            pid: ProcessId(9),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        },
        frame: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        title: Some("Synthetic".into()),
        subrole: Some(["AX", "StandardWindow"].concat()),
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

fn host_with_state() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_stand_ins(Box::new(TestStandIns::default()))
}

fn host_with_state_and_stand_ins(
    stand_ins: Box<dyn EngineStandIns>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_components(stand_ins, Box::new(TestInteraction))
}

fn host_with_state_components(
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let world = TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        limits: HashMap::from([
            (WindowId(1), WindowLimits::unconstrained()),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        layer_order: Vec::new(),
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
    };
    let state = Rc::new(RefCell::new(world));
    let diagnostics = TestDiagnostics::default();
    let host = EngineHost::new(
        LayoutConfig {
            padding: spool_domain::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            gap: 0.0,
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: diagnostics.clone(),
            desktop_diagnostics: diagnostics.clone(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(TestBackdrop(state.clone())),
                interaction,
            ),
        },
    );
    (host, state, diagnostics)
}

fn host() -> EngineHost<TestDesktop, TestWriter, TestDiagnostics> {
    host_with_state().0
}

// ---------------------------------------------------------------------------
// Test-only Known Space fixture
//
// An EngineHost scenario needs a representative Known Space world before it can
// exercise user-visible behaviour: specific ContainerIDs and ratios, a focused
// Container, recorded layout facts. Production offers those only through the
// behaviour operations on `EngineState`, so the tests below never build a world
// inline — they declare a `KnownSpaceWorld` and import it in one call. This
// section is compiled only inside `#[cfg(test)] mod tests` and is unreachable
// from production code.
// ---------------------------------------------------------------------------

/// One focus move of an imported world.
enum WorldFocus {
    /// Focus this Container.
    Container(spool_domain::NodeId),
    /// Focus the Container that holds this window in the world's Tree.
    Window(WindowId),
    /// Focus the root Container of the world's Tree, which is how a
    /// cross-Space move picks up a whole Tree.
    TreeRoot,
}

/// A complete Known Space world for one scenario.
struct KnownSpaceWorld {
    /// The Known Space to create and activate; `None` keeps the current one.
    space: Option<SpaceId>,
    tree: Option<spool_domain::ContainerNode>,
    /// Focus moves applied in order after the Tree is installed. Each one is a
    /// user focus move, so the Tree's MRU order ends up as the sequence says.
    focus: Vec<WorldFocus>,
    /// Drop the Space's recorded layout facts after the import.
    forget_layout_facts: bool,
}

impl KnownSpaceWorld {
    /// The world of the Known Space the host already activated.
    fn current() -> Self {
        Self {
            space: None,
            tree: None,
            focus: Vec::new(),
            forget_layout_facts: false,
        }
    }

    /// The world of `space`, created and activated by the import.
    fn in_space(space: SpaceId) -> Self {
        Self {
            space: Some(space),
            ..Self::current()
        }
    }

    fn tiled(mut self, tree: spool_domain::ContainerNode) -> Self {
        self.tree = Some(tree);
        self
    }

    fn focused_on(mut self, container: spool_domain::NodeId) -> Self {
        self.focus.push(WorldFocus::Container(container));
        self
    }

    fn focused_on_window(mut self, window: WindowId) -> Self {
        self.focus.push(WorldFocus::Window(window));
        self
    }

    fn focused_on_root(mut self) -> Self {
        self.focus.push(WorldFocus::TreeRoot);
        self
    }

    /// Scenarios that reason about the writes a layout pass makes start from a
    /// Space with no layout facts, so nothing they assert was already settled.
    fn without_layout_facts(mut self) -> Self {
        self.forget_layout_facts = true;
        self
    }
}

/// Imports `world` in one call.
fn import_world(engine: &mut EngineState, world: KnownSpaceWorld) {
    if let Some(space) = world.space {
        engine.ensure_space(space);
        engine.switch_space(space);
    }
    if let Some(tree) = world.tree {
        engine.set_tree_root(Some(tree));
    }
    for focus in world.focus {
        let container = match focus {
            WorldFocus::Container(container) => container,
            WorldFocus::Window(window) => {
                current_view(engine)
                    .tree()
                    .find_leaf(window)
                    .expect("the imported Tree holds the window to focus")
                    .0
            }
            WorldFocus::TreeRoot => current_view(engine)
                .tree()
                .root()
                .expect("a TreeRoot world imports a Tree")
                .id(),
        };
        engine.set_focused_node(Some(container));
    }
    if world.forget_layout_facts {
        engine.clear_layout_memory();
    }
}

/// Read-only projection of the host's current Known Space.
///
/// Every scenario below builds its world before it reads, so a missing Space is
/// a broken fixture rather than an expected state.
fn current_view(engine: &EngineState) -> KnownSpaceView<'_> {
    engine
        .current_space_view()
        .expect("the fixture left a Known Space active")
}

/// The two-leaf world every Drag to Swap scenario starts from: windows 1 and 2
/// side by side under one horizontal split.
fn drag_tree() -> spool_domain::ContainerNode {
    spool_domain::ContainerNode::split(
        spool_domain::NodeId(3),
        SplitOrientation::Horizontal,
        vec![
            spool_domain::ContainerNode::leaf(spool_domain::NodeId(1), WindowId(1)),
            spool_domain::ContainerNode::leaf(spool_domain::NodeId(2), WindowId(2)),
        ],
        Some(vec![0.5, 0.5]),
    )
}

#[test]
fn engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles() {
    let mut host = host();
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let status = host.engine_loop_status(spool_ipc::EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.0,
        completed_loops: 10,
        overrun_loops: 0,
        last_frame_milliseconds: 1.0,
        max_frame_milliseconds: 2.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    });

    assert_eq!(status.dirty_reason_counts.get("windowAppeared"), Some(&2));
    assert_eq!(status.dirty_reason_counts.get("windowVanished"), Some(&1));
    assert_eq!(status.completed_reconciles, 1);
}

#[test]
fn system_focus_can_adopt_a_window_on_another_visible_display() {
    let left = WindowId(51);
    let right = WindowId(52);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(left), live_window(right)];
    world.borrow_mut().spaces =
        HashMap::from([(left, vec![SpaceId(1)]), (right, vec![SpaceId(2)])]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(1)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(2)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().focused_window = Some(right);

    host.on_tick();

    assert_eq!(host.engine.current_space(), Some(SpaceId(2)));
    assert_eq!(host.focused_window_id(), Some(right));
}

#[test]
fn session_window_set_poll_ignores_auxiliary_layers_and_tiny_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    dock.window.cg_bounds = Some(Rect::new(0.0, 900.0, 1000.0, 180.0));
    let mut tiny = live_window(WindowId(10));
    tiny.window.cg_bounds = Some(Rect::new(10.0, 10.0, 40.0, 40.0));
    world.borrow_mut().windows.extend([dock, tiny]);

    host.poll_session_window_set();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "Dock/menu surfaces and sub-50pt helper windows are not tiling candidates"
    );
}

#[test]
fn session_window_set_poll_marks_only_real_collection_changes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the first real snapshot establishes a baseline mark")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
    host.poll_session_window_set();
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unchanged poll must stay idle"
    );

    world.borrow_mut().windows[0].window.is_on_screen = false;
    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("an on-screen membership change marks dirty")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
}

fn two_display_visible_spaces() -> Vec<DisplayInfo> {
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

#[test]
fn each_display_current_visible_space_gets_a_full_layout() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert!(world.borrow().frames.contains_key(&first));
    assert!(world.borrow().frames.contains_key(&second));
    assert!(host.engine.tree_for_space(SpaceId(1)).is_some());
    assert!(host.engine.tree_for_space(SpaceId(2)).is_some());
}

#[test]
fn visible_space_sync_restores_handles_for_the_active_space() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert_eq!(
        calls.borrow().last().map(|(space, _)| *space),
        Some(SpaceId(1)),
        "the active display Space is displayed last after multi-display sync"
    );
}

#[test]
fn an_unchanged_two_display_sync_does_not_rewrite_the_same_windows() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let writes_after_start = world.borrow().writes;
    assert!(writes_after_start > 0);
    let _ = host.scheduler.take_for_tick();

    host.on_window_fact(WindowFactChange::Moved(first));
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "switching visible Spaces for reconciliation must not discard layout memory"
    );
}

#[test]
fn startup_builds_the_current_space_tree_in_active_order() {
    let mut host = host();
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
}

#[test]
fn toggle_and_layout_share_the_engine_command_entry() {
    let mut host = host();
    host.start();

    assert_eq!(
        host.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
        EngineCommandResult::Layout {
            status: spool_domain::LayoutCommandStatus::Changed,
            orientation: SplitOrientation::Vertical,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert!(!host.is_enabled());
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
    assert!(host.is_enabled());
}

#[test]
fn manual_reconcile_corrects_geometry_before_returning_ran() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_id = current_view(&host.engine)
        .tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let expected = current_view(&host.engine)
        .tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
    let displaced = Rect::new(
        expected.origin.x + 120.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), displaced);

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}

#[test]
fn manual_reconcile_keeps_layout_facts_of_an_unrelated_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some()
    );

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some()
        );
    }

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![WindowId(3), WindowId(4)],
        "Manual Reconcile must leave members of an unrelated Known Space alone"
    );
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some(),
            "Manual Reconcile must not clear an unrelated Known Space's layout facts"
        );
    }
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some(),
        "the current Known Space keeps its own layout facts"
    );
}

#[test]
fn manual_reconcile_queues_behind_a_gate_and_disabled_does_no_work() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.set_gate(ReconcileGate::Dragging, false);
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);

    host.set_gate(ReconcileGate::Dragging, true);
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Disabled);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn window_facts_only_mark_dirty_until_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let reads = world.borrow().reads;
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        world.borrow().reads,
        reads,
        "the event itself must not reconcile"
    );
    host.on_tick();
    assert!(
        world.borrow().reads > reads,
        "the next tick runs the sync pass"
    );
}

#[test]
fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    let space_one_tree = current_view(&host.engine).tree().clone();

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(3), WindowId(4)]
    );

    let root = current_view(&host.engine).tree().root().unwrap().clone();
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(5), vec![SpaceId(8)]);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        current_view(&host.engine).tree().root().unwrap().id(),
        root.id()
    );
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(3), WindowId(5), WindowId(4)]
    );

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(current_view(&host.engine).tree(), &space_one_tree);
}

#[test]
fn reconcile_evicts_a_window_that_floats_in_a_background_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    // The window belongs to both Spaces, so the background Space keeps it in
    // its own membership. What reconcile must drop is the stale Floating Layer
    // entry: the window is showing in the current Space, not there.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7), SpaceId(8)]);
    host.start();
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1)]
    );

    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(1))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| layer.contains(WindowId(1)))
    );

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| !layer.contains(WindowId(1))),
        "a window reconciled into the current Known Space must not stay floating in a background one"
    );
    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), WindowId(1)),
        "the current Known Space keeps the window"
    );
}

#[test]
fn hidden_and_minimized_windows_release_their_slot_and_rejoin() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows[0].is_hidden = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_hidden = false;
    world.borrow_mut().windows[0].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_minimized = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );
}

#[test]
fn unreadable_visible_window_does_not_prevent_adopting_readable_windows() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    host.start();

    let managed = host.engine.managed_window_ids();
    assert!(managed.contains(&WindowId(2)));
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window fact unreadable"
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn unreadable_space_membership_is_diagnosed_not_treated_as_empty() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .contains(&WindowId(1)),
        "a read failure is not evidence that the window left"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_a = spool_domain::ContainerNode::leaf(spool_domain::NodeId(101), WindowId(1));
    let leaf_b = spool_domain::ContainerNode::leaf(spool_domain::NodeId(102), WindowId(2));
    let root = spool_domain::ContainerNode::Split {
        id: spool_domain::NodeId(103),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.35, 0.65],
    };
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().tiled(root.clone()),
    );
    let initial_expected = current_view(&host.engine)
        .tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_a.id()];
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            initial_expected.origin.x + 80.0,
            initial_expected.origin.y,
            initial_expected.size.width,
            initial_expected.size.height,
        ),
    );
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    let current_root = current_view(&host.engine).tree().root().unwrap();
    assert_eq!(current_root.id(), root.id());
    assert_eq!(current_root.ratios(), &[0.35, 0.65]);
    assert!(
        current_view(&host.engine)
            .tree()
            .find_leaf(WindowId(3))
            .is_some()
    );
    let corrected_leaf = current_view(&host.engine)
        .tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let corrected = current_view(&host.engine)
        .tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
    assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
}

#[test]
fn manual_reconcile_corrects_geometry_after_a_transient_clamp() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..2 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame not as requested on consecutive passes"
    }));
    world.borrow_mut().clamp_frames_to = None;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().writes > writes);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}

#[test]
fn a_space_switch_preserves_each_spaces_stand_ins_for_reuse() {
    let first = WindowId(1);
    let second = WindowId(2);
    let world = TestWorld {
        windows: vec![live_window(first), live_window(second)],
        limits: HashMap::from([
            (
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (
                second,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([(first, vec![SpaceId(7)]), (second, vec![SpaceId(8)])]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        layer_order: Vec::new(),
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
    };
    let state = Rc::new(RefCell::new(world));
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let mut host = EngineHost::new(
        LayoutConfig {
            padding: spool_domain::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            gap: 0.0,
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: TestDiagnostics::default(),
            desktop_diagnostics: TestDiagnostics::default(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            ui: EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
        },
    );

    host.start();
    state.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    state.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "Space switches must reuse stand-ins instead of dismiss/recreate: {:?}",
        events.borrow()
    );
}

#[test]
fn rescue_skips_the_engines_own_parked_window_and_moves_a_genuine_orphan() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));

    let orphan = live_window(WindowId(9));
    world.borrow_mut().windows.push(orphan);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        Rect::new(999.0, 774.0, 2000.0, 1500.0)
    );
    assert!(world.borrow().frames[&WindowId(9)].origin.x < 1000.0);
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn startup_runs_orphan_rescue_before_the_initial_layout() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    host.start();
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn rescue_reports_an_unreadable_frame_instead_of_claiming_nothing_to_do() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    let outcome = host.rescue();
    assert_eq!(outcome.scanned, 3);
    assert_eq!(outcome.unreadable(), 1);
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"9".to_string())
    }));
}

#[test]
fn graceful_restore_counts_each_refused_window_exactly_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
        world.reject_writes_for = Some(WindowId(2));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 1);
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .filter(|event| {
                event.level == spool_domain::DiagnosticLevel::Error
                    && event.fields.get("window") == Some(&"2".to_string())
            })
            .count(),
        1
    );
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn a_managed_window_visible_on_a_secondary_display_is_left_alone() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Main".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            menu_bar_height: 0.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Second".into(),
            is_active: false,
        },
    ];
    host.start();
    let secondary = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), secondary);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(secondary);
        window.window.cg_bounds = Some(secondary);
    }
    let writes = world.borrow().writes;
    let errors = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 0);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().frames[&WindowId(2)], secondary);
    assert_eq!(diagnostics.0.borrow().len(), errors);
}

#[test]
fn graceful_restore_includes_managed_floating_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(2));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), offscreen);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(offscreen);
        window.window.cg_bounds = Some(offscreen);
    }
    assert_eq!(host.graceful_restore(), 0);
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(2)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn hidden_and_minimized_managed_windows_are_not_restored() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        let hidden = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        hidden.is_hidden = true;
        hidden.frame = Some(Rect::new(2_000.0, 100.0, 500.0, 400.0));
        hidden.window.cg_bounds = hidden.frame;
        let minimized = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        minimized.is_minimized = true;
        minimized.frame = Some(Rect::new(2_100.0, 100.0, 500.0, 400.0));
        minimized.window.cg_bounds = minimized.frame;
        world
            .frames
            .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
        world
            .frames
            .insert(WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 0);
    assert_eq!(diagnostics.0.borrow().len(), before);
}

/// A window too large for its display is parked behind a stand-in proxy, which
/// is the observable fact rescue and shutdown-restore must not mistake for a
/// foreign orphan.
fn park_too_large(window_id: WindowId, world: &Rc<RefCell<TestWorld>>) {
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
}

/// Leaves the active display on a Known Space that owns no window, so every
/// parked window of the engine belongs to a background Known Space.
fn switch_to_an_empty_background_space(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) {
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

#[test]
fn rescue_skips_a_parked_window_that_belongs_to_a_background_known_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    switch_to_an_empty_background_space(&mut host);
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "a window parked by another Known Space is still this engine's own"
    );

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(1, 1, 0, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked_frame,
        "rescue must not move a window the engine parked in another Known Space"
    );
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn graceful_restore_restores_parked_windows_of_every_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    switch_to_an_empty_background_space(&mut host);
    assert_eq!(host.graceful_restore(), 0);
    assert!(
        frame_is_visible(
            world.borrow().frames[&WindowId(1)],
            &[Rect::new(0.0, 0.0, 1920.0, 1080.0)]
        ),
        "shutdown must restore windows parked by any Known Space, not only the current one"
    );
}

#[test]
fn shutdown_restores_once_and_reuses_the_same_result() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    let first = host.shutdown();
    assert!(first.restore_executed);
    assert_eq!(first.unrestored, 0);
    let writes = world.borrow().writes;
    let diagnostics_after_first = diagnostics.0.borrow().len();
    let second = host.shutdown();
    assert!(!second.restore_executed);
    assert_eq!(second.unrestored, first.unrestored);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
}

#[test]
fn focus_command_activates_the_winner_and_presents_the_same_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref().map(|placement| placement.node_id),
        Some(
            current_view(&host.engine)
                .tree()
                .find_leaf(WindowId(2))
                .unwrap()
                .0
        )
    );

    host.execute(EngineCommand::Toggle);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
}

fn dialog_window(id: WindowId) -> LiveWindow {
    let mut window = live_window(id);
    window.subrole = Some(["AX", "Dialog"].concat());
    window
}

fn host_with_dialog() -> (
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
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), Some(id));
    (host, world, diagnostics, id)
}

#[test]
fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let moved = host
        .move_floating(FocusDirection::Right)
        .expect("a focused float accepts a move");
    assert_eq!(moved, GeometryOutcome::Applied);
    let after_move = world.borrow().frames[&id];
    assert_eq!(
        after_move.origin.x,
        before.origin.x + spool_domain::MOVE_STEP
    );
    assert_eq!(after_move.origin.y, before.origin.y);

    let resized = host
        .resize_floating(FocusDirection::Down)
        .expect("a focused float accepts a resize");
    assert_eq!(resized, GeometryOutcome::Applied);
    let after_resize = world.borrow().frames[&id];
    assert_eq!(
        after_resize.size.height,
        after_move.size.height + spool_domain::RESIZE_STEP
    );
}

#[test]
fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
    let (mut host, world, diagnostics, id) = host_with_dialog();
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Refused)
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "floating geometry write refused"
            && event.fields.get("window") == Some(&id.0.to_string())
    }));
}

#[test]
fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let clamped = Rect::new(
        before.origin.x + 10.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().clamp_frames_to = Some(clamped);
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Clamped(clamped))
    );
}

#[test]
fn floating_raise_is_bottom_to_top_and_active_float_is_activated() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().raised.clear();
    world.borrow_mut().activated.clear();
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(world.borrow().activated, vec![id]);
    assert_eq!(host.floating_order(), vec![id]);
    assert!(world.borrow().raised.contains(&id));
}

#[test]
fn active_floating_settle_rejects_reentrant_focus_toggle_and_geometry() {
    let (mut host, _, _, id) = host_with_dialog();
    host.set_floating_geometry_settling_for_test(true);
    let focused_before = host.focused_window_id();
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Tiling,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), focused_before);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None }
    );
    assert_eq!(host.move_floating(FocusDirection::Right), None);
    assert_eq!(host.focused_window_id(), Some(id));
    assert!(host.floating_order().contains(&id));
}

fn install_drag_tree(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1)),
    );
}

/// A settled layout pass — including the one `start` runs before any test installs
/// its drag tree — makes every window it wrote report its own `WindowMoved`.
/// `on_window_fact` absorbs exactly one such echo per window before it can reach a
/// drag gesture, so spend those echoes here: the next `Moved` for a window models a
/// genuine native drag.
fn absorb_settled_layout_echoes(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    for window_id in current_view(&host.engine).tree().all_window_ids() {
        host.on_window_fact(WindowFactChange::Moved(window_id));
    }
}

#[test]
fn layer_order_drives_real_drag_source_and_success_swaps_once() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);
    // The drained echoes are themselves facts; take the tick they mark dirty so the
    // counts below still describe the drop and nothing else.
    let _ = host.scheduler.take_for_tick();

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let live_read_ids_before = world.borrow().live_read_ids.len();
    let limits_reads_before = world.borrow().limits_reads;
    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(9001), WindowId(202), WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));

    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "the successful drop must not run a settled readback layout pass"
    );
    assert_eq!(
        world.borrow().interactive_writes - interactive_writes_before,
        2,
        "the successful drop must land the swapped tree exactly once, placing each of its two leaves"
    );
    // The landing derives every frame from the swapped tree, the screen bounds and
    // Layout Memory, so it reads no window back. The one live read a drop causes is
    // `present_focus_backdrop`'s fullscreen probe of the Focus Owner's window
    // (engine_host.rs `present_focus_backdrop`): that decides whether the bubble is
    // suppressed over a fullscreen window, which is presentation, not swap readback.
    // A per-window readback would show up as a read of the other swapped leaf too.
    let focused = host
        .engine
        .focused_window_id()
        .expect("the swapped tree keeps a Focus Owner");
    let live_read_ids = world.borrow().live_read_ids.clone();
    assert_eq!(
        &live_read_ids[live_read_ids_before..],
        &[focused],
        "the successful drop must not read the swapped windows back; only the focus backdrop probe may read live AX facts"
    );
    assert_eq!(
        world.borrow().limits_reads,
        limits_reads_before,
        "the successful drop must not read AX size limits"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the successful drop must not enqueue its own settled reconcile"
    );
}

#[test]
fn drag_target_prefers_the_latest_window_interaction_rect() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);
    host.engine
        .update_layout_config(|config| config.padding.left = 200.0);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    world.borrow_mut().pointer = Point::new(550.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("the previous right-window interaction rect remains the target");
    assert_eq!(target.target_rect, Rect::new(500.0, 25.0, 500.0, 750.0));
    assert_eq!(target.drop_zone, Rect::new(590.0, 300.0, 320.0, 200.0));
    assert!(!target.drop_active);

    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        interaction.targets.borrow().last().copied().flatten(),
        Some(DragSwapPlacement {
            drop_active: true,
            ..target
        })
    );

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(interaction.targets.borrow().last().copied(), Some(None));
}

#[test]
fn a_drop_zone_resolves_and_lands_inside_the_current_known_space_only() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let background_tree = host.engine.tree_for_space(SpaceId(7)).unwrap().clone();
    let background_memory = host
        .engine
        .layout_memory_for_space(SpaceId(7))
        .unwrap()
        .clone();

    // The active display moves to a second Known Space that owns its own pair, so
    // the engine holds two Known Spaces with different Trees and Layout Memories.
    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(3)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(3)));
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        interaction.targets.borrow().last().copied().flatten(),
        Some(DragSwapPlacement {
            target_rect: Rect::new(500.0, 25.0, 500.0, 750.0),
            drop_zone: Rect::new(590.0, 300.0, 320.0, 200.0),
            drop_active: true,
        }),
        "the Drop Zone comes from the current Known Space's Tree and Layout Memory"
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(4), WindowId(3)],
        "the drop swaps the current Known Space's two leaf slots"
    );
    assert_eq!(
        host.engine.tree_for_space(SpaceId(7)),
        Some(&background_tree),
        "a drop never rewrites the Tree of a background Known Space"
    );
    assert_eq!(
        host.engine.layout_memory_for_space(SpaceId(7)),
        Some(&background_memory),
        "a drop never records layout facts in a background Known Space"
    );
}

#[test]
fn a_split_handle_drag_reads_placements_and_ratios_of_the_current_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A second Known Space whose split sits at a quarter of the visible frame:
    // the same pointer is over its handle and over the background Space's first
    // window, so only a projection read of the current Space can find it.
    let first = spool_domain::ContainerNode::leaf(spool_domain::NodeId(21), WindowId(3));
    let second = spool_domain::ContainerNode::leaf(spool_domain::NodeId(22), WindowId(4));
    let current_root = spool_domain::ContainerNode::split(
        spool_domain::NodeId(23),
        SplitOrientation::Horizontal,
        vec![first, second],
        Some(vec![0.25, 0.75]),
    );
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8)).tiled(current_root),
    );

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(370.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert!(
        host.drag.is_none(),
        "a pointer over the current Space's handle never starts a window drag"
    );
    let current_ratios = host
        .engine
        .tree_for_space(SpaceId(8))
        .unwrap()
        .root()
        .unwrap()
        .ratios()
        .to_vec();
    assert!(
        current_ratios[0] > 0.25 && current_ratios[1] < 0.75,
        "the ratio change lands in the current Known Space: {current_ratios:?}"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .root()
            .unwrap()
            .ratios(),
        &[0.5, 0.5],
        "a handle drag never adjusts a background Known Space's ratios"
    );
}

#[test]
fn pointer_drag_without_a_tree_source_never_enters_the_swap_path() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(9001)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "an unmanaged source must not present drag feedback"
    );
    assert!(host.scheduler.take_for_tick().is_none());
}

#[test]
fn drag_eligibility_is_independent_of_modifiers_and_does_not_activate_the_target() {
    for modifiers in [
        spool_domain::KeyModifiers::empty(),
        spool_domain::KeyModifiers::OPTION,
        spool_domain::KeyModifiers::COMMAND,
        spool_domain::KeyModifiers::SHIFT,
        spool_domain::KeyModifiers::CONTROL,
    ] {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();
        absorb_settled_layout_echoes(&mut host);
        world.borrow_mut().activated.clear();

        world.borrow_mut().pointer = Point::new(250.0, 400.0);
        world.borrow_mut().layer_order = vec![WindowId(1)];
        let pointer = world.borrow().pointer;
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers,
            origin: PointerOrigin::Global,
            point: pointer,
        });
        host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
        world.borrow_mut().pointer = Point::new(750.0, 400.0);
        let pointer = world.borrow().pointer;
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Global,
            point: pointer,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Global,
            point: pointer,
        });

        assert_eq!(
            current_view(&host.engine).tree().all_window_ids(),
            vec![WindowId(2), WindowId(1)],
            "modifiers must not change drag-to-swap eligibility: {modifiers:?}"
        );
        assert!(
            world.borrow().activated.is_empty(),
            "drag-to-swap must not activate the target for {modifiers:?}"
        );
    }
}

#[test]
fn mouse_up_before_adjacent_source_move_still_swaps_once() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });

    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "mouse-up alone must not commit before the source move fact arrives"
    );

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    world.borrow_mut().activated.clear();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_writes_before + 2,
        "one two-leaf interactive layout pass must place both swapped leaves"
    );
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "the reordered event pair must not trigger settled readback"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "the adjacent source move must not activate either application"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the qualifying adjacent move must commit without a settled reconcile"
    );
}

#[test]
fn pending_release_survives_tick_until_adjacent_source_move_arrives() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    host.on_tick();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)],
        "a tick must not erase the adjacent source-move ordering fact"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the pending release must commit interactively without a settled reconcile"
    );
}

#[test]
fn unresolved_release_without_a_source_move_does_not_leave_the_gate_closed() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    host.on_tick();

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "a later source move must not revive a resolved release"
    );
    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Ran,
        "an unresolved release must release the drag gate promptly"
    );
}

#[test]
fn real_window_drag_outside_drop_zone_marks_reconcile_without_swap() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    world.borrow_mut().pointer = Point::new(550.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a real drag miss must reconcile the moved window")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );
}

#[test]
fn source_move_after_mouse_up_outside_drop_zone_requests_manual_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(550.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "a release outside the Drop Zone must not swap"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect(
                "a moved real source must be reconciled even when the move fact follows mouse-up"
            )
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );
}

#[test]
fn source_move_after_mouse_up_outside_all_targets_requests_manual_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(500.0, 790.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    host.on_tick();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "a release outside every target must not swap"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a moved real source must reconcile even outside all targets")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );
}

#[test]
fn drag_feedback_switches_between_targets_and_hides_immediately() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    // Drained before Window 3 joins the tree: spending an echo for a window that has
    // none would plant a dirty mark whose tick writes the leaves and re-arms them.
    absorb_settled_layout_echoes(&mut host);
    let first = spool_domain::ContainerNode::leaf(spool_domain::NodeId(1), WindowId(1));
    let second = spool_domain::ContainerNode::leaf(spool_domain::NodeId(2), WindowId(2));
    let third = spool_domain::ContainerNode::leaf(spool_domain::NodeId(3), WindowId(3));
    let root = spool_domain::ContainerNode::split(
        spool_domain::NodeId(4),
        SplitOrientation::Horizontal,
        vec![first.clone(), second.clone(), third.clone()],
        Some(vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
    );
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(root)
            .focused_on(first.id())
            .without_layout_facts(),
    );
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(160.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        interaction
            .targets
            .borrow()
            .last()
            .copied()
            .flatten()
            .map(|target| target.target_rect.origin.x),
        Some(333.3333333333333)
    );

    world.borrow_mut().pointer = Point::new(830.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        interaction
            .targets
            .borrow()
            .last()
            .copied()
            .flatten()
            .map(|target| target.target_rect.origin.x),
        Some(666.6666666666666)
    );

    world.borrow_mut().pointer = Point::new(160.0, 790.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        interaction.targets.borrow().last().copied(),
        Some(None),
        "leaving the target rect must hide feedback before mouse-up"
    );
}

#[test]
fn late_source_move_arms_with_latest_drag_pointer_without_reading_global_pointer() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    let latest_drag = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = latest_drag;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: latest_drag,
    });
    assert_eq!(interaction.targets.borrow().last().copied(), Some(None));

    // If the handler falls back to the desktop's current pointer, this value
    // would resolve no target. The late move must instead use the latest event.
    world.borrow_mut().pointer = Point::new(100.0, 790.0);
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("a late same-source move arms the gesture and refreshes target feedback");
    assert!(target.drop_active);
    assert!((target.target_rect.origin.x - 500.0).abs() < 0.1);
}

#[test]
fn consecutive_real_drags_reuse_the_gate_without_arming_from_stale_facts() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );

    world.borrow_mut().pointer = Point::new(550.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(2)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)],
        "a stale fact for the previous source must not arm the next real drag"
    );

    // The first fact for Window 2 is the previous interactive write's echo and
    // must be absorbed. The following same-source fact belongs to this gesture.
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "the next gesture must commit once its own source moves after the echo"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

fn assert_lifecycle_event_cancels_active_drag(event: SystemEvent) {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    let drag = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = drag;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: drag,
    });
    assert!(
        interaction
            .targets
            .borrow()
            .last()
            .copied()
            .flatten()
            .is_some()
    );

    interaction.targets.borrow_mut().clear();
    interaction.cursors.borrow_mut().clear();
    host.on_system_event(event);

    assert_eq!(
        interaction.targets.borrow().last().copied(),
        Some(None),
        "{event:?} must hide target feedback"
    );
    assert_eq!(
        interaction.cursors.borrow().last().copied(),
        Some(PointerCursor::Arrow),
        "{event:?} must restore the pointer cursor"
    );
    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Ran,
        "{event:?} must release the drag gate"
    );
}

#[test]
fn application_termination_cancels_active_drag_and_releases_its_gate() {
    assert_lifecycle_event_cancels_active_drag(SystemEvent::ApplicationTerminated(ProcessId(9)));
}

#[test]
fn space_and_display_changes_cancel_active_drag_and_release_its_gate() {
    assert_lifecycle_event_cancels_active_drag(SystemEvent::SpaceChanged);
    assert_lifecycle_event_cancels_active_drag(SystemEvent::DisplaysChanged);
}

#[test]
fn system_lifecycle_events_discard_pending_real_drag_release() {
    for event in [
        SystemEvent::ApplicationTerminated(ProcessId(9)),
        SystemEvent::SpaceChanged,
        SystemEvent::DisplaysChanged,
    ] {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();

        let down = Point::new(250.0, 400.0);
        world.borrow_mut().pointer = down;
        world.borrow_mut().layer_order = vec![WindowId(1)];
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Global,
            point: down,
        });
        let release = Point::new(550.0, 400.0);
        world.borrow_mut().pointer = release;
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Global,
            point: release,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Global,
            point: release,
        });

        host.on_system_event(event);
        host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

        let mark = host
            .scheduler
            .take_for_tick()
            .expect("the late move fact remains a normal geometry dirty mark");
        assert!(
            !mark.contains(spool_domain::DirtyReason::ManualReconcile),
            "{event:?} must discard the pending drag instead of completing it as a miss"
        );
        assert_eq!(
            current_view(&host.engine).tree().all_window_ids(),
            vec![WindowId(1), WindowId(2)]
        );
    }
}

#[test]
fn same_source_interactive_geometry_echo_does_not_arm_consecutive_drag() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let first_down = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: first_down,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    let first_drop = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = first_drop;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: first_drop,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: first_drop,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );

    interaction.targets.borrow_mut().clear();
    let second_down = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = second_down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: second_down,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    let second_drag = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = second_drag;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: second_drag,
    });

    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "the previous interactive write's same-source geometry echo must not arm the next drag"
    );
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: second_drag,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)],
        "an echo-only movement fact must not produce a swap"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|mark| !mark.contains(spool_domain::DirtyReason::ManualReconcile)),
        "the echo must not create a drag dirty mark"
    );
}

#[test]
fn settled_layout_writes_suppress_their_own_geometry_echo() {
    let (mut host, _world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    host.apply_current_layout();

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "settled layout writes must absorb their own geometry echoes"
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

#[test]
fn a_rejected_layout_write_does_not_seed_geometry_echo() {
    let (mut host, world, _) = host_with_state();
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));

    host.apply_current_layout();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a refused write must not suppress the next genuine move")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

#[test]
fn a_suppressed_source_move_falls_back_to_manual_reconcile_after_release() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    host.apply_current_layout();

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    let release = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = release;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: release,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: release,
    });
    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "a suppressed move must not arm drag feedback"
    );
    assert_eq!(
        interaction.cursors.borrow().last().copied(),
        Some(PointerCursor::Arrow),
        "mouse-up must restore the cursor"
    );

    host.pending_drag_release
        .as_mut()
        .expect("the moved-but-unarmed release remains pending")
        .expires_at = std::time::Instant::now() - std::time::Duration::from_millis(1);
    host.expire_pending_drag_release();

    assert!(
        host.scheduler
            .take_for_tick()
            .expect("an unresolved suppressed move must request reconcile")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );
    assert!(!host.drag_gate.is_closed(), "the drag gate must be open");
}

#[test]
fn a_suppressed_source_move_is_reconciled_when_the_next_mouse_down_interrupts_the_wait() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    host.apply_current_layout();

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    let release = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = release;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: release,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: release,
    });

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: down,
    });

    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a new mouse-down must not erase the suppressed-move outcome")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );
}

#[test]
fn a_settled_layout_echo_does_not_arm_the_next_real_drag() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    // The settled layout pass wrote Window 1, so the first geometry fact for it is
    // that pass's own echo and must be absorbed instead of arming the gesture.
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    let drag = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = drag;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: drag,
    });
    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "a settled layout echo must not present drag feedback"
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: drag,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "an echo-only movement fact must not produce a swap"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an echo-only gesture must not mark a manual reconcile"
    );

    // The echo is spent, so the next same-source fact is a genuine native drag.
    world.borrow_mut().pointer = down;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: down,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    world.borrow_mut().pointer = drag;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: drag,
    });
    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("a genuine same-source move must arm the gesture");
    assert!(target.drop_active);
}

#[test]
fn vanishing_pending_release_does_not_cancel_the_next_producer() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(2), Rect::new(500.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    world.borrow_mut().layer_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)],
        "vanishing the previous source must not release the active stand-in producer"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

#[test]
fn content_drag_without_window_movement_does_not_swap_or_mark() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "content drag must remain entirely native"
    );
    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "content drag must not present swap feedback"
    );

    host.pending_drag_release
        .as_mut()
        .expect("the unarmed content drag remains pending")
        .expires_at = std::time::Instant::now() - std::time::Duration::from_millis(1);
    host.expire_pending_drag_release();
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "content drag must not request reconcile merely because the wait expired"
    );
}

#[test]
fn split_handle_drag_changes_only_the_adjacent_ratio_and_keeps_the_gate_until_mouse_up() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.engine.update_layout_config(|config| config.gap = 10.0);
    let _ = host.scheduler.take_for_tick();

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);

    world.borrow_mut().pointer = Point::new(600.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    let ratios = current_view(&host.engine)
        .tree()
        .root()
        .unwrap()
        .ratios()
        .to_vec();
    assert!(
        ratios[0] > 0.5 && ratios[1] < 0.5,
        "ratios must follow the drag: {ratios:?}"
    );
    assert_eq!(ratios[0] + ratios[1], 1.0);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert!(
        world.borrow().interactive_writes > interactive_writes_before,
        "mouse-up must use the no-readback interactive write path"
    );
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "mouse-up must not run a settled readback layout pass"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the explicit queued manual reconcile survives the gate")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );

    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(spool_domain::WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive AX writes must not enqueue their own settled reconcile"
    );
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

#[test]
fn a_vanished_drag_source_clears_feedback_and_releases_its_gate() {
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    absorb_settled_layout_echoes(&mut host);

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order = vec![WindowId(1)];
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: pointer,
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Global,
        point: pointer,
    });
    assert!(
        interaction
            .targets
            .borrow()
            .last()
            .copied()
            .flatten()
            .is_some()
    );
    interaction.cursors.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    assert_eq!(interaction.targets.borrow().last().copied(), Some(None));
    assert_eq!(
        interaction.cursors.borrow().last().copied(),
        Some(PointerCursor::Arrow),
        "cancelling the source producer must clear its cursor"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

#[test]
fn clicking_a_stand_in_focuses_and_activates_the_real_window() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    world.borrow_mut().activated.clear();
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
}

#[test]
fn standin_drag_below_eight_points_never_arms_or_swaps() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins), Box::new(interaction.clone()));
    host.start();
    install_drag_tree(&mut host);
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    let interactive_writes_before = world.borrow().interactive_writes;
    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(999)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: down,
    });
    let below_threshold = Point::new(257.9, 400.0);
    world.borrow_mut().pointer = below_threshold;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: below_threshold,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: below_threshold,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "7.9pt must remain below the stand-in arm threshold"
    );
    assert!(
        interaction.targets.borrow().iter().all(Option::is_none),
        "an unarmed stand-in must not present target feedback"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_writes_before,
        "an unarmed stand-in must not commit an interactive layout"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unarmed stand-in miss must not reconcile"
    );
}

#[test]
fn standin_drag_inside_target_frame_but_outside_drop_zone_is_a_non_reconciling_miss() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins), Box::new(interaction.clone()));
    host.start();
    install_drag_tree(&mut host);
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(999)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: down,
    });
    let target_frame_only = Point::new(550.0, 400.0);
    world.borrow_mut().pointer = target_frame_only;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_frame_only,
    });
    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("the adjacent leaf's outer frame is visible");
    assert!(!target.drop_active);
    assert!(!target.drop_zone.contains(target_frame_only));

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_frame_only,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stand-in miss must not request a settled Manual Reconcile"
    );
}

#[test]
fn standin_target_uses_cached_proxy_rect_and_the_shared_fixed_drop_zone() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let interaction = RecordingDragInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins), Box::new(interaction.clone()));
    host.start();
    install_drag_tree(&mut host);
    world.borrow_mut().limits.insert(
        WindowId(2),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    host.engine
        .update_layout_config(|config| config.padding.left = 200.0);
    let down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = down;
    world.borrow_mut().layer_order = vec![WindowId(999)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: down,
    });
    let proxy_only = Point::new(520.0, 400.0);
    world.borrow_mut().pointer = proxy_only;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: proxy_only,
    });
    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("the cached stand-in proxy accepts target hits");
    assert_eq!(target.target_rect, Rect::new(500.0, 25.0, 500.0, 750.0));
    assert_eq!(target.drop_zone, Rect::new(590.0, 300.0, 320.0, 200.0));
    assert!(!target.drop_active);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: proxy_only,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)],
        "the outer proxy frame alone is not a valid drop"
    );
    assert!(host.scheduler.take_for_tick().is_none());

    world.borrow_mut().pointer = down;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: down,
    });
    let drop = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = drop;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: drop,
    });
    let target = interaction
        .targets
        .borrow()
        .last()
        .copied()
        .flatten()
        .expect("the cached proxy remains the target on the drop");
    assert!(target.drop_active);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: drop,
    });
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );
}

#[test]
fn an_active_drag_producer_is_not_replaced_by_a_second_mouse_down() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(500.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let real_down = Point::new(250.0, 400.0);
    world.borrow_mut().pointer = real_down;
    world.borrow_mut().layer_order = vec![WindowId(1)];
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: real_down,
    });
    let standin_down = Point::new(750.0, 400.0);
    world.borrow_mut().pointer = standin_down;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: standin_down,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: standin_down,
    });

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Ran,
        "a second producer must not replace the active drag and leave its shared gate closed"
    );
}

#[test]
fn a_stand_in_drag_uses_the_same_tree_swap_and_interactive_layout() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().layer_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(750.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2), WindowId(1)]
    );
    assert!(
        world.borrow().interactive_writes > interactive_writes_before,
        "a stand-in swap must commit through the interactive layout writer"
    );
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "a stand-in swap must not run a settled readback layout pass"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stand-in swap must not enqueue its own settled reconcile"
    );
}

#[test]
fn moving_a_split_container_to_hidden_space_keeps_focus_on_the_source_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let windows = current_view(&host.engine).tree().all_window_ids();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .is_empty()
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        windows
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().spaces[&WindowId(1)], vec![SpaceId(8)]);
    assert_eq!(world.borrow().spaces[&WindowId(2)], vec![SpaceId(8)]);
}

#[test]
fn a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let before = host.engine.window_ids_for_space(SpaceId(7));
    assert_eq!(before, vec![WindowId(1), WindowId(2)]);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(host.engine.window_ids_for_space(SpaceId(7)).is_empty());
    assert_eq!(host.engine.window_ids_for_space(SpaceId(8)), before);
    for window_id in [WindowId(1), WindowId(2)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(7))
                .unwrap()
                .interaction_rect(window_id)
                .is_none(),
            "a window that left a Known Space keeps no layout fact there"
        );
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_none(),
            "the target forgets the rect the window had before it arrived"
        );
    }

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        before,
        "the target's membership survives its first layout pass"
    );
    for window_id in [WindowId(1), WindowId(2)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some(),
            "the target's layout pass records the moved windows"
        );
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(7))
                .unwrap()
                .interaction_rect(window_id)
                .is_none(),
            "the source stays clean after the target lays the windows out"
        );
    }
}

#[test]
fn moving_a_split_container_submits_the_complete_window_batch_once() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let windows = current_view(&host.engine).tree().all_window_ids();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(windows, SpaceId(8))]
    );
}

#[test]
fn moving_a_split_into_a_nonempty_target_tree_inserts_without_retiling() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(8),
        WindowId(3),
        Rect::new(0.0, 25.0, 1000.0, 750.0),
    ));
    let source_root = current_view(&host.engine).tree().root().unwrap().clone();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on(source_root.id()),
    );

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(current_view(&host.engine).tree().root().is_none());
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    let target = host.engine.tree_for_space(SpaceId(8)).unwrap();
    let root = target.root().unwrap();
    assert_eq!(root.ratios(), &[0.5, 0.5]);
    assert_eq!(root.children().len(), 2);
    assert_eq!(root.children()[0].window_id(), Some(WindowId(3)));
    assert_eq!(root.children()[1].id(), source_root.id());
    assert_eq!(root.children()[1].all_leaves(), source_root.all_leaves());
    let target_leaf_before = host.tree_payload()["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap()["tree"]["children"][0]
        .clone();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        spool_domain::SpaceSwitchCommandOutcome::Switched
    );
    let restored =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(7)), false);

    assert_eq!(restored, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        host.engine.tree_for_space(SpaceId(7)).unwrap().root(),
        Some(&source_root)
    );
    let payload = host.tree_payload();
    let target_leaf = &payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap()["tree"];
    assert_eq!(
        target_leaf["containerId"],
        target_leaf_before["containerId"]
    );
    assert_eq!(target_leaf["windowId"], target_leaf_before["windowId"]);
    assert_eq!(target_leaf["focused"], true);
}

#[test]
fn moving_a_split_with_desktop_io_disabled_does_not_adopt_unrelated_windows() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    host.disable_desktop_io_for_e2e();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .is_empty()
    );
}

#[test]
fn moving_with_follow_switches_to_the_target_space_and_focuses_the_container() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(focused));
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .contains(&focused)
    );
    assert_eq!(world.borrow().space, SpaceId(8));
}

#[test]
fn partial_window_space_move_immediately_reconciles_actual_membership() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let before = current_view(&host.engine).tree().all_window_ids();
    world.borrow_mut().move_window_limit = Some(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Partial);
    assert_eq!(before.len(), 2);
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1)]
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::SpaceChanged))
    );
}

#[test]
fn source_target_transient_membership_is_partial_not_committed_as_a_full_move() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let before = current_view(&host.engine).tree().all_window_ids();
    world.borrow_mut().window_move_memberships = Some(HashMap::from([
        (WindowId(1), vec![SpaceId(7), SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Partial);
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(1)]
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(2))
    );
    assert_eq!(before, vec![WindowId(1), WindowId(2)]);
}

#[test]
fn source_removed_target_present_membership_commits_the_full_move() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let before = current_view(&host.engine).tree().all_window_ids();
    world.borrow_mut().window_move_memberships = Some(HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        current_view(&host.engine)
            .tree()
            .all_window_ids()
            .is_empty()
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        before
    );
}

#[test]
fn indeterminate_window_space_move_still_requires_membership_readback() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let before = current_view(&host.engine).tree().all_window_ids();
    world.borrow_mut().window_move_outcome = WindowSpaceMoveOutcome::Indeterminate;

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        before
    );
}

#[test]
fn indeterminate_partial_membership_is_not_committed_as_a_full_move() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    world.borrow_mut().window_move_outcome = WindowSpaceMoveOutcome::Indeterminate;
    world.borrow_mut().move_window_limit = Some(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Partial);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1)]
    );
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2)]
    );
}

#[test]
fn switch_space_platform_failures_do_not_mutate_engine_layout_or_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
        let current_space = host.engine.current_space();
        let tree = current_view(&host.engine).tree().clone();
        let activated = world.borrow().activated.clone();
        let writes = world.borrow().writes;
        world.borrow_mut().switch_space_outcome = outcome;

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::from(outcome)
        );
        assert_eq!(host.engine.current_space(), current_space);
        assert_eq!(current_view(&host.engine).tree(), &tree);
        assert_eq!(world.borrow().activated, activated);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
    }
}

#[test]
fn unsupported_window_space_bridge_does_not_mutate_the_container_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let before = current_view(&host.engine).tree().all_window_ids();
    world.borrow_mut().window_move_outcome = WindowSpaceMoveOutcome::Unsupported;

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Unsupported);
    assert_eq!(current_view(&host.engine).tree().all_window_ids(), before);
}

#[test]
fn switch_space_target_updates_the_focus_display_space_and_can_be_a_noop() {
    let (mut host, world, _) = host_with_state();
    let display = DisplayInfo {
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
    };
    world.borrow_mut().displays = vec![display];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop
    );
}

#[test]
fn switch_space_to_empty_secondary_space_keeps_focus_display_for_relative_targets() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_target_activates_the_active_leaf_of_remembered_split_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(2)),
        live_window(WindowId(3)),
        live_window(WindowId(4)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Parent,
        floating_entry: None,
    });
    assert!(matches!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(node_id) if current_view(&host.engine).tree().find_node(node_id).is_some_and(|node| node.is_split())
    ));
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)]
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    world.borrow_mut().reject_activation_for = Some(WindowId(4));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::SwitchedFocusFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_platform_noop_commits_local_state_and_reports_switched() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Noop;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

#[test]
fn focus_display_missing_exact_id_fails_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let current_space = host.engine.current_space();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("missing".into()))),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn focus_display_activates_a_window_on_the_directional_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();

    let outcome = host.focus_display_target(spool_domain::DisplayTarget::Direction(
        FocusDirection::Right,
    ));

    assert_eq!(outcome, spool_domain::DisplayFocusOutcome::Focused);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("left".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("right".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn focus_display_skips_wrong_space_and_unreadable_membership_candidates() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(8)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(8), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(10)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(10),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    world.borrow_mut().fail_spaces_for = Some(WindowId(8));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_a_candidate_that_vanishes_before_activation() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().vanish_activation_for = Some(WindowId(9));
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_unreadable_windows_before_the_frontmost_managed_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().fail_live_window_for = Some(WindowId(9));
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_ignores_non_normal_layer_windows_in_front() {
    let (mut host, world, _) = host_with_state();
    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    world.borrow_mut().windows = vec![dock, live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_all_vanished_candidates_fall_back_to_pointer_only() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().vanish_all_activations = true;
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));
    assert!(world.borrow().activated.is_empty());
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
}

#[test]
fn focus_display_upserts_a_new_frontmost_window_into_an_existing_target_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(4)),
        live_window(WindowId(3)),
        live_window(WindowId(2)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(2), WindowId(3)],
        Rect::new(1000.0, 25.0, 1200.0, 850.0),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(4)));
    assert_eq!(world.borrow().activated, vec![WindowId(4)]);
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(4))
            .is_some()
    );
}

#[test]
fn focus_display_activates_the_frontmost_managed_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
    ]);
    // CG window order is front-to-back; the first target-space window is latest.
    world.borrow_mut().windows = vec![
        live_window(WindowId(3)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(2), WindowId(3)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(world.borrow().activated, vec![WindowId(3)]);
}

#[test]
fn tree_payload_reports_remembered_focus_for_each_initialized_space() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));

    let payload = host.tree_payload();
    let spaces = payload["spaces"].as_array().unwrap();
    let focused_in = |space_id: &str| {
        spaces
            .iter()
            .find(|space| space["spaceId"] == space_id)
            .and_then(|space| focused_window(&space["tree"]))
    };

    assert_eq!(focused_in("7"), Some("2"));
    assert_eq!(focused_in("8"), Some("4"));
}

#[test]
fn tree_payload_falls_back_when_hidden_space_focused_container_is_removed() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    host.engine.remove_from_space(SpaceId(8), WindowId(4));

    let payload = host.tree_payload();
    let hidden_space = payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap();

    assert_eq!(focused_window(&hidden_space["tree"]), Some("3"));
}

#[test]
fn tree_payload_exposes_namespaced_container_ids_and_structure() {
    let (mut host, _, _) = host_with_state();
    host.start();
    let payload = host.tree_payload();
    let space = &payload["spaces"][0];
    assert_eq!(space["spaceId"], "7");
    let root = &space["tree"];
    assert!(
        root["containerId"]
            .as_str()
            .is_some_and(|id| id.starts_with("t:"))
    );
    assert!(root.get("children").is_some());
}

fn single_display_with_spaces(current: u64, other: u64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(current),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(other),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(current)),
        name: "Main".into(),
        is_active: true,
    }
}

#[test]
fn moving_a_floating_container_to_another_space_keeps_it_floating() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .is_none_or(|tree| !tree.all_window_ids().contains(&WindowId(9)))
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

#[test]
fn follow_failure_after_full_move_keeps_engine_on_source_and_reports_moved_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Failed;
    host.start();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .len(),
        1
    );
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids().len(),
        1,
        "source must retain only the windows that were not moved"
    );
}

#[test]
fn following_a_moved_split_container_activates_a_descendant_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    world.borrow_mut().activated.clear();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        world
            .borrow()
            .activated
            .iter()
            .any(|window_id| [WindowId(1), WindowId(2)].contains(window_id)),
        "a split root must activate one of its descendant windows"
    );
}

#[test]
fn hidden_space_floating_containers_stay_out_of_the_tiling_tree_during_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn hidden_space_floating_containers_are_removed_when_their_window_closes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );
    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(9));

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn tree_payload_marks_only_the_active_floating_container_when_focus_leaves_the_tree() {
    let (mut host, _, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));

    let payload = host.tree_payload();
    let mut focused_tree_containers = Vec::new();
    fn collect_focused(node: &serde_json::Value, found: &mut Vec<String>) {
        if node["focused"].as_bool() == Some(true) {
            found.push(node["containerId"].as_str().unwrap_or("?").into());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect_focused(child, found);
        }
    }
    collect_focused(&payload["spaces"][0]["tree"], &mut focused_tree_containers);

    assert!(focused_tree_containers.is_empty());
    assert_eq!(
        payload["spaces"][0]["floating"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|container| container["focused"] == true)
            .count(),
        1
    );
}

#[test]
fn relative_space_switch_without_another_user_space_is_a_noop() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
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
                id: SpaceId(456),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();

    let activated_before = world.borrow().activated.clone();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(world.borrow().activated, activated_before);
}

#[test]
fn returning_to_a_space_restores_its_floating_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    let activated_before_return = world.borrow().activated.len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );
    assert_eq!(
        &world.borrow().activated[activated_before_return..],
        &[WindowId(77)]
    );
}

#[test]
fn focus_display_direction_on_single_display_returns_no_neighbour() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    let current_space = host.engine.current_space();
    let focus_owner = host.engine.focus_owner();
    let tree = current_view(&host.engine).tree().clone();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let displays = world.borrow().displays.clone();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::NoNeighbour
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(host.engine.focus_owner(), focus_owner);
    assert_eq!(current_view(&host.engine).tree(), &tree);
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().displays, displays);
}

#[test]
fn focus_display_same_display_noop_does_not_store_focus_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("test".into()))),
        DisplayFocusOutcome::Noop
    );
    assert_eq!(host.focus_display_id, None);
    assert!(world.borrow().activated.is_empty());
}

#[test]
fn focus_display_empty_target_warps_pointer_and_persists_for_relative_space_switch() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    let activated_before_focus = world.borrow().activated.clone();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().activated, activated_before_focus);
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));

    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(9)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(9)));

    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

#[test]
fn focus_display_activation_and_pointer_failures_leave_local_state_unchanged() {
    for failure in ["activation", "pointer", "focused-read"] {
        let (mut host, world, _) = host_with_state();
        world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
        world.borrow_mut().spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(8)]),
        ]);
        world.borrow_mut().displays = vec![
            DisplayInfo {
                id: DisplayId("left".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(7)),
                name: "Left".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("right".into()),
                frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(8)),
                name: "Right".into(),
                is_active: false,
            },
        ];
        host.start();
        match failure {
            "activation" => world.borrow_mut().reject_activation_for = Some(WindowId(2)),
            "pointer" => {
                world
                    .borrow_mut()
                    .windows
                    .retain(|window| window.id() != WindowId(2));
                world.borrow_mut().reject_pointer_writes = true;
            }
            "focused-read" => {
                world
                    .borrow_mut()
                    .windows
                    .retain(|window| window.id() != WindowId(2));
                world.borrow_mut().fail_focused_window = true;
            }
            _ => unreachable!(),
        }
        let current_space = host.engine.current_space();
        let focus_owner = host.engine.focus_owner();
        let tree = current_view(&host.engine).tree().clone();
        let floating_order = current_view(&host.engine).floating_layer().order().to_vec();
        let remembered_focus = host
            .engine
            .initialized_spaces()
            .into_iter()
            .map(|space| (space, host.engine.focus_owner_for_space(space)))
            .collect::<Vec<_>>();
        let focus_display_id = host.focus_display_id.clone();
        let suppressed_system_focus = host.suppressed_system_focus;
        let pointer = world.borrow().pointer;
        let writes = world.borrow().writes;
        let activated = world.borrow().activated.clone();

        assert_eq!(
            host.focus_display_target(spool_domain::DisplayTarget::Direction(
                FocusDirection::Right,
            )),
            DisplayFocusOutcome::Failed
        );
        assert_eq!(host.engine.current_space(), current_space);
        assert_eq!(host.engine.focus_owner(), focus_owner);
        assert_eq!(current_view(&host.engine).tree(), &tree);
        assert_eq!(
            current_view(&host.engine).floating_layer().order(),
            floating_order.as_slice()
        );
        assert_eq!(
            host.engine
                .initialized_spaces()
                .into_iter()
                .map(|space| (space, host.engine.focus_owner_for_space(space)))
                .collect::<Vec<_>>(),
            remembered_focus
        );
        assert_eq!(host.focus_display_id, focus_display_id);
        assert_eq!(host.suppressed_system_focus, suppressed_system_focus);
        assert_eq!(world.borrow().pointer, pointer);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().activated, activated);
    }
}

#[test]
fn focus_display_activates_floating_container_when_target_tree_is_empty() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(9))
    );
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Floating(WindowId(9)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(9)));
}

#[test]
fn moving_a_floating_container_across_displays_preserves_relative_position() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    let original_frame = Rect::new(700.0, 100.0, 400.0, 300.0);
    floating.frame = Some(original_frame);
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), original_frame);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    let displays = world.borrow().displays.clone();
    let left_display = displays[0].clone();
    let right_display = displays[1].clone();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let outcome = host.move_focused_container_to_display(
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
        true,
    );

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        world.borrow().frames[&WindowId(9)],
        Rect::new(1800.0, 130.0, 400.0, 300.0)
    );

    let return_frame = host
        .floating_frame_for_transfer(
            ContainerId::floating(WindowId(9)),
            &right_display,
            &left_display,
        )
        .expect("return transfer remains readable")
        .expect("floating window returns a frame")
        .1;
    assert_eq!(
        return_frame, original_frame,
        "an unchanged round trip must restore the original display geometry after clamping"
    );
}

#[test]
fn follow_activation_failure_restores_source_space_and_reports_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();
    world.borrow_mut().reject_activation_for = Some(focused);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(world.borrow().space, SpaceId(7));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
}

#[test]
fn focus_display_split_falls_back_to_a_live_sibling_leaf() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(spool_domain::ContainerNode::split(
                spool_domain::NodeId(500),
                spool_domain::SplitOrientation::Horizontal,
                vec![
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(501), WindowId(1)),
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(502), WindowId(2)),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on(spool_domain::NodeId(502))
            .focused_on(spool_domain::NodeId(500)),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().vanish_activation_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_node(spool_domain::NodeId(500))
            .is_none()
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(2))
            .is_none()
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(1))
            .is_some()
    );
}

#[test]
fn focus_display_activates_an_active_leaf_when_target_focus_is_split() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(spool_domain::ContainerNode::split(
                spool_domain::NodeId(500),
                spool_domain::SplitOrientation::Horizontal,
                vec![
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(501), WindowId(1)),
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(502), WindowId(2)),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on(spool_domain::NodeId(502))
            .focused_on(spool_domain::NodeId(500)),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(spool_domain::NodeId(500))
    );
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn externally_moved_user_floating_container_stays_floating_in_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "StandardWindow"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    let _ = host.request_reconcile();

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
}

#[test]
fn unreadable_floating_geometry_blocks_cross_display_move() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    floating.frame = None;
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let outcome = host.move_focused_container_to_display(
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        false,
    );

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Failed);
    assert_eq!(world.borrow().spaces[&WindowId(9)], vec![SpaceId(7)]);
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_none_or(|layer| !layer.contains(WindowId(9)))
    );
}

#[test]
fn paused_partial_move_still_performs_membership_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    let _ = host.execute(EngineCommand::Toggle);
    assert!(!host.engine.tiling_enabled());
    world.borrow_mut().move_window_limit = Some(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Partial);
    assert_eq!(
        current_view(&host.engine).tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1)]
    );
}
