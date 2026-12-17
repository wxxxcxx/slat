//! The focus ring's daemon-side judgement (ticket 03 of the
//! focus-truth-monocle spec).
//!
//! The platform draws; these tests lock when a ring is owed: a focus event
//! that names a *different* managed window with a readable presented surface.

use super::super::*;
use spool_domain::LogicalWindowId;

fn ring_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
) {
    let (host, world, _standins, interaction) = ring_host_with_standins();
    (host, world, interaction)
}

/// The stand-in host is a recording fake, so a test can inject the frame of a
/// presented stand-in the way the platform presenter answers it.
fn ring_host_with_standins() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins.clone()), Box::new(interaction.clone()));
    host.start();
    install_drag_tree(&mut host);
    (host, world, standins, interaction)
}

fn rings(interaction: &RecordingInteraction) -> Vec<(SpaceId, WindowId, Rect, f64)> {
    interaction.focus_rings.borrow().clone()
}

#[test]
fn a_window_switch_plays_one_ring_at_the_live_window_server_frame() {
    let (mut host, world, interaction) = ring_host();
    let space = host.spaces.current_space().expect("a current Space");
    let frame = Rect::new(120.0, 80.0, 400.0, 300.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), frame);

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    assert_eq!(
        rings(&interaction),
        vec![(space, WindowId(2), frame, 10.0)],
        "the ring must follow the WindowServer frame and the configured corner radius"
    );
}

#[test]
fn a_ring_on_a_presented_window_traces_the_stand_in_frame() {
    let (mut host, world, standins, interaction) = ring_host_with_standins();
    let space = host.spaces.current_space().expect("a current Space");
    // The real window is parked off screen; the user sees the stand-in.
    let parked = Rect::new(-40_000.0, -40_000.0, 400.0, 300.0);
    let presented = Rect::new(120.0, 80.0, 400.0, 300.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), parked);
    standins
        .frames
        .borrow_mut()
        .insert(LogicalWindowId(2), presented);

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    assert_eq!(
        rings(&interaction),
        vec![(space, WindowId(2), presented, 10.0)],
        "the ring must trace the presented stand-in surface, not the parked real window"
    );
    assert!(
        standins.frame_reads.borrow().contains(&LogicalWindowId(2)),
        "the ring asks the stand-in host before the WindowServer"
    );
}

#[test]
fn a_ring_without_a_presented_stand_in_uses_the_window_server_frame() {
    let (mut host, world, standins, interaction) = ring_host_with_standins();
    let space = host.spaces.current_space().expect("a current Space");
    let frame = Rect::new(120.0, 80.0, 400.0, 300.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), frame);

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    assert_eq!(
        rings(&interaction),
        vec![(space, WindowId(2), frame, 10.0)],
        "without a presented stand-in the WindowServer frame is the surface"
    );
    assert!(
        standins.frame_reads.borrow().contains(&LogicalWindowId(2)),
        "the fallback still asks the stand-in host first"
    );
}

#[test]
fn a_ring_with_neither_a_stand_in_nor_a_window_frame_plays_nothing() {
    let (mut host, world, interaction) = ring_host(); // No stand-in frame fact and no WindowServer frame fact at all.
    world.borrow_mut().frames.remove(&WindowId(2));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));
    assert!(
        rings(&interaction).is_empty(),
        "no presented surface and no readable WindowServer frame means no ring"
    );
}

#[test]
fn a_presented_cover_without_a_frame_fact_plays_nothing() {
    let (mut host, world, mut standins, interaction) = ring_host_with_standins();
    // The presenter shows a cover, but the frame read fails: the real window's
    // parked rectangle is not a surface the user can see.
    standins.present(
        LogicalWindowId(2),
        Rect::new(120.0, 80.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), Rect::new(-40_000.0, -40_000.0, 400.0, 300.0));

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    assert!(
        rings(&interaction).is_empty(),
        "a presented cover with no readable frame must not fall back to the parked window"
    );
}

#[test]
fn a_ring_plays_on_the_space_that_owns_the_window() {
    let (mut host, world, standins, interaction) = ring_host_with_standins();
    let home = host.spaces.current_space().expect("a current Space");
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    // The multi-display risk this locks: the engine's current Space is not the
    // window's, and the surface the user sees is the cover, not the parked
    // real window.
    let presented = Rect::new(60.0, 40.0, 300.0, 200.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(-40_000.0, -40_000.0, 300.0, 200.0));
    standins
        .frames
        .borrow_mut()
        .insert(LogicalWindowId(1), presented);

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));

    assert_eq!(
        rings(&interaction),
        vec![(home, WindowId(1), presented, 10.0)],
        "the ring lands on the Space that owns the window, not the engine's current Space"
    );
}

#[test]
fn refocusing_the_same_window_does_not_replay_the_ring() {
    let (mut host, world, interaction) = ring_host();
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(0.0, 0.0, 300.0, 200.0));

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));

    assert_eq!(
        rings(&interaction).len(),
        1,
        "an internal click that refocuses the same window is not a new focus event"
    );
}

#[test]
fn leaving_and_returning_plays_a_second_ring() {
    let (mut host, world, interaction) = ring_host();
    {
        let mut world = world.borrow_mut();
        world
            .window_server_frames
            .insert(WindowId(1), Rect::new(0.0, 0.0, 300.0, 200.0));
        world
            .window_server_frames
            .insert(WindowId(2), Rect::new(300.0, 0.0, 300.0, 200.0));
    }

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));

    assert_eq!(rings(&interaction).len(), 3);
    assert_eq!(
        rings(&interaction).last().map(|ring| ring.1),
        Some(WindowId(1))
    );
}

#[test]
fn no_focused_window_and_an_unreadable_frame_play_nothing() {
    let (mut host, world, interaction) = ring_host();
    host.on_system_event(SystemEvent::FocusChanged(None));
    assert!(rings(&interaction).is_empty());

    // A closed window (or one the WindowServer no longer lists) has no live
    // frame: it must not draw a ring at a stale rectangle.
    world
        .borrow_mut()
        .window_server_unreadable
        .insert(WindowId(1));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    assert!(
        rings(&interaction).is_empty(),
        "no readable WindowServer frame means no ring"
    );
}

#[test]
fn an_unmanaged_window_plays_nothing_but_still_becomes_the_previous_event() {
    let (mut host, world, interaction) = ring_host();
    let frame = Rect::new(0.0, 0.0, 300.0, 200.0);
    {
        let mut world = world.borrow_mut();
        world.window_server_frames.insert(WindowId(99), frame);
        world.window_server_frames.insert(WindowId(1), frame);
    }

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(99))));
    assert!(
        rings(&interaction).is_empty(),
        "a window Spool does not manage must not draw a ring"
    );
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    assert_eq!(
        rings(&interaction).len(),
        1,
        "focus back onto a managed window is a fresh edge even after an unmanaged one"
    );
}

#[test]
fn a_floating_window_plays_a_ring_through_the_same_path() {
    let (mut host, world, interaction) = ring_host();
    let frame = Rect::new(400.0, 200.0, 320.0, 240.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), frame);
    host.spaces.add_floating_window(LogicalWindowId(2));
    host.spaces.focus_floating_window(LogicalWindowId(2));

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    assert_eq!(rings(&interaction).len(), 1);
    assert_eq!(
        rings(&interaction)[0].2,
        frame,
        "a floating ring uses the same WindowServer geometry as a tiled one"
    );
}

#[test]
fn a_disabled_ring_plays_nothing() {
    let interaction = RecordingInteraction::default();
    let config = LayoutConfig {
        focus_ring: spool_domain::FocusRingConfig {
            enabled: false,
            ..spool_domain::FocusRingConfig::default()
        },
        ..LayoutConfig::default()
    };
    let (mut host, world, _) = host_with_state_and_config(
        config,
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    install_drag_tree(&mut host);
    let frame = Rect::new(0.0, 0.0, 300.0, 200.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), frame);

    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));

    assert!(
        rings(&interaction).is_empty(),
        "`focusRing.enabled == false` must not draw a ring"
    );
}

#[test]
fn a_space_switch_landing_replays_the_judgement_against_live_focus() {
    let (mut host, world, interaction) = ring_host();
    let frame = Rect::new(0.0, 0.0, 300.0, 200.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), frame);
    let home = host.spaces.current_space().expect("a current Space");

    // The first observation only records the Space the engine already
    // presented; it is not a landing and plays nothing.
    host.replay_focus_ring_after_space_change();
    assert!(rings(&interaction).is_empty());

    // Focus lands on the managed window without a system focus event; the
    // landing replay is what draws the ring.
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.replay_focus_ring_after_space_change();
    host.spaces.switch_space(home);
    // The system moved focus while no `FocusChanged` arrived: the landing
    // replay judges the live read against the trace the daemon already had.
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.replay_focus_ring_after_space_change();

    assert_eq!(
        rings(&interaction).len(),
        1,
        "a Space switch landing replays the ring judgement once"
    );
    assert_eq!(rings(&interaction)[0].1, WindowId(1));
}
