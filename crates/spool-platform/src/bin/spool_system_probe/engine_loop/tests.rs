use super::metrics::{
    parse_ps_cpu_time, reconciles_settled, validate_no_window_transition_churn,
    window_transition_deltas,
};
use std::collections::BTreeMap;
use std::time::Duration;

#[test]
fn cpu_time_parser_handles_macos_ps_formats() {
    assert_eq!(parse_ps_cpu_time("0:00.12"), Some(0.12));
    assert_eq!(parse_ps_cpu_time("12:34.50"), Some(754.5));
    assert_eq!(parse_ps_cpu_time("2:03:04.50"), Some(7384.5));
    assert_eq!(parse_ps_cpu_time("1-02:03:04.50"), Some(93_784.5));
    assert_eq!(parse_ps_cpu_time("2380:30.10"), Some(142830.1));
    assert_eq!(parse_ps_cpu_time("not-time"), None);
    assert_eq!(parse_ps_cpu_time("1:99.00"), None);
}

#[test]
fn quiescence_requires_a_completed_reconcile_before_the_count_can_settle() {
    let stable_for = Duration::from_secs(1);

    assert!(
        !reconciles_settled(0, Duration::from_secs(10), stable_for),
        "a daemon that has not reconciled yet must not be accepted as quiescent"
    );
    assert!(
        !reconciles_settled(1, Duration::from_millis(500), stable_for),
        "a completed reconcile still has to remain unchanged for the full window"
    );
    assert!(reconciles_settled(1, stable_for, stable_for));
}

#[test]
fn repeated_window_appeared_and_vanished_fact_churn_is_a_failure() {
    let before = BTreeMap::from([("windowAppeared".into(), 4), ("windowVanished".into(), 4)]);
    let after = BTreeMap::from([("windowAppeared".into(), 9), ("windowVanished".into(), 8)]);

    let deltas = window_transition_deltas(&before, &after);

    assert_eq!(deltas, (5, 4));
    let error = validate_no_window_transition_churn(deltas).unwrap_err();
    let message = format!("{error:?}");
    assert!(message.contains("WindowAppeared"), "{message}");
    assert!(message.contains("WindowVanished"), "{message}");
}
