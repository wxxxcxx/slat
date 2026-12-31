//! Tests for `WorldFacts` snapshot construction and own-surface filtering
//! below the semantic core boundary.

use super::tests::{RecordingStandIns, display_info, live_window, zero_padding_config};
use super::{SemanticExecutionContext, SemanticTilingPipeline};
use slat_core::{DisplayId, ProcessId, Rect, SpaceId, WindowId};
use slat_platform_api::legacy::{InstantPresentation, WindowLimits};
use slat_testkit::{RecordingDiagnostics, ScriptedDesktop, ScriptedWindowWriter};
use std::time::Instant;

#[test]
fn own_surfaces_and_own_pid_windows_never_enter_world_facts() {
    let space = SpaceId(1);
    let now = Instant::now();
    let desktop = ScriptedDesktop::default();
    let writer = ScriptedWindowWriter::default();
    let diagnostics = RecordingDiagnostics::default();
    let mut standins = RecordingStandIns::default();
    let mut presentation = InstantPresentation;
    let mut pipeline =
        SemanticTilingPipeline::new(zero_padding_config()).with_own_pid(ProcessId(7777));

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

    // 1. Registered own surface (e.g. stand-in, toast, overlay) is excluded even with foreign pid.
    pipeline.register_own_surface(WindowId(500));
    let standin_surface = live_window(500, 100, Rect::new(0.0, 0.0, 300.0, 200.0), "StandIn");
    let summary = pipeline.ingest_window(1, &standin_surface, space, None, &mut ctx);
    assert!(summary.skipped_unchanged);
    assert!(
        pipeline
            .converger()
            .current_world_facts()
            .windows
            .is_empty()
    );
    assert!(pipeline.core().window_chain(space).is_none());

    // 2. Unregistered window belonging to slat's own PID is excluded by PID fallback.
    let own_pid_toast = live_window(501, 7777, Rect::new(0.0, 0.0, 200.0, 60.0), "Toast");
    let summary = pipeline.ingest_window(2, &own_pid_toast, space, None, &mut ctx);
    assert!(summary.skipped_unchanged);
    assert!(
        pipeline
            .converger()
            .current_world_facts()
            .windows
            .is_empty()
    );
    assert!(pipeline.core().window_chain(space).is_none());

    // 3. Regular external window enters WorldFacts normally.
    let external = live_window(10, 100, Rect::new(10.0, 10.0, 400.0, 400.0), "Editor");
    desktop.state().borrow_mut().windows.push(external.clone());
    desktop
        .state()
        .borrow_mut()
        .limits
        .insert(WindowId(10), WindowLimits::unconstrained());
    let summary = pipeline.ingest_window(3, &external, space, None, &mut ctx);
    assert!(!summary.skipped_unchanged);
    assert_eq!(pipeline.converger().current_world_facts().windows.len(), 1);
    assert_eq!(
        pipeline
            .core()
            .window_chain(space)
            .unwrap()
            .window_ids()
            .len(),
        1
    );

    // 4. Focusing a registered own surface does not enter WorldFacts.focus.
    let _ = pipeline.ingest_focus_changed(Some(WindowId(500)), &mut ctx);
    assert_eq!(pipeline.converger().current_world_facts().focus, None);

    // 5. Unregistering a retired own surface works cleanly.
    pipeline.unregister_own_surface(WindowId(500));
    assert!(
        !pipeline
            .converger()
            .is_own_surface(WindowId(500), ProcessId(100))
    );
    assert!(
        pipeline
            .converger()
            .is_own_surface(WindowId(501), ProcessId(7777))
    );
}
