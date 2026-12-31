//! An exchange where both legs are carried by stand-in flights (Item #196
//! ticket 03 unified the discrete animation track).

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

const TICK: Duration = Duration::from_millis(10);
const MAX_TICKS: usize = 40;

/// Historical name kept: both exchange legs fly as stand-ins, the real
/// windows receive zero per-frame AX writes, and each lands once at the other's
/// slot.
#[test]
fn a_stand_in_leg_never_starves_the_real_windows_frames_in_an_exchange() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    let first = WindowId(1);
    let second = WindowId(2);
    let live: Vec<Rect> = desktop_state.borrow().windows[..2]
        .iter()
        .map(|window| window.frame.expect("the live frame"))
        .collect();
    let start = Instant::now();
    seed_stand_in_flight_at(
        &mut host,
        &writer,
        &mut standins,
        first,
        live[0],
        live[1],
        start,
    );
    seed_stand_in_flight_at(
        &mut host,
        &writer,
        &mut standins,
        second,
        live[1],
        live[0],
        start,
    );
    writer.writes().borrow_mut().clear();

    let mut real_places_during_flight = 0usize;
    let mut cover_end_step = None;
    for step in 0..=MAX_TICKS {
        let now = start + TICK * step as u32;
        host.advance_frame_animations(now);
        real_places_during_flight += writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.kind.is_place() && !write.kind.is_unpark())
            .count();
        host.drain_transition_completions();
        if cover_end_step.is_none()
            && host.presentation.is_idle()
            && host.active_stand_in_flight_windows().is_empty()
        {
            cover_end_step = Some(step);
            break;
        }
    }
    let cover_end_step = cover_end_step.expect("the flights end");
    assert_eq!(
        real_places_during_flight, 0,
        "no real-window per-frame Place writes during the flight"
    );
    assert!(cover_end_step > 1, "the stand-ins animated across ticks");
    for id in [first, second] {
        let frames = standins
            .inner
            .stand_in_frames
            .borrow()
            .iter()
            .filter(|(window, _)| *window == legacy_surface_to_logical(id))
            .count();
        let animations = standins
            .animations
            .borrow()
            .iter()
            .filter(|(window, _, _)| *window == id)
            .count();
        assert!(
            frames >= 1 && animations >= 1,
            "window {id:?} starts an AppKit animation and keeps its frame write: \
             frames={frames} animations={animations}"
        );
    }
    let landed_first = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|window| window.id() == first)
        .unwrap()
        .frame
        .expect("readable");
    let landed_second = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|window| window.id() == second)
        .unwrap()
        .frame
        .expect("readable");
    assert_eq!(landed_first, live[1], "first lands on the second's slot");
    assert_eq!(landed_second, live[0], "second lands on the first's slot");
    let _ = LogicalWindowId(1);
}
