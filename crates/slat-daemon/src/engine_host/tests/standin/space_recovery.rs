//! Visible-Space recovery and ordering for snapshot-proxy covers.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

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

/// Leaving a Space must not treat another Known Space's resident stand-in as
/// unmanaged: only presented covers are ever retired, and the switch itself
/// neither retires nor dismisses a stand-in that stays in its own Space.
#[test]
fn switching_away_keeps_another_known_spaces_resident_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert!(standins.presented_windows().contains(&LogicalWindowId(1)));

    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("retire:")),
        "Space 7's stand-in is still managed in a Known Space: {:?}",
        standins.events.borrow()
    );
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("dismiss:")),
        "switching Spaces does not dismiss another Known Space's cover: {:?}",
        standins.events.borrow()
    );
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the offscreen stand-in stays registered for the return: {:?}",
        standins.presented_windows()
    );
}

/// Returning to a Space whose proxy cover went missing recovers it on the
/// first `SpaceChanged` reconcile, without waiting for another dirty event.
#[test]
fn returning_to_a_visible_space_recovers_its_missing_standin_immediately() {
    let mut standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();

    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    standins.dismiss(LogicalWindowId(1));
    assert!(!standins.presented_windows().contains(&LogicalWindowId(1)));

    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the first reconcile after SpaceChanged re-presents the missing cover: {:?}",
        standins.presented_windows()
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "stand-in missing for snapshot proxy; rebuild queued in visible Space"),
        "the recovery is diagnosed in the same reconcile: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the queued rebuild runs in the same reconcile: {:?}",
        diagnostics.0.borrow()
    );
}

/// Forgetting a window from its old Space retires its presented cover and
/// leaves a bounded Notice naming the window and reason.
#[test]
fn forgetting_a_window_from_another_space_reports_its_retired_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert!(standins.presented_windows().contains(&LogicalWindowId(1)));

    let evicted =
        host.forget_windows_from_other_spaces_and_dismiss(&[LogicalWindowId(1)], SpaceId(8));

    assert!(evicted);
    assert!(
        standins
            .events
            .borrow()
            .iter()
            .any(|event| event == "retire:1"),
        "the presented cover is retired: {:?}",
        standins.events.borrow()
    );
    let events = diagnostics.0.borrow();
    let retired = events
        .iter()
        .find(|event| event.message == "stand-in retired; window moved to another Space")
        .expect("the retire is diagnosed");
    assert_eq!(
        retired.level,
        slat_platform_api::legacy::DiagnosticLevel::Notice
    );
    assert_eq!(
        retired.fields.get("reason").map(String::as_str),
        Some("window moved to another Space")
    );
    assert!(retired.fields.contains_key("window"));
}

fn assert_no_retire_or_dismiss(standins: &RecordingEngineStandIns) {
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("retire:") || event.starts_with("dismiss:")),
        "no retire or dismiss happened: {:?}",
        standins.events.borrow()
    );
}

fn world_with_fullscreen_sibling(current_space: SpaceId) -> TestWorld {
    let mut world = proxied_window_world(SpaceId(7));
    let mut display = single_display_with_spaces(7, 7);
    display.spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    display.current_space = Some(current_space);
    world.displays = vec![display];
    world.space = current_space;
    world
}

/// Item 211 root cause 1: reconciling a fullscreen Space must not read the
/// previous Owned Space as `managed_before` and silently retire its stand-ins.
#[test]
fn visiting_a_fullscreen_space_never_retires_the_previous_spaces_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(world_with_fullscreen_sibling(SpaceId(7)), standins.clone());
    host.start();
    assert!(standins.presented_windows().contains(&LogicalWindowId(1)));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));

    // The user enters a native fullscreen Space: the engine keeps pointing at
    // Owned Space 7 while reconciling Space 9.
    world.borrow_mut().space = SpaceId(9);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(9));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the engine keeps its Owned Space while a fullscreen Space is active"
    );
    assert_no_retire_or_dismiss(&standins);
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the resident stand-in survives the fullscreen visit: {:?}",
        standins.presented_windows()
    );

    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(7));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the stand-in is still presented on return: {:?}",
        standins.presented_windows()
    );
    assert!(
        !diagnostics.0.borrow().iter().any(|event| event.message
            == "stand-in missing for snapshot proxy; rebuild queued in visible Space"),
        "returning does not need missing-stand-in recovery: {:?}",
        diagnostics.0.borrow()
    );
    assert_no_retire_or_dismiss(&standins);
}

/// Item 211 root cause 2: `SpaceChanged` immediately orders in only the
/// presented stand-ins on visible Spaces, leaving non-visible Spaces alone.
#[test]
fn space_changed_orders_in_only_visible_presented_standins() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert!(standins.presented_windows().contains(&LogicalWindowId(1)));

    // Leaving Space 7 for Space 8 must not touch Space 7's stand-in.
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        standins.order_ins.borrow().is_empty(),
        "a non-visible Space's stand-in is not ordered in: {:?}",
        standins.order_ins.borrow()
    );
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "the single-Space binding keeps Space 7's cover presented: {:?}",
        standins.presented_windows()
    );

    // Returning to Space 7 orders its presented cover in immediately.
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        standins.order_ins.borrow().as_slice(),
        &[LogicalWindowId(1)],
        "the visible Space's presented stand-in is ordered in on SpaceChanged"
    );
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "ordering in does not dismiss or rebuild the cover: {:?}",
        standins.presented_windows()
    );
}
