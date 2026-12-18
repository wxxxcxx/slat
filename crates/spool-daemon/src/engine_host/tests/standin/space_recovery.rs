//! Visible-Space recovery for snapshot proxies whose cover went missing.

use super::super::*;
use spool_domain::LogicalWindowId;

#[test]
fn a_visible_snapshot_proxy_with_no_presented_cover_is_re_presented() {
    let mut standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let original_rect = standins.presentations.borrow()[0].1;
    let target = *standins
        .targets
        .borrow()
        .get(&LogicalWindowId(1))
        .expect("the proxy registered a snapshot target");

    // Simulate the pre-fix hole: the cover is gone while Layout Memory still
    // records the SnapshotProxy effect.
    standins.dismiss(LogicalWindowId(1));
    assert!(standins.presented_windows().is_empty());
    let presentations_before = standins.presentations.borrow().len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the missing visible proxy is presented again: {:?}",
        standins.presented_windows()
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(presentations.len(), presentations_before + 1);
    let (window_id, rect, _) = presentations.last().expect("a recovery present");
    assert_eq!(*window_id, LogicalWindowId(1));
    assert_eq!(
        *rect, original_rect,
        "recovery reuses the remembered layout projection rect"
    );
    assert_eq!(
        standins.registered.borrow().last(),
        Some(&(LogicalWindowId(1), target)),
        "recovery re-registers the snapshot target"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "stand-in missing for snapshot proxy; rebuild queued in visible Space"),
        "the recovery is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn a_missing_proxy_on_a_non_visible_space_is_not_presented_in_the_current_space() {
    let mut standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    standins.dismiss(LogicalWindowId(1));
    let presentations_before = standins.presentations.borrow().len();

    // The proxy belongs to Space 7 while the current visible Space is 8.
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        standins.presented_windows().is_empty(),
        "single-Space binding forbids presenting a non-visible Space's proxy: {:?}",
        standins.presented_windows()
    );
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before,
        "no cross-Space present happens"
    );
    assert!(
        !diagnostics.0.borrow().iter().any(|event| event.message
            == "stand-in missing for snapshot proxy; rebuild queued in visible Space"),
        "no recovery diagnostic fires for a non-visible Space"
    );
}

#[test]
fn dump_onscreen_for_a_standin_tracks_the_presented_cover_not_layout_memory() {
    let mut standins = RecordingEngineStandIns::default();
    let (mut host, _world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();

    let proxied = |host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>| {
        let snapshot = host.dump_snapshot();
        snapshot.displays[0].spaces[0]
            .windows
            .iter()
            .find(|window| window.window_id == 1)
            .cloned()
            .expect("window 1 is dumped")
    };
    let presented = proxied(&host);
    assert!(presented.standin, "{presented:?}");
    assert!(
        presented.onscreen,
        "a presented resident cover reports onscreen: {presented:?}"
    );

    standins.dismiss(LogicalWindowId(1));
    let missing = proxied(&host);
    assert!(missing.standin, "{missing:?}");
    assert!(
        !missing.onscreen,
        "Layout Memory alone must not report an absent cover as onscreen: {missing:?}"
    );
}
