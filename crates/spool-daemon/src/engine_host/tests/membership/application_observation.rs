//! Starting and retrying observation of a launching application.

use super::super::*;

#[test]
fn application_launch_attaches_observation_in_the_launch_batch() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4242)],
        "a launch must attach the observer before the first window exists"
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the launch still schedules the settled reconcile");
    assert!(
        mark.contains(spool_domain::DirtyReason::ApplicationLaunched),
        "registration must not replace the launch dirty mark"
    );
}

#[test]
fn application_activation_retries_observation() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(4343)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4343)],
        "activation is the retry point for a failed launch registration"
    );
}

#[test]
fn failed_application_observation_is_diagnosed_with_its_polling_fallback() {
    let observer = TestObserver::default();
    observer
        .event_failures
        .borrow_mut()
        .insert(ProcessId(4242), "AXObserverCreate failed".into());
    let (mut host, _world, diagnostics, _observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        observer,
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .find(|event| event.message == "window observation could not be established")
        .expect("a failed registration must be diagnosed");
    assert_eq!(failure.fields.get("pid").map(String::as_str), Some("4242"));
    assert_eq!(
        failure.fields.get("fallback").map(String::as_str),
        Some("sessionWindowSetPoll"),
        "the diagnostic must name how the application is still covered"
    );
}
