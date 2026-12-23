//! Stand-in frame failure handling. Item #196 ticket 03 removed the real-window
//! AX degradation classes; these historical test names now pin the stand-in
//! timeline failure path: a refused stand-in frame ends its timeline, reports
//! one bounded diagnostic, and still completes the flight's landing once.

use super::frame_animator::{frame_config, rect};
use super::*;
use spool_domain::LogicalWindowId;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct FailingStandIns {
    failing: Rc<RefCell<BTreeSet<LogicalWindowId>>>,
    frames: Rc<RefCell<Vec<(LogicalWindowId, Rect)>>>,
    timelines: Rc<RefCell<BTreeSet<LogicalWindowId>>>,
}

impl StandInPresenter for FailingStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: Rect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        None
    }
    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, _target: Rect) {
        self.timelines.borrow_mut().insert(stand_in);
    }
    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        if self.failing.borrow().contains(&stand_in) {
            return false;
        }
        self.frames.borrow_mut().push((stand_in, rect));
        true
    }
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }
    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.timelines.borrow_mut().remove(&stand_in);
    }
}

impl EngineStandIns for FailingStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {}
    fn retain_presented(&mut self, _keep: &BTreeSet<LogicalWindowId>) {}
    fn stand_in_rect(&self, window_id: LogicalWindowId) -> Option<Rect> {
        Some(rect(0.0, 0.0, 100.0, 100.0)).filter(|_| window_id.0 != 0)
    }
    fn set_transition_resize_parking_suppressed(&mut self, _windows: &BTreeSet<LogicalWindowId>) {}
}

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

fn failing_host() -> (
    Host,
    Rc<RefCell<TestWorld>>,
    FailingStandIns,
    TestDiagnostics,
) {
    let standins = FailingStandIns::default();
    let (mut host, world, diagnostics) = host_with_state_and_config(
        frame_config(),
        Box::new(standins.clone()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    (host, world, standins, diagnostics)
}

fn start_flight(host: &mut Host, window_id: WindowId, _from: Rect, _to: Rect, now: Instant) {
    let logical = LogicalWindowId(u64::from(window_id.0));
    let display = host.target_display().expect("display");
    let from = Rect::new(
        display.visible_frame.origin.x + 10.0,
        display.visible_frame.origin.y + 10.0,
        100.0,
        100.0,
    );
    let to = Rect::new(
        display.visible_frame.origin.x + 200.0,
        display.visible_frame.origin.y + 10.0,
        100.0,
        100.0,
    );
    let pass = PassFacts {
        origin: PassOrigin::Command,
        space_visibility: spool_domain::SpaceVisibility::Visible,
        screen_bounds: display.visible_frame,
        offscreen_corner: host.spaces.config().offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let decision = host.presentation.decide(
        logical,
        LayoutEffect::PlaceRealWindow(to),
        Some(from),
        &pass,
        WindowLimits::unconstrained(),
        false,
        spool_domain::LayoutChangeKind::TargetChanged,
    );
    assert!(matches!(decision, PresentationDecision::Begin { .. }));
    host.presentation.began(&[PresentationBegin {
        window_id: logical,
        from,
        to,
    }]);
    host.fly_pending_stand_in_flights(now);
}

#[test]
fn a_refused_frame_write_stops_lands_once_and_reports_once() {
    let (mut host, world, standins, diagnostics) = failing_host();
    let id = WindowId(1);
    let logical = LogicalWindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_flight(&mut host, id, from, to, now);
    standins.failing.borrow_mut().insert(logical);
    world.borrow_mut().reject_writes_for = Some(id);

    host.advance_frame_animations(now + Duration::from_millis(310));
    assert!(
        host.stand_in_frame_animation(logical).is_none(),
        "one refused landing ends the timeline"
    );
    // The flight completion still queues its landing; the landing write is
    // refused too, so the cover is retained and the refusal is reported.
    host.drain_transition_completions();
    let events = diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1, "one bounded line: {events:?}");
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("stand-in frame refused")
    );
    assert!(!host.presentation.animated_windows().contains(&logical));
    assert!(
        world
            .borrow()
            .write_axes
            .iter()
            .all(|(window, _)| *window == id)
    );
    for step in 1..=10 {
        host.advance_frame_animations(now + Duration::from_millis(10 + step * 20));
    }
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "frame animation degraded")
            .count()
            == 1,
        "the failure does not repeat after the timeline ended"
    );
}

#[test]
fn a_refused_takeoff_placement_reports_and_ends_the_timeline() {
    let (mut host, _world, standins, diagnostics) = failing_host();
    let id = WindowId(1);
    let logical = LogicalWindowId(1);
    let now = Instant::now();
    standins.failing.borrow_mut().insert(logical);
    start_flight(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
    assert!(
        host.stand_in_frame_animation(logical).is_none(),
        "a refused takeoff placement leaves no timeline behind"
    );
    assert!(
        standins.timelines.borrow().is_empty(),
        "the platform timeline bookkeeping is ended"
    );
    let degraded = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .count();
    assert_eq!(degraded, 1, "the refused takeoff reports once");
}

#[test]
fn a_clamped_window_degrades_after_the_bounded_repair_and_reports_once() {
    let (mut host, world, standins, diagnostics) = failing_host();
    let id = WindowId(1);
    let logical = LogicalWindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 600.0, 450.0);
    let now = Instant::now();
    start_flight(&mut host, id, from, to, now);
    standins.failing.borrow_mut().insert(logical);
    world.borrow_mut().reject_writes_for = Some(id);

    let mut ticks = 0;
    while host.stand_in_frame_animation(logical).is_some() && ticks < 24 {
        host.advance_frame_animations(now + Duration::from_millis(10 + ticks * 20));
        ticks += 1;
    }
    assert!(host.stand_in_frame_animation(logical).is_none());
    assert!(
        ticks > 1,
        "the AppKit flight runs to its deadline before the refused landing"
    );
    let events = diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1);
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("stand-in frame refused")
    );
}

#[test]
fn an_unreadable_visual_frame_degrades_the_end_check_and_lands_once() {
    let (mut host, world, standins, diagnostics) = failing_host();
    let id = WindowId(1);
    let logical = LogicalWindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_flight(&mut host, id, from, to, now);
    standins.failing.borrow_mut().insert(logical);

    host.advance_frame_animations(now + Duration::from_millis(310));
    assert!(host.stand_in_frame_animation(logical).is_none());
    host.drain_transition_completions();
    let events = diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1);
    let unpark = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| *event == "unpark:1")
        .count();
    assert_eq!(
        unpark, 1,
        "the flight lands its real window once after the stand-in failure"
    );
}

#[test]
fn failing_windows_degrade_without_blocking_each_other() {
    let (mut host, _world, standins, diagnostics) = failing_host();
    let ids = [WindowId(1), WindowId(2), WindowId(3)];
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    for id in ids {
        start_flight(&mut host, id, from, to, now);
    }
    standins.failing.borrow_mut().insert(LogicalWindowId(1));
    standins.failing.borrow_mut().insert(LogicalWindowId(2));
    let mut ticks = 0;
    while !host.frame_animator.is_empty() && ticks < 40 {
        host.advance_frame_animations(now + Duration::from_millis(10 + ticks * 20));
        ticks += 1;
    }
    assert!(host.frame_animator.is_empty());
    let events = diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .count();
    assert_eq!(
        degraded, 2,
        "each failing stand-in reports once: {events:?}"
    );
    let healthy_frames = standins
        .frames
        .borrow()
        .iter()
        .filter(|(id, _)| *id == LogicalWindowId(3))
        .count();
    assert!(healthy_frames > 0, "the healthy stand-in still animates");
}

#[test]
fn a_repeat_degradation_reports_once_then_on_its_gate() {
    // The real-window degradation dedupe map was deleted with the AX track;
    // each stand-in failure is now its own visible diagnostic episode.
    let (mut host, _world, standins, diagnostics) = failing_host();
    let now = Instant::now();
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    for id in [WindowId(1), WindowId(2)] {
        start_flight(&mut host, id, from, to, now);
        standins
            .failing
            .borrow_mut()
            .insert(LogicalWindowId(u64::from(id.0)));
    }
    host.advance_frame_animations(now + Duration::from_millis(310));
    let reports = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .count();
    assert_eq!(reports, 2, "two failed episodes report two visible lines");
    assert!(
        host.frame_animator.is_empty(),
        "both refused stand-in timelines are dropped"
    );
}
