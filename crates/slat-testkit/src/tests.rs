use super::{
    FakeStageManager, ParityHarness, ScriptedDesktop, ScriptedDesktopState, ScriptedWindowWriter,
    ScriptedWriteKind,
};
use slat_core::{ProcessId, Rect, WindowId, WindowLayer};
use slat_platform_api::{
    LiveWindow, StageManagerObservation, StageManagerObserving, Window, WindowReading,
    WindowWriting, WriteIntent,
};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn scripted_ports_record_observable_desktop_and_write_facts() {
    let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
    let state = desktop.state();
    state.borrow_mut().layer_order = vec![WindowId(4)];
    assert_eq!(
        slat_platform_api::WindowReading::window_ids_at(&desktop, slat_core::Point::new(0.0, 0.0))
            .unwrap(),
        vec![WindowId(4)]
    );

    let writer = ScriptedWindowWriter::default();
    writer
        .write(
            WindowId(4),
            WriteIntent::place(Rect::new(1.0, 2.0, 3.0, 4.0), true),
        )
        .unwrap();
    writer.enter_fullscreen(WindowId(4)).unwrap();
    assert_eq!(writer.writes().borrow().len(), 2);
    assert_eq!(
        writer.writes().borrow()[1].kind,
        ScriptedWriteKind::EnterFullscreen
    );
    assert_eq!(ParityHarness.compare(|| 7, || 7).unwrap(), 7);
}

#[test]
fn fake_stage_manager_pushes_read_and_failed_facts_through_the_same_port() {
    let mut stage_manager = FakeStageManager::default();
    let observations = Rc::new(RefCell::new(Vec::new()));
    let output = Rc::clone(&observations);
    stage_manager.set_on_change(Some(Box::new(move |observation| {
        output.borrow_mut().push(observation);
    })));
    assert_eq!(stage_manager.read(), Ok(false));

    stage_manager.set_state(Ok(true));
    stage_manager.emit_current();
    stage_manager.set_state(Err("defaults unavailable".into()));
    stage_manager.emit_current();

    assert_eq!(
        observations.borrow().as_slice(),
        &[
            StageManagerObservation::Enabled(true),
            StageManagerObservation::Failed("defaults unavailable".into()),
        ]
    );
}

/// The batch WindowServer read the daemon's liveness poll uses (Item #137
/// ticket 137b): unreadable unless the test asks, and then only the windows
/// the scripted application still lists minus the ones it was told are gone.
#[test]
fn scripted_desktop_answers_window_liveness_only_when_asked() {
    let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
    let state = desktop.state();
    let ids = [WindowId(1), WindowId(2)];
    let unreadable = desktop.window_server_windows(&ids);
    assert!(
        matches!(
            unreadable,
            Err(slat_platform_api::ReadError::Unavailable(_))
        ),
        "the default scripted compositor cannot answer: {unreadable:?}"
    );

    state.borrow_mut().windows = ids.iter().map(|id| scripted_live_window(*id)).collect();
    state.borrow_mut().window_server_liveness_readable = true;
    state.borrow_mut().window_server_dead.insert(WindowId(2));
    let alive = desktop
        .window_server_windows(&ids)
        .expect("the read is enabled");
    assert_eq!(
        alive.iter().map(|window| window.id).collect::<Vec<_>>(),
        vec![WindowId(1)],
        "the window the compositor forgot is omitted, not reported dead by name"
    );
    assert_eq!(
        alive[0].cg_bounds,
        Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        "the batch record carries the window's frame"
    );
}

fn scripted_live_window(id: WindowId) -> LiveWindow {
    let frame = Rect::new(0.0, 0.0, 100.0, 100.0);
    LiveWindow {
        window: Window {
            id,
            pid: ProcessId(9),
            app_name: Some("Scripted".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(frame),
        },
        frame: Some(frame),
        title: Some("Scripted".into()),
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
