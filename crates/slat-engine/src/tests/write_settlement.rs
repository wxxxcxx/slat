use crate::write_settlement::*;
use slat_core::Rect;
use slat_platform_api::PlatformWindow;
use std::collections::BTreeMap;

fn win(id: u32) -> PlatformWindow {
    PlatformWindow::from_raw_parts(u64::from(id), 1)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn obs(pairs: &[(PlatformWindow, Rect)]) -> BTreeMap<PlatformWindow, Rect> {
    pairs.iter().copied().collect()
}

#[test]
fn immediate_target_match_resolves_as_landed_on_first_round() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(5);
    let id = win(1);
    let before = rect(0.0, 0.0, 500.0, 500.0);
    let target = rect(100.0, 50.0, 600.0, 700.0);
    confirmer.submit([PendingWrite {
        window: id,
        before: Some(before),
        target,
        constrained: false,
    }]);

    let settled = confirmer.advance(&obs(&[(id, rect(100.5, 50.5, 601.0, 699.0))]));
    assert_eq!(settled.len(), 1);
    assert!(matches!(settled[0].outcome, WriteOutcome::Landed(_)));
    assert_eq!(settled[0].rounds, 1);
    assert!(confirmer.is_empty());
}

#[test]
fn pre_write_frame_across_consecutive_rounds_does_not_false_settle() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
    let id = win(2);
    let before = rect(0.0, 0.0, 500.0, 500.0);
    let target = rect(200.0, 50.0, 600.0, 700.0);
    confirmer.submit([PendingWrite {
        window: id,
        before: Some(before),
        target,
        constrained: false,
    }]);

    // Slow app still reports `before` for 3 ticks: must NOT settle as Stable(before).
    assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
    assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
    assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
    assert!(confirmer.is_pending(id));

    // On tick 4 it finally lands at target.
    let settled = confirmer.advance(&obs(&[(id, target)]));
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].outcome, WriteOutcome::Landed(target));
    assert_eq!(settled[0].rounds, 4);
}

#[test]
fn two_consecutive_identical_clamped_frames_resolve_as_clamped() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
    let id = win(3);
    let before = rect(0.0, 0.0, 800.0, 600.0);
    let target = rect(100.0, 50.0, 300.0, 600.0);
    let clamped = rect(100.0, 50.0, 420.0, 600.0);
    confirmer.submit([PendingWrite {
        window: id,
        before: Some(before),
        target,
        constrained: false,
    }]);

    // First observation at clamped frame: not settled yet.
    assert!(confirmer.advance(&obs(&[(id, clamped)])).is_empty());
    // Second consecutive identical observation: Clamped!
    let settled = confirmer.advance(&obs(&[(id, clamped)]));
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].outcome, WriteOutcome::Clamped(clamped));
    assert_eq!(settled[0].rounds, 2);
}

#[test]
fn two_consecutive_identical_shifted_origin_frames_resolve_as_stable() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
    let id = win(4);
    let before = rect(0.0, 0.0, 500.0, 500.0);
    let target = rect(100.0, 10.0, 500.0, 500.0);
    let shifted = rect(100.0, 38.0, 500.0, 500.0); // menu-bar clamped origin
    confirmer.submit([PendingWrite {
        window: id,
        before: Some(before),
        target,
        constrained: false,
    }]);

    assert!(confirmer.advance(&obs(&[(id, shifted)])).is_empty());
    let settled = confirmer.advance(&obs(&[(id, shifted)]));
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].outcome, WriteOutcome::Stable(shifted));
}

#[test]
fn budget_exhaustion_while_moving_resolves_as_unstable() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(3);
    let id = win(5);
    confirmer.submit([PendingWrite {
        window: id,
        before: Some(rect(0.0, 0.0, 400.0, 400.0)),
        target: rect(300.0, 0.0, 400.0, 400.0),
        constrained: false,
    }]);

    assert!(
        confirmer
            .advance(&obs(&[(id, rect(50.0, 0.0, 400.0, 400.0))]))
            .is_empty()
    );
    assert!(
        confirmer
            .advance(&obs(&[(id, rect(120.0, 0.0, 400.0, 400.0))]))
            .is_empty()
    );
    let last = rect(180.0, 0.0, 400.0, 400.0);
    let settled = confirmer.advance(&obs(&[(id, last)]));
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].outcome, WriteOutcome::Unstable(last));
    assert!(confirmer.is_empty());
}

#[test]
fn per_window_replace_preserves_other_pending_windows() {
    let mut confirmer = WriteSettlementConfirmer::with_max_rounds(5);
    let a = win(10);
    let b = win(11);
    let target_a1 = rect(100.0, 0.0, 400.0, 400.0);
    let target_a2 = rect(200.0, 0.0, 400.0, 400.0);
    let target_b = rect(600.0, 0.0, 400.0, 400.0);
    confirmer.submit([
        PendingWrite {
            window: a,
            before: None,
            target: target_a1,
            constrained: false,
        },
        PendingWrite {
            window: b,
            before: None,
            target: target_b,
            constrained: false,
        },
    ]);

    // New write for `a` only: `b` stays pending.
    confirmer.submit([PendingWrite {
        window: a,
        before: Some(target_a1),
        target: target_a2,
        constrained: false,
    }]);
    assert!(confirmer.is_pending(a));
    assert!(confirmer.is_pending(b));

    let settled = confirmer.advance(&obs(&[(a, target_a2), (b, target_b)]));
    assert_eq!(settled.len(), 2);
    assert!(confirmer.is_empty());
}
