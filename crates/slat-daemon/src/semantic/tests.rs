use super::{EchoCheck, SemanticExecutionContext, SemanticTilingPipeline};
use slat_core::{
    CommandKind, CommandOutcome, CommandRejection, DisplayId, FocusDirection, LayoutRatioAction,
    LogicalWindowId, ProcessId, Rect, SpaceId, SpaceInfo, SpaceType, WindowId, WindowLayer,
};
use slat_domain::{
    DisplayInfo, InstantPresentation, LayoutConfig, LiveWindow, NativeAnim, StandIn,
    StandInContent, StandInPresenter, Window, WindowLimits,
};
use slat_testkit::{RecordingDiagnostics, ScriptedDesktop, ScriptedWindowWriter};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Default)]
struct RecordingStandIns {
    presented: BTreeMap<LogicalWindowId, Rect>,
    dismissed: Vec<LogicalWindowId>,
    retired: Vec<LogicalWindowId>,
}

impl StandInPresenter for RecordingStandIns {
    fn present(&mut self, stand_in: StandIn, rect: Rect, _content: StandInContent) {
        self.presented.insert(stand_in, rect);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.presented.remove(&stand_in);
        self.dismissed.push(stand_in);
    }

    fn retire(&mut self, stand_in: StandIn) {
        self.presented.remove(&stand_in);
        self.retired.push(stand_in);
    }
}

fn display_info(space: SpaceId, width: f64, height: f64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, width, height),
        visible_frame: Rect::new(0.0, 0.0, width, height),
        menu_bar_height: 0.0,
        spaces: Some(vec![SpaceInfo {
            id: space,
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(space),
        name: "Main".into(),
        is_active: true,
    }
}

fn live_window(id: u32, pid: i32, frame: Rect, title: &str) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: Some("App".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(frame),
        },
        frame: Some(frame),
        title: Some(title.into()),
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

fn upsert_live_window(desktop: &ScriptedDesktop, window: LiveWindow) {
    let state_rc = desktop.state();
    let mut state = state_rc.borrow_mut();
    if let Some(existing) = state.windows.iter_mut().find(|w| w.id() == window.id()) {
        *existing = window;
    } else {
        state.windows.push(window);
    }
}

fn set_limits(desktop: &ScriptedDesktop, id: WindowId, limits: WindowLimits) {
    desktop.state().borrow_mut().limits.insert(id, limits);
}

fn set_focused(desktop: &ScriptedDesktop, id: Option<WindowId>) {
    let state_rc = desktop.state();
    let mut state = state_rc.borrow_mut();
    state.focused = id.and_then(|target| state.windows.iter().find(|w| w.id() == target).cloned());
}

fn zero_padding_config() -> LayoutConfig {
    LayoutConfig {
        space_padding: slat_core::LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        container_padding: 0.0,
        ..LayoutConfig::default()
    }
}

fn assert_rect_approx(actual: Rect, expected: Rect) {
    let eps = 1e-4;
    assert!(
        (actual.origin.x - expected.origin.x).abs() < eps
            && (actual.origin.y - expected.origin.y).abs() < eps
            && (actual.size.width - expected.size.width).abs() < eps
            && (actual.size.height - expected.size.height).abs() < eps,
        "rect mismatch: actual={actual:?}, expected={expected:?}"
    );
}

#[test]
fn single_space_vertical_slice_open_swap_ratio_and_close_via_semantic_pipeline() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    let display = display_info(space, 1000.0, 800.0);
    desktop.state().borrow_mut().displays = vec![display.clone()];
    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);

    // 1. Window 10 appears -> placed to fill 1000x800.
    let w1 = live_window(10, 100, Rect::new(10.0, 10.0, 400.0, 400.0), "One");
    upsert_live_window(&desktop, w1.clone());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    let summary = pipeline.ingest_window(1, &w1, space, Some("com.example.one".into()), &mut ctx);
    assert!(!summary.skipped_unchanged);
    assert_eq!(summary.unsupported_effects, 0);
    assert_eq!(summary.deferred_effects, 0);
    assert!(summary.report.is_some());
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].window_id, WindowId(10));
        assert_rect_approx(writes[0].frame.unwrap(), Rect::new(0.0, 0.0, 1000.0, 800.0));
    }

    // Update desktop live frame to reflect the landed write, then test echo suppression.
    let mut w1_landed = w1.clone();
    w1_landed.frame = Some(Rect::new(0.0, 0.0, 1000.0, 800.0));
    w1_landed.window.cg_bounds = w1_landed.frame;
    upsert_live_window(&desktop, w1_landed);
    assert_eq!(
        pipeline.ingest_geometry_notification(
            WindowId(10),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            now + Duration::from_millis(20),
        ),
        EchoCheck::Absorbed
    );
    assert_eq!(
        pipeline.ingest_geometry_notification(
            WindowId(10),
            Rect::new(50.0, 50.0, 500.0, 500.0),
            now + Duration::from_millis(20),
        ),
        EchoCheck::NotAnEcho
    );
    assert_eq!(
        pipeline.ingest_geometry_notification(
            WindowId(10),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            now + Duration::from_millis(200),
        ),
        EchoCheck::NotAnEcho
    );

    // 2. Window 20 appears -> horizontal split by DEFAULT_SLOT_RATIO.
    let w2 = live_window(20, 200, Rect::new(20.0, 20.0, 400.0, 400.0), "Two");
    upsert_live_window(&desktop, w2.clone());
    set_limits(&desktop, WindowId(20), WindowLimits::unconstrained());
    writer.writes().borrow_mut().clear();
    let _ = pipeline.ingest_window(2, &w2, space, Some("com.example.two".into()), &mut ctx);
    let split_x = 1000.0 * slat_core::DEFAULT_SLOT_RATIO;
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_eq!(writes.len(), 2);
        assert_rect_approx(
            writes[0].frame.unwrap(),
            Rect::new(0.0, 0.0, split_x, 800.0),
        );
        assert_rect_approx(
            writes[1].frame.unwrap(),
            Rect::new(split_x, 0.0, 1000.0 - split_x, 800.0),
        );
    }

    // 3. Ratio adjustment (SetSlotProfileRatio 0.5 + Grow on focused window 10 -> 0.55).
    set_focused(&desktop, Some(WindowId(10)));
    writer.writes().borrow_mut().clear();
    let (outcome, _) = pipeline.dispatch_command(
        CommandKind::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.5,
        },
        &mut ctx,
    );
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_eq!(writes.len(), 2);
        assert_rect_approx(writes[0].frame.unwrap(), Rect::new(0.0, 0.0, 500.0, 800.0));
        assert_rect_approx(
            writes[1].frame.unwrap(),
            Rect::new(500.0, 0.0, 500.0, 800.0),
        );
    }

    // Re-running SetSlotProfileRatio with identical 0.5 is skipped by full-target diff.
    writer.writes().borrow_mut().clear();
    let (outcome, summary) = pipeline.dispatch_command(
        CommandKind::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.5,
        },
        &mut ctx,
    );
    assert_eq!(outcome, CommandOutcome::Applied { changed: false });
    assert!(summary.skipped_unchanged);
    assert!(writer.writes().borrow().is_empty());

    // Grow focused window 10 -> 0.55 / 0.45.
    writer.writes().borrow_mut().clear();
    let (outcome, _) = pipeline.dispatch_command(
        CommandKind::AdjustLayoutRatio(LayoutRatioAction::Grow),
        &mut ctx,
    );
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_rect_approx(writes[0].frame.unwrap(), Rect::new(0.0, 0.0, 550.0, 800.0));
        assert_rect_approx(
            writes[1].frame.unwrap(),
            Rect::new(550.0, 0.0, 450.0, 800.0),
        );
    }

    // 4. Swap Right with ADR-0047 NativeAnim: windows swap slots and emit stand-in covers + Park!
    let mut w1_at_slot0 = w1.clone();
    w1_at_slot0.frame = Some(Rect::new(0.0, 0.0, 550.0, 800.0));
    w1_at_slot0.window.cg_bounds = w1_at_slot0.frame;
    upsert_live_window(&desktop, w1_at_slot0);
    let mut w2_at_slot1 = w2.clone();
    w2_at_slot1.frame = Some(Rect::new(550.0, 0.0, 450.0, 800.0));
    w2_at_slot1.window.cg_bounds = w2_at_slot1.frame;
    upsert_live_window(&desktop, w2_at_slot1);

    let mut flight_presentation = NativeAnim::default();
    let mut flight_ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut flight_presentation,
        now,
    };
    writer.writes().borrow_mut().clear();
    let (outcome, summary) =
        pipeline.dispatch_command(CommandKind::Swap(FocusDirection::Right), &mut flight_ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        summary.begins.len(),
        2,
        "ADR-0047 NativeAnim must cover both swapped windows"
    );
    assert!(
        writer.writes().borrow().iter().all(|w| w.kind.is_park()),
        "ADR-0047 takeoff must only Park real windows, never mid-flight AX Place"
    );

    // 5. Window 10 closes -> stand-in retired and remaining window 20 reflows to 1000x800.
    let mut instant_ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    writer.writes().borrow_mut().clear();
    let _ = pipeline.ingest_window_closed(WindowId(10), &mut instant_ctx);
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].window_id, WindowId(20));
        assert_rect_approx(writes[0].frame.unwrap(), Rect::new(0.0, 0.0, 1000.0, 800.0));
    }
}

#[test]
fn three_state_rendering_absorbs_window_limits_and_retires_standin_on_close() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    let display = display_info(space, 1000.0, 800.0);
    desktop.state().borrow_mut().displays = vec![display.clone()];
    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);

    let w1 = live_window(10, 100, Rect::new(0.0, 0.0, 600.0, 800.0), "Normal");
    let w2 = live_window(20, 200, Rect::new(0.0, 0.0, 600.0, 800.0), "WideMin");
    upsert_live_window(&desktop, w1.clone());
    upsert_live_window(&desktop, w2.clone());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    let mut constrained = WindowLimits::unconstrained();
    constrained.min_width = Some(700.0);
    constrained.min_height = Some(400.0);
    set_limits(&desktop, WindowId(20), constrained);

    let _ = pipeline.ingest_window(1, &w1, space, None, &mut ctx);
    writer.writes().borrow_mut().clear();
    let _ = pipeline.ingest_window(2, &w2, space, None, &mut ctx);

    let logical_w2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();
    assert!(
        standins.presented.contains_key(&logical_w2),
        "constrained window must degrade to Snapshot Proxy below semantic core"
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|w| w.window_id == WindowId(20) && w.kind.is_park()),
        "Snapshot Proxy must park real window offscreen"
    );

    // Closing the constrained window must retire its stand-in (no orphan stand-in).
    let mut close_ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    let _ = pipeline.ingest_window_closed(WindowId(20), &mut close_ctx);
    assert!(!standins.presented.contains_key(&logical_w2));
    assert!(standins.retired.contains(&logical_w2));
}

#[test]
fn platform_event_guarantees_identity_consistency_and_non_regression() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());
    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };

    // Guarantee #2: unreadable Space inventory (spaces: None) is dropped.
    let mut unreadable_display = display_info(space, 1000.0, 800.0);
    unreadable_display.spaces = None;
    pipeline.ingest_topology(
        1,
        &[unreadable_display],
        Some(DisplayId("main".into())),
        &mut ctx,
    );
    assert!(pipeline.core().displays().is_empty());

    // Valid topology is accepted.
    let display = display_info(space, 1000.0, 800.0);
    pipeline.ingest_topology(2, &[display], Some(DisplayId("main".into())), &mut ctx);
    assert_eq!(pipeline.core().displays().len(), 1);

    // Guarantee #2: unreadable AX facts (!has_accessibility_facts()) are dropped.
    let unreadable_window = LiveWindow {
        window: Window {
            id: WindowId(99),
            pid: ProcessId(100),
            app_name: Some("App".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 500.0, 500.0)),
        },
        frame: Some(Rect::new(0.0, 0.0, 500.0, 500.0)),
        title: None,
        subrole: None,
        identifier: None,
        has_titlebar: false,
        is_movable: false,
        is_resizable: false,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    pipeline.ingest_window(1, &unreadable_window, space, None, &mut ctx);
    assert!(
        pipeline
            .converger()
            .logical_id_for_surface(WindowId(99))
            .is_none()
    );

    // Guarantee #1 (Stable Identity): native tab switch rebinds surface 10 -> surface 11.
    let mut tab1 = live_window(10, 100, Rect::new(0.0, 0.0, 500.0, 500.0), "Tab A");
    tab1.tab_group_hash = Some(0xABCD);
    upsert_live_window(&desktop, tab1.clone());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    pipeline.ingest_window(2, &tab1, space, None, &mut ctx);
    let logical_id = pipeline
        .converger()
        .logical_id_for_surface(WindowId(10))
        .unwrap();

    let mut tab2 = live_window(11, 100, Rect::new(0.0, 0.0, 500.0, 500.0), "Tab B");
    tab2.tab_group_hash = Some(0xABCD);
    upsert_live_window(&desktop, tab2.clone());
    set_limits(&desktop, WindowId(11), WindowLimits::unconstrained());
    pipeline.ingest_window(3, &tab2, space, None, &mut ctx);
    assert_eq!(
        pipeline.converger().logical_id_for_surface(WindowId(11)),
        Some(logical_id),
        "native tab switch must preserve LogicalWindowId"
    );
    // Closing retired surface 10 must NOT close the logical window!
    pipeline.ingest_window_closed(WindowId(10), &mut ctx);
    assert_eq!(
        pipeline.core().window_chain(space).unwrap().window_ids(),
        vec![logical_id]
    );

    // Guarantee #3 (Non-regression): stale generation=1 must not overwrite generation=3 title.
    let stale_tab = live_window(11, 100, Rect::new(0.0, 0.0, 500.0, 500.0), "Stale Title");
    pipeline.ingest_window(1, &stale_tab, space, None, &mut ctx);
    assert_eq!(
        pipeline
            .core()
            .window_facts(logical_id)
            .and_then(|f| f.title.as_deref()),
        Some("Tab B")
    );

    // Fail-closed live focus: absent focus rejects Swap with NoFocusedWindow.
    set_focused(&desktop, None);
    let (outcome, _) =
        pipeline.dispatch_command(CommandKind::Swap(FocusDirection::Right), &mut ctx);
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
}
