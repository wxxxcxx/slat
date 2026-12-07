//! An exchange where one leg is covered by a stand-in and the other leg is
//! a real window (Item #167 step 3).

use super::super::*;

/// Item #167 step 3: an exchange where one leg is covered by a stand-in and
/// the other leg is a real window moving directly. Both legs share `now` and
/// the spec, and each side holds its own per-frame write budget, so the
/// visible real window keeps animating during the cover's flight instead of
/// waiting for it to finish and then jumping to its target.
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
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    // An exchange: the covered leg's target is the real leg's current frame
    // and the real leg's target is the covered leg's.
    let covered = WindowId(1);
    let real = WindowId(2);
    let live: Vec<Rect> = desktop_state.borrow().windows[..2]
        .iter()
        .map(|window| window.frame.expect("the live frame"))
        .collect();
    let start = Instant::now();
    seed_stand_in_flight_at(
        &mut host,
        &writer,
        &mut standins,
        covered,
        live[0],
        live[1],
        start,
    );
    host.start_frame_animation(real, live[1], live[0], None, false, start);
    // The cover's timeline target is the presentation's own (the park-path
    // decision may adjust the handed target).
    let cover_target = standins.flights()[0].1;
    // Only the two legs' per-frame writes count from here on.
    writer.writes().borrow_mut().clear();

    let mut per_step_real_places: Vec<usize> = Vec::new();
    let mut previous_places = 0usize;
    let mut cover_end_step = None;
    let mut cover_endpoint_step = None;
    let mut real_endpoint_step = None;
    for step in 0..=170usize {
        let now = start + Duration::from_millis(step as u64 * 10);
        host.advance_frame_animations(now);
        let places = writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == real && write.kind.is_place())
            .count();
        per_step_real_places.push(places - previous_places);
        previous_places = places;
        if cover_endpoint_step.is_none()
            && standins
                .frames
                .borrow()
                .iter()
                .any(|(window_id, rect)| *window_id == covered && *rect == cover_target)
        {
            cover_endpoint_step = Some(step);
        }
        if real_endpoint_step.is_none()
            && writer
                .writes()
                .borrow()
                .iter()
                .any(|write| write.window_id == real && write.frame == Some(live[0]))
        {
            real_endpoint_step = Some(step);
        }
        host.drain_transition_completions();
        if cover_end_step.is_none() && host.stand_in_frame_animation(covered).is_none() {
            cover_end_step = Some(step);
        }
        if cover_end_step.is_some() && real_endpoint_step.is_some() {
            break;
        }
    }

    let cover_end_step = cover_end_step.expect("the stand-in leg ends");
    // The real window's writes up to and including the tick the cover ends
    // on: the whole flight plus the shared landing boundary.
    let real_places_during_flight: usize = per_step_real_places[..=cover_end_step].iter().sum();
    assert!(
        real_places_during_flight >= 3,
        "the real window keeps its own per-frame writes while the stand-in flies \
         (got {real_places_during_flight}, per step {per_step_real_places:?})"
    );
    let first_real_place = per_step_real_places[..=cover_end_step]
        .iter()
        .position(|places| *places > 0)
        .expect("the real window's first frame is written during the cover's flight");
    assert!(
        first_real_place < cover_end_step,
        "the real window's first frame lands before the stand-in leg ends \
         (first {first_real_place}, cover end {cover_end_step})"
    );
    let cover_frames = standins
        .frames
        .borrow()
        .iter()
        .filter(|(window_id, _)| *window_id == covered)
        .count();
    // The stand-in's own rule and budget are untouched, so it keeps the frame
    // count it had before the split (one write per due tick, 10 of them here).
    assert!(
        cover_frames >= 10,
        "the stand-in leg keeps its own per-frame writes (got {cover_frames})"
    );
    assert_eq!(
        (cover_endpoint_step, real_endpoint_step),
        (Some(cover_end_step), Some(cover_end_step)),
        "both legs write their endpoint on the same tick"
    );
    let landed = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|window| window.id() == real)
        .expect("window 2 exists")
        .frame
        .expect("the real frame is readable");
    assert_eq!(
        landed, live[0],
        "the real leg landed on the covered leg's slot"
    );
}
