use super::super::{InvalidationScope, SnapshotCacheState, WindowSnapshot};
use super::support::{generation_snapshot, inventory_window, publish_generation};
use slat_platform_api::legacy::{ProcessId, ReadError, WindowFactAge, WindowId};

/// ADR-0034: a window this generation did not enumerate keeps its
/// Accessibility facts but every inventory/AppKit field is refreshed, so
/// `dump` can no longer report a window on another Space as on-screen.
#[test]
fn a_retained_fact_refreshes_on_screen_and_hidden_from_the_current_generation() {
    let mut state = SnapshotCacheState::default();
    let rect = slat_platform_api::legacy::Rect::new(10.0, 20.0, 300.0, 400.0);
    let first = publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(WindowId(7), rect)],
            &[],
        ),
    );
    let fact = state.recent_window_fact(WindowId(7)).expect("current fact");
    assert_eq!(
        fact.snapshot.facts_age,
        WindowFactAge::Current {
            generation: first.id
        }
    );
    assert!(fact.snapshot.is_on_screen);
    assert!(!fact.snapshot.is_hidden);

    let second = publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), false)],
            &[],
            &[ProcessId(1)],
        ),
    );
    assert!(second.id > first.id);
    let fact = state
        .recent_window_fact(WindowId(7))
        .expect("retained fact");
    assert_eq!(
        fact.snapshot.facts_age,
        WindowFactAge::Retained {
            generation: first.id
        },
        "the generation that actually read the AX facts is the one reported"
    );
    assert!(
        !fact.snapshot.is_on_screen,
        "on-screen must follow this generation's inventory, never the retained read"
    );
    assert!(
        fact.snapshot.is_hidden,
        "hidden is an AppKit fact refreshed every generation"
    );
    assert_eq!(fact.snapshot.title.as_deref(), Some("title 7"));
    assert_eq!(fact.snapshot.frame, Some(rect));
}

/// Only a successful inventory read may delete a retained fact.
#[test]
fn a_window_absent_from_a_successful_inventory_is_pruned() {
    let mut state = SnapshotCacheState::default();
    publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(
                WindowId(7),
                slat_platform_api::legacy::Rect::new(0.0, 0.0, 10.0, 10.0),
            )],
            &[],
        ),
    );
    publish_generation(&mut state, generation_snapshot(Vec::new(), &[], &[]));
    assert_eq!(
        state.recent_window_fact(WindowId(7)),
        None,
        "a window the WindowServer no longer lists anywhere must not keep its facts"
    );
    assert!(!state.retained_window_facts.contains_key(&WindowId(7)));
}

/// A failed generation is a missing read, not an empty world.
#[test]
fn a_failed_generation_neither_prunes_nor_ages_the_ledger() {
    let mut state = SnapshotCacheState::default();
    let rect = slat_platform_api::legacy::Rect::new(0.0, 0.0, 40.0, 50.0);
    let first = publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(WindowId(7), rect)],
            &[],
        ),
    );

    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(
        request,
        WindowSnapshot::failed(ReadError::AccessibilityDenied)
    ));
    state.consume();
    assert!(
        state.recent_window_fact(WindowId(7)).is_some(),
        "losing Accessibility must not erase facts the user could still be looking at"
    );

    let recovered = publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[],
            &[],
        ),
    );
    assert!(recovered.id > request.id);
    assert_eq!(
        state
            .recent_window_fact(WindowId(7))
            .expect("retained fact")
            .snapshot
            .facts_age,
        WindowFactAge::Retained {
            generation: first.id
        },
        "the first recovered generation still reports the old read generation"
    );
}

/// A WindowID the system reused belongs to a different window; inheriting
/// the previous title/frame would describe a window that no longer exists.
#[test]
fn a_reused_window_id_does_not_inherit_retained_facts() {
    let mut state = SnapshotCacheState::default();
    publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(
                WindowId(7),
                slat_platform_api::legacy::Rect::new(0.0, 0.0, 10.0, 10.0),
            )],
            &[],
        ),
    );
    publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(2), true)],
            &[],
            &[],
        ),
    );
    assert_eq!(
        state.recent_window_fact(WindowId(7)),
        None,
        "the same id under a new owner is a different window"
    );
}

/// Retained facts are diagnostic only: the snapshot's current-fact map must
/// not grow an entry, because `live_window`/layout read exactly that map.
#[test]
fn retained_facts_never_enter_the_current_fact_map() {
    let mut state = SnapshotCacheState::default();
    publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(
                WindowId(7),
                slat_platform_api::legacy::Rect::new(0.0, 0.0, 10.0, 10.0),
            )],
            &[],
        ),
    );
    publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[],
            &[],
        ),
    );

    let snapshot = state.current().expect("published snapshot");
    assert!(
        !snapshot.facts_by_window.contains_key(&WindowId(7)),
        "a retained fact is not a current fact"
    );
    assert_eq!(
        snapshot.facts_age_by_window.get(&WindowId(7)),
        Some(&WindowFactAge::Retained { generation: 1 }),
        "the age map names the generation that read it"
    );
    assert!(state.recent_window_fact(WindowId(7)).is_some());
}

/// An older generation whose publish is rejected must not advance ages or
/// prune: the newer invalidation already owns the ledger.
#[test]
fn a_rejected_older_generation_leaves_the_ledger_untouched() {
    let mut state = SnapshotCacheState::default();
    let first = publish_generation(
        &mut state,
        generation_snapshot(
            vec![inventory_window(WindowId(7), ProcessId(1), true)],
            &[(
                WindowId(7),
                slat_platform_api::legacy::Rect::new(0.0, 0.0, 10.0, 10.0),
            )],
            &[],
        ),
    );
    let before = state.recent_window_fact(WindowId(7));

    // A refresh captured before the invalidation finishes afterwards with
    // an empty inventory; it must be discarded, not prune the window.
    assert!(state.prepare().is_none());
    let stale = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Inventory);
    assert!(!state.publish(stale, generation_snapshot(Vec::new(), &[], &[])));

    assert_eq!(state.recent_window_fact(WindowId(7)), before);
    assert_eq!(
        state
            .retained_window_facts
            .get(&WindowId(7))
            .map(|f| f.read_generation),
        Some(first.id)
    );
}
