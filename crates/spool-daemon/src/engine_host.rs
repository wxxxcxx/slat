use serde_json::{Value, json};
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayInfo, EngineCommand,
    EngineCommandResult, EngineState, LayoutConfig, WindowFilterOptions, WindowId, WindowReading,
    WindowWriting, apply_layout,
};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "engine-v1";

pub(crate) struct EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    engine: EngineState,
    desktop: D,
    writer: W,
    diagnostics: G,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn new(config: LayoutConfig, desktop: D, writer: W, diagnostics: G) -> Self {
        Self {
            engine: EngineState::new(config),
            desktop,
            writer,
            diagnostics,
        }
    }

    pub(crate) fn start(&mut self) {
        self.retile_and_apply();
    }

    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        let result = self.engine.execute(command);
        match result {
            EngineCommandResult::Toggled {
                tiling_enabled: true,
            } => self.retile_and_apply(),
            EngineCommandResult::Toggled {
                tiling_enabled: false,
            } => self.engine.model_mut().layout_memory.clear(),
            EngineCommandResult::Layout {
                status: spool_domain::LayoutCommandStatus::Changed,
                ..
            } => self.apply_current_layout(),
            EngineCommandResult::Layout { .. } => {}
        }
        result
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.engine.tiling_enabled()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.engine.model().tree.all_window_ids().len()
    }

    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.engine.focused_window_id()
    }

    fn retile_and_apply(&mut self) {
        if !self.engine.tiling_enabled() {
            return;
        }
        let Some(display) = self.target_display() else {
            self.report_error(
                "active display unreadable",
                format!("{:?}", self.desktop.displays()),
            );
            return;
        };
        let active_space = self.desktop.active_space().ok().flatten();
        let window_ids = self.current_space_window_ids(&display, active_space);
        self.engine.retile(&window_ids, display.visible_frame);
        self.apply_current_layout();
    }

    fn apply_current_layout(&mut self) {
        if !self.engine.tiling_enabled() {
            return;
        }
        let Some(display) = self.target_display() else {
            self.report_error(
                "active display unreadable",
                format!("{:?}", self.desktop.displays()),
            );
            return;
        };
        let model = self.engine.model_mut();
        let _ = apply_layout(
            &model.tree,
            display.visible_frame,
            &self.desktop,
            &self.writer,
            &self.diagnostics,
            &mut model.layout_memory,
        );
    }

    fn target_display(&self) -> Option<DisplayInfo> {
        let displays = self.desktop.displays().ok()?;
        displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .cloned()
    }

    fn current_space_window_ids(
        &self,
        display: &DisplayInfo,
        active_space: Option<spool_domain::SpaceId>,
    ) -> Vec<WindowId> {
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::standard_visible(), Some(&display.id))
        else {
            return Vec::new();
        };
        windows
            .into_iter()
            .filter(|window| {
                let Some(active_space) = active_space else {
                    return true;
                };
                match self.desktop.spaces_of_window(window.id) {
                    Ok(Some(spaces)) => spaces.is_empty() || spaces.contains(&active_space),
                    Ok(None) | Err(_) => true,
                }
            })
            .map(|window| window.id)
            .collect()
    }

    fn report_error(&self, message: &str, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileDiagnostics {
    path: PathBuf,
}

impl FileDiagnostics {
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl DiagnosticsReporting for FileDiagnostics {
    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        let entry = json!({
            "ts": format!("{:.6}", unix_time()),
            "schema": SCHEMA,
            "stage": "diagnostic",
            "level": format!("{:?}", event.level).to_ascii_lowercase(),
            "message": event.message,
            "fields": event.fields,
            "privateFieldCount": event.private_fields.len(),
        });
        append_json_line(&self.path, &entry);
    }
}

fn append_json_line(path: &Path, value: &Value) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{value}");
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::EngineHost;
    use spool_domain::{
        DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayId, DisplayInfo,
        EngineCommand, EngineCommandResult, LayoutConfig, LiveWindow, Point, ProcessId, ReadError,
        Rect, SpaceId, SplitOrientation, Window, WindowFilterOptions, WindowId, WindowLayer,
        WindowLimits, WindowReading, WindowWriteError, WindowWriting,
    };
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    #[derive(Clone)]
    struct TestDesktop(Rc<RefCell<TestWorld>>);

    struct TestWorld {
        windows: Vec<LiveWindow>,
        limits: HashMap<WindowId, WindowLimits>,
        frames: HashMap<WindowId, Rect>,
        space: SpaceId,
    }

    impl WindowReading for TestDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(self
                .0
                .borrow()
                .windows
                .iter()
                .map(|live| live.window.clone())
                .collect())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            let world = self.0.borrow();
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

    impl DisplayAndSpaceReading for TestDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            Ok(vec![DisplayInfo {
                id: DisplayId("test".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![self.0.borrow().space]),
                current_space: Some(self.0.borrow().space),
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

        fn spaces_of_window(
            &self,
            _window_id: WindowId,
        ) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![self.0.borrow().space]))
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
            self.0.borrow_mut().frames.insert(window_id, frame);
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

    fn host() -> EngineHost<TestDesktop, TestWriter, TestDiagnostics> {
        let world = TestWorld {
            windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
            limits: HashMap::from([
                (WindowId(1), WindowLimits::unconstrained()),
                (WindowId(2), WindowLimits::unconstrained()),
            ]),
            frames: HashMap::new(),
            space: SpaceId(7),
        };
        let state = Rc::new(RefCell::new(world));
        EngineHost::new(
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
            TestDesktop(state.clone()),
            TestWriter(state),
            TestDiagnostics::default(),
        )
    }

    #[test]
    fn startup_builds_the_current_space_tree_in_active_order() {
        let mut host = host();
        host.start();
        assert_eq!(host.tiled_window_count(), 2);
        assert_eq!(
            host.engine.model().tree.all_window_ids(),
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
}
