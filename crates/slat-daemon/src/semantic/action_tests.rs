//! Platform-layer integration tests for window/application action fallback
//! chains (`Minimize`, `Fullscreen`, `CloseWindow`, `QuitApp`) and Toggle-off
//! full original-frame restoration + proxy release below the semantic core.

use super::tests::{RecordingStandIns, display_info, live_window, zero_padding_config};
use super::{SemanticExecutionContext, SemanticTilingPipeline};
use slat_core::{
    CommandKind, CommandOutcome, CommandRejection, DisplayId, FullscreenAction, Notification,
    ProcessId, Rect, SpaceId,
};
use slat_platform_api::legacy::{
    DisplayInfo, FrontmostApplication, InstantPresentation, LiveWindow, Point, ReadError, Window,
    WindowControlState, WindowFilterOptions, WindowId, WindowLimits, WindowReading,
    WindowWriteError, WindowWriting, WriteIntent, WriteKind,
};
use slat_testkit::RecordingDiagnostics;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Default)]
struct ActionDesktopState {
    displays: Vec<DisplayInfo>,
    windows: BTreeMap<WindowId, LiveWindow>,
    limits: BTreeMap<WindowId, WindowLimits>,
    control_states: BTreeMap<WindowId, WindowControlState>,
    focused: Option<WindowId>,
    frontmost: Option<FrontmostApplication>,
}

#[derive(Default)]
struct ActionDesktop {
    state: RefCell<ActionDesktopState>,
}

impl WindowReading for ActionDesktop {
    fn windows(
        &self,
        _options: WindowFilterOptions,
        _display_id: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(Vec::new())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(self.state.borrow().windows.get(&window_id).cloned())
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Ok(self
            .state
            .borrow()
            .limits
            .get(&window_id)
            .cloned()
            .unwrap_or_else(WindowLimits::unconstrained))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let state = self.state.borrow();
        Ok(state.focused.and_then(|id| state.windows.get(&id).cloned()))
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }

    fn control_state(&self, window_id: WindowId) -> Result<Option<WindowControlState>, ReadError> {
        Ok(self.state.borrow().control_states.get(&window_id).copied())
    }

    fn frontmost_application(&self) -> Result<Option<FrontmostApplication>, ReadError> {
        Ok(self.state.borrow().frontmost.clone())
    }
}

#[derive(Default)]
struct ActionWriterState {
    writes: Vec<(WindowId, WriteIntent)>,
    activated: Vec<WindowId>,
    closed: Vec<WindowId>,
    terminated: Vec<i32>,
    minimized_attr: Vec<WindowId>,
    minimized_button: Vec<WindowId>,
    entered_fs_attr: Vec<WindowId>,
    exited_fs_attr: Vec<WindowId>,
    fs_button: Vec<WindowId>,
    fail_minimize_attr: bool,
    fail_enter_fs_attr: bool,
    fail_exit_fs_attr: bool,
}

#[derive(Default)]
struct ActionWriter {
    state: RefCell<ActionWriterState>,
}

impl WindowWriting for ActionWriter {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().writes.push((window_id, intent));
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().activated.push(window_id);
        Ok(())
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut state = self.state.borrow_mut();
        state.minimized_attr.push(window_id);
        if state.fail_minimize_attr {
            return Err(WindowWriteError::Platform("minimize attr refused".into()));
        }
        Ok(())
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().minimized_button.push(window_id);
        Ok(())
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().closed.push(window_id);
        Ok(())
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut state = self.state.borrow_mut();
        state.entered_fs_attr.push(window_id);
        if state.fail_enter_fs_attr {
            return Err(WindowWriteError::Platform("fullscreen attr refused".into()));
        }
        Ok(())
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut state = self.state.borrow_mut();
        state.exited_fs_attr.push(window_id);
        if state.fail_exit_fs_attr {
            return Err(WindowWriteError::Platform(
                "fullscreen exit attr refused".into(),
            ));
        }
        Ok(())
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().fs_button.push(window_id);
        Ok(())
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        self.state.borrow_mut().terminated.push(pid);
        Ok(())
    }
}

#[test]
fn minimize_and_fullscreen_fallback_chains_stay_strictly_below_core_boundary() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ActionDesktop::default();
    let writer = ActionWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    let display = display_info(space, 1000.0, 800.0);
    let w1 = live_window(10, 100, Rect::new(50.0, 60.0, 400.0, 300.0), "Editor");
    {
        let mut st = desktop.state.borrow_mut();
        st.displays = vec![display.clone()];
        st.windows.insert(WindowId(10), w1.clone());
        st.focused = Some(WindowId(10));
        st.control_states.insert(
            WindowId(10),
            WindowControlState {
                is_minimized: false,
                is_full_screen: false,
            },
        );
    }

    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: None,
        space_switcher: None,
        space_mover: None,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
    pipeline.ingest_window(1, &w1, space, None, &mut ctx);
    let id1 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(10))
        .unwrap();

    // 1. Minimize attribute refused + control_state confirms not minimized -> button fallback.
    writer.state.borrow_mut().fail_minimize_attr = true;
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::Minimize, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.minimized_windows, vec![id1]);
    assert_eq!(summary.fallback_button_presses, vec![id1]);
    assert_eq!(writer.state.borrow().minimized_attr, vec![WindowId(10)]);
    assert_eq!(writer.state.borrow().minimized_button, vec![WindowId(10)]);

    // 2. Minimize attribute refused + control_state already minimized -> no button press.
    writer.state.borrow_mut().minimized_button.clear();
    desktop.state.borrow_mut().control_states.insert(
        WindowId(10),
        WindowControlState {
            is_minimized: true,
            is_full_screen: false,
        },
    );
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::Minimize, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.minimized_windows, vec![id1]);
    assert!(summary.fallback_button_presses.is_empty());
    assert!(writer.state.borrow().minimized_button.is_empty());

    // 3. Fullscreen Enter attribute refused + control_state not fullscreen -> button fallback.
    writer.state.borrow_mut().fail_enter_fs_attr = true;
    desktop.state.borrow_mut().control_states.insert(
        WindowId(10),
        WindowControlState {
            is_minimized: false,
            is_full_screen: false,
        },
    );
    let (outcome, summary) =
        pipeline.dispatch_command(CommandKind::Fullscreen(FullscreenAction::Enter), &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.fullscreen_transitions, vec![(id1, true)]);
    assert_eq!(summary.fallback_button_presses, vec![id1]);
    assert_eq!(writer.state.borrow().fs_button, vec![WindowId(10)]);

    // 4. Fullscreen Exit attribute refused + control_state already exited -> no button press.
    writer.state.borrow_mut().fs_button.clear();
    writer.state.borrow_mut().fail_exit_fs_attr = true;
    desktop
        .state
        .borrow_mut()
        .windows
        .get_mut(&WindowId(10))
        .unwrap()
        .is_full_screen = true;
    desktop.state.borrow_mut().control_states.insert(
        WindowId(10),
        WindowControlState {
            is_minimized: false,
            is_full_screen: false,
        },
    );
    let (outcome, summary) =
        pipeline.dispatch_command(CommandKind::Fullscreen(FullscreenAction::Exit), &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.fullscreen_transitions, vec![(id1, false)]);
    assert!(summary.fallback_button_presses.is_empty());
    assert!(writer.state.borrow().fs_button.is_empty());
}

#[test]
fn close_window_reveals_parked_proxy_and_quit_app_enforces_protection() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ActionDesktop::default();
    let writer = ActionWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline =
        SemanticTilingPipeline::new(zero_padding_config()).with_protected_pid(ProcessId(9999));

    let display = display_info(space, 1000.0, 800.0);
    let w1 = live_window(10, 100, Rect::new(0.0, 0.0, 500.0, 800.0), "Normal");
    let w2 = live_window(20, 200, Rect::new(100.0, 100.0, 700.0, 500.0), "WideMin");
    let mut constrained = WindowLimits::unconstrained();
    constrained.min_width = Some(700.0);
    constrained.min_height = Some(400.0);
    {
        let mut st = desktop.state.borrow_mut();
        st.displays = vec![display.clone()];
        st.windows.insert(WindowId(10), w1.clone());
        st.windows.insert(WindowId(20), w2.clone());
        st.limits.insert(WindowId(20), constrained);
        st.focused = Some(WindowId(20));
    }

    {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: None,
            space_switcher: None,
            space_mover: None,
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
        pipeline.ingest_window(1, &w1, space, None, &mut ctx);
        pipeline.ingest_window(2, &w2, space, None, &mut ctx);
    }
    let id2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();
    assert!(standins.presented.contains_key(&id2));

    // Closing the parked Snapshot Proxy reveals (unparks + activates + retires stand-in) before close.
    writer.state.borrow_mut().writes.clear();
    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: None,
        space_switcher: None,
        space_mover: None,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::CloseWindow, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.released_proxies, vec![id2]);
    assert_eq!(summary.closed_windows, vec![id2]);
    assert!(writer.state.borrow().writes.iter().any(|(wid, intent)| {
        *wid == WindowId(20) && matches!(intent.kind, WriteKind::Unpark { .. })
    }));
    assert_eq!(writer.state.borrow().activated, vec![WindowId(20)]);
    assert_eq!(writer.state.borrow().closed, vec![WindowId(20)]);

    // QuitApp protects Finder and emits warning notification.
    desktop.state.borrow_mut().frontmost = Some(FrontmostApplication {
        pid: 42,
        bundle_identifier: Some("com.apple.finder".into()),
        executable_name: Some("Finder".into()),
    });
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::QuitApp, &mut ctx);
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Protected)
    );
    assert_eq!(
        summary.notifications,
        vec![Notification::warning("Protected app cannot be quit")]
    );
    assert!(writer.state.borrow().terminated.is_empty());

    // QuitApp terminates regular frontmost app.
    desktop.state.borrow_mut().frontmost = Some(FrontmostApplication {
        pid: 300,
        bundle_identifier: Some("com.example.notes".into()),
        executable_name: Some("Notes".into()),
    });
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::QuitApp, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.terminated_apps, vec![ProcessId(300)]);
    assert_eq!(writer.state.borrow().terminated, vec![300]);
}

#[test]
fn toggle_off_restores_original_frames_and_releases_parked_proxies() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ActionDesktop::default();
    let writer = ActionWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    let display = display_info(space, 1000.0, 800.0);
    let orig_w1 = Rect::new(40.0, 50.0, 420.0, 320.0);
    let orig_w2 = Rect::new(120.0, 80.0, 720.0, 500.0);
    let w1 = live_window(10, 100, orig_w1, "Normal");
    let w2 = live_window(20, 200, orig_w2, "WideMin");
    let mut constrained = WindowLimits::unconstrained();
    constrained.min_width = Some(700.0);
    constrained.min_height = Some(400.0);
    {
        let mut st = desktop.state.borrow_mut();
        st.displays = vec![display.clone()];
        st.windows.insert(WindowId(10), w1.clone());
        st.windows.insert(WindowId(20), w2.clone());
        st.limits.insert(WindowId(20), constrained);
    }

    {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: None,
            space_switcher: None,
            space_mover: None,
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
        pipeline.ingest_window(1, &w1, space, None, &mut ctx);
        pipeline.ingest_window(2, &w2, space, None, &mut ctx);
    }
    let id1 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(10))
        .unwrap();
    let id2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();
    assert!(standins.presented.contains_key(&id2));

    // Toggle OFF restores both original pre-tiling frames and releases w2's proxy stand-in.
    writer.state.borrow_mut().writes.clear();
    let (outcome, summary) = {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: None,
            space_switcher: None,
            space_mover: None,
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.dispatch_command(CommandKind::ToggleTiling, &mut ctx)
    };
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(!pipeline.core().is_tiling_enabled());
    assert!(
        summary
            .notifications
            .contains(&Notification::info("TILING OFF"))
    );
    assert_eq!(summary.released_proxies, vec![id2]);
    assert!(summary.restored_windows.contains(&(id1, orig_w1)));
    assert!(summary.restored_windows.contains(&(id2, orig_w2)));
    assert!(!standins.presented.contains_key(&id2));
    assert!(standins.retired.contains(&id2));
    assert!(writer.state.borrow().writes.iter().any(|(wid, intent)| {
        *wid == WindowId(20)
            && matches!(intent.kind, WriteKind::Unpark { .. })
            && intent.frame == orig_w2
    }));
    assert!(
        writer
            .state
            .borrow()
            .writes
            .iter()
            .any(|(wid, intent)| *wid == WindowId(10) && intent.frame == orig_w1)
    );

    // Toggle ON re-tiles both windows and emits TILING ON notification.
    let (outcome, summary) = {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: None,
            space_switcher: None,
            space_mover: None,
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.dispatch_command(CommandKind::ToggleTiling, &mut ctx)
    };
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(pipeline.core().is_tiling_enabled());
    assert!(
        summary
            .notifications
            .contains(&Notification::info("TILING ON"))
    );
    assert!(summary.report.is_some());
}

#[test]
fn unmanaged_focused_window_and_unreadable_focus_preserve_action_outcomes_and_toasts() {
    let now = Instant::now();
    let desktop = ActionDesktop::default();
    let writer = ActionWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    // An unmanaged live focused window (never ingested into converger) can still be closed
    // and fullscreened via system window actions.
    let unmanaged = live_window(77, 700, Rect::new(10.0, 20.0, 500.0, 400.0), "Unmanaged");
    {
        let mut st = desktop.state.borrow_mut();
        st.windows.insert(WindowId(77), unmanaged);
        st.focused = Some(WindowId(77));
    }
    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: None,
        space_switcher: None,
        space_mover: None,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::CloseWindow, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.closed_windows.len(), 1);
    assert_eq!(writer.state.borrow().closed, vec![WindowId(77)]);

    // Unreadable live focus fails closed AND emits the warning notification via CoreMachine.
    struct UnreadableDesktop;
    impl WindowReading for UnreadableDesktop {
        fn windows(
            &self,
            _: WindowFilterOptions,
            _: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(Vec::new())
        }
        fn live_window(&self, _: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }
        fn size_limits(&self, _: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(WindowLimits::unconstrained())
        }
        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Err(ReadError::Platform("focus read timeout".into()))
        }
        fn window_ids_at(&self, _: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }
    let unreadable = UnreadableDesktop;
    let mut err_ctx = SemanticExecutionContext {
        desktop: &unreadable,
        writer: &writer,
        pointer: None,
        space_switcher: None,
        space_mover: None,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::CloseWindow, &mut err_ctx);
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert_eq!(
        summary.notifications,
        vec![Notification::warning("No focused window")]
    );
}
