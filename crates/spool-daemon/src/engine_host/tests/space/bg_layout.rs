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
