use super::{EchoCheck, SemanticExecutionContext, SemanticTilingPipeline};
use slat_core::{
    CommandKind, CommandOutcome, CommandRejection, DisplayId, DisplayTarget, FocusCommand,
    FocusDirection, LayoutRatioAction, LogicalWindowId, Point, ProcessId, Rect, SpaceId, SpaceInfo,
    SpaceType, WindowId, WindowLayer,
};
use slat_platform_api::legacy::{
    DisplayInfo, InstantPresentation, LayoutConfig, LiveWindow, NativeAnim, StandIn,
    StandInContent, StandInPresenter, Window, WindowLimits,
};
use slat_testkit::{RecordingDiagnostics, ScriptedDesktop, ScriptedWindowWriter};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct RecordingStandIns {
    pub(super) presented: BTreeMap<LogicalWindowId, Rect>,
    pub(super) dismissed: Vec<LogicalWindowId>,
    pub(super) retired: Vec<LogicalWindowId>,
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

pub(super) fn display_info(space: SpaceId, width: f64, height: f64) -> DisplayInfo {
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

pub(super) fn live_window(id: u32, pid: i32, frame: Rect, title: &str) -> LiveWindow {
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

pub(super) fn zero_padding_config() -> LayoutConfig {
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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
    assert_eq!(summary.deferred_effects, 0);
    assert!(summary.report.is_some());
    {
        let writes = writer.writes();
        let writes = writes.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].window_id, WindowId(10));
        assert_rect_approx(writes[0].frame.unwrap(), Rect::new(0.0, 0.0, 1000.0, 800.0));
    }

    // Record the landed frame on the desktop so later steps observe the settled window.
    let mut w1_landed = w1.clone();
    w1_landed.frame = Some(Rect::new(0.0, 0.0, 1000.0, 800.0));
    w1_landed.window.cg_bounds = w1_landed.frame;
    upsert_live_window(&desktop, w1_landed);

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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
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

#[test]
fn focus_raise_warp_and_focus_echo_suppression_via_semantic_pipeline() {
    let space1 = SpaceId(1);
    let space2 = SpaceId(2);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline =
        SemanticTilingPipeline::with_warp_pointer_on_focus(zero_padding_config(), true);

    let left = display_info(space1, 1000.0, 800.0);
    let mut right = display_info(space2, 1000.0, 800.0);
    right.id = DisplayId("right".into());
    right.frame = Rect::new(1000.0, 0.0, 1000.0, 800.0);
    right.visible_frame = Rect::new(1000.0, 0.0, 1000.0, 800.0);
    right.is_active = false;
    desktop.state().borrow_mut().displays = vec![left.clone(), right.clone()];

    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[left, right], Some(DisplayId("main".into())), &mut ctx);

    let w1 = live_window(10, 100, Rect::new(0.0, 0.0, 500.0, 800.0), "Left");
    let w2 = live_window(20, 100, Rect::new(500.0, 0.0, 500.0, 800.0), "Right");
    upsert_live_window(&desktop, w1.clone());
    upsert_live_window(&desktop, w2.clone());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    set_limits(&desktop, WindowId(20), WindowLimits::unconstrained());
    pipeline.ingest_window(1, &w1, space1, None, &mut ctx);
    pipeline.ingest_window(2, &w2, space1, None, &mut ctx);

    set_focused(&desktop, Some(WindowId(10)));
    let (outcome, summary) =
        pipeline.dispatch_command(CommandKind::Focus(FocusCommand::Right), &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    let id2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();
    assert_eq!(summary.activated_windows, vec![id2]);
    assert_eq!(summary.raised_windows, vec![id2]);
    assert_eq!(summary.warped_points.len(), 1);
    assert_eq!(desktop.state().borrow().pointer, summary.warped_points[0]);

    // Self-induced activation echo within 100ms is absorbed (Guarantee #4).
    ctx.now = now + Duration::from_millis(20);
    assert_eq!(
        pipeline
            .ingest_focus_changed(Some(WindowId(20)), &mut ctx)
            .0,
        EchoCheck::Absorbed
    );
    // An independent user focus change to Window 10 is forwarded to core MRU.
    ctx.now = now + Duration::from_millis(30);
    assert_eq!(
        pipeline
            .ingest_focus_changed(Some(WindowId(10)), &mut ctx)
            .0,
        EchoCheck::NotAnEcho
    );
    let id1 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(10))
        .unwrap();
    assert_eq!(
        pipeline.core().mru_history(space1).and_then(|h| h.first()),
        Some(&id1)
    );

    // FocusDisplay to empty right display warps pointer to its visible_frame center.
    let (outcome, summary) = pipeline.dispatch_command(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
        &mut ctx,
    );
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.warped_points, vec![Point::new(1500.0, 400.0)]);

    // Unreadable live focus fails closed even for Focus commands.
    struct UnreadableFocusReader;
    impl slat_platform_api::legacy::WindowReading for UnreadableFocusReader {
        fn windows(
            &self,
            _: slat_platform_api::legacy::WindowFilterOptions,
            _: Option<&DisplayId>,
        ) -> Result<Vec<Window>, slat_platform_api::legacy::ReadError> {
            Ok(Vec::new())
        }
        fn live_window(
            &self,
            _: WindowId,
        ) -> Result<Option<LiveWindow>, slat_platform_api::legacy::ReadError> {
            Ok(None)
        }
        fn size_limits(
            &self,
            _: WindowId,
        ) -> Result<WindowLimits, slat_platform_api::legacy::ReadError> {
            Ok(WindowLimits::unconstrained())
        }
        fn focused_window(
            &self,
        ) -> Result<Option<LiveWindow>, slat_platform_api::legacy::ReadError> {
            Err(slat_platform_api::legacy::ReadError::Platform(
                "AX timeout".into(),
            ))
        }
        fn window_ids_at(
            &self,
            _: Point,
        ) -> Result<Vec<WindowId>, slat_platform_api::legacy::ReadError> {
            Ok(Vec::new())
        }
    }
    let unreadable = UnreadableFocusReader;
    let mut err_ctx = SemanticExecutionContext {
        desktop: &unreadable,
        writer: &writer,
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    let (outcome, _) =
        pipeline.dispatch_command(CommandKind::Focus(FocusCommand::Left), &mut err_ctx);
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
}

#[test]
fn toggle_floating_releases_snapshot_proxy_and_window_rules_classify_via_semantic_pipeline() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let rules = slat_core::RuleSet {
        enabled: true,
        adopt_existing: true,
        rules: vec![slat_core::WindowRule {
            name: Some("float-settings".into()),
            matches: slat_core::RuleMatch {
                title_regex: Some(slat_core::TitlePattern::new("^Settings").unwrap()),
                ..slat_core::RuleMatch::default()
            },
            action: slat_core::RuleAction::Floating,
        }],
    };
    let mut pipeline = SemanticTilingPipeline::with_rules(zero_padding_config(), rules);

    let display = display_info(space, 1000.0, 800.0);
    desktop.state().borrow_mut().displays = vec![display.clone()];
    let settings = live_window(30, 300, Rect::new(100.0, 100.0, 400.0, 300.0), "Settings");
    let w1 = live_window(10, 100, Rect::new(0.0, 0.0, 600.0, 800.0), "Editor");
    let w2 = live_window(20, 200, Rect::new(0.0, 0.0, 600.0, 800.0), "WideMin");
    upsert_live_window(&desktop, settings.clone());
    upsert_live_window(&desktop, w1.clone());
    upsert_live_window(&desktop, w2.clone());
    set_limits(&desktop, WindowId(30), WindowLimits::unconstrained());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    let mut constrained = WindowLimits::unconstrained();
    constrained.min_width = Some(700.0);
    constrained.min_height = Some(400.0);
    set_limits(&desktop, WindowId(20), constrained);
    {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: Some(&desktop),
            space_switcher: Some(&desktop),
            space_mover: Some(&desktop),
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
        pipeline.ingest_window(1, &settings, space, None, &mut ctx);
        pipeline.ingest_window(2, &w1, space, None, &mut ctx);
        pipeline.ingest_window(3, &w2, space, None, &mut ctx);
    }
    let id_settings = pipeline
        .converger()
        .logical_id_for_surface(WindowId(30))
        .unwrap();
    assert!(
        pipeline
            .core()
            .floating_layer(space)
            .unwrap()
            .contains(id_settings)
    );
    let id_w2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();
    assert!(standins.presented.contains_key(&id_w2));

    // Toggling the Snapshot Proxy window to floating unparks it and retires its stand-in.
    writer.writes().borrow_mut().clear();
    set_focused(&desktop, Some(WindowId(20)));
    let (outcome, summary) = {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: Some(&desktop),
            space_switcher: Some(&desktop),
            space_mover: Some(&desktop),
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.dispatch_command(CommandKind::ToggleFloating, &mut ctx)
    };
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(summary.released_proxies.contains(&id_w2));
    assert!(!standins.presented.contains_key(&id_w2));
    assert!(standins.retired.contains(&id_w2));
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|w| w.window_id == WindowId(20) && w.kind.is_unpark()),
        "toggling Snapshot Proxy to floating must unpark the real window"
    );

    // Toggling it back to tiled re-tiles it into the WindowChain.
    let (outcome, _) = {
        let mut ctx = SemanticExecutionContext {
            desktop: &desktop,
            writer: &writer,
            pointer: Some(&desktop),
            space_switcher: Some(&desktop),
            space_mover: Some(&desktop),
            diagnostics: &diagnostics,
            standins: &mut standins,
            presentation: &mut presentation,
            now,
        };
        pipeline.dispatch_command(CommandKind::ToggleFloating, &mut ctx)
    };
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(pipeline.core().window_chain(space).unwrap().contains(id_w2));
}

#[test]
fn maximize_place_hide_and_focus_auto_exit_via_semantic_pipeline() {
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
    let w1 = live_window(10, 100, Rect::new(0.0, 0.0, 500.0, 800.0), "One");
    let w2 = live_window(20, 100, Rect::new(500.0, 0.0, 500.0, 800.0), "Two");
    upsert_live_window(&desktop, w1.clone());
    upsert_live_window(&desktop, w2.clone());
    set_limits(&desktop, WindowId(10), WindowLimits::unconstrained());
    set_limits(&desktop, WindowId(20), WindowLimits::unconstrained());

    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
    pipeline.ingest_window(1, &w1, space, None, &mut ctx);
    pipeline.ingest_window(2, &w2, space, None, &mut ctx);

    let id1 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(10))
        .unwrap();
    let id2 = pipeline
        .converger()
        .logical_id_for_surface(WindowId(20))
        .unwrap();

    // Enter Maximize on w1: parks sibling w2 offscreen and maximizes w1 to full frame.
    writer.writes().borrow_mut().clear();
    set_focused(&desktop, Some(WindowId(10)));
    let (outcome, summary) = pipeline.dispatch_command(CommandKind::Maximize, &mut ctx);
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.hidden_windows, vec![id2]);
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|w| w.window_id == WindowId(20) && w.kind.is_park())
    );
    assert_eq!(pipeline.core().maximized_window(space), Some(id1));

    // Focusing hidden sibling w2 auto-exits Maximize and unparks w2.
    writer.writes().borrow_mut().clear();
    ctx.now = now + Duration::from_millis(200);
    let (echo, summary) = pipeline.ingest_focus_changed(Some(WindowId(20)), &mut ctx);
    assert_eq!(echo, EchoCheck::NotAnEcho);
    assert_eq!(pipeline.core().maximized_window(space), None);
    assert_eq!(summary.unhidden_windows, vec![id2]);
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|w| w.window_id == WindowId(20) && w.kind.is_unpark())
    );
}

#[test]
fn space_switch_temporal_convergence_and_move_via_semantic_pipeline() {
    let space1 = SpaceId(1);
    let space2 = SpaceId(2);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline = SemanticTilingPipeline::new(zero_padding_config());

    let mut display = display_info(space1, 1000.0, 800.0);
    display.spaces = Some(vec![
        SpaceInfo {
            id: space1,
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: space2,
            kind: SpaceType::UserDesktop,
        },
    ]);
    desktop.state().borrow_mut().displays = vec![display.clone()];
    // Script Superseded on the first switch_space call so ADR-0039 / Guarantee #5
    // arms in-flight temporal convergence below the semantic boundary.
    desktop
        .state()
        .borrow_mut()
        .space_switch_outcomes
        .push_back(slat_core::SpaceSwitchOutcome::Superseded);

    let mut ctx = SemanticExecutionContext {
        desktop: &desktop,
        writer: &writer,
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(
        1,
        &[display.clone()],
        Some(DisplayId("main".into())),
        &mut ctx,
    );

    let (outcome, summary) = pipeline.dispatch_command(
        CommandKind::SwitchSpace(slat_core::SpaceTarget::Step(slat_core::SpaceStep::Next)),
        &mut ctx,
    );
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(summary.superseded_space_target, Some(space2));
    assert_eq!(pipeline.converger().in_flight_space_target(), Some(space2));

    // Guarantee #5: intermediate pre-transition snapshot still showing space1 is suppressed.
    let mid = pipeline.ingest_topology(
        2,
        &[display.clone()],
        Some(DisplayId("main".into())),
        &mut ctx,
    );
    assert!(mid.skipped_unchanged);
    assert_eq!(pipeline.core().displays()[0].current_space, Some(space1));

    // Once target space2 lands, the converged topology is delivered to core.
    let mut landed = display;
    landed.current_space = Some(space2);
    pipeline.ingest_topology(3, &[landed], Some(DisplayId("main".into())), &mut ctx);
    assert_eq!(pipeline.converger().in_flight_space_target(), None);
    assert_eq!(pipeline.core().displays()[0].current_space, Some(space2));
}

#[test]
fn ingest_window_reports_binding_constraints_to_core_and_writes_centred_place() {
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
        pointer: Some(&desktop),
        space_switcher: Some(&desktop),
        space_mover: Some(&desktop),
        diagnostics: &diagnostics,
        standins: &mut standins,
        presentation: &mut presentation,
        now,
    };
    pipeline.ingest_topology(1, &[display], Some(DisplayId("main".into())), &mut ctx);
    let window = live_window(10, 100, Rect::new(0.0, 0.0, 300.0, 300.0), "Constrained");
    upsert_live_window(&desktop, window.clone());
    set_limits(
        &desktop,
        WindowId(10),
        WindowLimits {
            min_width: Some(100.0),
            min_height: Some(100.0),
            max_width: Some(400.0),
            max_height: Some(800.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        },
    );
    let summary = pipeline.ingest_window(1, &window, space, None, &mut ctx);
    assert!(!summary.skipped_unchanged);
    let writes = writer.writes();
    let writes = writes.borrow();
    assert_eq!(writes.len(), 1);
    assert_rect_approx(
        writes[0].frame.unwrap(),
        Rect::new(300.0, 0.0, 400.0, 800.0),
    );
}
