use super::{
    FakeStageManager, ParityHarness, ScriptedDesktop, ScriptedDesktopState, ScriptedWindowWriter,
    ScriptedWriteKind,
};
use spool_domain::{
    Rect, StageManagerObservation, StageManagerObserving, WindowId, WindowWriting, WriteIntent,
};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn scripted_ports_record_observable_desktop_and_write_facts() {
    let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
    let state = desktop.state();
    state.borrow_mut().layer_order = vec![WindowId(4)];
    assert_eq!(
        spool_domain::WindowReading::window_ids_at(&desktop, spool_domain::Point::new(0.0, 0.0))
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
