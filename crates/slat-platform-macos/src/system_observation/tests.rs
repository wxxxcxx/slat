use super::SystemWindowObserver;
use super::ax::is_observable_window;
use super::observer::should_observe_application;
use super::shared::{
    ObserverCommand, ObserverCommandState, drain_observer_events, enqueue_reregister,
};
use super::worker::unregistered_candidates;
use crate::accessibility::AXWindowFacts;
use slat_platform_api::legacy::{ProcessId, WindowFactChange, WindowId, WindowObserving};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn window_observation_only_tracks_resizable_standard_windows() {
    let standard = AXWindowFacts {
        subrole: Some("AXStandardWindow".into()),
        has_titlebar: true,
        is_resizable: true,
        ..AXWindowFacts::default()
    };
    assert!(is_observable_window(&standard));
    assert!(!is_observable_window(&AXWindowFacts {
        is_resizable: false,
        ..standard.clone()
    }));
    assert!(!is_observable_window(&AXWindowFacts {
        has_titlebar: false,
        ..standard.clone()
    }));
    assert!(!is_observable_window(&AXWindowFacts {
        subrole: Some("AXDialog".into()),
        ..standard
    }));
}

#[test]
fn window_observation_excludes_the_daemon_process_itself() {
    let own_pid = std::process::id() as i32;
    assert!(!should_observe_application(own_pid));
    assert!(!should_observe_application(0));
    assert!(should_observe_application(own_pid.saturating_add(1)));
}

#[test]
fn queued_window_fact_changes_drain_to_main_callback_and_stop_clears_tracked_apps() {
    let mut observer = SystemWindowObserver::new();
    let received = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&received);
    observer.set_on_change(Some(Box::new(move |change| {
        sink.borrow_mut().push(change);
    })));

    observer
        .shared
        .event_tx
        .send(WindowFactChange::Moved(WindowId(77)))
        .expect("send queued fact");
    drain_observer_events(observer.observer_id);
    assert_eq!(
        *received.borrow(),
        vec![WindowFactChange::Moved(WindowId(77))]
    );

    observer.tracked_pids.insert(ProcessId(42));
    assert_eq!(observer.observed_application_count(), 1);
    let queued_before = observer.shared.state.lock().expect("lock").commands.len();
    let _ = observer.observe_applications(&[ProcessId(42)]);
    let queued_after = observer.shared.state.lock().expect("lock").commands.len();
    assert_eq!(queued_before, queued_after);

    observer.stop();
    assert_eq!(observer.observed_application_count(), 0);
    assert_eq!(observer.generation, 1);
    observer
        .shared
        .enqueue(ObserverCommand::Stop { generation: 1 });
}

/// Re-registration must add notifications only for windows the observation
/// does not know yet: repeat Space events cannot duplicate registrations.
#[test]
fn reregistration_skips_windows_that_are_already_observed() {
    let known = std::collections::BTreeMap::from([(11, WindowId(101)), (22, WindowId(102))]);
    assert_eq!(
        unregistered_candidates(&known, [(11, WindowId(101)), (33, WindowId(103))]),
        vec![(33, WindowId(103))],
        "only the window the observation does not track may be registered again"
    );
    assert!(
        unregistered_candidates(&known, [(11, WindowId(101))]).is_empty(),
        "an unchanged application produces no duplicate registration"
    );
}

#[test]
fn repeated_space_changes_coalesce_into_one_reregistration() {
    let mut state = ObserverCommandState::default();
    enqueue_reregister(&mut state, 0, vec![ProcessId(42)]);
    enqueue_reregister(&mut state, 0, vec![ProcessId(42), ProcessId(43)]);

    assert_eq!(
        state.commands.len(),
        1,
        "a second Space event must not queue a second re-registration"
    );
    match &state.commands[0] {
        ObserverCommand::Reregister { pids, .. } => assert_eq!(
            pids,
            &vec![ProcessId(42), ProcessId(43)],
            "applications tracked between the two events are still re-enumerated"
        ),
        other => panic!("expected a re-registration, got {other:?}"),
    }

    enqueue_reregister(&mut state, 1, vec![ProcessId(42)]);
    assert_eq!(
        state.commands.len(),
        2,
        "a new observer generation is a different command"
    );
}

#[test]
fn reregistration_without_tracked_applications_queues_nothing() {
    let mut state = ObserverCommandState::default();
    enqueue_reregister(&mut state, 0, Vec::new());
    assert!(state.commands.is_empty());
}
