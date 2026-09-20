//! Declarative window-frame pipeline.
//!
//! Layout and commands write [`DesiredWindowFrame`]. Animation derives
//! [`PresentedWindowFrame`], the only frame committed to macOS. AX/WindowServer
//! reads update `ObservedWindowFrame` separately, so an optimistic write can
//! never masquerade as physical truth.

use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::system::{Commands, Local, Query, Res};
use bevy::math::{IRect, IVec2};
use bevy::time::Time;
use std::collections::{HashMap, HashSet};
use tracing::{Level, debug, instrument, trace};

use super::workspace::WindowSpaceReassignmentPending;
use super::{Bounds, Position, RepositionMarker, ResizeMarker, Window};
use crate::config::Config;

const ANIMATE_SNAP_THRESHOLD: i64 = 5;
const MAX_FRAME_ANIMATION_SECONDS: f64 = 1.0;

/// Pure presentation transition. Native observations and attempt budgets have
/// separate owners; reaching this target never claims that macOS accepted it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameTransition {
    target: IRect,
    presented: IRect,
    origin: IRect,
    elapsed: f64,
}

impl FrameTransition {
    fn new(presented: IRect, target: IRect) -> Self {
        Self {
            target,
            presented,
            origin: presented,
            elapsed: 0.0,
        }
    }

    fn retarget(&mut self, target: IRect) {
        if self.target != target {
            self.origin = self.presented;
            self.target = target;
            self.elapsed = 0.0;
        }
    }

    fn advance(&mut self, delta: f64, rate: f64) -> IRect {
        if delta.is_finite() && delta > 0.0 {
            self.elapsed += delta;
        }
        if !rate.is_finite() || rate <= 0.0 || self.elapsed >= MAX_FRAME_ANIMATION_SECONDS {
            return self.snap_to_target();
        }
        // Sample from the origin using accumulated time, rather than rounding
        // each increment back into the next frame. Small steps cannot stall.
        let next = interpolate_frame(
            self.origin,
            self.target,
            ease_out_factor(rate, self.elapsed),
        );
        self.presented = if frame_is_close(next, self.target) {
            self.target
        } else {
            next
        };
        self.presented
    }

    fn snap_to_target(&mut self) -> IRect {
        self.presented = self.target;
        self.presented
    }

    fn is_finished(&self) -> bool {
        self.presented == self.target
    }
}

/// The final frame derived from Spool's current layout state.
///
/// This is analogous to a rendered value in a React-style architecture: it is
/// replaced whenever state changes and is never overwritten by animation or a
/// speculative macOS write.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesiredWindowFrame(pub IRect);

/// The frame currently being presented by the animation/effects layer.
///
/// This is the sole geometry projection allowed to drive macOS writes during
/// normal operation.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentedWindowFrame(pub IRect);

/// Marks a window whose presentation has not yet converged to its desired
/// frame.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug, Default)]
pub struct WindowFrameMotion;

/// An audit request, revalidated against current intent at commit time.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug)]
pub(crate) struct WindowFrameCorrection(pub IRect);

/// Prepared initialization geometry; success, not enqueueing, completes defaults.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug)]
pub(crate) struct DefaultWindowFrame {
    pub(crate) target: IRect,
    pub(crate) incarnation: crate::platform::WindowIncarnation,
}

/// Coalesced pointer intent. Only confirmed commit readback enters settling.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug)]
pub(crate) struct InteractiveWindowFrame {
    pub(crate) target: IRect,
    pub(crate) start: IRect,
    pub(crate) incarnation: crate::platform::WindowIncarnation,
}

/// One physical attempt owned by a pending display transfer. Membership,
/// rather than AX success, decides when the source layout can be released.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug)]
pub(crate) struct DisplayTransferFrame {
    pub(crate) target: IRect,
    pub(crate) viewport: IRect,
    pub(crate) source_space_id: crate::platform::WorkspaceId,
    pub(crate) target_space_id: crate::platform::WorkspaceId,
    pub(crate) display_id: u32,
    pub(crate) incarnation: crate::platform::WindowIncarnation,
    pub(crate) tiled: bool,
}

#[derive(bevy::ecs::component::Component, Clone, Copy, Debug)]
pub(crate) struct DisplayTransferReadback {
    pub(crate) frame: IRect,
    pub(crate) incarnation: crate::platform::WindowIncarnation,
    pub(crate) tiled: bool,
}

/// Suspends frame-by-frame commits after an AX failure or constrained correction.
///
/// The declarative desired frame remains intact; the central reconciler owns
/// bounded retry admission; the presentation committer executes the retries.
/// A genuinely new desired frame clears this suspension and
/// starts a fresh presentation attempt.
/// New pointer input also gets one attempt; failed input is never replayed.
#[derive(bevy::ecs::component::Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFrameCommitSuspended {
    desired: IRect,
}

impl WindowFrameCommitSuspended {
    pub(crate) fn new(desired: IRect) -> Self {
        Self { desired }
    }
}

type WindowFrameRequests<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Position,
        &'static mut Bounds,
        Option<&'static DesiredWindowFrame>,
        Option<&'static PresentedWindowFrame>,
        Option<&'static RepositionMarker>,
        Option<&'static ResizeMarker>,
    ),
    (With<Window>, Without<WindowSpaceReassignmentPending>),
>;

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
        Without<WindowSpaceReassignmentPending>,
    ),
>;

type SuspendedWindowFrames<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
        &'static WindowFrameCommitSuspended,
        Option<&'static super::ObservedWindowFrame>,
    ),
>;

pub(crate) fn checked_window_frame(origin: IVec2, size: IVec2) -> Option<IRect> {
    if size.x <= 0 || size.y <= 0 {
        return None;
    }
    let max = IVec2::new(origin.x.checked_add(size.x)?, origin.y.checked_add(size.y)?);
    Some(IRect::from_corners(origin, max))
}

pub(crate) fn checked_frame_size(frame: IRect) -> Option<IVec2> {
    let size = IVec2::new(
        frame.max.x.checked_sub(frame.min.x)?,
        frame.max.y.checked_sub(frame.min.y)?,
    );
    (size.x > 0 && size.y > 0).then_some(size)
}

/// Re-enables projection only when layout state produces a new desired frame.
pub(crate) fn resume_suspended_window_frame_commits(
    mut windows: SuspendedWindowFrames,
    mut commands: Commands,
) {
    for (entity, desired, mut presented, suspended, observed) in &mut windows {
        if desired.0 == suspended.desired {
            continue;
        }
        // A previous write may have partially succeeded. Rebase a new
        // presentation on readback; without it, submit the endpoint directly.
        let origin = observed.map_or(desired.0, |observed| observed.0);
        if presented.0 != origin {
            presented.0 = origin;
        }
        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<WindowFrameCommitSuspended>();
            if presented.0 != desired.0 {
                entity_commands.try_insert(WindowFrameMotion);
            }
        }
    }
}

/// Adapts legacy movement/resize commands into declarative layout state.
///
/// `LayoutStrip` still uses `Position`/`Bounds` internally while the migration
/// is in progress. The request becomes an immediate desired frame; when it
/// also changes tiled layout inputs, the following layout pass may replace
/// that target with the fully derived frame.
#[instrument(level = Level::TRACE, skip_all)]
pub(crate) fn apply_window_frame_requests(
    mut windows: WindowFrameRequests,
    mut commands: Commands,
) {
    for (entity, mut position, mut bounds, desired, presented, reposition, resize) in &mut windows {
        if reposition.is_none() && resize.is_none() {
            continue;
        }

        let origin = reposition.map_or(position.0, |request| request.0);
        let size = resize.map_or(bounds.0, |request| request.0);
        let Some(target) = checked_window_frame(origin, size) else {
            debug!(
                ?entity,
                ?origin,
                ?size,
                "ignoring an unrepresentable window frame"
            );
            if let Ok(mut entity_commands) = commands.get_entity(entity) {
                entity_commands.remove::<(RepositionMarker, ResizeMarker)>();
            }
            continue;
        };
        if position.0 != origin {
            position.0 = origin;
        }
        if bounds.0 != size {
            bounds.0 = size;
        }

        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.remove::<(RepositionMarker, ResizeMarker)>();
            if desired.is_none_or(|desired| desired.0 != target) {
                entity_commands.try_insert(DesiredWindowFrame(target));
            }
            if presented.is_none() {
                entity_commands.try_insert(PresentedWindowFrame(target));
            } else if presented.is_some_and(|presented| presented.0 != target) {
                entity_commands.try_insert(WindowFrameMotion);
            }
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to [0, 1], so only sub-pixel precision is discarded"
)]
fn ease_out_factor(rate: f64, delta: f64) -> f32 {
    (1.0 - (-rate * delta).exp()).clamp(0.0, 1.0) as f32
}

fn interpolate_vector(current: IVec2, target: IVec2, factor: f32) -> IVec2 {
    current
        .as_vec2()
        .lerp(target.as_vec2(), factor)
        .round()
        .as_ivec2()
}

pub(crate) fn interpolate_frame(current: IRect, target: IRect, factor: f32) -> IRect {
    IRect::from_corners(
        interpolate_vector(current.min, target.min, factor),
        interpolate_vector(current.max, target.max, factor),
    )
}

fn frame_is_close(left: IRect, right: IRect) -> bool {
    [left.min.x, left.min.y, left.max.x, left.max.y]
        .into_iter()
        .zip([right.min.x, right.min.y, right.max.x, right.max.y])
        .all(|(left, right)| (i64::from(left) - i64::from(right)).abs() <= ANIMATE_SNAP_THRESHOLD)
}

/// Derives presentation while keeping target change detection independent.
#[instrument(level = Level::TRACE, skip_all)]
#[allow(
    clippy::too_many_arguments,
    reason = "independent ECS inputs gate presentation before advancing it"
)]
pub(crate) fn animate_presented_window_frames(
    mut windows: AnimatedWindowFrames,
    time: Res<Time>,
    config: Res<Config>,
    strips: Query<&super::layout::LayoutStrip>,
    participants: super::params::LayoutParticipants,
    mut sync: bevy::ecs::system::ResMut<super::reconcile::WindowStateSync>,
    mut transitions: Local<HashMap<Entity, FrameTransition>>,
    mut commands: Commands,
) {
    let mut live = HashSet::new();
    for (entity, desired, mut presented) in &mut windows {
        if strips.iter().any(|strip| {
            strip.contains(entity)
                && (strip.projection_is_blocked() || participants.height_blocked(strip))
        }) {
            sync.finish_frame_attempt(entity, desired.0, false);
            commands
                .entity(entity)
                .remove::<WindowFrameMotion>()
                .insert(WindowFrameCommitSuspended::new(desired.0));
            continue;
        }
        live.insert(entity);
        // A transition created or rebased during this tick did not exist for any
        // of the interval this tick's delta measures — that time belonged to the
        // previous target. Crediting it lets one long stall (an AX write timeout,
        // a Space animation, a suspended process) consume the whole ease-out, so
        // the first step lands on the target and the window appears to jump. A
        // fresh or rebased transition therefore samples zero and moves on the
        // next tick. An ongoing transition — including an in-place retarget that
        // rebases itself on the current presentation — consumes its own delta, so
        // sustained changes stay progressive.
        let mut fresh = false;
        let transition = transitions.entry(entity).or_insert_with(|| {
            fresh = true;
            FrameTransition::new(presented.0, desired.0)
        });
        if transition.presented != presented.0 {
            *transition = FrameTransition::new(presented.0, desired.0);
            fresh = true;
        }
        transition.retarget(desired.0);
        let delta = if fresh { 0.0 } else { time.delta_secs_f64() };
        let next = transition.advance(delta, config.animation_speed());
        trace!(?entity, current = ?presented.0, target = ?desired.0, ?next, "presenting window frame");
        if presented.0 != next {
            presented.0 = next;
        }
        if transition.is_finished()
            && let Ok(mut entity_commands) = commands.get_entity(entity)
        {
            entity_commands.try_remove::<WindowFrameMotion>();
        }
    }
    transitions.retain(|entity, _| live.contains(entity));
}

/// Updates the desired frame and schedules presentation convergence.
pub(crate) fn set_desired_frame(
    entity: Entity,
    frame: IRect,
    snap: bool,
    desired: Option<&mut DesiredWindowFrame>,
    presented: Option<&mut PresentedWindowFrame>,
    commands: &mut Commands,
) {
    let presented_matches = presented.as_ref().is_some_and(|value| value.0 == frame);
    if let Some(desired) = desired {
        if desired.0 != frame {
            desired.0 = frame;
        }
    } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_insert(DesiredWindowFrame(frame));
    }

    if snap {
        if let Some(presented) = presented {
            if presented.0 != frame {
                presented.0 = frame;
            }
        } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_insert(PresentedWindowFrame(frame));
        }
        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<WindowFrameMotion>();
        }
    } else if !presented_matches && let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_insert(WindowFrameMotion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::WorkspaceId;

    #[test]
    fn interpolation_moves_origin_and_size_as_one_frame() {
        let current = IRect::new(0, 20, 400, 300);
        let target = IRect::new(100, 40, 800, 600);

        assert_eq!(
            interpolate_frame(current, target, 0.5),
            IRect::new(50, 30, 600, 450)
        );
    }
    #[test]
    fn transition_is_bounded_even_when_integer_steps_would_stall() {
        let start = IRect::new(0, 0, 600, 400);
        let end = IRect::new(0, 0, 900, 400);
        for rate in [0.001, 0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut transition = FrameTransition::new(start, end);
            for _ in 0..101 {
                transition.advance(0.01, rate);
            }
            assert_eq!(transition.presented, end);
            assert!(transition.is_finished());
        }
    }

    #[test]
    fn retarget_preserves_presentation_and_equal_targets_do_not_restart() {
        let mut transition =
            FrameTransition::new(IRect::new(0, 0, 600, 400), IRect::new(0, 0, 900, 400));
        let midway = transition.advance(0.1, 5.0);
        transition.retarget(IRect::new(0, 0, 1200, 400));
        assert_eq!(transition.presented, midway);
        assert_eq!(transition.advance(0.0, 5.0), midway);
        for _ in 0..101 {
            transition.retarget(IRect::new(0, 0, 1200, 400));
            transition.advance(0.01, 0.001);
        }
        assert!(transition.is_finished());
    }
    #[test]
    fn native_animation_frames_share_one_attempt_and_finish_at_exact_target() {
        use crate::ecs::reconcile::WindowStateSync;
        use bevy::ecs::schedule::{IntoScheduleConfigs, Schedule};
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(15);
        let entity = crate::tests::find_window_entity(0, harness.world());
        let start = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .unwrap()
            .0;
        let target = IRect::from_corners(start.min, start.max + IVec2::new(300, 0));
        harness
            .world()
            .entity_mut(entity)
            .insert((DesiredWindowFrame(target), WindowFrameMotion));
        let writes = harness.mock_state.frame_write_attempts(0);
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                animate_presented_window_frames,
                crate::ecs::systems::commit_window_frame,
            )
                .chain(),
        );
        for _ in 0..70 {
            harness
                .world()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(harness.world());
        }
        assert_eq!(harness.mock_state.actual_window_frame(0), Some(target));
        assert!(harness.mock_state.frame_write_attempts(0) > writes + 3);
        let progress = harness
            .world()
            .resource::<WindowStateSync>()
            .frame_progress(entity)
            .unwrap();
        assert_eq!(progress.attempts, 1);
        assert!(progress.confirmed);
        assert!(harness.world().get::<WindowFrameMotion>(entity).is_none());
    }

    #[test]
    fn failed_native_animation_stops_and_correction_goes_directly_to_endpoint() {
        use crate::ecs::reconcile::WindowStateSync;
        use bevy::ecs::schedule::{IntoScheduleConfigs, Schedule};
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(15);
        let entity = crate::tests::find_window_entity(0, harness.world());
        let start = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .unwrap()
            .0;
        let target = IRect::from_corners(start.min, start.max + IVec2::new(300, 0));
        harness
            .world()
            .entity_mut(entity)
            .insert((DesiredWindowFrame(target), WindowFrameMotion));
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                animate_presented_window_frames,
                crate::ecs::systems::commit_window_frame,
            )
                .chain(),
        );
        harness.mock_state.reject_frame_writes(0, true);
        let writes = harness.mock_state.frame_write_attempts(0);
        for _ in 0..10 {
            harness
                .world()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            schedule.run(harness.world());
        }
        assert_eq!(harness.mock_state.frame_write_attempts(0), writes + 1);
        assert_eq!(
            harness
                .world()
                .resource::<WindowStateSync>()
                .frame_progress(entity)
                .unwrap()
                .attempts,
            1
        );
        assert!(harness.world().get::<WindowFrameMotion>(entity).is_none());
        harness.mock_state.reject_frame_writes(0, false);
        harness
            .world()
            .entity_mut(entity)
            .insert(WindowFrameCorrection(target));
        schedule.run(harness.world());
        assert_eq!(harness.mock_state.actual_window_frame(0), Some(target));
        assert_eq!(harness.mock_state.frame_write_attempts(0), writes + 2);
        assert_eq!(
            harness
                .world()
                .resource::<WindowStateSync>()
                .frame_progress(entity)
                .unwrap()
                .attempts,
            2
        );
    }
    #[test]
    fn a_new_blocked_intent_cancels_old_animation_and_cannot_confirm_old_target() {
        use crate::ecs::layout::{LayoutStrip, WidthConstraint, WidthIntent};
        use crate::ecs::reconcile::WindowStateSync;
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(15);
        let entity = crate::tests::find_window_entity(0, harness.world());
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(entity))
                .unwrap();
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::Absolute(600.0))
                .unwrap();
        }
        harness.pump_frames(1);
        let old_target = harness.world().get::<DesiredWindowFrame>(entity).unwrap().0;
        assert!(harness.world().get::<WindowFrameMotion>(entity).is_some());
        let writes = harness.mock_state.frame_write_attempts(0);
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(entity))
                .unwrap();
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::Absolute(900.0))
                .unwrap();
            strip
                .set_column_constraints(id, vec![WidthConstraint::Unsupported])
                .unwrap();
            assert!(strip.projection_is_blocked());
        }
        harness.pump_frames(20);
        assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
        assert!(harness.world().get::<WindowFrameMotion>(entity).is_none());
        harness
            .mock_state
            .os_set_window_frame_silently(0, old_target);
        harness.world().entity_mut(entity).insert((
            super::super::ObservedWindowFrame(old_target),
            WindowFrameCorrection(old_target),
        ));
        harness.pump_frames(1);
        let progress = harness
            .world()
            .resource::<WindowStateSync>()
            .frame_progress(entity)
            .unwrap();
        assert!(
            !progress.confirmed,
            "A readback cannot complete the accepted but blocked B intent"
        );
        assert!(!progress.active);
        assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
    }

    /// Continuous-retarget control: while the desired frame keeps changing, the
    /// transition must keep advancing.
    ///
    /// Only a *created* or *rebased* transition samples zero; an in-place
    /// retarget must keep consuming its own frame delta. Otherwise a target that
    /// changes every tick (a sustained resize gesture, a strip that reflows
    /// while a neighbour settles) would restart the animation each tick and the
    /// window would never move at all.
    #[test]
    fn a_continuously_retargeted_transition_still_advances() {
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(30);
        let entity = crate::tests::find_window_entity(0, harness.world());

        let start = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        // Grow the target every tick, so no retarget can ever complete and the
        // transition is continuously rebased on its own presentation.
        for step in 1..=10 {
            let target = IRect::from_corners(start.min, start.max + IVec2::new(step * 40, 0));
            harness
                .world()
                .entity_mut(entity)
                .insert((DesiredWindowFrame(target), WindowFrameMotion));
            harness.pump_frames(1);
        }

        let presented = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        assert!(
            presented.width() > start.width(),
            "a continuously retargeted transition must still advance, stayed at {presented:?}"
        );
    }

    /// A long idle interval must not be credited to a transition it predates.
    ///
    /// A frame delta measures how long the previous tick took, and a transition
    /// is created *during* the tick that reads it, so the interval elapsed before
    /// that transition existed. Crediting it lets one long stall — an AX write
    /// timeout, a Space animation, a suspended process — consume the entire
    /// ease-out, so the first step lands on the target and the window teleports
    /// instead of moving. Drives the real scheduled system, so the system-level
    /// birth-delta rule is what is asserted.
    #[test]
    fn a_large_idle_delta_does_not_collapse_the_first_animated_step() {
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(30);
        let entity = crate::tests::find_window_entity(0, harness.world());

        let start = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        let target = IRect::from_corners(start.min, start.max + IVec2::new(600, 0));

        // The next tick spans a whole idle second, the way a stalled process or a
        // blocking AX write presents itself.
        harness
            .world()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs(1),
            ));
        harness
            .world()
            .entity_mut(entity)
            .insert((DesiredWindowFrame(target), WindowFrameMotion));
        harness.pump_frames(1);
        // Bevy caps `Time` deltas at `Time<Virtual>`'s 0.25 s `max_delta`, so that
        // is the largest interval a real stall can present. It is still enough to
        // matter: at rate 8 the ease-out factor is 1 - e^(-2) = 0.865, i.e. the
        // window would cover most of the distance in a single tick.
        let stall_delta = harness.world().resource::<Time>().delta_secs_f64();
        assert!(
            (stall_delta - 0.25).abs() < f64::EPSILON,
            "the birth tick under test must span Bevy's maximum frame delta, got {stall_delta}"
        );
        assert!(
            ease_out_factor(8.0, stall_delta) > 0.8,
            "the stalled delta must be large enough to collapse the transition"
        );

        let first = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        assert_eq!(
            first, start,
            "the birth tick must not consume the idle second that elapsed before the transition existed"
        );

        // The rule bounds the birth tick only. The next ordinary frame must
        // consume its own 16 ms and move the window part of the way, so the
        // animation is delayed by one frame rather than disabled.
        harness
            .world()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(16),
            ));
        harness.pump_frames(1);
        let after_one_frame = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .expect("presented frame")
            .0;
        assert!(
            after_one_frame.width() > start.width() && after_one_frame.width() < target.width(),
            "the frame after the birth tick must be an intermediate step, got {after_one_frame:?}"
        );

        // The transition still converges afterwards, so the rule delays it by one
        // frame rather than stranding it.
        harness.pump_frames(60);
        assert_eq!(
            harness
                .world()
                .get::<PresentedWindowFrame>(entity)
                .expect("presented frame")
                .0,
            target,
            "the bounded transition must still converge on the target"
        );
    }

    /// Documented invariant at the presentation seam: while a window is
    /// animating, a native rectangle change does not splice into the transition.
    /// The presented trajectory continues from its own origin rather than
    /// teleporting to the foreign rectangle, so `ObservedWindowFrame` is not
    /// allowed to become the next write's origin mid-flight. Regression guard:
    /// adopting the foreign rectangle as the origin fails this.
    #[test]
    fn native_frame_change_during_motion_does_not_splice_the_trajectory() {
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(2.0),
                ..Default::default()
            },
            vec![],
        )
            .into();
        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_windows(1);
        harness.pump_frames(30);
        let entity = crate::tests::find_window_entity(0, harness.world());

        let start = harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .unwrap()
            .0;
        let target = IRect::from_corners(start.min, start.max + IVec2::new(300, 0));
        harness
            .world()
            .entity_mut(entity)
            .insert((DesiredWindowFrame(target), WindowFrameMotion));
        harness.pump_frames(1);
        assert!(
            harness.world().get::<WindowFrameMotion>(entity).is_some(),
            "the window must still be mid-animation for this check"
        );

        // macOS replaces the window's rectangle behind Spool's back.
        let foreign = IRect::new(700, 500, 1500, 900);
        harness.mock_state.os_set_window_frame_silently(0, foreign);
        harness.mock_state.os_move_window(0, foreign.min);
        harness.mock_state.clear_frame_write_log();
        harness.pump_frames(3);

        let writes = harness.mock_state.requested_frame_series(0);
        assert!(!writes.is_empty(), "the animation must keep presenting");
        assert!(
            writes.iter().all(|frame| *frame != foreign),
            "the foreign native rectangle must not become a presented frame, got {writes:?}"
        );
        assert!(
            writes.iter().all(|frame| frame.min == start.min),
            "the transition must keep its own origin, got {writes:?}"
        );
        let distance = |frame: IRect| i64::from(frame.width()) - i64::from(target.width());
        for window in writes.windows(2) {
            assert!(
                distance(window[1]).abs() <= distance(window[0]).abs(),
                "the transition must keep converging, got {writes:?}"
            );
        }
    }

    /// Decisive acceptance test for the primary native ordering: macOS has
    /// already restored its own windowed rectangle before fullscreen exit is
    /// admitted, and that rectangle differs from both the stale fullscreen
    /// frame and the layout target.
    ///
    /// The shared presentation seam must therefore derive its transition from
    /// state: the first native write is an intermediate frame strictly between
    /// the restored rectangle and the target, further writes approach the
    /// target, and no write is the stale fullscreen rectangle. A hand-authored
    /// exit tween, a snapshot restore, or a first write straight to the final
    /// target would all fail this.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one end-to-end fullscreen entry/exit scenario with its frame-by-frame evidence"
    )]
    fn fullscreen_exit_motion_is_derived_from_restored_state_not_a_snap() {
        use crate::events::Event;
        const FULLSCREEN_WORKSPACE_ID: WorkspaceId = crate::tests::TEST_WORKSPACE_ID + 100;
        let config: Config = (
            crate::config::MainOptions {
                animation_speed: Some(8.0),
                ..Default::default()
            },
            vec![],
        )
            .into();

        let mut harness = crate::tests::TestHarness::new()
            .with_config(config)
            .with_display(
                crate::tests::TEST_DISPLAY_ID,
                IRect::new(
                    0,
                    0,
                    crate::tests::TEST_DISPLAY_WIDTH,
                    crate::tests::TEST_DISPLAY_HEIGHT,
                ),
                vec![crate::tests::TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
            )
            .with_windows(3);
        harness.pump_frames(30);

        let entity = crate::tests::find_window_entity(0, harness.world());

        // Entry: the window leaves the user Space for its native fullscreen one.
        harness.mock_state.update_window(0, |window| {
            window.workspace_id = FULLSCREEN_WORKSPACE_ID;
            window.is_full_screen = true;
        });
        harness.mock_state.activate_workspace(
            crate::tests::TEST_DISPLAY_ID,
            FULLSCREEN_WORKSPACE_ID,
            true,
        );
        harness.mock_state.focus_window(0);
        harness.pump_frames(30);

        let fullscreen_frame = harness
            .world()
            .get::<super::super::ObservedWindowFrame>(entity)
            .expect("the fullscreen surface is observed before exit")
            .0;

        // Exit: macOS has already restored a windowed rectangle, distinct from
        // the fullscreen surface, and keeps the window focused.
        let restored = IRect::new(900, 600, 1400, 1000);
        harness.mock_state.clear_frame_write_log();
        harness.mock_state.update_window(0, |window| {
            window.workspace_id = crate::tests::TEST_WORKSPACE_ID;
            window.is_full_screen = false;
        });
        harness.mock_state.os_set_window_frame_silently(0, restored);
        harness.mock_state.activate_workspace(
            crate::tests::TEST_DISPLAY_ID,
            crate::tests::TEST_WORKSPACE_ID,
            false,
        );
        harness
            .mock_state
            .destroy_workspace(crate::tests::TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
        harness.mock_state.focus_window(0);
        harness.world().write_message(Event::SpaceDestroyed {
            space_id: FULLSCREEN_WORKSPACE_ID,
        });

        // Step frame by frame so the first native write can be compared with the
        // origin and desired frame in effect at that exact moment. Layout staging
        // may retarget repeatedly, so the final target alone would not identify
        // the intended endpoint of the first step. `Update` runs layout and
        // `PostUpdate` runs the presentation, so the origin is read before the
        // frame and the desired frame after it.
        let mut written = 0;
        let mut first_step: Option<(IRect, IRect, IRect)> = None;
        for _ in 0..40 {
            let origin = harness
                .world()
                .get::<PresentedWindowFrame>(entity)
                .map(|frame| frame.0);
            harness.pump_frames(1);
            let desired = harness
                .world()
                .get::<DesiredWindowFrame>(entity)
                .map(|frame| frame.0);
            let writes = harness.mock_state.requested_frame_series(0);
            if writes.len() > written {
                if let (Some(origin), Some(desired)) = (origin, desired)
                    && first_step.is_none()
                {
                    first_step = Some((origin, desired, writes[written]));
                }
                written = writes.len();
            }
        }

        let target = harness
            .world()
            .get::<DesiredWindowFrame>(entity)
            .expect("the restored window has a layout target")
            .0;
        let writes = harness.mock_state.requested_frame_series(0);
        let (origin, desired, step) = first_step.expect("fullscreen exit must present a frame");

        assert!(
            writes.len() >= 3,
            "the restored window needs a multi-frame transition, got {writes:?}"
        );
        assert_eq!(
            origin, restored,
            "the transition origin must be the restored native rectangle, not the stale fullscreen frame"
        );
        assert!(
            desired != restored,
            "the step under test must be a real move"
        );
        assert_ne!(
            step, desired,
            "the first write must be a derived step, not the desired frame itself (a snap)"
        );
        assert_ne!(
            step, restored,
            "the first write must already have advanced from the restored rectangle"
        );
        assert_ne!(
            step, fullscreen_frame,
            "the first write must not present the stale fullscreen rectangle"
        );
        // Every edge is inside the origin/desired pair, so the step is an
        // interpolation rather than an endpoint or an unrelated rectangle.
        for (from, to, value) in [
            (origin.min.x, desired.min.x, step.min.x),
            (origin.min.y, desired.min.y, step.min.y),
            (origin.max.x, desired.max.x, step.max.x),
            (origin.max.y, desired.max.y, step.max.y),
        ] {
            let (low, high) = if from <= to { (from, to) } else { (to, from) };
            assert!(
                value >= low && value <= high,
                "step edge {value} from {from} toward {to} left the origin/target interval"
            );
        }
        assert_eq!(
            *writes.last().unwrap(),
            target,
            "presentation must converge on the exact layout target"
        );
        let distance = |frame: IRect| {
            (i64::from(frame.min.x) - i64::from(target.min.x)).abs()
                + (i64::from(frame.min.y) - i64::from(target.min.y)).abs()
        };
        for window in writes.windows(2) {
            assert!(
                distance(window[1]) <= distance(window[0]),
                "presentation must approach the target, got {writes:?}"
            );
        }
        assert!(
            writes.iter().all(|frame| *frame != fullscreen_frame),
            "no write may present the stale fullscreen rectangle, got {writes:?}"
        );
    }

    /// Control for the test above: with animation configured off, the seam
    /// must still reach the exact target without presenting the stale
    /// fullscreen rectangle. Disabled animation snaps; it does not invent a
    /// trajectory.
    #[test]
    fn fullscreen_exit_without_animation_snaps_to_target_without_stale_origin() {
        use crate::events::Event;
        const FULLSCREEN_WORKSPACE_ID: WorkspaceId = crate::tests::TEST_WORKSPACE_ID + 100;

        let mut harness = crate::tests::TestHarness::new().with_display(
            crate::tests::TEST_DISPLAY_ID,
            IRect::new(
                0,
                0,
                crate::tests::TEST_DISPLAY_WIDTH,
                crate::tests::TEST_DISPLAY_HEIGHT,
            ),
            vec![crate::tests::TEST_WORKSPACE_ID, FULLSCREEN_WORKSPACE_ID],
        );
        harness = harness.with_windows(3);
        harness.pump_frames(30);

        let entity = crate::tests::find_window_entity(0, harness.world());
        harness.mock_state.update_window(0, |window| {
            window.workspace_id = FULLSCREEN_WORKSPACE_ID;
            window.is_full_screen = true;
        });
        harness.mock_state.activate_workspace(
            crate::tests::TEST_DISPLAY_ID,
            FULLSCREEN_WORKSPACE_ID,
            true,
        );
        harness.mock_state.focus_window(0);
        harness.pump_frames(30);
        let fullscreen_frame = harness
            .world()
            .get::<super::super::ObservedWindowFrame>(entity)
            .unwrap()
            .0;

        let restored = IRect::new(900, 600, 1400, 1000);
        harness.mock_state.clear_frame_write_log();
        harness.mock_state.update_window(0, |window| {
            window.workspace_id = crate::tests::TEST_WORKSPACE_ID;
            window.is_full_screen = false;
        });
        harness.mock_state.os_set_window_frame_silently(0, restored);
        harness.mock_state.activate_workspace(
            crate::tests::TEST_DISPLAY_ID,
            crate::tests::TEST_WORKSPACE_ID,
            false,
        );
        harness
            .mock_state
            .destroy_workspace(crate::tests::TEST_DISPLAY_ID, FULLSCREEN_WORKSPACE_ID);
        harness.mock_state.focus_window(0);
        harness.world().write_message(Event::SpaceDestroyed {
            space_id: FULLSCREEN_WORKSPACE_ID,
        });
        harness.pump_frames(40);

        let target = harness.world().get::<DesiredWindowFrame>(entity).unwrap().0;
        assert_eq!(
            harness
                .world()
                .get::<PresentedWindowFrame>(entity)
                .unwrap()
                .0,
            target
        );
        assert_eq!(harness.mock_state.actual_window_frame(0), Some(target));
        assert!(
            harness
                .mock_state
                .requested_frame_series(0)
                .iter()
                .all(|frame| *frame != fullscreen_frame),
            "disabled animation must not present the stale fullscreen rectangle"
        );
    }
}
