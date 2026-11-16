//! Pure four-state layout selection and the injected layout pass.

use crate::{
    ContainerTree, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, Rect, WindowId,
    WindowLimits, WindowReading, WindowWriting,
};
use std::collections::{BTreeMap, HashMap};

pub const ORIGIN_TOLERANCE: f64 = 1.0;
pub const SIZE_TOLERANCE: f64 = 2.0;
const MAX_CONSTRAINT_SENTINEL: f64 = 50_000.0;
const UNCONFIRMED_RETRY_LIMIT: u8 = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum WindowTileState {
    Normal { frame: Rect },
    Centered { frame: Rect, container_rect: Rect },
}

impl WindowTileState {
    pub fn target_frame(&self) -> Rect {
        match self {
            Self::Normal { frame } | Self::Centered { frame, .. } => *frame,
        }
    }

    pub const fn label(&self) -> &'static str {
        match self {
            Self::Normal { .. } => "normal",
            Self::Centered { .. } => "centered",
        }
    }
}

/// Ticket 17 owns Normal/Centered. Snapshot and icon proxies are the ticket-22
/// continuation of this same evaluator; below-minimum containers deliberately stay
/// real windows here rather than being reported as proxy states that do not exist yet.
pub fn evaluate_window_state(limits: WindowLimits, container_rect: Rect) -> WindowTileState {
    let width = container_rect.size.width;
    let height = container_rect.size.height;
    let min_width = limits.min_width.unwrap_or(0.0);
    let min_height = limits.min_height.unwrap_or(0.0);
    let max_width = valid_max(limits.max_width);
    let max_height = valid_max(limits.max_height);
    let under_min_width = min_width > 0.0 && width < min_width;
    let under_min_height = min_height > 0.0 && height < min_height;
    let over_max_width = max_width.is_some_and(|maximum| width > maximum);
    let over_max_height = max_height.is_some_and(|maximum| height > maximum);

    if under_min_width || under_min_height || over_max_width || over_max_height {
        let target_width = if over_max_width {
            max_width.unwrap()
        } else if under_min_width {
            min_width
        } else {
            width
        };
        let target_height = if over_max_height {
            max_height.unwrap()
        } else if under_min_height {
            min_height
        } else {
            height
        };
        let frame = Rect::new(
            container_rect.origin.x + (width - target_width) / 2.0,
            container_rect.origin.y + (height - target_height) / 2.0,
            target_width,
            target_height,
        );
        return WindowTileState::Centered {
            frame,
            container_rect,
        };
    }

    WindowTileState::Normal {
        frame: container_rect,
    }
}

fn valid_max(value: Option<f64>) -> Option<f64> {
    value.filter(|maximum| *maximum > 0.0 && *maximum < MAX_CONSTRAINT_SENTINEL)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LayoutEffect {
    PlaceRealWindow(Rect),
}

impl LayoutEffect {
    fn from_state(state: &WindowTileState) -> Self {
        Self::PlaceRealWindow(state.target_frame())
    }

    const fn frame(self) -> Rect {
        match self {
            Self::PlaceRealWindow(frame) => frame,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutMemory {
    last_applied: HashMap<WindowId, LayoutEffect>,
    unconfirmed_streak: HashMap<WindowId, u8>,
}

impl LayoutMemory {
    pub fn clear(&mut self) {
        self.last_applied.clear();
        self.unconfirmed_streak.clear();
    }

    pub fn forget(&mut self, window_id: WindowId) {
        self.last_applied.remove(&window_id);
        self.unconfirmed_streak.remove(&window_id);
    }

    pub fn retry_all_unconfirmed(&mut self) {
        self.unconfirmed_streak.clear();
    }

    fn record_applied(&mut self, window_id: WindowId, effect: LayoutEffect) {
        self.last_applied.insert(window_id, effect);
    }

    fn streak(&self, window_id: WindowId) -> u8 {
        self.unconfirmed_streak
            .get(&window_id)
            .copied()
            .unwrap_or(0)
    }

    fn record_unconfirmed(&mut self, window_id: WindowId) -> bool {
        let streak = self.streak(window_id);
        if streak >= UNCONFIRMED_RETRY_LIMIT {
            return false;
        }
        let next = streak + 1;
        self.unconfirmed_streak.insert(window_id, next);
        next == UNCONFIRMED_RETRY_LIMIT
    }

    fn clear_unconfirmed(&mut self, window_id: WindowId) {
        self.unconfirmed_streak.remove(&window_id);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutPassReport {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub writes: usize,
    pub skipped: usize,
    pub errors: usize,
}

pub fn apply_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let layouts = tree.compute_layout(screen_bounds);
    let mut report = LayoutPassReport {
        layouts: layouts.clone(),
        ..LayoutPassReport::default()
    };

    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let live = match desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => continue,
            Err(error) => {
                report_error(
                    diagnostics,
                    "window facts unreadable",
                    window_id,
                    error.to_string(),
                    None,
                    &mut report,
                );
                continue;
            }
        };
        let limits = match desktop.size_limits(window_id) {
            Ok(limits) => limits,
            Err(error) => {
                report_error(
                    diagnostics,
                    "window limits unreadable",
                    window_id,
                    error.to_string(),
                    live.title.as_deref(),
                    &mut report,
                );
                WindowLimits::unconstrained()
            }
        };
        let state = evaluate_window_state(limits, container_rect);
        let effect = LayoutEffect::from_state(&state);
        let last_applied = memory.last_applied.get(&window_id).copied();
        let live_frame = if last_applied == Some(effect) {
            live.frame
        } else {
            None
        };

        if last_applied == Some(effect) && !in_place(effect, live_frame) {
            if memory.streak(window_id) >= UNCONFIRMED_RETRY_LIMIT {
                continue;
            }
            if memory.record_unconfirmed(window_id) {
                let message = if live_frame.is_none() {
                    "window frame unreadable on consecutive passes"
                } else {
                    "window frame not as requested on consecutive passes"
                };
                report_error(
                    diagnostics,
                    message,
                    window_id,
                    String::new(),
                    None,
                    &mut report,
                );
                continue;
            }
        } else {
            memory.clear_unconfirmed(window_id);
        }

        if last_applied == Some(effect) && in_place(effect, live_frame) {
            report.skipped += 1;
            if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                fields.insert("reason".into(), "already in place".into());
                fields.insert("state".into(), state.label().into());
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Debug,
                    "window left alone",
                    fields,
                    BTreeMap::new(),
                ));
            }
            continue;
        }

        report.writes += 1;
        if let Err(error) = writer.place(window_id, effect.frame(), false) {
            report_error(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                live.title.as_deref(),
                &mut report,
            );
        }
        memory.record_applied(window_id, effect);
    }

    report
}

fn report_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: WindowId,
    reason: String,
    title: Option<&str>,
    report: &mut LayoutPassReport,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    if !reason.is_empty() {
        fields.insert("reason".into(), reason);
    }
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        private_fields,
    ));
    report.errors += 1;
}

fn in_place(effect: LayoutEffect, live_frame: Option<Rect>) -> bool {
    let Some(live) = live_frame else {
        return false;
    };
    let expected = effect.frame();
    (live.origin.x - expected.origin.x).abs() <= ORIGIN_TOLERANCE
        && (live.origin.y - expected.origin.y).abs() <= ORIGIN_TOLERANCE
        && (live.size.width - expected.size.width).abs() <= SIZE_TOLERANCE
        && (live.size.height - expected.size.height).abs() <= SIZE_TOLERANCE
}

#[cfg(test)]
mod tests {
    use super::{LayoutMemory, WindowTileState, apply_layout, evaluate_window_state};
    use crate::{
        ContainerTree, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayId,
        DisplayInfo, LayoutConfig, LayoutPadding, LiveWindow, Point, ProcessId, ReadError, Rect,
        SpaceId, Window, WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading,
        WindowWriteError, WindowWriting,
    };
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    #[derive(Default)]
    struct DesktopState {
        windows: HashMap<WindowId, LiveWindow>,
        limits: HashMap<WindowId, WindowLimits>,
        writes: Vec<(WindowId, Rect)>,
        reject_writes: bool,
        clamped_width: Option<f64>,
        unreadable_frame: bool,
    }

    struct FakeDesktop(Rc<RefCell<DesktopState>>);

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
            let world = self.0.borrow();
            Ok(world.windows.get(&window_id).cloned().map(|mut live| {
                if world.unreadable_frame {
                    live.frame = None;
                }
                live
            }))
        }

        fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(self
                .0
                .borrow()
                .limits
                .get(&window_id)
                .copied()
                .unwrap_or(WindowLimits::unconstrained()))
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    struct FakeWriter(Rc<RefCell<DesktopState>>);

    impl WindowWriting for FakeWriter {
        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let mut state = self.0.borrow_mut();
            state.writes.push((window_id, frame));
            if state.reject_writes {
                return Err(WindowWriteError::Platform("synthetic refusal".into()));
            }
            let mut applied = frame;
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
    struct RecordingDiagnostics {
        enabled_debug: bool,
        events: RefCell<Vec<DiagnosticEvent>>,
    }

    impl DiagnosticsReporting for RecordingDiagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug || self.enabled_debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.events.borrow_mut().push(event);
        }
    }

    struct Fixture {
        tree: ContainerTree,
        desktop: FakeDesktop,
        writer: FakeWriter,
        diagnostics: RecordingDiagnostics,
        state: Rc<RefCell<DesktopState>>,
        screen: Rect,
    }

    fn fixture(window_id: WindowId, limits: WindowLimits) -> Fixture {
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let config = LayoutConfig {
            padding: LayoutPadding {
                top: 12.0,
                bottom: 12.0,
                left: 12.0,
                right: 12.0,
            },
            gap: 12.0,
            ..LayoutConfig::default()
        };
        let mut tree = ContainerTree::new(config);
        tree.insert_dwindle(&[window_id], screen);
        let window = Window {
            id: window_id,
            pid: ProcessId(999),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        };
        let live = LiveWindow {
            window,
            frame: Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
            title: Some("Synthetic".into()),
            subrole: Some(["AX", "StandardWindow"].concat()),
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        };
        let state = Rc::new(RefCell::new(DesktopState::default()));
        state.borrow_mut().windows.insert(window_id, live);
        state.borrow_mut().limits.insert(window_id, limits);
        Fixture {
            tree,
            desktop: FakeDesktop(state.clone()),
            writer: FakeWriter(state.clone()),
            diagnostics: RecordingDiagnostics::default(),
            state,
            screen,
        }
    }

    fn run(fixture: &mut Fixture, memory: &mut LayoutMemory) -> super::LayoutPassReport {
        apply_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.writer,
            &fixture.diagnostics,
            memory,
        )
    }

    #[test]
    fn normal_state_places_the_real_window_at_the_container_rect() {
        let id = WindowId(5_200_001);
        let mut fixture = fixture(
            id,
            WindowLimits {
                min_width: Some(100.0),
                min_height: Some(100.0),
                ..WindowLimits::unconstrained()
            },
        );
        let mut memory = LayoutMemory::default();

        let report = run(&mut fixture, &mut memory);

        let container = Rect::new(12.0, 12.0, 976.0, 776.0);
        assert_eq!(fixture.state.borrow().writes, vec![(id, container)]);
        assert_eq!(report.writes, 1);
        assert_eq!(fixture.state.borrow().windows[&id].frame, Some(container));
    }

    #[test]
    fn an_unchanged_in_place_window_is_skipped_without_a_write() {
        let id = WindowId(5_200_002);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.diagnostics.enabled_debug = true;
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let report = run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 1);
        assert_eq!(report.skipped, 1);
        let events = fixture.diagnostics.events.borrow();
        assert_eq!(
            events.last().map(|event| event.level),
            Some(DiagnosticLevel::Debug)
        );
        assert_eq!(
            events
                .last()
                .and_then(|event| event.fields.get("reason"))
                .map(String::as_str),
            Some("already in place")
        );
    }

    #[test]
    fn an_external_move_is_rewritten_on_the_next_pass() {
        let id = WindowId(5_200_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .frame = Some(Rect::new(500.0, 400.0, 640.0, 480.0));

        run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 2);
        assert_eq!(
            fixture.state.borrow().windows[&id].frame,
            Some(Rect::new(12.0, 12.0, 976.0, 776.0))
        );
    }

    #[test]
    fn centered_state_clamps_only_the_window_not_the_container_geometry() {
        let limits = WindowLimits {
            min_width: Some(300.0),
            min_height: Some(200.0),
            max_width: Some(740.0),
            max_height: Some(600.0),
        };
        let container = Rect::new(100.0, 100.0, 1000.0, 800.0);

        let state = evaluate_window_state(limits, container);

        assert_eq!(
            state,
            WindowTileState::Centered {
                frame: Rect::new(230.0, 200.0, 740.0, 600.0),
                container_rect: container,
            }
        );
        assert_eq!(container.size, crate::Size::new(1000.0, 800.0));
    }

    #[test]
    fn a_refused_write_reports_an_error_with_the_title_private() {
        let id = WindowId(5_300_001);
        let title = "Untitled — secret document";
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().reject_writes = true;
        fixture
            .state
            .borrow_mut()
            .windows
            .get_mut(&id)
            .unwrap()
            .title = Some(title.into());
        let mut memory = LayoutMemory::default();

        run(&mut fixture, &mut memory);

        let events = fixture.diagnostics.events.borrow();
        let error = events
            .iter()
            .find(|event| event.level == DiagnosticLevel::Error)
            .unwrap();
        assert_eq!(error.message, "window write refused");
        assert_eq!(
            error.fields.get("window").map(String::as_str),
            Some("5300001")
        );
        assert!(error.fields.contains_key("reason"));
        assert_eq!(
            error.private_fields.get("title").map(String::as_str),
            Some(title)
        );
        assert!(!error.fields.contains_key("title"));
    }

    #[test]
    fn a_clamped_within_tolerance_width_converges_without_rewriting() {
        let id = WindowId(5_300_002);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        // Container width 976; a 978pt readback differs by exactly SIZE_TOLERANCE.
        fixture.state.borrow_mut().clamped_width = Some(978.0);
        let mut memory = LayoutMemory::default();
        run(&mut fixture, &mut memory);

        let report = run(&mut fixture, &mut memory);

        assert_eq!(fixture.state.borrow().writes.len(), 1);
        assert_eq!(report.skipped, 1);
    }

    #[test]
    fn a_fixed_size_window_near_its_minimum_stays_real_and_centers_at_the_minimum() {
        let limits = WindowLimits {
            min_width: Some(360.0),
            min_height: Some(240.0),
            max_width: Some(360.0),
            max_height: None,
        };
        let container = Rect::new(100.0, 100.0, 352.5, 443.0);

        let state = evaluate_window_state(limits, container);

        assert_eq!(
            state,
            WindowTileState::Centered {
                frame: Rect::new(96.25, 100.0, 360.0, 443.0),
                container_rect: container,
            }
        );
    }

    #[test]
    fn an_unreadable_frame_gives_up_with_the_unreadable_message() {
        let id = WindowId(5_300_004);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().unreadable_frame = true;
        let mut memory = LayoutMemory::default();

        for _ in 0..4 {
            run(&mut fixture, &mut memory);
        }

        assert!(fixture.state.borrow().writes.len() <= 2);
        let events = fixture.diagnostics.events.borrow();
        let count = events
            .iter()
            .filter(|event| event.message == "window frame unreadable on consecutive passes")
            .count();
        assert_eq!(count, 1, "events: {events:?}");
    }

    #[test]
    fn a_persistently_mismatched_frame_gives_up_and_reports_once() {
        let id = WindowId(5_300_003);
        let mut fixture = fixture(id, WindowLimits::unconstrained());
        fixture.state.borrow_mut().clamped_width = Some(930.0);
        let mut memory = LayoutMemory::default();

        for _ in 0..4 {
            run(&mut fixture, &mut memory);
        }

        assert!(fixture.state.borrow().writes.len() <= 2);
        let events = fixture.diagnostics.events.borrow();
        let give_up = events
            .iter()
            .filter(|event| event.message == "window frame not as requested on consecutive passes")
            .count();
        assert_eq!(give_up, 1);
        assert!(
            memory.streak(id) == super::UNCONFIRMED_RETRY_LIMIT,
            "the give-up limit is reached exactly once"
        );
        drop(events);

        let _unused = (
            DisplayId::default(),
            SpaceId::default(),
            DisplayInfo {
                id: DisplayId::default(),
                frame: Rect::default(),
                visible_frame: Rect::default(),
                menu_bar_height: 0.0,
                spaces: None,
                current_space: None,
                name: String::new(),
                is_active: true,
            },
        );
    }
}
