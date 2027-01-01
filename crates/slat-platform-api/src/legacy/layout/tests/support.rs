use crate::legacy::ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use crate::legacy::layout::{LayoutMemory, apply_settled_layout_with_transitions};
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayId, InstantPresentation,
    LiveWindow, LogicalWindowId, PassFacts, PassOrigin, Point, ProcessId, Reach, ReadError, Rect,
    SnapshotTarget, StandIn, StandInContent, StandInPresenter, Window, WindowFilterOptions,
    WindowId, WindowLayer, WindowLimits, WindowReading, WindowWriteError, WindowWriting,
    WriteIntent, WriteKind,
};
use slat_core::ContainerTree;
use slat_core::{LayoutConfig, LayoutPadding};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Instant;

#[derive(Default)]
pub(super) struct DesktopState {
    pub(super) windows: HashMap<LogicalWindowId, LiveWindow>,
    pub(super) limits: HashMap<LogicalWindowId, WindowLimits>,
    pub(super) writes: Vec<(LogicalWindowId, Rect)>,
    /// Every layout intent in issue order, kind and axes included, so a test
    /// can assert a window's write *sequence* (Item #164's unpack arm) rather
    /// than only the frames it landed on.
    pub(super) intents: Vec<(LogicalWindowId, WriteIntent)>,
    pub(super) animated_writes: Vec<(LogicalWindowId, Rect)>,
    /// Writes that went through the bounded off-Space locator, so a test
    /// can tell a background-Space landing from the ordinary one.
    pub(super) off_space_writes: Vec<(LogicalWindowId, Rect)>,
    pub(super) events: Vec<String>,
    pub(super) reject_writes: bool,
    pub(super) rejected_window: Option<LogicalWindowId>,
    pub(super) clamped_width: Option<f64>,
    pub(super) unreadable_frame: bool,
    pub(super) unreadable_limits: bool,
    pub(super) unreadable_window_for: Option<LogicalWindowId>,
    /// The WindowServer's frame per window, injected to contradict — or
    /// confirm — what the AX snapshot echoes. Absent means unreadable,
    /// the production fake's default.
    pub(super) window_server_frames: HashMap<LogicalWindowId, Rect>,
    /// How often the settled pass asked for the compositor's frame.
    pub(super) compositor_reads: usize,
}

pub(super) struct FakeDesktop(Rc<RefCell<DesktopState>>);

impl WindowReading for FakeDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(self
            .0
            .borrow()
            .windows
            .values()
            .map(|live| live.window.clone())
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let window_id = legacy_surface_to_logical(window_id);
        self.0
            .borrow_mut()
            .events
            .push(format!("read:frame:{}", window_id.0));
        let world = self.0.borrow();
        if world.unreadable_window_for == Some(window_id) {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        Ok(world.windows.get(&window_id).cloned().map(|mut live| {
            if world.unreadable_frame {
                live.frame = None;
            }
            live
        }))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let window_id = legacy_surface_to_logical(window_id);
        self.0
            .borrow_mut()
            .events
            .push(format!("read:limits:{}", window_id.0));
        let world = self.0.borrow();
        if world.unreadable_limits {
            return Err(ReadError::Unavailable("synthetic limits refusal".into()));
        }
        Ok(world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or(WindowLimits::unconstrained()))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        let window_id = legacy_surface_to_logical(window_id);
        let mut world = self.0.borrow_mut();
        world.compositor_reads += 1;
        world.window_server_frames.get(&window_id).copied()
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

pub(super) struct FakeWriter(Rc<RefCell<DesktopState>>);

impl WindowWriting for FakeWriter {
    /// Keeps the old per-method recording: animated placements land in
    /// `animated_writes` with an `animated-write:{id}` event, off-Space
    /// placements in `off_space_writes` with an `off-space-write:{id}`
    /// event, and every other layout write (including parks, which the old
    /// trait defaulted to `place`) in `writes` with a `write:{id}` event.
    /// Only the instant, visible-path branch honors the rejection fakes.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let window_id = legacy_surface_to_logical(window_id);
        let mut state = self.0.borrow_mut();
        state.intents.push((window_id, intent));
        match intent.kind {
            WriteKind::Place {
                reach: Reach::OffSpace,
                ..
            } => {
                state.off_space_writes.push((window_id, intent.frame));
                state.writes.push((window_id, intent.frame));
                state
                    .events
                    .push(format!("off-space-write:{}", window_id.0));
                if state.reject_writes || state.rejected_window == Some(window_id) {
                    return Err(WindowWriteError::Platform("synthetic refusal".into()));
                }
            }
            WriteKind::Place { .. } | WriteKind::Park { .. } | WriteKind::Unpark { .. } => {
                state.writes.push((window_id, intent.frame));
                state.events.push(format!("write:{}", window_id.0));
                if state.reject_writes || state.rejected_window == Some(window_id) {
                    return Err(WindowWriteError::Platform("synthetic refusal".into()));
                }
            }
        }
        let mut applied = intent.frame;
        if let Some(width) = state.clamped_width {
            applied.size.width = width;
        }
        state.windows.get_mut(&window_id).unwrap().frame = Some(applied);
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct RecordingDiagnostics {
    pub(super) enabled_debug: bool,
    pub(super) events: RefCell<Vec<DiagnosticEvent>>,
}

impl DiagnosticsReporting for RecordingDiagnostics {
    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        level != DiagnosticLevel::Debug || self.enabled_debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.events.borrow_mut().push(event);
    }
}

#[derive(Default)]
pub(super) struct RecordingStandIns {
    pub(super) state: Option<Rc<RefCell<DesktopState>>>,
    pub(super) presentations: RefCell<Vec<(LogicalWindowId, Rect, StandInContent)>>,
    pub(super) dismissals: RefCell<Vec<LogicalWindowId>>,
    /// Windows whose real frame was raised over its stand-in without the cover
    /// being dismissed yet (the Maximize entry's restore leg).
    pub(super) reveals: RefCell<Vec<LogicalWindowId>>,
    /// The face each shown stand-in window currently occupies. It is the
    /// platform truth `exit_cover_flight` reads (Item #170 H1).
    pub(super) shown: RefCell<HashMap<LogicalWindowId, Rect>>,
    /// Visible restores dismissed through `dismiss_with_fade`, with duration.
    pub(super) faded: RefCell<Vec<(LogicalWindowId, u64)>>,
    /// Every capture registration, in order, so a test can assert which
    /// geometry the exit's cover asks the worker for (Item #170 H1).
    pub(super) snapshot_registrations: RefCell<Vec<(LogicalWindowId, SnapshotTarget)>>,
}

impl RecordingStandIns {
    pub(super) fn attached(state: Rc<RefCell<DesktopState>>) -> Self {
        Self {
            state: Some(state),
            ..Self::default()
        }
    }

    pub(super) fn note(&self, event: impl Into<String>) {
        if let Some(state) = &self.state {
            state.borrow_mut().events.push(event.into());
        }
    }
}

impl StandInPresenter for RecordingStandIns {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.note(format!("standin:present:{}", stand_in.0));
        self.shown.borrow_mut().insert(stand_in, rect);
        self.presentations
            .borrow_mut()
            .push((stand_in, rect, content));
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.note(format!("standin:dismiss:{}", stand_in.0));
        self.shown.borrow_mut().remove(&stand_in);
        self.dismissals.borrow_mut().push(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.faded.borrow_mut().push((stand_in, duration_ms));
        self.dismiss(stand_in);
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.shown.borrow().get(&stand_in).copied()
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        self.note(format!("standin:reveal:{}", stand_in.0));
        self.reveals.borrow_mut().push(stand_in);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.snapshot_registrations
            .borrow_mut()
            .push((stand_in, target));
        self.note(format!("standin:snapshot:{}", stand_in.0));
    }
    fn begin_stand_in_flight(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }
}

pub(super) struct Fixture {
    pub(super) tree: ContainerTree,
    pub(super) desktop: FakeDesktop,
    pub(super) writer: FakeWriter,
    pub(super) diagnostics: RecordingDiagnostics,
    pub(super) standins: RecordingStandIns,
    pub(super) state: Rc<RefCell<DesktopState>>,
    pub(super) screen: Rect,
}

/// The strategy-free interactive landing the decision-level tests use: the
/// plain instant write sink over the shared preview. The production command
/// path runs the same preview through the presentation strategy; this is
/// the write sink alone (ADR-0040's one-geometry-two-sinks form).
pub(super) fn apply_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> crate::legacy::layout::LayoutPassReport {
    let preview = crate::legacy::layout::preview_interactive_layout(tree, screen_bounds, memory);
    let facts = crate::legacy::layout_presentation::PassFacts {
        origin: crate::legacy::layout_presentation::PassOrigin::Background,
        space_visibility: crate::legacy::SpaceVisibility::Visible,
        screen_bounds,
        offscreen_corner: tree.config.offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let mut presentation = InstantPresentation;
    crate::legacy::layout::interactive::apply_interactive_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        &mut presentation,
        facts,
        &BTreeSet::new(),
        None,
    )
    .0
}

pub(super) fn fixture(window_id: LogicalWindowId, limits: WindowLimits) -> Fixture {
    fixture_for(&[window_id], limits)
}

pub(super) fn fixture_for(window_ids: &[LogicalWindowId], limits: WindowLimits) -> Fixture {
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let config = LayoutConfig {
        space_padding: LayoutPadding {
            top: 6.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0,
        },
        container_padding: 6.0,
        // Existing layout assertions describe the instant baseline; the
        // animated policy has its own dedicated tests below.
        window_frame_animation: false,
        ..LayoutConfig::default()
    };
    let mut tree = ContainerTree::new(config);
    tree.insert_dwindle(window_ids, screen);
    let state = Rc::new(RefCell::new(DesktopState::default()));
    for window_id in window_ids {
        state
            .borrow_mut()
            .windows
            .insert(*window_id, live_window(*window_id));
        state.borrow_mut().limits.insert(*window_id, limits);
    }
    Fixture {
        tree,
        desktop: FakeDesktop(state.clone()),
        writer: FakeWriter(state.clone()),
        diagnostics: RecordingDiagnostics::default(),
        standins: RecordingStandIns::attached(state.clone()),
        state,
        screen,
    }
}

pub(super) fn live_window(window_id: LogicalWindowId) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: legacy_logical_to_surface(window_id),
            pid: ProcessId(999),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        },
        frame: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        title: Some("Synthetic".into()),
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}

pub(super) fn run(
    fixture: &mut Fixture,
    memory: &mut LayoutMemory,
) -> crate::legacy::layout::LayoutPassReport {
    let facts = PassFacts {
        origin: PassOrigin::Background,
        space_visibility: crate::legacy::SpaceVisibility::Visible,
        screen_bounds: fixture.screen,
        offscreen_corner: fixture.tree.config.offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let mut presentation = InstantPresentation;
    apply_settled_layout_with_transitions(
        &fixture.tree,
        facts,
        &fixture.desktop,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        memory,
        &mut presentation,
        Instant::now(),
    )
    .0
}
