use super::observe::{ManualReconcileReply, ReconcileObservation, poll_until_reconcile_converged};
use super::space::{FAILURE_DUMP_ARTIFACT, shared_helper_space, write_failure_dump};
use crate::ProbeFailure;
use slat_platform_api::legacy::{Rect, SpaceId, WindowId};
use std::time::Duration;

const TARGET: Rect = Rect::new(100.0, 200.0, 800.0, 500.0);
const DISPLACED: Rect = Rect::new(160.0, 230.0, 720.0, 440.0);

fn observation(completed_reconciles: u64, frame: Rect) -> ReconcileObservation {
    ReconcileObservation {
        status: serde_json::json!({
            "data": {
                "engineLoop": {"completedReconciles": completed_reconciles},
                "focusedWindowID": 7,
            }
        }),
        completed_reconciles,
        frame,
    }
}

/// Drive the real convergence poll over a scripted sample sequence. The
/// production path feeds live `status` + frame samples into the same
/// predicate; the budget must not outlast the script.
fn converge(
    completed_before: u64,
    samples: Vec<ReconcileObservation>,
) -> Result<ReconcileObservation, ProbeFailure> {
    let mut samples = samples.into_iter();
    poll_until_reconcile_converged(
        "second",
        completed_before,
        TARGET,
        3,
        Duration::ZERO,
        || {
            samples
                .next()
                .ok_or_else(|| ProbeFailure::Failed("test ran out of samples".into()))
        },
    )
}

#[test]
fn a_retrying_request_passes_once_the_engine_loop_lands_the_target() {
    let before = 7;
    let result = converge(
        before,
        vec![
            // The request answered `retrying`: no reconcile completed yet.
            observation(before, DISPLACED),
            // The next engine loop completed; the app has not applied it yet.
            observation(before + 1, DISPLACED),
            // The live frame reached the target.
            observation(before + 1, TARGET),
        ],
    )
    .expect("a retrying request converges through the engine loop");

    assert_eq!(result.completed_reconciles, before + 1);
    assert_eq!(result.frame, TARGET);
}

#[test]
fn a_retrying_request_with_no_drift_waits_for_the_engine_loop_retry() {
    let before = 7;
    let result = converge(
        before,
        vec![
            // The frame is already at the target, but no later reconcile has
            // completed the request.
            observation(before, TARGET),
            observation(before, TARGET),
            observation(before + 1, TARGET),
        ],
    )
    .expect("the deferred retry must still be observed");

    assert_eq!(result.completed_reconciles, before + 1);
    assert_eq!(result.frame, TARGET);
}

#[test]
fn a_request_that_keeps_retrying_never_passes() {
    let before = 7;
    let result = converge(
        before,
        vec![
            observation(before, DISPLACED),
            observation(before, DISPLACED),
            observation(before, DISPLACED),
        ],
    );

    match result {
        Err(ProbeFailure::Failed(message)) => {
            assert!(message.contains("did not converge"), "{message}");
            assert!(message.contains("completedReconciles 7 -> 7"), "{message}");
        }
        Err(ProbeFailure::Permission(message)) => {
            panic!("unexpected permission failure: {message}")
        }
        Err(ProbeFailure::Unverified(message)) => {
            panic!("unexpected unverified result: {message}")
        }
        Ok(observation) => panic!("a request that never converges passed: {observation:?}"),
    }
}

#[test]
fn a_completed_reconcile_without_the_target_frame_does_not_pass() {
    let before = 7;
    let result = converge(
        before,
        vec![
            observation(before + 1, DISPLACED),
            observation(before + 1, DISPLACED),
            observation(before + 1, DISPLACED),
        ],
    );

    match result {
        Err(ProbeFailure::Failed(message)) => {
            assert!(message.contains("did not converge"), "{message}");
        }
        Err(ProbeFailure::Permission(message)) => {
            panic!("unexpected permission failure: {message}")
        }
        Err(ProbeFailure::Unverified(message)) => {
            panic!("unexpected unverified result: {message}")
        }
        Ok(observation) => panic!("a completed pass left the drift in place: {observation:?}"),
    }
}

#[test]
fn manual_reconcile_accepts_ran_and_retrying() {
    let ran = serde_json::json!({"data": {"status": "ran"}, "success": true});
    let retrying = serde_json::json!({"data": {"status": "retrying"}, "success": true});

    assert_eq!(
        ManualReconcileReply::parse(&ran, "first").unwrap(),
        ManualReconcileReply::Ran
    );
    assert_eq!(
        ManualReconcileReply::parse(&retrying, "first").unwrap(),
        ManualReconcileReply::Retrying
    );
}

#[test]
fn manual_reconcile_rejects_outcomes_that_are_not_finished() {
    for status in ["queued", "disabled", "paused"] {
        let response = serde_json::json!({"data": {"status": status}, "success": true});
        match ManualReconcileReply::parse(&response, "second") {
            Err(ProbeFailure::Failed(message)) => {
                assert!(message.contains("instead of ran or retrying"), "{message}");
            }
            Err(ProbeFailure::Permission(message)) => {
                panic!("unexpected permission failure: {message}")
            }
            Err(ProbeFailure::Unverified(message)) => {
                panic!("unexpected unverified result: {message}")
            }
            Ok(reply) => panic!("{status} must not be accepted, got {}", reply.as_str()),
        }
    }
}

#[test]
fn helpers_in_one_space_share_it() {
    let membership = [
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
    ];

    assert_eq!(shared_helper_space(&membership), Ok(SpaceId(7)));
}

#[test]
fn a_split_fixture_names_every_helper_and_space() {
    let membership = [
        (WindowId(184897), vec![SpaceId(3794)]),
        (WindowId(184898), vec![SpaceId(1)]),
    ];

    let error = shared_helper_space(&membership).unwrap_err();
    assert!(error.contains("#184897 -> [SpaceId(3794)]"), "{error}");
    assert!(error.contains("#184898 -> [SpaceId(1)]"), "{error}");
}

#[test]
fn an_unreadable_helper_space_is_not_assumed() {
    let membership = [(WindowId(1), Vec::new())];

    let error = shared_helper_space(&membership).unwrap_err();
    assert!(error.contains("helper #1 reported no Space"), "{error}");
}

#[test]
fn the_failure_dump_lands_in_the_evidence_directory() {
    let directory = std::env::temp_dir().join(format!(
        "slat-reconcile-dump-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));

    let path = write_failure_dump(&directory, r#"{"success":true}"#).unwrap();

    assert_eq!(path, directory.join(FAILURE_DUMP_ARTIFACT));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        r#"{"success":true}"#
    );
    std::fs::remove_dir_all(&directory).unwrap();
}
