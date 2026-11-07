//! Present: interruptible, velocity-preserving animation of presented frames.
//!
//! [`WindowSpring`] holds each window's `(position, velocity)` privately and
//! advances it toward a target with a critically damped spring (damping ratio
//! one: no overshoot, no oscillation, the fastest non-oscillating convergence).
//! A target change only swaps the target, so a continuously retargeted window
//! keeps its speed instead of stopping and starting.
//!
//! The spring reads no `Config`: the caller passes `rate`, the `animation_speed`
//! envelope decay rate. This module knows nothing about layout semantics, native
//! state, commit suspension, or attempt budgets — those stay in the effects
//! layer.

use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::system::{Commands, Local, Query, Res};
use bevy::math::IRect;
use bevy::time::Time;
use std::collections::{HashMap, HashSet};
use tracing::{Level, instrument, trace};

use super::window_frame::{
    DesiredWindowFrame, PresentedWindowFrame, WindowFrameCommitSuspended, WindowFrameMotion,
    WindowFrameProjectionHold,
};
use super::workspace::WindowSpaceReassignmentPending;
use crate::config::Config;

/// Below this edge distance the spring is snapped to its exact target. It is
/// under half a point, so the rounded frame already equals the target and
/// settling changes nothing visible.
const SETTLE_POSITION: f64 = 0.5;

/// A critically damped spring over a frame's four edges.
///
/// The edges are `[min.x, min.y, max.x, max.y]`, matching the shape of the
/// existing frame interpolation: origin and size move as one frame, each edge
/// independently. `position` is kept as floats so repeated stepping does not
/// accumulate rounding error; the frame handed out is its rounding.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindowSpring {
    target: IRect,
    position: [f64; 4],
    velocity: [f64; 4],
}

impl WindowSpring {
    pub(crate) fn new(position: IRect, target: IRect) -> Self {
        Self {
            target,
            position: edges(position),
            velocity: [0.0; 4],
        }
    }

    /// Swaps the target, keeping position and velocity. That is what makes a
    /// retarget continuous instead of a stop-and-restart.
    pub(crate) fn retarget(&mut self, target: IRect) {
        if self.target != target {
            self.target = target;
        }
    }

    pub(crate) fn presented(&self) -> IRect {
        frame_from_edges(self.position)
    }

    /// The current per-edge speed, exposed so the velocity-preservation
    /// contract can be asserted.
    #[cfg(test)]
    pub(crate) fn velocity(&self) -> [f64; 4] {
        self.velocity
    }

    pub(crate) fn is_settled(&self) -> bool {
        edges(self.target)
            .iter()
            .zip(self.position)
            .all(|(&target, position)| (position - target).abs() < SETTLE_POSITION)
    }

    fn settle(&mut self) {
        self.position = edges(self.target);
        self.velocity = [0.0; 4];
    }

    /// Advances by `dt` at angular rate `rate` and returns this frame's position.
    ///
    /// Critically damped solution for `u = position - target`:
    /// `u(t) = (u₀ + (v₀ + ω·u₀)·t)·e^(−ω·t)`, and its derivative
    /// `u'(t) = e^(−ω·t)·(v₀ − ω·(v₀ + ω·u₀)·t)`.
    pub(crate) fn advance(&mut self, dt: f64, rate: f64) -> IRect {
        if self.is_settled() {
            self.settle();
            return self.presented();
        }
        // A zero, negative, or non-finite rate means "no animation".
        if !rate.is_finite() || rate <= 0.0 {
            self.settle();
            return self.presented();
        }
        if !dt.is_finite() || dt <= 0.0 {
            return self.presented();
        }
        let omega = rate;
        let decay = (-omega * dt).exp();
        let target = edges(self.target);
        for (index, target_edge) in target.iter().enumerate() {
            let u0 = self.position[index] - target_edge;
            let v0 = self.velocity[index];
            let u = (u0 + (v0 + omega * u0) * dt) * decay;
            let v = decay * (v0 - omega * (v0 + omega * u0) * dt);
            self.position[index] = target_edge + u;
            self.velocity[index] = v;
        }
        if self.is_settled() {
            self.settle();
        }
        self.presented()
    }
}

fn edges(frame: IRect) -> [f64; 4] {
    [
        f64::from(frame.min.x),
        f64::from(frame.min.y),
        f64::from(frame.max.x),
        f64::from(frame.max.y),
    ]
}

fn frame_from_edges(edges: [f64; 4]) -> IRect {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "edges are rounded to whole points; the value is a screen coordinate"
    )]
    IRect::new(
        edges[0].round() as i32,
        edges[1].round() as i32,
        edges[2].round() as i32,
        edges[3].round() as i32,
    )
}

type AnimatedWindowFrames<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
    ),
    (
        With<WindowFrameMotion>,
        Without<WindowFrameCommitSuspended>,
        Without<WindowFrameProjectionHold>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

/// Advances every moving window's presented frame one step.
///
/// A target change made this frame is consumed by this frame's own delta — there
/// is no birth-frame zero-delta rule. An externally written presented frame (a
/// rebase on native readback, a corrected commit) restarts the spring from
/// there, because the spring's own position no longer describes what is on
/// screen.
#[instrument(level = Level::TRACE, skip_all)]
pub(crate) fn present_window_frames(
    mut windows: AnimatedWindowFrames,
    time: Res<Time>,
    config: Res<Config>,
    mut springs: Local<HashMap<Entity, WindowSpring>>,
    mut commands: Commands,
) {
    let rate = config.animation_speed();
    let delta = time.delta_secs_f64();
    let mut live = HashSet::new();
    for (entity, desired, mut presented) in &mut windows {
        live.insert(entity);
        let spring = springs
            .entry(entity)
            .or_insert_with(|| WindowSpring::new(presented.0, desired.0));
        if spring.presented() != presented.0 {
            *spring = WindowSpring::new(presented.0, desired.0);
        }
        spring.retarget(desired.0);
        let next = spring.advance(delta, rate);
        trace!(?entity, current = ?presented.0, target = ?desired.0, ?next, "presenting window frame");
        if presented.0 != next {
            presented.0 = next;
        }
        if spring.is_settled()
            && let Ok(mut entity_commands) = commands.get_entity(entity)
        {
            entity_commands.try_remove::<WindowFrameMotion>();
        }
    }
    springs.retain(|entity, _| live.contains(entity));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(min_x: i32, min_y: i32, width: i32, height: i32) -> IRect {
        IRect::from_corners(
            bevy::math::IVec2::new(min_x, min_y),
            bevy::math::IVec2::new(min_x + width, min_y + height),
        )
    }

    /// The change frame moves: a target set on this frame is consumed by this
    /// frame's own delta, never by a zero-delta birth tick.
    #[test]
    fn a_target_change_starts_moving_on_its_own_frame() {
        let start = frame(0, 0, 600, 400);
        let target = frame(300, 0, 600, 400);
        let mut spring = WindowSpring::new(start, target);
        let first = spring.advance(1.0 / 60.0, 8.0);
        assert_ne!(first, start, "the spring must not spend a frame at rest");
        assert_ne!(first, target, "the spring must not teleport");
    }

    /// Retargeting mid-flight keeps the speed: the velocity vector is unchanged
    /// by the swap, so a continuously retargeted window never stalls.
    #[test]
    fn retargeting_mid_flight_preserves_velocity() {
        let start = frame(0, 0, 600, 400);
        let mut spring = WindowSpring::new(start, frame(1000, 0, 600, 400));
        for _ in 0..5 {
            spring.advance(1.0 / 60.0, 8.0);
        }
        let velocity_before = spring.velocity();
        let position_before = spring.presented();
        assert!(
            velocity_before[0] > 1.0,
            "the fixture must be moving, got {velocity_before:?}"
        );

        spring.retarget(frame(2000, 0, 600, 400));

        assert_eq!(
            spring.presented(),
            position_before,
            "position is continuous"
        );
        let velocity_after = spring.velocity();
        for (before, after) in velocity_before.iter().zip(velocity_after) {
            assert!(
                (before - after).abs() < f64::EPSILON,
                "velocity is continuous across a retarget: {velocity_before:?} -> {velocity_after:?}"
            );
        }
    }

    /// A retarget keeps enough momentum that the very next step continues in the
    /// same direction at the same speed; a velocity-zeroing retarget would
    /// restart from rest.
    #[test]
    fn the_step_after_a_retarget_continues_at_the_old_speed() {
        let start = frame(0, 0, 600, 400);
        let mut spring = WindowSpring::new(start, frame(1000, 0, 600, 400));
        let dt = 1.0 / 240.0;
        for _ in 0..5 {
            spring.advance(dt, 8.0);
        }
        let speed = spring.velocity()[0].abs();
        let before = spring.presented();

        spring.retarget(frame(1500, 0, 600, 400));
        let after = spring.advance(dt, 8.0);

        let travelled = f64::from((after.min.x - before.min.x).abs());
        assert!(
            travelled > 0.6 * speed * dt,
            "the first step after a retarget must continue the motion, travelled {travelled} at speed {speed}"
        );
    }

    /// Equal targets are not a change and must not disturb the spring.
    #[test]
    fn an_equal_target_does_not_restart_the_spring() {
        let start = frame(0, 0, 600, 400);
        let mut spring = WindowSpring::new(start, frame(600, 0, 600, 400));
        let midway = spring.advance(0.1, 5.0);
        spring.retarget(frame(600, 0, 600, 400));
        assert_eq!(spring.presented(), midway);
        assert_eq!(spring.advance(0.0, 5.0), midway);
    }

    /// The spring converges on the exact target and settles to zero speed.
    #[test]
    fn the_spring_converges_on_the_exact_target() {
        let start = frame(0, 0, 600, 400);
        let target = frame(0, 0, 900, 400);
        let mut spring = WindowSpring::new(start, target);
        for _ in 0..600 {
            spring.advance(1.0 / 60.0, 8.0);
            if spring.is_settled() {
                break;
            }
        }
        assert_eq!(spring.presented(), target);
        assert!(
            spring
                .velocity()
                .iter()
                .all(|velocity| velocity.abs() < f64::EPSILON),
            "a settled spring has no velocity, got {:?}",
            spring.velocity()
        );
    }

    /// A disabled or invalid rate snaps instead of animating.
    #[test]
    fn a_disabled_rate_snaps_to_the_target() {
        for rate in [0.0, -1.0, f64::NAN] {
            let mut spring = WindowSpring::new(frame(0, 0, 600, 400), frame(300, 0, 600, 400));
            assert_eq!(spring.advance(0.016, rate), frame(300, 0, 600, 400));
            assert!(spring.is_settled());
        }
    }

    /// Translating a window keeps its size exactly: min and max move by the same
    /// amount, so both edges land together.
    #[test]
    fn a_translation_preserves_the_size() {
        let start = frame(0, 0, 600, 400);
        let target = frame(500, 250, 600, 400);
        let mut spring = WindowSpring::new(start, target);
        for _ in 0..60 {
            let step = spring.advance(1.0 / 60.0, 8.0);
            assert_eq!(step.width(), 600, "size drifted at {step:?}");
            assert_eq!(step.height(), 400, "size drifted at {step:?}");
        }
    }

    /// A snapping change lands on its target without ever entering the spring.
    ///
    /// A swipe moves the strip and marks every change `snap`; after one frame the
    /// window presents exactly the target with no motion marker left, which at
    /// this distance and rate is only possible by landing instead of animating.
    #[test]
    fn a_snapping_change_does_not_enter_the_spring() {
        use crate::config::MainOptions;
        use crate::events::Event;
        use crate::tests::{TestHarness, find_window_entity};

        let config: Config = (
            MainOptions {
                animation_speed: Some(8.0),
                swipe_gesture_fingers: Some(3),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = TestHarness::new().with_config(config).with_windows(2);
        harness.pump_frames(30);
        let entity = find_window_entity(0, harness.world());

        harness.world().write_message(Event::Swipe {
            delta: 0.3,
            fingers: 3,
        });
        harness.pump_frames(1);

        let desired = harness
            .world()
            .get::<DesiredWindowFrame>(entity)
            .expect("desired frame")
            .0;
        let presented = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        assert_eq!(
            presented, desired,
            "a swipe must land on the target instead of animating toward it"
        );
        assert!(
            harness.world().get::<WindowFrameMotion>(entity).is_none(),
            "a snapping change must not leave a motion marker"
        );
    }
}
