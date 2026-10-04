use bevy::app::{App, Plugin, Update};
use bevy::ecs::change_detection::DetectChangesMut as _;
use bevy::ecs::entity::Entity;
use bevy::ecs::lifecycle::Remove;
use bevy::ecs::message::MessageReader;
use bevy::ecs::observer::On;
use bevy::ecs::query::{With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, Populated, Query, Res, Single};
use bevy::math::IRect;
use bevy::time::Time;
use std::time::Duration;
use tracing::{Level, instrument};

use crate::config::Config;
use crate::config::swipe::SwipeGestureDirection;
use crate::ecs::layout::{Column, LayoutStrip};
use crate::ecs::params::{ActiveDisplay, Windows};
use crate::ecs::{
    ActiveWorkspaceMarker, MissionControlActive, Position, Scrolling, SendMessageTrigger,
};
use crate::errors::Result;
use bevy::ecs::schedule::common_conditions::on_message;

use crate::events::{Event, InputEvent};
use crate::manager::{Window, WindowManager};
use crate::platform::Modifiers;
use crate::util::round_px;

pub struct ScrollEventsPlugin;

/// The on-screen strip, its origin, and the scroll state being applied to it.
type ScrollingStrip<'w, 's> = Single<
    'w,
    's,
    (
        &'static LayoutStrip,
        &'static Position,
        &'static mut Scrolling,
    ),
    (With<ActiveWorkspaceMarker>, Without<Window>),
>;

impl Plugin for ScrollEventsPlugin {
    fn build(&self, app: &mut App) {
        let mission_control_inactive = |mission_control: Option<Res<MissionControlActive>>| {
            mission_control.is_none_or(|active| !active.0)
        };

        // Only the two gesture systems are gated on an input event. The rest of
        // the chain (inertia, snap force, integrator) must keep running after
        // the fingers stop sending events, since that's when they take over.
        app.add_systems(
            Update,
            ((
                swipe_gesture
                    .run_if(mission_control_inactive)
                    .run_if(on_message::<InputEvent>),
                apply_inertia,
                scrolling_integrator,
                apply_scrolling_constraints,
                swiping_timeout,
            )
                .chain(),),
        );
        app.add_observer(peek_ended);
    }
}

/// A peek ends by `Scrolling` being removed — settling in [`swiping_timeout`], a
/// click (`mouse_down_trigger`), or Mission Control (which discards all scroll
/// state), so covering the removal covers them all.
///
/// The strip's own origin never moved during the peek: the gesture was an
/// overlay the render added to it. So dropping the overlay restores the windows
/// by itself only if the render runs once more, and nothing else announces that
/// — the members it displaced are the same ones it displaces back. Mark the
/// origin changed to wake them.
#[instrument(level = Level::TRACE, skip_all)]
fn peek_ended(
    trigger: On<Remove, Scrolling>,
    mut positions: Query<&mut Position, With<LayoutStrip>>,
) {
    let Ok(mut position) = positions.get_mut(trigger.entity) else {
        return;
    };
    position.set_changed();
}

#[instrument(level = Level::TRACE, skip_all)]
fn swipe_gesture(
    mut messages: MessageReader<InputEvent>,
    active_display: ActiveDisplay,
    mut active_workspace: Single<(Entity, Option<&mut Scrolling>), With<ActiveWorkspaceMarker>>,
    time: Res<Time>,
    config: Res<Config>,
    mut commands: Commands,
) {
    let swipe_sensitivity = config.swipe_sensitivity();
    let mut total_delta = 0.0;
    let mut gesture_delta = 0.0;
    let mut touchpad_down = false;
    let mut has_scroll_event = false;
    let mut has_gesture_event = false;

    // Normalization: Touchpad deltas are typically small fractions.
    // Scroll wheel deltas can be larger. We scale it down slightly
    // to match the "feel" of a finger swipe.
    const SCROLL_SCALE_UPPER: f64 = 0.15;
    const SCROLL_SCALE_LOWER: f64 = 0.005;
    const SCROLL_FULL_RANGE: f64 = 2.0;
    let scroll_scale = SCROLL_SCALE_LOWER
        + ((SCROLL_SCALE_UPPER - SCROLL_SCALE_LOWER) / SCROLL_FULL_RANGE) * swipe_sensitivity;

    for InputEvent(event) in messages.read() {
        match event {
            Event::TouchpadDown => {
                touchpad_down = true;
                total_delta = 0.0;
            }
            Event::Scroll { delta } => {
                total_delta += *delta * scroll_scale;
                has_scroll_event = true;
            }
            Event::Swipe { delta, fingers }
                if config
                    .swipe_gesture_fingers()
                    .is_some_and(|fingers_configured| fingers_configured == *fingers) =>
            {
                total_delta += delta;
                gesture_delta += delta;
                has_scroll_event = true;
                has_gesture_event = true;
            }
            _ => (),
        }
    }

    if !touchpad_down && !has_scroll_event {
        return;
    }

    let (entity, scrolling) = &mut *active_workspace;

    if touchpad_down && let Some(scrolling) = scrolling.as_mut() {
        scrolling.velocity = 0.0;
        scrolling.is_user_swiping = true;
        scrolling.last_event = time.elapsed();
    }

    if has_scroll_event {
        let viewport_width = f64::from(active_display.bounds().width());
        let direction_modifier = match config.swipe_gesture_direction() {
            SwipeGestureDirection::Natural => -1.0,
            SwipeGestureDirection::Reversed => 1.0,
        };

        let dt = time.delta_secs_f64();
        let new_velocity = if has_gesture_event && dt > 0.0 {
            gesture_delta * swipe_sensitivity / dt
        } else {
            0.0
        };

        if let Some(scrolling) = scrolling.as_mut() {
            // Native modifier-scroll events already include macOS momentum.
            // Add synthetic inertia only for raw multi-finger gestures.
            scrolling.velocity = if has_gesture_event {
                // Smoothen gesture velocity changes using EMA.
                0.3 * new_velocity + 0.7 * scrolling.velocity
            } else {
                0.0
            };
            scrolling.is_user_swiping = true;
            scrolling.last_event = time.elapsed();
            scrolling.delta +=
                total_delta * viewport_width * direction_modifier * swipe_sensitivity;
        } else if let Ok(mut entity_commands) = commands.get_entity(*entity) {
            entity_commands.try_insert(Scrolling {
                velocity: new_velocity,
                // A peek starts where the strip rests: the gesture is a
                // displacement from it, not a position of its own.
                delta: total_delta * viewport_width * direction_modifier * swipe_sensitivity,
                is_user_swiping: true,
                last_event: time.elapsed(),
            });
        }
    }
}

#[instrument(level = Level::TRACE, skip_all)]
pub(super) fn swiping_timeout(
    strips: Populated<(Entity, &mut Scrolling), With<LayoutStrip>>,
    active_display: ActiveDisplay,
    time: Res<Time>,
    window_manager: Res<WindowManager>,
    mut commands: Commands,
) {
    const FINGER_LIFT_THRESHOLD: Duration = Duration::from_millis(50);
    const MIN_VELOCITY_PX: f64 = 5.0;
    let dt = time.delta_secs_f64();
    let viewport_width = f64::from(active_display.bounds().width());

    for (entity, mut scroll) in strips {
        if time.elapsed().abs_diff(scroll.last_event) > FINGER_LIFT_THRESHOLD {
            scroll.is_user_swiping = false;

            if scroll.velocity.abs() * dt * viewport_width < MIN_VELOCITY_PX
                && let Ok(mut entity_commands) = commands.get_entity(entity)
            {
                entity_commands.try_remove::<Scrolling>();
            }
            if let Some(point) = window_manager.cursor_position() {
                commands.trigger(SendMessageTrigger(Event::MouseMoved {
                    point,
                    modifiers: Modifiers::empty(),
                }));
            }
        }
    }
}

#[instrument(level = Level::TRACE, skip_all)]
fn apply_inertia(
    mut strips: Populated<(Entity, &mut Scrolling), With<LayoutStrip>>,
    time: Res<Time>,
    config: Res<Config>,
) {
    let dt = time.delta_secs_f64();
    for (_, mut scroll) in &mut strips {
        if scroll.is_user_swiping {
            continue;
        }

        if scroll.velocity.abs() > 0.001 {
            let decay_rate = config.swipe_deceleration();
            scroll.velocity *= (-decay_rate * dt).exp();
        } else {
            scroll.velocity = 0.0;
        }
    }
}

#[instrument(level = Level::TRACE, skip_all)]
fn scrolling_integrator(
    mut strip: Single<&mut Scrolling, With<LayoutStrip>>,
    time: Res<Time>,
    active_display: ActiveDisplay,
    config: Res<Config>,
) {
    let dt = time.delta_secs_f64();
    let viewport = active_display.actual_bounds(&config);
    let viewport_width = f64::from(viewport.width());

    // Direction modifier: Natural moves strip left (negative offset) for positive delta (finger left)
    let direction_modifier = match config.swipe_gesture_direction() {
        SwipeGestureDirection::Natural => -1.0,
        SwipeGestureDirection::Reversed => 1.0,
    };

    let scroll = &mut *strip;
    if scroll.velocity.abs() > 0.0001 {
        scroll.delta += scroll.velocity * dt * viewport_width * direction_modifier;
    }
}

#[instrument(level = Level::TRACE, skip_all)]
fn apply_scrolling_constraints(
    mut strip: ScrollingStrip,
    active_display: ActiveDisplay,
    windows: Windows,
    config: Res<Config>,
) {
    let viewport = active_display.actual_bounds(&config);
    let (strip, position, ref mut scroll) = *strip;
    let base = position.x;

    let get_window_frame = |entity| windows.moving_frame(entity);
    if let Some(clamped) = clamp_viewport_offset(
        round_px(f64::from(base) + scroll.delta),
        strip,
        &windows,
        &get_window_frame,
        &viewport,
        &config,
    ) {
        // Trim the gesture's displacement at the edge rather than rewriting the
        // strip's position. The strip keeps whatever its own movement is doing —
        // the peek is an overlay, so the two compose instead of overwriting each
        // other — and the gesture cannot overshoot the content.
        scroll.delta = f64::from(clamped - base);
    } else {
        scroll.velocity = 0.0;
    }
}

#[instrument(level = Level::TRACE, skip_all)]
fn clamp_viewport_offset<W>(
    current_offset: i32,
    layout_strip: &LayoutStrip,
    windows: &Windows,
    get_window_frame: &W,
    viewport: &IRect,
    config: &Config,
) -> Option<i32>
where
    W: Fn(Entity) -> Option<IRect>,
{
    let total_strip_width = layout_strip
        .last()
        .ok()
        .and_then(|column| column.top())
        .and_then(|entity| {
            windows
                .layout_position(entity)
                .zip(get_window_frame(entity))
        })
        .map(|(position, frame)| position.x + frame.width())?;

    let continuous_swipe = config.continuous_swipe();
    let strip_position = |column: Result<Column>| {
        column
            .ok()
            .and_then(|column| column.top())
            .and_then(|entity| windows.layout_position(entity))
            .map(|position| position.0.x)
    };

    let left_snap = strip_position(layout_strip.last());
    let right_snap = strip_position(layout_strip.get(1));

    Some(
        if continuous_swipe && let Some((left_snap, right_snap)) = left_snap.zip(right_snap) {
            // Allow to scroll away until the last or first window snaps.
            current_offset.clamp(viewport.min.x - left_snap, viewport.max.x - right_snap)
        } else if viewport.width() < total_strip_width {
            // Snap the strip directly to the edges.
            current_offset.clamp(viewport.max.x - total_strip_width, viewport.min.x)
        } else {
            // Snap the strip directly to the edges.
            current_offset.clamp(viewport.min.x, viewport.max.x - total_strip_width)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Action;
    use crate::config::{Config, MainOptions};
    use crate::events::Event;
    use crate::position::PositionMode;
    use crate::tests::{TEST_DISPLAY_WIDTH, TEST_WINDOW_WIDTH, TestHarness};
    use bevy::prelude::World;

    /// Where the strip actually is: its own origin, plus whatever a gesture is
    /// displacing it by. The peek is an overlay, so reading the origin alone
    /// would report where the strip would be without the fingers.
    fn active_offset(world: &mut World) -> i32 {
        let mut query =
            world.query_filtered::<(&Position, Option<&Scrolling>), With<ActiveWorkspaceMarker>>();
        let (position, scrolling) = query.single(world).expect("exactly one active strip");
        position.0.x + scrolling.map_or(0, |scroll| round_px(scroll.delta))
    }

    /// A gesture is a peek: it moves the strip while it runs, and the retained
    /// offset comes back once it settles. Guards ADR 0014's rule that a scroll
    /// never writes what a Space's offset is.
    #[test]
    fn a_settled_scroll_restores_the_retained_offset() {
        let config: Config = (
            MainOptions {
                position_mode: Some(PositionMode::Center),
                swipe_gesture_fingers: Some(3),
                animation_speed: Some(10_000.0),
                preset_column_widths: vec![
                    f64::from(TEST_WINDOW_WIDTH) / f64::from(TEST_DISPLAY_WIDTH),
                ],
                ..Default::default()
            },
            vec![],
        )
            .into();

        let mut harness = TestHarness::new().with_config(config).with_windows(3);
        harness.pump_frames(20);

        // Center the second column: 312 is the centered origin, less its own
        // layout x of one column width.
        harness
            .world()
            .write_message(Event::action_requested(Action::FocusWindow {
                window_id: 1,
            }));
        harness.pump_frames(20);
        harness.world().write_message(Event::window_focused(1));
        harness.pump_frames(20);

        let centered = (TEST_DISPLAY_WIDTH - TEST_WINDOW_WIDTH) / 2;
        let retained = active_offset(harness.world());
        assert_eq!(
            retained,
            centered - TEST_WINDOW_WIDTH,
            "Center must place the focused column in the middle"
        );

        // Peek: the strip moves freely while the gesture runs.
        harness.world().write_message(Event::Swipe {
            delta: 0.4,
            fingers: 3,
        });
        harness.pump_frames(2);
        assert_ne!(
            active_offset(harness.world()),
            retained,
            "the gesture must move the strip, otherwise the probe proves nothing"
        );

        // Settle, then the retained offset is back.
        harness.pump_frames(80);
        assert_eq!(
            active_offset(harness.world()),
            retained,
            "a settled scroll is a peek: the strip must return to its retained offset"
        );
    }

    /// A peek does not lose a layout change that happens while it runs.
    ///
    /// The peek is transient, so it must not decide where the strip rests. When the
    /// retained offset was a snapshot taken at gesture start, a layout change during
    /// the gesture — here, removing the focused column's left neighbour, which
    /// continuity compensates by one column width — reached the strip and was then
    /// thrown away on release, so the focused window jumped back.
    #[test]
    fn a_layout_change_during_a_peek_survives_the_release() {
        use crate::ecs::layout::LayoutStrip;
        use crate::tests::find_window_entity;

        let config: Config = (
            MainOptions {
                position_mode: Some(PositionMode::Center),
                swipe_gesture_fingers: Some(3),
                animation_speed: Some(10_000.0),
                preset_column_widths: vec![
                    f64::from(TEST_WINDOW_WIDTH) / f64::from(TEST_DISPLAY_WIDTH),
                ],
                ..Default::default()
            },
            vec![],
        )
            .into();

        let mut harness = TestHarness::new().with_config(config).with_windows(3);
        harness.pump_frames(20);

        // Focus the last column, so removing the first one shifts *its* layout x and
        // continuity has something to compensate.
        harness
            .world()
            .write_message(Event::action_requested(Action::FocusWindow {
                window_id: 2,
            }));
        harness.pump_frames(20);
        harness.world().write_message(Event::window_focused(2));
        harness.pump_frames(20);
        let before = active_offset(harness.world());

        // Start the peek, then change the layout while the fingers are down.
        harness.world().write_message(Event::Swipe {
            delta: 0.4,
            fingers: 3,
        });
        harness.pump_frames(2);
        {
            let victim = find_window_entity(0, harness.world());
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(victim))
                .expect("the strip holding the removed column");
            strip.remove(victim);
        }
        harness.pump_frames(120);

        assert_eq!(
            active_offset(harness.world()),
            before + TEST_WINDOW_WIDTH,
            "continuity moved the retained offset by the removed column's width, and the \
         peek's release must land on that value rather than the one from before the \
         layout change"
        );
    }
}
