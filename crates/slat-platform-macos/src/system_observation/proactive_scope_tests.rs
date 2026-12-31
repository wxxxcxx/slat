use super::SystemWindowObserver;
use super::proactive::{
    ApplicationRole, MAX_PROACTIVE_APPLICATIONS, ObservationTrigger, ProactiveAdmission,
    admit_proactive,
};
use slat_platform_api::legacy::{ProcessId, WindowObserving};

#[test]
fn startup_scope_covers_foreground_applications_only() {
    for (role, expected) in [
        (ApplicationRole::Regular, ProactiveAdmission::Observe),
        (ApplicationRole::Accessory, ProactiveAdmission::OutOfScope),
        (ApplicationRole::Prohibited, ProactiveAdmission::OutOfScope),
    ] {
        assert_eq!(
            admit_proactive(ObservationTrigger::Startup, role, false, 0, 64),
            expected,
            "startup role {role:?}"
        );
    }
}

#[test]
fn launch_and_activation_cover_menu_bar_apps_but_not_background_services() {
    for (role, expected) in [
        (ApplicationRole::Regular, ProactiveAdmission::Observe),
        (ApplicationRole::Accessory, ProactiveAdmission::Observe),
        (ApplicationRole::Prohibited, ProactiveAdmission::OutOfScope),
    ] {
        assert_eq!(
            admit_proactive(ObservationTrigger::LaunchOrActivation, role, false, 0, 64),
            expected,
            "event role {role:?}"
        );
    }
}

#[test]
fn proactive_observation_is_capped_and_tracked_apps_do_not_consume_budget() {
    let limit = MAX_PROACTIVE_APPLICATIONS;
    assert_eq!(
        admit_proactive(
            ObservationTrigger::Startup,
            ApplicationRole::Regular,
            false,
            limit - 1,
            limit
        ),
        ProactiveAdmission::Observe
    );
    assert_eq!(
        admit_proactive(
            ObservationTrigger::Startup,
            ApplicationRole::Regular,
            false,
            limit,
            limit
        ),
        ProactiveAdmission::LimitReached
    );
    assert_eq!(
        admit_proactive(
            ObservationTrigger::Startup,
            ApplicationRole::Regular,
            true,
            limit,
            limit
        ),
        ProactiveAdmission::AlreadyTracked,
        "re-observing a tracked application must not hit the cap"
    );
    assert_eq!(
        admit_proactive(
            ObservationTrigger::Startup,
            ApplicationRole::Accessory,
            false,
            limit,
            limit
        ),
        ProactiveAdmission::OutOfScope,
        "an out-of-scope application must not be reported as capped"
    );
}

#[test]
fn an_application_past_the_cap_is_diagnosed_and_not_queued() {
    let mut observer = SystemWindowObserver::new();
    observer.tracked_pids = (1..=MAX_PROACTIVE_APPLICATIONS as i32)
        .map(ProcessId)
        .collect();

    let failures = observer.observe_application_event(ProcessId(9000));

    assert_eq!(
        observer.observed_application_count(),
        MAX_PROACTIVE_APPLICATIONS,
        "the proactive budget must not grow past its cap"
    );
    assert!(
        failures
            .iter()
            .any(|failure| failure.pid == ProcessId(9000) && failure.reason.contains("capped")),
        "the refused application must surface the polling fallback: {failures:?}"
    );
    let queued = observer
        .shared
        .state
        .lock()
        .expect("observer state")
        .commands
        .iter()
        .any(|command| {
            matches!(
                command,
                super::shared::ObserverCommand::Observe { pids, .. } if pids.contains(&ProcessId(9000))
            )
        });
    assert!(!queued, "a capped application must not enter the AX queue");
}
