//! The one read path for "which window is focused" on the window, layout and
//! presentation side, and the two facts its soundness rests on: the frame-order
//! consistency of the marker, the one deliberate difference from the accessor,
//! and the singleton the accessor reads with `single()`.
//!
//! `Windows::focused()` is the reader; the raw `FocusedMarker` is written in
//! `PostUpdate`, after these `Update`-side readers. Within one frame every reader
//! therefore observes the confirmed focus as of the end of the previous frame,
//! and a focus change made in a frame lands for all of them on the next frame.

use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use super::*;
use crate::ecs::FocusedMarker;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::params::Windows;
use crate::ecs::reconcile::WindowUnavailable;

/// One reading per reader per frame, in the order the two readers ran.
#[derive(Resource, Default)]
struct FocusReadings(Vec<Option<Entity>>);

fn record_focus_a(windows: Windows, mut readings: ResMut<FocusReadings>) {
    readings.0.push(windows.focused().map(|(_, entity)| entity));
}

fn record_focus_b(windows: Windows, mut readings: ResMut<FocusReadings>) {
    readings.0.push(windows.focused().map(|(_, entity)| entity));
}

fn confirmed(harness: &mut TestHarness) -> Option<Entity> {
    harness
        .world()
        .resource::<FocusCoordinator>()
        .snapshot()
        .confirmed_entity()
}

fn focus_read(harness: &mut TestHarness) -> Option<Entity> {
    harness
        .world()
        .run_system_once(|windows: Windows| windows.focused().map(|(_, entity)| entity))
        .unwrap()
}

/// Within one frame every reader observes the same focus — the confirmed focus as
/// of the end of the previous frame — and a change lands for all of them on the
/// next frame. The marker is written in `PostUpdate` while these readers run in
/// `Update`, so the change cannot be torn into the frame that makes it.
#[test]
fn every_reader_in_a_frame_sees_the_same_focus() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.world().init_resource::<FocusReadings>();
    harness
        .app
        .add_systems(Update, (record_focus_a, record_focus_b));
    harness.pump_frames(30);

    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    assert_eq!(
        confirmed(&mut harness),
        Some(first),
        "precondition: window 0 is the confirmed focus"
    );
    harness.world().resource_mut::<FocusReadings>().0.clear();

    harness.mock_state.focus_window(1);
    let mut seen = Vec::new();
    let mut confirmed_at_end = Vec::new();
    for _ in 0..4 {
        harness.pump_frames(1);
        let readings = std::mem::take(&mut harness.world().resource_mut::<FocusReadings>().0);
        assert_eq!(readings.len(), 2, "both readers must run each frame");
        assert_eq!(
            readings[0], readings[1],
            "two readers in one frame must observe the same focus"
        );
        seen.push(readings[0]);
        confirmed_at_end.push(confirmed(&mut harness));
    }

    let changed = confirmed_at_end
        .iter()
        .position(|confirmed| *confirmed == Some(second))
        .expect("the coordinator must confirm the new focus within the window");
    assert_eq!(
        seen[changed],
        Some(first),
        "the frame that changes focus must not tear the change into its readers"
    );
    assert_eq!(
        seen[changed + 1],
        Some(second),
        "the changed value appears for every reader on the next frame"
    );
}

/// The one deliberate difference between the marker and the accessor: a window
/// whose native surface is unavailable may still hold the marker — the focus
/// policy keeps a confirmed focus through a transient AX failure — while
/// `Windows::focused()` reports none. The filter must not be "fixed" to match.
#[test]
fn an_unavailable_window_keeps_the_marker_but_is_not_a_focus_read() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    let focused = find_window_entity(0, harness.world());
    assert!(
        harness.world().get::<FocusedMarker>(focused).is_some(),
        "precondition: the confirmed window holds the marker"
    );

    // The transient state between a lifecycle suspension and the coordinator's
    // own signal: the surface is gone, the coordinator still confirms the
    // window, and `project_confirmed_focus` marks it regardless of availability.
    harness
        .world()
        .entity_mut(focused)
        .insert(WindowUnavailable::suspended(
            None,
            false,
            None,
            Duration::ZERO,
        ));
    assert!(
        harness.world().get::<FocusedMarker>(focused).is_some(),
        "the marker may sit on an unavailable window"
    );
    assert_eq!(
        focus_read(&mut harness),
        None,
        "an unavailable window is not a focus read; do not delete the filter"
    );
}

/// `Windows::focused()` reads with `single()`, so two holders would silently read
/// as "no focus" for every reader. The singleton is executed each frame, not only
/// when the coordinator changes.
#[test]
fn a_stray_second_focused_marker_is_removed_so_focused_never_reads_none() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    assert_eq!(confirmed(&mut harness), Some(first));

    // A stray writer leaves the marker on a second window.
    harness.world().entity_mut(second).insert(FocusedMarker);
    harness.pump_frames(1);

    let marked = {
        let world = harness.world();
        let mut query = world.query_filtered::<Entity, With<FocusedMarker>>();
        query.iter(world).collect::<Vec<_>>()
    };
    assert_eq!(
        marked,
        vec![first],
        "only the confirmed window may keep the marker"
    );
    assert_eq!(
        focus_read(&mut harness),
        Some(first),
        "a second holder must not turn every focus read into `None`"
    );
}
