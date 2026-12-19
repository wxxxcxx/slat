//! Background `UserDesktop` Space instant pre-layout (Item 213 ticket 03).

use super::super::*;
use spool_domain::{
    LogicalWindowId, OffSpaceWindowFacts, Reach, SpaceType, StandInMode, TransitionKind, WriteKind,
};

fn background_window(id: u32) -> LiveWindow {
    let mut live = live_window(WindowId(id));
    live.window.is_on_screen = false;
    live
}

fn standard_facts(min_size: Option<spool_domain::Size>) -> OffSpaceWindowFacts {
    OffSpaceWindowFacts {
        role: Some("AXWindow".into()),
        subrole: Some("AXStandardWindow".into()),
        min_size,
        max_size: None,
        title: Some("Background".into()),
        frame: Some(Rect::new(40.0, 40.0, 500.0, 400.0)),
        has_titlebar: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
    }
}

fn background_host(
    windows: &[LiveWindow],
    facts: Vec<(WindowId, OffSpaceWindowFacts)>,
    standins: RecordingEngineStandIns,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics) =
        crate::engine_host::tests::support::host_with_state_and_stand_ins(Box::new(
            standins.clone(),
        ));
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        for window in windows {
            let pid = window.window.pid;
            world.windows.push(window.clone());
            world.spaces.insert(window.id(), vec![SpaceId(8)]);
            if let Some((_, value)) = facts.iter().find(|(id, _)| *id == window.id()) {
                world
                    .off_space_facts
                    .insert((pid, window.id()), value.clone());
            }
        }
    }
    (host, world, diagnostics)
}

#[test]
fn background_user_desktop_space_lays_out_instantly_off_space_without_touching_foreground() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins.clone(),
    );
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let current_before = host.spaces.current_space();
    let focus_before = host.focus_owner();

    host.on_tick();

    assert_eq!(host.spaces.current_space(), current_before);
    assert_eq!(host.focus_owner(), focus_before);
    let state = world.borrow();
    assert!(
        state.off_space_writes.contains(&WindowId(3)),
        "background layout writes through the off-Space locator: {:?}",
        state.off_space_writes
    );
    let background_writes = state
        .write_intents
        .iter()
        .filter(|(id, _)| *id == WindowId(3))
        .collect::<Vec<_>>();
    assert!(
        background_writes.iter().all(|(_, intent)| matches!(
            intent.kind,
            WriteKind::Place {
                transition: TransitionKind::Instant,
                reach: Reach::OffSpace,
                interactive: false,
                ..
            }
        )),
        "every background write is instant, off-Space and non-interactive: {:?}",
        background_writes
    );
    assert!(state.raised.is_empty());
    assert!(state.activated.is_empty());
    drop(state);
    assert!(standins.stand_in_animations.borrow().is_empty());
    assert!(
        diagnostics.0.borrow().iter().all(|event| !event
            .message
            .contains("background Space layout began an animation")),
        "background pre-layout starts zero layout animations: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        standins.present_on_space_calls.borrow().is_empty(),
        "a fitting real window needs no stand-in"
    );
}

#[test]
fn background_narrow_window_presents_on_space_before_parking() {
    let standins = RecordingEngineStandIns::default();
    *standins.present_on_space_succeeds.borrow_mut() = true;
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(
            WindowId(3),
            standard_facts(Some(spool_domain::Size::new(1200.0, 900.0))),
        )],
        standins.clone(),
    );
    *standins.timeline.borrow_mut() = Some(world.borrow().events.clone());
    host.start();

    host.on_tick();

    let calls = standins.present_on_space_calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, LogicalWindowId(3));
    assert_eq!(calls[0].1, SpaceId(8));
    assert_eq!(calls[0].3, StandInMode::Resident);
    drop(calls);
    let events = world.borrow().events.borrow().clone();
    let present_at = events
        .iter()
        .position(|event| event == "standin-present-on-space:3")
        .expect("zero-flash presentation recorded");
    let park_at = events
        .iter()
        .position(|event| event == "park:3")
        .expect("real window parked after the cover exists");
    assert!(
        present_at < park_at,
        "present_on_space precedes park: {events:?}"
    );
    assert_eq!(
        world.borrow().spaces.get(&WindowId(3)),
        Some(&vec![SpaceId(8)])
    );
    assert_eq!(
        standins.deferred_registered.borrow().len(),
        1,
        "background pre-layout defers the snapshot target instead of starting SCK"
    );
    assert!(
        standins.registered.borrow().is_empty(),
        "background pre-layout must not start a capture worker"
    );
}

#[test]
fn failed_present_on_space_skips_park_and_queues_pending_rebuild() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(
            WindowId(3),
            standard_facts(Some(spool_domain::Size::new(1200.0, 900.0))),
        )],
        standins.clone(),
    );
    host.start();
    let frame_before = world.borrow().frames.get(&WindowId(3)).copied();

    host.on_tick();

    assert_eq!(standins.present_on_space_calls.borrow().len(), 1);
    let state = world.borrow();
    assert!(
        !state.events.borrow().iter().any(|event| event == "park:3"),
        "a failed stand-in presentation must never park the real window"
    );
    assert_eq!(state.frames.get(&WindowId(3)).copied(), frame_before);
    drop(state);
    assert_eq!(
        host.pending_rebuild_target(LogicalWindowId(3)),
        Some(SpaceId(8))
    );
    assert!(
        !_diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied"),
        "a refused park must not report an applied background layout"
    );
}

#[test]
fn presented_standin_lets_the_unpark_arm_park_without_present_on_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins.clone(),
    );
    host.start();
    let display = host.target_display().expect("display");
    let space = SpaceId(8);
    let logical = LogicalWindowId(3);
    host.spaces.ensure_space(space);
    assert!(
        host.spaces
            .insert_into_space(space, logical, display.visible_frame, FocusOwner::None)
    );
    let proxy_rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    let offscreen = spool_domain::calculate_offscreen_rect(
        proxy_rect.size,
        display.visible_frame,
        host.spaces.config().offscreen_corner,
    );
    {
        let memory = host
            .spaces
            .layout_memory_mut_for_space(Some(space))
            .expect("background Space layout memory");
        memory.record_resident_proxy(logical, proxy_rect, offscreen, 4.0 / 3.0, proxy_rect.size);
    }
    host.background_space_discovery
        .seed_hydrated_facts(space, WindowId(3), standard_facts(None));
    standins
        .presented
        .borrow_mut()
        .insert(logical, standin_window_number(logical));
    host.background_space_discovery
        .bg_layout_dirty
        .insert(space);

    host.drain_background_space_layout_at(Instant::now());

    assert!(
        standins.present_on_space_calls.borrow().is_empty(),
        "the unpark arm never calls present_on_space"
    );
    let state = world.borrow();
    assert!(
        state.events.borrow().iter().any(|event| event == "park:3"),
        "the prefilled gate lets the existing stand-in cover the park: {:?}",
        state.events.borrow()
    );
    assert!(
        !state.off_space_writes.is_empty(),
        "the unpark arm still writes the real window off-Space"
    );
    drop(state);
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "background Space pre-layout applied"
            && event.fields.get("space").map(String::as_str) == Some("8")),
        "the unparked proxy settles and reports applied: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn prefilled_gate_is_overwritten_when_present_on_space_refuses() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(
            WindowId(3),
            standard_facts(Some(spool_domain::Size::new(1200.0, 900.0))),
        )],
        standins.clone(),
    );
    host.start();
    let display = host.target_display().expect("display");
    let space = SpaceId(8);
    let logical = LogicalWindowId(3);
    host.spaces.ensure_space(space);
    assert!(
        host.spaces
            .insert_into_space(space, logical, display.visible_frame, FocusOwner::None)
    );
    let proxy_rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    let offscreen = spool_domain::calculate_offscreen_rect(
        proxy_rect.size,
        display.visible_frame,
        host.spaces.config().offscreen_corner,
    );
    host.spaces
        .layout_memory_mut_for_space(Some(space))
        .expect("background Space layout memory")
        .record_resident_proxy(logical, proxy_rect, offscreen, 4.0 / 3.0, proxy_rect.size);
    host.background_space_discovery.seed_hydrated_facts(
        space,
        WindowId(3),
        standard_facts(Some(spool_domain::Size::new(1200.0, 900.0))),
    );
    standins
        .presented
        .borrow_mut()
        .insert(logical, standin_window_number(logical));
    host.background_space_discovery
        .bg_layout_dirty
        .insert(space);
    *standins.present_on_space_succeeds.borrow_mut() = false;

    host.drain_background_space_layout_at(Instant::now());

    assert_eq!(standins.present_on_space_calls.borrow().len(), 1);
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "park:3"),
        "present_on_space false overwrites the prefill and refuses the park"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied")
    );
}

#[test]
fn background_layout_retries_a_deviated_origin_after_cooldown_then_applies() {
    use crate::engine_host::space::bg_settle::BG_LAYOUT_SETTLE_RETRY_DELAY;
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins,
    );
    host.start();
    let now = Instant::now();
    host.drain_background_space_discovery(now);
    let stale = Rect::new(12.0, 31.0, 988.0, 738.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(3), stale);

    host.drain_background_space_layout_at(now);
    let target = world.borrow().frames[&WindowId(3)];
    assert!((target.origin.x - stale.origin.x).abs() > 2.0);
    let first_writes = world.borrow().writes;
    assert!(first_writes > 0);
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8)),
        "the deviated Space is re-queued for a bounded retry"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        1
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied"),
        "a deviated origin is not reported as applied"
    );

    let mid = now + Duration::from_millis(50);
    host.drain_background_space_layout_at(mid);
    assert_eq!(
        world.borrow().writes,
        first_writes,
        "a cooling Space issues no write before the delay expires"
    );
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );

    let due = now + BG_LAYOUT_SETTLE_RETRY_DELAY;
    host.drain_background_space_layout_at(due);
    assert!(
        world.borrow().writes > first_writes,
        "the due retry writes the target origin again"
    );
    assert!(
        world
            .borrow()
            .write_axes
            .contains(&(WindowId(3), spool_domain::WriteAxes::PositionOnly)),
        "the retry sees the compositor mismatch and narrows to position: target={target:?} axes={:?}",
        world.borrow().write_axes
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        2
    );

    // The async relayout settles once the re-issued position lands.
    world.borrow_mut().window_server_frames.remove(&WindowId(3));
    let settled = due + BG_LAYOUT_SETTLE_RETRY_DELAY;
    host.drain_background_space_layout_at(settled);
    assert!(
        host.background_space_discovery.bg_layout_dirty.is_empty(),
        "the aligned retry completes the background Space"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        0,
        "a settled Space clears its retry state"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "background Space pre-layout applied"
            && event.fields.get("space").map(String::as_str) == Some("8")),
        "the settled retry reports applied: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn background_layout_stops_after_bounded_deviations_and_reports_a_notice() {
    use crate::engine_host::space::bg_settle::BG_LAYOUT_SETTLE_RETRY_DELAY;
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins,
    );
    host.start();
    let now = Instant::now();
    host.drain_background_space_discovery(now);
    let stale = Rect::new(12.0, 31.0, 988.0, 738.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(3), stale);

    host.drain_background_space_layout_at(now);
    host.drain_background_space_layout_at(now + BG_LAYOUT_SETTLE_RETRY_DELAY);
    host.drain_background_space_layout_at(now + BG_LAYOUT_SETTLE_RETRY_DELAY * 2);

    assert!(
        host.background_space_discovery.bg_layout_dirty.is_empty(),
        "an exhausted retry bound drops the Space instead of spinning"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        crate::engine_host::space::bg_settle::BG_LAYOUT_MAX_SETTLE_RETRIES
    );
    let notices = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.message
                == "background Space pre-layout origin did not settle after bounded retries"
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1, "one bounded Notice at the retry limit");
    assert_eq!(
        notices[0].fields.get("space").map(String::as_str),
        Some("8")
    );
    assert_eq!(
        notices[0].fields.get("window").map(String::as_str),
        Some("3")
    );
    assert!(notices[0].fields.contains_key("requested"));
    assert!(notices[0].fields.contains_key("observed"));
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied")
    );

    let writes_at_limit = world.borrow().writes;
    host.drain_background_space_layout_at(now + BG_LAYOUT_SETTLE_RETRY_DELAY * 3);
    assert_eq!(
        world.borrow().writes,
        writes_at_limit,
        "no writes after the retry bound is exhausted"
    );
}

#[test]
fn fullscreen_app_spaces_are_never_pre_layouted() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins.clone(),
    );
    {
        let mut state = world.borrow_mut();
        let mut display = single_display_with_spaces(7, 8);
        display.spaces = Some(vec![
            spool_domain::SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            spool_domain::SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::FullscreenApp,
            },
        ]);
        state.displays = vec![display];
    }
    host.start();

    host.on_tick();

    let state = world.borrow();
    assert!(!state.off_space_writes.contains(&WindowId(3)));
    assert!(state.write_intents.iter().all(|(id, _)| *id != WindowId(3)));
    assert!(
        host.spaces
            .known_spaces()
            .iter()
            .all(|space| *space != SpaceId(8))
    );
    assert!(standins.present_on_space_calls.borrow().is_empty());
}

#[test]
fn foreground_drag_yields_background_pre_layout_and_resumes_after_release() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), standard_facts(None))],
        standins.clone(),
    );
    host.start();
    host.drain_background_space_discovery(Instant::now());
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );
    world.borrow_mut().write_intents.clear();
    world.borrow_mut().off_space_writes.clear();

    let placements = current_split_handles(&host);
    let handle = placements
        .first()
        .expect("a two-slot tree exposes a split handle");
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let space = host.spaces.current_space().expect("current Space adopted");
    assert!(host.split_handle_drag.begin(space, point, &placements));

    host.on_tick();
    assert!(world.borrow().write_intents.is_empty());
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );

    host.split_handle_drag.end();
    host.on_tick();
    assert!(
        world.borrow().off_space_writes.contains(&WindowId(3)),
        "background pre-layout resumes after the foreground drag ends"
    );
}

#[test]
fn background_membership_removal_marks_dirty_and_relayouts_instantly() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3), background_window(4)],
        vec![
            (WindowId(3), standard_facts(None)),
            (WindowId(4), standard_facts(None)),
        ],
        standins,
    );
    host.start();
    host.on_tick();
    host.on_tick();
    {
        let mut state = world.borrow_mut();
        assert!(
            state.off_space_writes.contains(&WindowId(3))
                && state.off_space_writes.contains(&WindowId(4)),
            "both background windows are laid out before the removal"
        );
        state.windows.retain(|window| window.id() != WindowId(4));
        state.spaces.remove(&WindowId(4));
        state.write_intents.clear();
        state.off_space_writes.clear();
    }

    host.sync_visible_spaces(true);
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8)),
        "removing a background Space member marks it dirty"
    );
    host.drain_background_space_layout();

    let state = world.borrow();
    assert!(state.off_space_writes.contains(&WindowId(3)));
    assert!(state.write_intents.iter().all(|(id, intent)| {
        *id != WindowId(3)
            || matches!(
                intent.kind,
                WriteKind::Place {
                    transition: TransitionKind::Instant,
                    reach: Reach::OffSpace,
                    ..
                }
            )
    }));
}

#[test]
fn background_narrow_slot_uses_desktop_limits_when_ax_min_is_missing() {
    let standins = RecordingEngineStandIns::default();
    *standins.present_on_space_succeeds.borrow_mut() = true;
    let mut facts = standard_facts(None);
    facts.frame = Some(Rect::new(0.0, 0.0, 1055.0, 1025.0));
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), facts)],
        standins.clone(),
    );
    {
        let mut state = world.borrow_mut();
        let mut display = single_display_with_spaces(7, 8);
        display.visible_frame = Rect::new(0.0, 25.0, 921.9, 457.6);
        state.displays = vec![display];
        state.limits.insert(
            WindowId(3),
            WindowLimits::from_sizes(Some(spool_domain::Size::new(626.0, 469.0)), None),
        );
    }
    host.start();
    host.on_tick();

    assert_eq!(standins.present_on_space_calls.borrow().len(), 1);
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "park:3"),
        "the real window is parked behind the proxy: {events:?}"
    );
    let state = world.borrow();
    assert!(
        state.write_intents.iter().all(|(id, intent)| {
            *id != WindowId(3) || !matches!(intent.kind, WriteKind::Place { .. })
        }),
        "the real window is not placed into the narrow slot: {:?}",
        state.events.borrow()
    );
}

#[test]
fn background_unknown_limits_keep_min_unknown_and_project_the_live_frame() {
    let standins = RecordingEngineStandIns::default();
    *standins.present_on_space_succeeds.borrow_mut() = true;
    let mut facts = standard_facts(None);
    facts.frame = Some(Rect::new(0.0, 0.0, 500.0, 400.0));
    let (mut host, world, _diagnostics) = background_host(
        &[background_window(3)],
        vec![(WindowId(3), facts)],
        standins.clone(),
    );
    {
        let mut state = world.borrow_mut();
        let mut display = single_display_with_spaces(7, 8);
        display.visible_frame = Rect::new(0.0, 25.0, 450.0, 350.0);
        state.displays = vec![display];
        state.limits.insert(WindowId(3), WindowLimits::unknown());
        state
            .frames
            .insert(WindowId(3), Rect::new(0.0, 0.0, 500.0, 400.0));
    }
    host.start();
    host.on_tick();

    assert_eq!(
        standins.present_on_space_calls.borrow().len(),
        1,
        "unknown limits stay unknown instead of becoming a known zero minimum"
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "park:3"),
        "the projected live frame exceeds the slot and parks the real window: {events:?}"
    );
}
