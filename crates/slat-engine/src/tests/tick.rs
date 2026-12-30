//! Fake-time single tick scheduler tests.

use crate::{IDLE_FALLBACK_INTERVAL, TickInputs, next_loop_deadline, next_tick_deadline};
use std::time::{Duration, Instant};

fn base(now: Instant) -> TickInputs {
    TickInputs {
        now,
        engine_deadline: None,
        platform_deadline: None,
        host_deadline: None,
        dirty_frame_deadline: None,
    }
}

#[test]
fn converged_idle_sleeps_until_the_200ms_fallback() {
    let now = Instant::now();
    let next = next_tick_deadline(base(now));
    assert_eq!(next, now + IDLE_FALLBACK_INTERVAL);
    assert_eq!(IDLE_FALLBACK_INTERVAL, Duration::from_millis(200));
}

#[test]
fn the_earliest_of_engine_platform_host_and_dirty_deadlines_wins() {
    let now = Instant::now();
    let engine = now + Duration::from_millis(40);
    let platform = now + Duration::from_millis(30);
    let host = now + Duration::from_millis(20);
    let dirty = now + Duration::from_millis(10);
    let input = TickInputs {
        now,
        engine_deadline: Some(engine),
        platform_deadline: Some(platform),
        host_deadline: Some(host),
        dirty_frame_deadline: Some(dirty),
    };
    assert_eq!(next_tick_deadline(input), dirty);

    let input = TickInputs {
        dirty_frame_deadline: None,
        ..input
    };
    assert_eq!(next_tick_deadline(input), host);

    let input = TickInputs {
        host_deadline: None,
        ..input
    };
    assert_eq!(next_tick_deadline(input), platform);

    let input = TickInputs {
        platform_deadline: None,
        ..input
    };
    assert_eq!(next_tick_deadline(input), engine);
}

#[test]
fn deadlines_beyond_the_idle_fallback_do_not_delay_the_fallback_tick() {
    let now = Instant::now();
    let input = TickInputs {
        engine_deadline: Some(now + Duration::from_secs(5)),
        platform_deadline: Some(now + Duration::from_secs(5)),
        host_deadline: Some(now + Duration::from_secs(5)),
        dirty_frame_deadline: None,
        ..base(now)
    };
    assert_eq!(next_tick_deadline(input), now + IDLE_FALLBACK_INTERVAL);
}

#[test]
fn dirty_frames_keep_the_loop_hz_grid_without_catch_up_backlog() {
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert_eq!(
        next_loop_deadline(t0, t0 + Duration::from_millis(5), interval),
        t0 + interval
    );
    let overrun = t0 + Duration::from_millis(50);
    assert_eq!(next_loop_deadline(t0, overrun, interval), overrun);
}
