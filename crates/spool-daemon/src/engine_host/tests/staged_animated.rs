//! The staged size leg of an animated both-axes write (Item #145 ticket 2,
//! ADR-0044 Amendment):
//!
//! - a both-axes animated write sends only its position leg in the pass;
//! - the size leg waits for two consecutive 60 Hz ticks that report the
//!   origin arrived, or for the 320 ms deadline;
//! - a single-axis animated write sends that axis alone and owes no leg;
//! - every interruption class drops the pending legs before they can write.

use super::*;
use crate::engine_host::staged_animated::{
    ANIMATED_SIZE_STAGE_ARRIVAL_TICKS, ANIMATED_SIZE_STAGE_DEADLINE,
};
use spool_domain::{
    AnimatedWritePlan, LayoutPassReport, TransitionKind, WriteAxes, classify_animated_write_axes,
};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

fn animated_config() -> LayoutConfig {
    LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        window_frame_animation: true,
        ..LayoutConfig::default()
    }
}

fn animated_host() -> (Host, Rc<RefCell<TestWorld>>) {
    let (mut host, world, _) = host_with_state_and_config(
        animated_config(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    // Adopt the fixture's Space so the staged legs have real Layout Memory to
    // re-arm their tween exemption in.
    host.start();
    let _ = host.scheduler.take_for_tick();
    (host, world)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// A one-window report whose transition animated `from` → `to`.
fn animated_report(window_id: WindowId, from: Rect, to: Rect) -> LayoutPassReport {
    LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id,
            transition: spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: TransitionKind::Animated,
            },
            status: spool_domain::LayoutWindowStatus::Written(
                spool_domain::LayoutWindowReason::TargetChanged,
            ),
        }],
        ..LayoutPassReport::default()
    }
}

fn queue_two_axes(host: &mut Host, window_id: WindowId, from: Rect, to: Rect, now: Instant) {
    let space = host.spaces.current_space();
    let report = animated_report(window_id, from, to);
    host.register_staged_animated_writes(&report, space, false, &BTreeSet::new(), now);
}

/// A leg owed by a Space the display inventory does not show.
fn queue_two_axes_in_hidden_space(
    host: &mut Host,
    window_id: WindowId,
    from: Rect,
    to: Rect,
    now: Instant,
) {
    let report = animated_report(window_id, from, to);
    host.register_staged_animated_writes(&report, Some(SpaceId(99)), false, &BTreeSet::new(), now);
}

fn size_leg_writes(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> usize {
    world
        .borrow()
        .write_axes
        .iter()
        .filter(|(id, axes)| *id == window_id && *axes == WriteAxes::SizeOnly)
        .count()
}

/// Item #145 ticket 2: a both-axes animated write sends the position leg and
/// holds the size leg until the origin has arrived on two consecutive ticks.
#[test]
fn a_both_axes_animated_write_sends_position_first_then_the_size_after_two_arrival_ticks() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();

    queue_two_axes(&mut host, id, from, to, now);
    assert!(
        host.pending_animated_size_stage(id).is_some(),
        "a both-axes animated write owes its size leg"
    );

    // Tick 1: the WindowServer still reports the old origin.
    world.borrow_mut().window_server_frames.insert(id, from);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(16));
    assert_eq!(size_leg_writes(&world, id), 0, "the origin has not arrived");

    // Tick 2: the origin arrived once — not yet twice in a row.
    world.borrow_mut().window_server_frames.insert(
        id,
        rect(to.origin.x, to.origin.y, from.size.width, from.size.height),
    );
    host.advance_pending_animated_size_stages(now + Duration::from_millis(32));
    assert_eq!(
        size_leg_writes(&world, id),
        0,
        "one arrival tick is not enough"
    );
    assert!(host.pending_animated_size_stage(id).is_some());

    // Tick 3: a second consecutive arrival sends the size leg.
    host.advance_pending_animated_size_stages(now + Duration::from_millis(48));
    assert_eq!(size_leg_writes(&world, id), 1, "the size leg lands");
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "the landed leg is retired"
    );
    let echo = host
        .echo_ledger
        .round_state(id)
        .expect("the size leg arms its own echo round");
    assert!(
        echo.exempt_tween,
        "the size leg is still an application tween"
    );
    let memory = host
        .spaces
        .current_space()
        .and_then(|space| host.spaces.layout_memory_for_space(space))
        .expect("the current Space has layout memory");
    assert!(
        memory
            .tween_exempt_until(id)
            .is_some_and(|until| until > now + Duration::from_millis(300)),
        "the size leg re-arms the 400 ms tween exemption"
    );
}

/// A position leg that oscillates resets the arrival count: only two
/// consecutive arrival ticks send the size leg.
#[test]
fn a_jittering_origin_resets_the_arrival_count() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    world.borrow_mut().write_axes.clear();
    let arrived = rect(to.origin.x, to.origin.y, from.size.width, from.size.height);

    let tick = |world: &Rc<RefCell<TestWorld>>, frame: Rect| {
        world.borrow_mut().window_server_frames.insert(id, frame);
    };
    // Arrived, then displaced: the count resets.
    tick(&world, arrived);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(16));
    tick(
        &world,
        rect(
            arrived.origin.x - 40.0,
            arrived.origin.y,
            arrived.size.width,
            arrived.size.height,
        ),
    );
    host.advance_pending_animated_size_stages(now + Duration::from_millis(32));
    assert_eq!(
        size_leg_writes(&world, id),
        0,
        "a displacement resets the count"
    );
    // Two consecutive arrivals from here: the fourth tick sends.
    tick(&world, arrived);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(48));
    assert_eq!(size_leg_writes(&world, id), 0);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(64));
    assert_eq!(
        size_leg_writes(&world, id),
        1,
        "two consecutive arrivals send"
    );
}

/// An unreadable WindowServer frame never blocks the leg: the 320 ms deadline
/// writes it (engineering rule 5 — the work is never silently dropped).
#[test]
fn the_size_leg_deadline_writes_when_the_origin_cannot_be_read() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().frames.clear();
    world.borrow_mut().window_server_frames.clear();

    host.advance_pending_animated_size_stages(now + ANIMATED_SIZE_STAGE_DEADLINE / 2);
    assert_eq!(
        size_leg_writes(&world, id),
        0,
        "before the deadline nothing lands"
    );

    host.advance_pending_animated_size_stages(now + ANIMATED_SIZE_STAGE_DEADLINE);
    assert_eq!(
        size_leg_writes(&world, id),
        1,
        "the deadline lands the size leg"
    );
    assert!(host.pending_animated_size_stage(id).is_none());
}

/// A single-axis animated write sends its axis alone and owes no leg.
#[test]
fn single_axis_animated_writes_send_that_axis_and_never_queue_a_size_leg() {
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    for (to, expected) in [
        (rect(400.0, 300.0, 200.0, 150.0), WriteAxes::PositionOnly),
        (rect(100.0, 100.0, 600.0, 450.0), WriteAxes::SizeOnly),
    ] {
        assert_eq!(
            classify_animated_write_axes(Some(from), to),
            AnimatedWritePlan {
                initial_axes: expected,
                needs_size_stage: false,
            }
        );
    }

    // Through the engine: a Floating move animates the position axis only.
    let (mut host, world, _, dialog) = host_with_dialog();
    host.window_frame_animation = true;
    world.borrow_mut().write_axes.clear();
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Applied)
    );
    assert!(
        world
            .borrow()
            .write_axes
            .contains(&(dialog, WriteAxes::PositionOnly)),
        "a Floating move writes the position axis alone"
    );
    assert!(
        host.pending_animated_size_stage(dialog).is_none(),
        "a single-axis write owes no size leg"
    );
    let _ = id;
}

/// Only an animated both-axes write queues a leg: an instant write, a park
/// and a window inside a control action's grace period never do.
#[test]
fn instant_park_and_control_grace_writes_never_queue_a_size_leg() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    world.borrow_mut().frames.insert(id, from);

    // Instant: the whole frame lands at once, nothing to stage.
    let instant = LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id: id,
            transition: spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: TransitionKind::Instant,
            },
            status: spool_domain::LayoutWindowStatus::Written(
                spool_domain::LayoutWindowReason::TargetChanged,
            ),
        }],
        ..LayoutPassReport::default()
    };
    host.register_staged_animated_writes(&instant, Some(SpaceId(7)), false, &BTreeSet::new(), now);
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "instant: no leg"
    );

    // A park (the effect has no real-window placement) reports a park write;
    // its reported transition is never an animated placement, and a park
    // intent is `WriteAxes::Full` by contract at the writer.
    assert_eq!(
        spool_domain::WriteIntent::park(to).axes(),
        WriteAxes::Full,
        "a park is always a whole-frame write"
    );

    // Control Grace: the window under a pending control action is excluded.
    host.control_grace().insert(
        id,
        crate::engine_host::standins::PendingControlAction {
            action: spool_domain::StandInControlAction::Close,
            deadline: now + Duration::from_secs(2),
            fallback: None,
        },
    );
    assert!(host.control_grace().contains(id));
    queue_two_axes(&mut host, id, from, to, now);
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "a window under control grace is never staged"
    );
}

/// The pass observing a same-target `AlreadyAtTarget` skip is not a decision:
/// it must not cancel the leg already in flight. A skip for a different target
/// supersedes it.
#[test]
fn a_same_target_skip_keeps_the_pending_leg_and_a_new_target_cancels_it() {
    let (mut host, _world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    assert!(host.pending_animated_size_stage(id).is_some());

    let skipped = |to: Rect| LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id: id,
            transition: spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: TransitionKind::Animated,
            },
            status: spool_domain::LayoutWindowStatus::Skipped(
                spool_domain::LayoutWindowReason::AlreadyAtTarget,
            ),
        }],
        ..LayoutPassReport::default()
    };
    host.register_staged_animated_writes(
        &skipped(to),
        Some(SpaceId(7)),
        false,
        &BTreeSet::new(),
        now,
    );
    assert!(
        host.pending_animated_size_stage(id).is_some(),
        "the same target's skip keeps the leg in flight"
    );

    host.register_staged_animated_writes(
        &skipped(rect(700.0, 500.0, 300.0, 200.0)),
        Some(SpaceId(7)),
        false,
        &BTreeSet::new(),
        now,
    );
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "a skip for a different target supersedes the leg"
    );
}

/// Every interruption class drops the pending leg before it can write.
#[test]
fn every_interruption_class_drops_the_pending_size_leg() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let far = Duration::from_secs(5);

    let cases: Vec<(
        &str,
        Box<dyn Fn(&mut Host, WindowId, Rc<RefCell<TestWorld>>)>,
    )> = vec![
        (
            "cancel_running_transitions",
            Box::new(|host: &mut Host, _id, _world| {
                host.cancel_running_transitions("test interruption");
            }),
        ),
        (
            "window vanished",
            Box::new(|host: &mut Host, id, _world| {
                host.on_window_fact(WindowFactChange::Vanished(id));
            }),
        ),
        (
            "window minimized",
            Box::new(|host: &mut Host, id, _world| {
                host.on_window_fact(WindowFactChange::Minimized(id));
            }),
        ),
        (
            "application hidden",
            Box::new(|host: &mut Host, _id, _world| {
                host.on_system_event(SystemEvent::ApplicationHidden);
            }),
        ),
        (
            "application terminated",
            Box::new(|host: &mut Host, _id, _world| {
                host.on_system_event(SystemEvent::ApplicationTerminated(ProcessId(1)));
            }),
        ),
        (
            "displays changed",
            Box::new(|host: &mut Host, _id, _world| {
                host.on_system_event(SystemEvent::DisplaysChanged);
            }),
        ),
        (
            "space changed",
            Box::new(|host: &mut Host, _id, _world| {
                host.on_system_event(SystemEvent::SpaceChanged);
            }),
        ),
        (
            "manual reconcile",
            Box::new(|host: &mut Host, _id, _world| {
                let _ = host.request_reconcile();
            }),
        ),
        (
            "managed window set shrank",
            Box::new(|host: &mut Host, _id, _world| {
                let keep = BTreeSet::new();
                host.retain_staged_animated_for_kept_windows(&keep);
            }),
        ),
    ];

    for (name, interrupt) in cases {
        let (mut host, world) = animated_host();
        let id = WindowId(1);
        let now = Instant::now();
        if name == "space changed" {
            // The Visible-set cancel keeps a leg in a visible Space, so this
            // case queues one in a Space the inventory does not show.
            queue_two_axes_in_hidden_space(&mut host, id, from, to, now);
        } else {
            queue_two_axes(&mut host, id, from, to, now);
        }
        assert!(
            host.pending_animated_size_stage(id).is_some(),
            "{name}: the leg starts pending"
        );
        world.borrow_mut().write_axes.clear();
        interrupt(&mut host, id, world.clone());
        host.advance_pending_animated_size_stages(now + far);
        assert_eq!(
            size_leg_writes(&world, id),
            0,
            "{name}: no size leg may write after the interruption"
        );
        assert!(
            host.pending_animated_size_stage(id).is_none(),
            "{name}: the pending leg is dropped"
        );
    }
}

/// A Maximize entry whose target differs in position and size stages the size
/// leg through the real `apply_maximize_layout_for` entry, and the engine loop
/// lands it.
#[test]
fn a_maximize_entry_stages_its_size_leg_and_the_engine_loop_lands_it() {
    let (mut host, world) = animated_host();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let id = WindowId(1);
    world.borrow_mut().focused_window = Some(id);
    host.note_focus_event(Some(id));
    world
        .borrow_mut()
        .frames
        .insert(id, rect(100.0, 100.0, 200.0, 150.0));
    let _ = host.request_reconcile();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.pending_animated_size_stage(id).is_some(),
        "the animated Maximize placement owes a size leg"
    );
    let pending = host
        .pending_animated_size_stage(id)
        .expect("the entry staged its size leg");
    world.borrow_mut().write_axes.clear();
    // The origin is the maximized origin on two consecutive ticks.
    let arrival = pending.target_frame;
    world.borrow_mut().window_server_frames.insert(id, arrival);
    let now = Instant::now();
    host.advance_pending_animated_size_stages(now);
    assert_eq!(size_leg_writes(&world, id), 0);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(16));
    host.advance_pending_animated_size_stages(now + Duration::from_millis(32));
    assert_eq!(
        size_leg_writes(&world, id),
        1,
        "the engine loop lands the Maximize size leg"
    );
    assert_eq!(
        ANIMATED_SIZE_STAGE_ARRIVAL_TICKS, 2,
        "two arrival ticks gate the size leg"
    );
}

/// The deadline fallback also covers a readable-but-not-arrived origin: a
/// window that never reaches the target origin still gets its size leg.
#[test]
fn the_size_leg_deadline_writes_when_the_origin_is_readable_but_never_arrives() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    world.borrow_mut().write_axes.clear();
    // Readable, but stuck at the start origin: the arrival count never grows.
    world.borrow_mut().window_server_frames.insert(id, from);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(200));
    assert_eq!(size_leg_writes(&world, id), 0);
    host.advance_pending_animated_size_stages(now + ANIMATED_SIZE_STAGE_DEADLINE);
    assert_eq!(
        size_leg_writes(&world, id),
        1,
        "the deadline lands a leg whose origin never arrives"
    );
}

/// A real animated swap sends the position axis in the pass (Stage 1) and
/// stages the size legs for the engine loop (Stage 2).
#[test]
fn a_real_animated_swap_sends_the_position_axis_then_stages_the_size_legs() {
    let (mut host, world) = animated_host();
    let (one, two) = (WindowId(1), WindowId(2));
    host.start();
    let _ = host.scheduler.take_for_tick();
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for id in [one, two] {
        world.borrow_mut().frames.insert(
            id,
            Rect::new(
                screen.origin.x,
                screen.origin.y,
                screen.size.width / 2.0,
                screen.size.height,
            ),
        );
    }
    host.note_focus_event(Some(one));
    system_focused(&world, Some(one));
    let _ = host.request_reconcile();
    world.borrow_mut().write_axes.clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped { .. }
    ));
    assert!(
        world
            .borrow()
            .write_axes
            .iter()
            .any(|(_, axes)| *axes == WriteAxes::PositionOnly),
        "the swap's animated writes send the position axis: {:?}",
        world.borrow().write_axes
    );
    assert!(
        !world
            .borrow()
            .write_axes
            .iter()
            .any(|(_, axes)| *axes == WriteAxes::SizeOnly),
        "Stage 1 never sends the size axis"
    );
    // A dwindle swap moves each window to the other's slot: origin and size
    // both change, so each owes a size leg to the engine loop.
    let staged = [one, two]
        .into_iter()
        .filter(|id| host.pending_animated_size_stage(*id).is_some())
        .count();
    assert!(
        staged > 0,
        "the both-axes swap stages its size legs: {:?}",
        world.borrow().write_axes
    );
    // The engine loop lands them: the WindowServer reports each target
    // origin on consecutive ticks.
    let targets = [one, two]
        .into_iter()
        .filter_map(|id| {
            host.pending_animated_size_stage(id)
                .map(|stage| (id, stage.target_frame))
        })
        .collect::<Vec<_>>();
    for (id, target) in &targets {
        world.borrow_mut().window_server_frames.insert(*id, *target);
    }
    let now = Instant::now();
    host.advance_pending_animated_size_stages(now);
    host.advance_pending_animated_size_stages(now + Duration::from_millis(16));
    for id in [one, two] {
        assert!(
            host.pending_animated_size_stage(id).is_none(),
            "every staged size leg landed"
        );
    }
}

/// A parked window's landing stays a whole-frame write (`ParkedLandingWriter`
/// forces `Full`), and a window in the pass's `excluded` set (drag-follow,
/// written through) never queues a leg.
#[test]
fn a_parked_landing_and_an_excluded_window_never_queue_a_size_leg() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();

    // `excluded`: the drag-follow set is written through instantly.
    let report = animated_report(id, from, to);
    host.register_staged_animated_writes(
        &report,
        Some(SpaceId(99)),
        true,
        &BTreeSet::from([id]),
        now,
    );
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "an excluded window is never staged"
    );

    // `ParkedLandingWriter`: both legs of the two-leg landing are whole-frame.
    world.borrow_mut().write_axes.clear();
    let inner = TestWriter(world.clone());
    let parked = BTreeSet::from([id]);
    let writer = crate::engine_host::ParkedLandingWriter {
        inner: &inner,
        parked: &parked,
        visible_frame: rect(0.0, 0.0, 1000.0, 800.0),
        offscreen_corner: spool_domain::OffscreenCorner::BottomRight,
    };
    writer
        .write(
            id,
            WriteIntent {
                frame: to,
                kind: WriteKind::Place {
                    transition: TransitionKind::Animated,
                    reach: Reach::Visible,
                    clamping: false,
                    pid: None,
                    interactive: false,
                    axes: WriteAxes::PositionOnly,
                },
            },
        )
        .expect("the parked landing lands");
    let axes = world.borrow().write_axes.clone();
    assert!(
        axes.iter().all(|(_, axes)| *axes == WriteAxes::Full),
        "the parked landing rewrites both legs as whole-frame writes: {axes:?}"
    );
    assert!(host.pending_animated_size_stage(id).is_none());
}

/// A newer write for the same window supersedes its pending leg, and a
/// single-axis animated write drops it instead of leaving it to land.
#[test]
fn a_new_write_supersedes_the_pending_leg() {
    let (mut host, _world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    assert!(host.pending_animated_size_stage(id).is_some());

    // A newer both-axes write replaces the leg's target.
    let newer_to = rect(500.0, 350.0, 700.0, 500.0);
    queue_two_axes(&mut host, id, to, newer_to, now);
    let pending = host
        .pending_animated_size_stage(id)
        .expect("the newer write re-queues");
    assert_eq!(pending.target_frame, newer_to, "the newest write wins");

    // A newer single-axis write owes no leg and drops the pending one.
    let instant = LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id: id,
            transition: spool_domain::FrameTransition {
                from: Some(newer_to),
                to: rect(600.0, 400.0, 700.0, 500.0),
                kind: TransitionKind::Animated,
            },
            status: spool_domain::LayoutWindowStatus::Written(
                spool_domain::LayoutWindowReason::TargetChanged,
            ),
        }],
        ..LayoutPassReport::default()
    };
    host.register_staged_animated_writes(&instant, Some(SpaceId(99)), false, &BTreeSet::new(), now);
    assert!(
        host.pending_animated_size_stage(id).is_none(),
        "a single-axis write leaves no leg behind"
    );
}

/// Starting a Slot Drag or a Split Handle drag drops the pending leg: the
/// gesture owns the frames.
#[test]
fn slot_and_split_handle_drag_starts_drop_the_pending_leg() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();

    // Slot Drag: a press on the focused Slot's handle arms it.
    let (mut host, world) = animated_host();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let handle = slot_drag_handle(&host);
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    queue_two_axes(&mut host, WindowId(1), from, to, now);
    assert!(host.pending_animated_size_stage(WindowId(1)).is_some());
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert!(host.slot_drag.is_some(), "the press arms a Slot Drag");
    assert!(
        host.pending_animated_size_stage(WindowId(1)).is_none(),
        "the Slot Drag start drops the pending leg"
    );

    // Split Handle drag: a press on a divider arms it through the same entry.
    let (mut host, _world) = animated_host();
    install_drag_tree(&mut host);
    let placements = host.current_split_handle_placements();
    let point = handle_center(placements.first().expect("the tree has a divider"));
    queue_two_axes(&mut host, WindowId(1), from, to, now);
    host.split_handle_drag.begin(
        host.spaces.current_space().expect("a current Space"),
        point,
        &placements,
    );
    // The `advance` gate never writes under a live drag, and the drag end
    // path re-evaluates every window through its release pass.
    host.advance_pending_animated_size_stages(now + Duration::from_secs(5));
    assert!(
        host.pending_animated_size_stage(WindowId(1)).is_none(),
        "a live Split Handle drag leaves no leg to write"
    );
}

/// A control action entered after the leg was queued drops it before it can
/// write: the action owns the window's next frame.
#[test]
fn entering_control_grace_after_the_queue_drops_the_leg() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    queue_two_axes(&mut host, id, from, to, now);
    world.borrow_mut().write_axes.clear();
    host.control_grace().insert(
        id,
        crate::engine_host::standins::PendingControlAction {
            action: spool_domain::StandInControlAction::Minimize,
            deadline: now + Duration::from_secs(2),
            fallback: None,
        },
    );
    host.advance_pending_animated_size_stages(now + ANIMATED_SIZE_STAGE_DEADLINE);
    assert_eq!(
        size_leg_writes(&world, id),
        0,
        "a window in control grace is never written by the size leg"
    );
    assert!(host.pending_animated_size_stage(id).is_none());
    assert!(
        host.desktop_diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "animated size stage cancelled"),
        "the dropped leg is visible in diagnostics"
    );
}

/// The Interactive entry (the Split Handle release) stages its size leg too,
/// marked `interactive` so the write keeps the interactive adapter path. A
/// Split Handle drag changes the slot ratios, so the release moves and resizes
/// both neighbours while the display bounds stay put.
#[test]
fn an_interactive_release_stages_its_size_leg_as_interactive() {
    let (mut host, world) = animated_host();
    let (one, two) = (WindowId(1), WindowId(2));
    install_slot_drag_tree(&mut host, &[one, two]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().write_axes.clear();

    // The drag's effect: the first slot's ratio changes, so both windows
    // change origin and size together once the release lands the new tree.
    assert_eq!(
        host.spaces.set_current_slot_ratio(0, 0.6),
        spool_domain::SlotProfileEditOutcome::Applied,
        "the drag's ratio edit applies"
    );
    let display = host.target_display().expect("a target display");
    let report = host.apply_interactive_layout_for(
        &display,
        spool_domain::PassOrigin::SplitHandleRelease,
        &BTreeSet::new(),
    );
    let staged = [one, two]
        .into_iter()
        .filter_map(|id| {
            host.pending_animated_size_stage(id)
                .map(|stage| (id, stage))
        })
        .collect::<Vec<_>>();
    let report = report.expect("the release runs a pass");
    assert!(
        report
            .window_results
            .iter()
            .any(|result| result.transition.kind == TransitionKind::Animated),
        "the release animates its changed windows: report={:?}",
        report.window_results
    );
    assert!(
        !staged.is_empty(),
        "the shrinking release owes size legs: report={:?} axes={:?}",
        report.window_results,
        world.borrow().write_axes
    );
    assert!(
        staged.iter().all(|(_, stage)| stage.interactive),
        "an interactive pass stages interactive legs"
    );
}
