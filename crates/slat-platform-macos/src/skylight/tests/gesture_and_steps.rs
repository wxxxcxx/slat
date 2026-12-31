use super::super::gesture::{
    DockSwipeStep, LEFT_ARROW_KEYCODE, RIGHT_ARROW_KEYCODE, STRETCH_GROUP_GAP,
    STRETCH_STEP_INTERVAL, SWIPE_PHASE_BEGAN, SWIPE_PHASE_CHANGED, SWIPE_PHASE_ENDED,
    dock_swipe_steps, space_shortcut, stretch_pacing, stretch_step_count,
};
use super::super::iohid::{fixed_16_16, raw_iohid_payload};
use super::super::switch::{native_space_gesture_delta, readback_sleep};
use objc2_core_graphics::CGEventFlags;
use slat_platform_api::legacy::{
    DisplayId, DisplayInfo, Rect, SpaceId, SpaceInfo, SpaceStep, SpaceTarget, SpaceType,
    resolve_space_target,
};
use std::time::{Duration, Instant};

/// The readback's turn keeps its wall-clock budget off the main thread,
/// where there is no run loop to pump. On the main thread the turn runs
/// the run loop instead; servicing the tap there is only observable on a
/// real machine (待人工验收) and has no deterministic seam.
#[test]
fn off_the_main_thread_the_readback_turn_is_a_plain_sleep() {
    let started_at = Instant::now();
    readback_sleep(Duration::from_millis(25));
    assert!(started_at.elapsed() >= Duration::from_millis(25));
}

/// The neighbour `resolve_space_target` picks and the gesture step count
/// must describe the same move, including wrapping across the strip
/// boundary. macOS 27 reported `[1, 3987, 3794]` where 3794 is a
/// fullscreen Space.
#[test]
fn relative_space_target_and_gesture_delta_agree_on_the_reported_layout() {
    let order = [SpaceId(1), SpaceId(3987), SpaceId(3794)];
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        visible_frame: Rect::new(0.0, 25.0, 1920.0, 1055.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(3987),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(3794),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        current_space: Some(SpaceId(1)),
        name: "main".into(),
        is_active: true,
    };
    for (current, step, expected, expected_delta) in [
        (SpaceId(1), SpaceStep::Next, SpaceId(3987), 1),
        (SpaceId(3987), SpaceStep::Next, SpaceId(3794), 1),
        (SpaceId(3794), SpaceStep::Next, SpaceId(1), -2),
        (SpaceId(3794), SpaceStep::Prev, SpaceId(3987), -1),
        (SpaceId(3987), SpaceStep::Prev, SpaceId(1), -1),
        (SpaceId(1), SpaceStep::Prev, SpaceId(3794), 2),
    ] {
        let mut display = display.clone();
        display.current_space = Some(current);
        let resolved = resolve_space_target(
            &[display],
            &DisplayId("main".into()),
            &SpaceTarget::StepWrap(step),
        )
        .unwrap();
        assert_eq!(resolved.space, expected, "{step:?} from {current:?}");
        assert_eq!(
            native_space_gesture_delta(&order, current, resolved.space),
            Some(expected_delta),
            "delta for {step:?} from {current:?}"
        );
    }
}

#[test]
fn gesture_delta_follows_the_displays_own_space_order() {
    let spaces = [SpaceId(10), SpaceId(20), SpaceId(30), SpaceId(40)];
    assert_eq!(
        native_space_gesture_delta(&spaces, SpaceId(10), SpaceId(40)),
        Some(3)
    );
    assert_eq!(
        native_space_gesture_delta(&spaces, SpaceId(40), SpaceId(20)),
        Some(-2)
    );
    assert_eq!(
        native_space_gesture_delta(&spaces, SpaceId(20), SpaceId(20)),
        Some(0)
    );
}

/// Two displays interleave their Space IDs. The step count must come from
/// this display's own order, never from the numeric difference between IDs.
#[test]
fn gesture_delta_ignores_spaces_that_live_on_another_display() {
    let display_a = [SpaceId(1), SpaceId(3), SpaceId(5)];
    let display_b = [SpaceId(2), SpaceId(4), SpaceId(6)];
    assert_eq!(
        native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(5)),
        Some(2)
    );
    assert_eq!(
        native_space_gesture_delta(&display_b, SpaceId(4), SpaceId(2)),
        Some(-1)
    );
    assert_eq!(
        native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(6)),
        None,
        "a target that is not on this display has no gesture delta"
    );
    assert_eq!(
        native_space_gesture_delta(&display_a, SpaceId(4), SpaceId(1)),
        None,
        "an unreadable current Space has no gesture delta"
    );
}

#[test]
fn gesture_delta_is_zero_for_the_current_space() {
    let spaces = [SpaceId(7), SpaceId(8)];
    assert_eq!(
        native_space_gesture_delta(&spaces, SpaceId(8), SpaceId(8)),
        Some(0)
    );
}

/// `instant` is today's flat triplet, unchanged value by value. A
/// zero-duration `stretch` degrades to the same group without switching
/// modes; whether the Dock accepts it and where it lands are real-machine
/// facts only (`./scripts/real-machine-regression run --suite core --json`).
#[test]
fn instant_swipe_keeps_the_original_flat_triplet_and_zero_stretch_matches_it() {
    use slat_platform_api::legacy::SpaceSwitchAnimation;
    let forward = dock_swipe_steps(2, SpaceSwitchAnimation::Instant, 250);
    assert_eq!(forward.len(), 6);
    assert_eq!(
        forward.iter().map(|step| step.phase).collect::<Vec<_>>(),
        vec![
            SWIPE_PHASE_BEGAN,
            SWIPE_PHASE_CHANGED,
            SWIPE_PHASE_ENDED,
            SWIPE_PHASE_BEGAN,
            SWIPE_PHASE_CHANGED,
            SWIPE_PHASE_ENDED,
        ]
    );
    assert!(forward.iter().all(|step| step.progress == -0.1));
    assert_eq!(forward[0].velocity_x, 0.0);
    assert_eq!(forward[1].velocity_x, 0.0);
    assert_eq!(forward[2].velocity_x, -9999.0);

    let back = dock_swipe_steps(-1, SpaceSwitchAnimation::Instant, 250);
    assert_eq!(back.len(), 3);
    assert!(back.iter().all(|step| step.progress == 0.1));
    assert_eq!(back[2].velocity_x, 9999.0);

    // A stretch duration of zero is the same one-group event sequence.
    assert_eq!(
        dock_swipe_steps(2, SpaceSwitchAnimation::Stretch, 0),
        forward
    );
    assert!(dock_swipe_steps(0, SpaceSwitchAnimation::Instant, 250).is_empty());
    assert!(dock_swipe_steps(0, SpaceSwitchAnimation::Stretch, 250).is_empty());
}

/// Table-driven stretch curve: T/16 rounded to 8/16/25/0 ticks; each
/// group is began + N changing phases + ended, amplitude near 0.9, and the
/// direction flips with the sign of delta (natural scrolling on).
#[test]
fn stretch_swipe_steps_follow_the_measured_duration_and_direction() {
    use slat_platform_api::legacy::SpaceSwitchAnimation;
    for (duration_ms, expected_steps) in [(0, 0), (120, 8), (250, 16), (400, 25)] {
        assert_eq!(stretch_step_count(duration_ms), expected_steps);
        for (delta, direction) in [(2, -1.0), (-1, 1.0)] {
            let steps = dock_swipe_steps(delta, SpaceSwitchAnimation::Stretch, duration_ms);
            if duration_ms == 0 {
                assert_eq!(
                    steps,
                    dock_swipe_steps(delta, SpaceSwitchAnimation::Instant, 250)
                );
                continue;
            }
            let group_size = expected_steps + 2;
            assert_eq!(steps.len(), delta.unsigned_abs() * group_size);
            assert_eq!(steps[0].phase, SWIPE_PHASE_BEGAN);
            assert_eq!(steps[group_size - 1].phase, SWIPE_PHASE_ENDED);
            let changed = &steps[1..group_size - 1];
            assert_eq!(changed.len(), expected_steps);
            assert!(
                changed.iter().all(|step| step.phase == SWIPE_PHASE_CHANGED),
                "every middle event is a changed phase"
            );
            // `direction = -1` makes the signed progress decrease; the
            // magnitude must still grow monotonically every tick.
            let progresses = changed.iter().map(|step| step.progress).collect::<Vec<_>>();
            for pair in progresses.windows(2) {
                assert!(
                    pair[0].abs() < pair[1].abs(),
                    "progress magnitude must increase each tick"
                );
            }
            let final_progress = steps[group_size - 1].progress;
            assert!((final_progress - direction * 0.9).abs() < 1e-9);
            // The last changed tick is i = steps - 1; the ended phase uses
            // progress(steps), one cosine increment further along.
            assert!(progresses.last().unwrap().abs() < final_progress.abs());
            assert_eq!(steps[group_size - 1].velocity_x, direction * 9999.0);
            assert!(
                steps[..group_size - 1]
                    .iter()
                    .all(|step| step.velocity_x == 0.0)
            );
            assert!(
                progresses
                    .iter()
                    .all(|progress| progress.signum() == direction)
            );
            assert!(
                progresses
                    .iter()
                    .any(|progress| (progress.abs() - 0.1).abs() > 1e-6),
                "a constant 0.1 is not a stretch curve"
            );
        }
    }
}

/// The whole stretch switch runs inside one `T` window, so delta=2 costs
/// about `T + 30 ms` instead of `2T`. This pins the real-machine failure
/// where two full T-paced groups took 751–794 ms for T=250: the shared
/// deadline is what the prototype measured at 344 ms.
#[test]
fn stretch_paces_one_group_per_space_inside_a_single_duration_window() {
    use std::time::Duration;
    for duration_ms in [120u32, 250, 400] {
        let single = stretch_pacing(1, duration_ms);
        let double = stretch_pacing(2, duration_ms);
        let total = |delays: &[Duration]| delays.iter().copied().sum::<Duration>();
        // Group 1 spreads the whole duration across began + ticks + ended.
        assert_eq!(
            total(&single),
            Duration::from_millis(u64::from(duration_ms))
        );
        // Group 2 waits only the inter-group gap: its ticks are not paced
        // against a second duration window.
        assert_eq!(
            total(&double),
            Duration::from_millis(u64::from(duration_ms)) + STRETCH_GROUP_GAP
        );
        assert!(
            total(&double) < total(&single) * 3 / 2,
            "delta=2 must not multiply the duration: {double:?}"
        );
        assert_eq!(
            double.len(),
            single.len() * 2,
            "still one full sequence per Space"
        );
        // Every later group starts after the gap and then bursts: only its
        // first event waits, because the shared deadline already passed.
        let per_group = single.len();
        assert_eq!(double[per_group], STRETCH_GROUP_GAP);
        assert!(
            double[per_group + 1..]
                .iter()
                .all(|delay| *delay == Duration::ZERO),
            "the second group is not re-paced across another duration window"
        );
    }
}

/// delta=2, T=250 sends two complete 18-event groups, not one sequence
/// with double the steps or twice the duration. The 30 ms gap between
/// groups and the single shared pacing window are delivery conventions.
#[test]
fn stretch_delta_two_sends_two_full_groups_with_a_thirty_millisecond_gap() {
    use slat_platform_api::legacy::SpaceSwitchAnimation;
    let steps = dock_swipe_steps(2, SpaceSwitchAnimation::Stretch, 250);
    assert_eq!(
        steps.len(),
        36,
        "two groups of 16 changed ticks + began/ended"
    );
    assert_eq!(steps[17].phase, SWIPE_PHASE_ENDED);
    assert_eq!(steps[18].phase, SWIPE_PHASE_BEGAN);
    assert_eq!(steps[35].phase, SWIPE_PHASE_ENDED);
    for group in steps.chunks(18) {
        assert_eq!(group[0].progress, 0.0, "each group starts at 0");
        assert!((group[17].progress + 0.9).abs() < 1e-9);
        assert_eq!(group[17].velocity_x, -9999.0);
    }
    assert_eq!(STRETCH_STEP_INTERVAL, std::time::Duration::from_millis(16));
    assert_eq!(STRETCH_GROUP_GAP, std::time::Duration::from_millis(30));
}

/// The queue header, the fluid-touch gesture record and the `event_count`
/// for a phase without a velocity, at the exact measured offsets.
#[test]
fn raw_payload_matches_the_measured_layout_for_the_began_phase() {
    let step = DockSwipeStep {
        phase: SWIPE_PHASE_BEGAN,
        progress: -0.1,
        velocity_x: 0.0,
    };
    let payload = raw_iohid_payload(0x0102_0304_0506_0708, &step);
    assert_eq!(payload.len(), 68);
    assert_eq!(
        payload[..8],
        [8, 7, 6, 5, 4, 3, 2, 1],
        "timestamp is little-endian"
    );
    assert_eq!(le_u64(&payload, 8), 0, "sender_id");
    assert_eq!(le_u32(&payload, 16), 0, "options");
    assert_eq!(le_u32(&payload, 20), 0, "attribute_length");
    assert_eq!(le_u32(&payload, 24), 1, "event_count");
    assert_eq!(le_u32(&payload, 28), 40, "fluid-touch base.size");
    assert_eq!(le_u32(&payload, 32), 23, "fluid-touch base.type");
    assert_eq!(
        le_u32(&payload, 36),
        0x0100_0000,
        "the phase rides in the base options' high byte"
    );
    assert_eq!(le_i32(&payload, 44), 6553, "position_x 0.1");
    assert_eq!(le_i32(&payload, 48), 0, "position_y");
    assert_eq!(le_i32(&payload, 52), 0, "position_z");
    assert_eq!(le_u32(&payload, 56), 0, "swipe_mask");
    assert_eq!(le_u16(&payload, 60), 1, "gesture_motion horizontal");
    assert_eq!(le_u16(&payload, 62), 3, "gesture_flavor Dock primary");
    assert_eq!(le_i32(&payload, 64), -6553, "swipe_progress -0.1");
}

/// The ended phase appends the velocity record and reports two events; the
/// measured construction is 96 bytes there and 68 bytes otherwise.
#[test]
fn raw_payload_appends_the_velocity_record_on_the_ended_phase() {
    let step = DockSwipeStep {
        phase: SWIPE_PHASE_ENDED,
        progress: -0.1,
        velocity_x: -9999.0,
    };
    let payload = raw_iohid_payload(1, &step);
    assert_eq!(payload.len(), 96);
    assert_eq!(le_u32(&payload, 24), 2, "event_count");
    assert_eq!(le_u32(&payload, 36), 0x0400_0000, "phase 4 options");
    assert_eq!(le_u32(&payload, 68), 28, "velocity base.size");
    assert_eq!(le_u32(&payload, 72), 9, "velocity base.type");
    assert_eq!(le_u32(&payload, 76), 0, "velocity base.options");
    assert_eq!(payload[80..84], [1, 0, 0, 0], "velocity base.depth");
    assert_eq!(le_i32(&payload, 84), -655_294_464, "velocity_x -9999");
    assert_eq!(le_i32(&payload, 88), 0, "velocity_y");
    assert_eq!(le_i32(&payload, 92), 0, "velocity_z");
}

#[test]
fn fixed_16_16_preserves_the_sign_of_small_non_zero_values() {
    assert_eq!(fixed_16_16(0.1), 6553);
    assert_eq!(fixed_16_16(-0.1), -6553);
    assert_eq!(fixed_16_16(1.0), 65536);
    assert_eq!(fixed_16_16(-9999.0), -655_294_464);
    assert_eq!(fixed_16_16(0.0), 0);
    assert_eq!(fixed_16_16(1e-9), 1);
    assert_eq!(fixed_16_16(-1e-9), -1);
}

fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn le_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[test]
fn animated_transport_uses_control_fn_arrows() {
    let (forward, flags) = space_shortcut(2).unwrap();
    assert_eq!(forward, RIGHT_ARROW_KEYCODE);
    assert_eq!(forward, 0x7c);
    assert!(flags.contains(CGEventFlags::MaskControl));
    assert!(flags.contains(CGEventFlags::MaskSecondaryFn));
    assert_eq!(
        flags,
        CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
        "flags are set, never merged with the caller's modifiers"
    );
    let (back, back_flags) = space_shortcut(-1).unwrap();
    assert_eq!(back, LEFT_ARROW_KEYCODE);
    assert_eq!(back, 0x7b);
    assert_eq!(back_flags, flags);
    assert_eq!(space_shortcut(0), None);
}

/// The chord and the two swipe sequences are three distinct transports.
/// The real posts need Accessibility and a live WindowServer (ticket 04),
/// so this table pins their observable parameters: keycode/flags for the
/// default system chord, event curves for stretch and instant.
#[test]
fn each_transition_mode_selects_its_own_transport() {
    use slat_platform_api::legacy::SpaceSwitchAnimation;
    for (delta, keycode) in [
        (1, RIGHT_ARROW_KEYCODE),
        (-1, LEFT_ARROW_KEYCODE),
        (2, RIGHT_ARROW_KEYCODE),
    ] {
        let (chosen, flags) = space_shortcut(delta).unwrap();
        assert_eq!(chosen, keycode);
        assert_eq!(
            flags,
            CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
            "flags are set, never merged with the caller's modifiers"
        );
        let stretch = dock_swipe_steps(delta, SpaceSwitchAnimation::Stretch, 250);
        let instant = dock_swipe_steps(delta, SpaceSwitchAnimation::Instant, 250);
        assert_eq!(stretch.len(), delta.unsigned_abs() * 18);
        assert_eq!(instant.len(), delta.unsigned_abs() * 3);
        assert!(stretch.iter().any(|step| step.progress.abs() > 0.5));
        assert!(instant.iter().all(|step| step.progress.abs() == 0.1));
    }
    assert_eq!(space_shortcut(0), None);
}
