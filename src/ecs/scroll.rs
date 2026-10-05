use bevy::app::{App, Plugin, Update};
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::With;
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, In, Populated, Query, Res, Single};
use bevy::math::IRect;
use bevy::time::Time;
use std::time::Duration;
use tracing::{Level, instrument, trace};

use crate::config::Config;
use crate::config::swipe::SwipeGestureDirection;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{ActiveDisplay, LayoutParticipants, LayoutPlacement, Windows};
use crate::ecs::{
    ActiveWorkspaceMarker, DockPosition, MissionControlActive, Scrolling, SendMessageTrigger,
    SpawnCommandsExt, StripOffset,
};
use crate::events::{Event, InputEvent};
use crate::manager::{Display, Origin, WindowManager};
use crate::platform::Modifiers;
use crate::position::{ColumnSlot, PositionMode, placement_offset, scroll_range};
use crate::util::round_px;

pub struct ScrollEventsPlugin;

/// The strip the gesture moves, its laid-out columns and resting offset, and
/// the gesture state when one is running.
type ActiveStrip<'w, 's> = Single<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        &'static StripOffset,
        Option<&'static mut Scrolling>,
    ),
    With<ActiveWorkspaceMarker>,
>;

impl Plugin for ScrollEventsPlugin {
    fn build(&self, app: &mut App) {
        let mission_control_inactive = |mission_control: Option<Res<MissionControlActive>>| {
            mission_control.is_none_or(|active| !active.0)
        };

        // A gesture must keep running after the fingers stop sending events,
        // since that is when momentum takes over, so it is not gated on input.
        app.add_systems(
            Update,
            ((
                scroll_strip.run_if(mission_control_inactive),
                swiping_timeout,
            )
                .chain(),),
        );
    }
}

/// The strip's columns as placement slots, plus the index of `focused` when it
/// is one of them.
///
/// The origin and the width both come from [`LayoutStrip::column_positions`],
/// so a placement measures a column exactly as the render lays it out: the
/// projection's eligibility (a member of an in-flight Space reassignment or a
/// retained window whose absence is confirmed holds no slot) and the column's
/// slot width, padding included. Measuring the width from the window's own
/// frame instead reports it a few points per side narrower than its slot, which
/// understates [`scroll_range`] and can leave the focused window that far off
/// screen.
pub(super) fn column_slots(
    strip: &LayoutStrip,
    windows: &Windows,
    focused: Option<Entity>,
    participants: &LayoutParticipants,
) -> (Vec<ColumnSlot>, Option<usize>) {
    let get_window_frame = |entity| {
        participants
            .contains(entity)
            .then(|| windows.moving_frame(entity))
            .flatten()
    };
    let mut columns = Vec::new();
    let mut focused_index = None;
    for (column, layout_x, width) in strip.column_positions(&get_window_frame) {
        if focused.is_some_and(|entity| {
            participants.contains(entity) && column.window_iter().any(|member| member == entity)
        }) {
            focused_index = Some(columns.len());
        }
        columns.push(ColumnSlot { layout_x, width });
    }
    (columns, focused_index)
}

/// One strip's resting offset and the geometry that bounds where it may go.
/// The two offset writers take this as one value, so the write path stays one
/// shape.
pub(super) struct ScrollTarget<'a> {
    pub entity: Entity,
    pub strip: &'a LayoutStrip,
    pub mode: PositionMode,
    pub viewport: IRect,
    pub current: Origin,
}

/// The offset that puts `focused` where `mode` wants it, clamped into the
/// strip's [`scroll_range`], written at `target_y`. This is the second way to
/// write an offset: it goes through the same clamped write as the raw set, so it
/// cannot park the strip out of range.
pub(super) fn scroll_into_view(
    target: ScrollTarget<'_>,
    focused: Entity,
    target_y: i32,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let ScrollTarget {
        entity,
        strip,
        mode,
        viewport,
        current,
    } = target;
    let (columns, focused_index) = column_slots(strip, windows, Some(focused), participants);
    let Some(focused_index) = focused_index else {
        return;
    };
    let Some(offset) = placement_offset(mode, &columns, focused_index, viewport, current.x) else {
        return;
    };
    let (low, high) = scroll_range(mode, &columns, viewport);
    let offset = offset.clamp(low, high);
    if offset != current.x || target_y != current.y {
        trace!(
            "scroll_into_view: strip {entity} offset {} -> {offset}",
            current.x
        );
        commands.set_strip_offset(entity, Origin::new(offset, target_y));
    }
}

/// Scrolls the focused window into view under `mode`, or the configured
/// position mode when `None`.
///
/// The command is the way back after a manual scroll parks the focused window
/// out of view: exactly one scroll-into-view, through the same clamped writer a
/// focus change uses, so the mode decides where the strip lands and no caller
/// writes the raw offset. A floating window is a member of no strip, so there is
/// nothing to scroll and the command succeeds having moved nothing; with nothing
/// focused it is refused.
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn reveal_focused_window(
    In(mode): In<Option<PositionMode>>,
    placement: LayoutPlacement,
    strips: Query<(Entity, &LayoutStrip, &StripOffset, &ChildOf)>,
    displays: Query<(&Display, Option<&DockPosition>)>,
    config: Res<Config>,
    mut commands: Commands,
) -> crate::errors::Result<()> {
    let Some((_, entity)) = placement.windows.focused() else {
        return Err(crate::errors::Error::rejected("no_focused_window"));
    };
    let Some((strip_entity, strip, strip_offset, child_of)) = strips
        .iter()
        .find(|(_, strip, _, _)| strip.contains(entity))
    else {
        return Ok(());
    };
    let Ok((display, dock)) = displays.get(child_of.parent()) else {
        return Err(crate::errors::Error::rejected("display_not_found"));
    };
    let viewport = display.actual_display_bounds(dock, &config);
    if crate::ecs::window_frame::checked_frame_size(viewport).is_none() {
        return Ok(());
    }
    scroll_into_view(
        ScrollTarget {
            entity: strip_entity,
            strip,
            mode: mode.unwrap_or_else(|| config.position_mode()),
            viewport,
            current: strip_offset.0,
        },
        entity,
        strip_offset.0.y,
        &placement.windows,
        &placement.participants,
        &mut commands,
    );
    Ok(())
}

/// The raw set: clamp `target_x` into the strip's range and write it when it
/// differs from `current`. Every decision about where the strip rests comes
/// through here, which is why no caller can park it out of range.
pub(super) fn set_strip_offset_clamped(
    target: ScrollTarget<'_>,
    target_x: i32,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let ScrollTarget {
        entity,
        strip,
        mode,
        viewport,
        current,
    } = target;
    let (columns, _) = column_slots(strip, windows, None, participants);
    let (low, high) = scroll_range(mode, &columns, viewport);
    let offset = target_x.clamp(low, high);
    if offset != current.x {
        commands.set_strip_offset(entity, Origin::new(offset, current.y));
    }
}

/// Clamp an existing offset into the strip's range, writing only when it moved.
/// A structural change with no focused window does nothing else.
pub(super) fn clamp_strip_offset(
    target: ScrollTarget<'_>,
    windows: &Windows,
    participants: &LayoutParticipants,
    commands: &mut Commands,
) {
    let target_x = target.current.x;
    set_strip_offset_clamped(target, target_x, windows, participants, commands);
}

/// What one frame's input events amount to, before any displacement is applied.
#[derive(Default)]
struct GestureInput {
    total_delta: f64,
    gesture_delta: f64,
    touchpad_down: bool,
    has_scroll_event: bool,
    has_gesture_event: bool,
}

/// Reads this frame's scroll and swipe events into one [`GestureInput`].
fn read_gesture_input(
    messages: &mut MessageReader<InputEvent>,
    config: &Config,
    scroll_scale: f64,
) -> GestureInput {
    let mut input = GestureInput::default();
    for InputEvent(event) in messages.read() {
        match event {
            Event::TouchpadDown => {
                input.touchpad_down = true;
                input.total_delta = 0.0;
            }
            Event::Scroll { delta } => {
                input.total_delta += *delta * scroll_scale;
                input.has_scroll_event = true;
            }
            Event::Swipe { delta, fingers }
                if config
                    .swipe_gesture_fingers()
                    .is_some_and(|fingers_configured| fingers_configured == *fingers) =>
            {
                input.total_delta += delta;
                input.gesture_delta += delta;
                input.has_scroll_event = true;
                input.has_gesture_event = true;
            }
            _ => (),
        }
    }
    input
}

/// Applies scroll wheel and swipe events to the strip's offset, and carries the
/// gesture's momentum after the fingers stop.
///
/// A gesture is an edit to the offset, not an overlay: the strip rests where the
/// gesture left it, and only a structural change or a focus change may overwrite
/// it. The displacement is clamped into the strip's [`scroll_range`], so the
/// gesture cannot park it out of range either.
#[instrument(level = Level::TRACE, skip_all)]
fn scroll_strip(
    mut messages: MessageReader<InputEvent>,
    active_display: ActiveDisplay,
    mut active_workspace: ActiveStrip,
    placement: LayoutPlacement,
    time: Res<Time>,
    config: Res<Config>,
    mut commands: Commands,
) {
    let swipe_sensitivity = config.swipe_sensitivity();

    // Normalization: Touchpad deltas are typically small fractions.
    // Scroll wheel deltas can be larger. We scale it down slightly
    // to match the "feel" of a finger swipe.
    const SCROLL_SCALE_UPPER: f64 = 0.15;
    const SCROLL_SCALE_LOWER: f64 = 0.005;
    const SCROLL_FULL_RANGE: f64 = 2.0;
    let scroll_scale = SCROLL_SCALE_LOWER
        + ((SCROLL_SCALE_UPPER - SCROLL_SCALE_LOWER) / SCROLL_FULL_RANGE) * swipe_sensitivity;
    let GestureInput {
        total_delta,
        gesture_delta,
        touchpad_down,
        has_scroll_event,
        has_gesture_event,
    } = read_gesture_input(&mut messages, &config, scroll_scale);

    let (entity, strip, strip_offset, scrolling) = &mut *active_workspace;
    if scrolling.is_none() && !touchpad_down && !has_scroll_event {
        return;
    }

    let viewport = active_display.actual_bounds(&config);
    let viewport_width = f64::from(viewport.width());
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

    let mut velocity = 0.0;
    if let Some(scrolling) = scrolling.as_mut() {
        if touchpad_down {
            scrolling.velocity = 0.0;
            scrolling.is_user_swiping = true;
            scrolling.last_event = time.elapsed();
        }
        if has_scroll_event {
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
        }
        if !scrolling.is_user_swiping {
            if scrolling.velocity.abs() > 0.001 {
                scrolling.velocity *= (-config.swipe_deceleration() * dt).exp();
            } else {
                scrolling.velocity = 0.0;
            }
        }
        velocity = scrolling.velocity;
    } else if let Ok(mut entity_commands) = commands.get_entity(*entity) {
        entity_commands.try_insert(Scrolling {
            velocity: new_velocity,
            is_user_swiping: true,
            last_event: time.elapsed(),
        });
    }

    let event_points = if has_scroll_event {
        round_px(total_delta * viewport_width * direction_modifier * swipe_sensitivity)
    } else {
        0
    };
    let inertia_points = round_px(velocity * dt * viewport_width * direction_modifier);
    let displacement = event_points.saturating_add(inertia_points);
    if displacement == 0 {
        return;
    }

    let target_x = strip_offset.x.saturating_add(displacement);
    set_strip_offset_clamped(
        ScrollTarget {
            entity: *entity,
            strip,
            mode: config.position_mode(),
            viewport,
            current: strip_offset.0,
        },
        target_x,
        &placement.windows,
        &placement.participants,
        &mut commands,
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{MainOptions, WindowParams};
    use crate::ecs::{Bounds, DesiredWindowFrame};
    use crate::tests::{TEST_WORKSPACE_ID, TestHarness, find_window_entity};
    use bevy::ecs::change_detection::DetectChangesMut as _;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::Query;

    /// Reads the placement's column widths and the frame each window reports.
    fn widths(
        windows: Windows,
        participants: LayoutParticipants,
        strips: Query<&LayoutStrip>,
    ) -> (Vec<i32>, Vec<i32>) {
        let mut slots = Vec::new();
        let mut frames = Vec::new();
        for strip in &strips {
            let (columns, _) = column_slots(strip, &windows, None, &participants);
            slots.extend(columns.iter().map(|column| column.width));
            for entity in strip.all_windows() {
                frames.push(
                    windows
                        .moving_frame(entity)
                        .map_or(0, |frame| frame.width()),
                );
            }
        }
        (slots, frames)
    }

    /// A column is measured by its **slot** width, padding included, not by the
    /// frame its window currently reports.
    ///
    /// The two agree while a window sits at its rendered target, so padding
    /// alone cannot tell them apart here. The divergence is a window whose
    /// reported frame is its own (padding-shrunk) frame while the slot is the
    /// padded one; the strip is then several points short and the focused
    /// window can sit off screen. Withdrawing the desired frame is the fallback
    /// that reports the window frame.
    #[test]
    fn a_column_is_measured_by_its_slot_not_by_the_window_frame() {
        let mut params = WindowParams::new(".*", None);
        params.horizontal_padding = Some(4);
        let config: crate::config::Config = (MainOptions::default(), vec![params]).into();
        let mut harness = TestHarness::new().with_config(config).with_windows(2);
        harness.pump_frames(20);

        let strip = {
            let world = harness.world();
            world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == TEST_WORKSPACE_ID)
                .expect("the Space's strip")
                .clone()
        };
        let slots = (0..strip.len())
            .map(|index| strip.effective_column_width(index).unwrap().slot)
            .collect::<Vec<_>>();
        assert_eq!(slots, vec![408, 408], "2 x 4 points of padding on 400");
        let reported = slots.iter().map(|slot| slot - 8).collect::<Vec<_>>();

        // Put every window at the frame it reports: no desired target, and a
        // bounds narrower than its slot by the padding.
        for (index, reported) in reported.iter().enumerate() {
            let id = crate::platform::WinID::try_from(index).expect("window id");
            let entity = find_window_entity(id, harness.world());
            let mut world = harness.world().entity_mut(entity);
            world.remove::<DesiredWindowFrame>();
            let mut bounds = world.get_mut::<Bounds>().expect("window bounds");
            bounds.bypass_change_detection().0.x = *reported;
        }

        let (measured, frames) = harness
            .world()
            .run_system_once(widths)
            .expect("placement widths");
        assert_eq!(
            frames, reported,
            "precondition: the window frames are narrower"
        );
        assert_eq!(
            measured, slots,
            "the placement must measure each column by its slot width"
        );
    }

    /// With nothing focused there is no window to reveal, so the command is
    /// refused with the shared `no_focused_window` code rather than guessing.
    #[test]
    fn reveal_refuses_a_missing_focus() {
        let mut harness = TestHarness::new().with_windows(1).without_focused_window();
        harness.pump_frames(20);
        let outcome = harness
            .world()
            .run_system_once_with(reveal_focused_window, None::<PositionMode>)
            .expect("the system runs");
        let error = outcome.expect_err("a missing focus must be refused");
        assert_eq!(error.admission_code(), "no_focused_window");
    }

    /// A floating window is a member of no strip, so there is nothing to scroll:
    /// the command succeeds having moved the strip nothing.
    #[test]
    fn reveal_ignores_a_floating_focus() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(20);
        let focused = find_window_entity(0, harness.world());
        harness
            .world()
            .entity_mut(focused)
            .insert(crate::ecs::Floating);
        harness.pump_frames(20);

        let strip = {
            let world = harness.world();
            assert!(
                world.get::<crate::ecs::FocusedMarker>(focused).is_some(),
                "precondition: the floating window kept focus"
            );
            let strip = world
                .query_filtered::<Entity, With<LayoutStrip>>()
                .single(world)
                .expect("the Space's strip");
            assert!(
                !world
                    .get::<LayoutStrip>(strip)
                    .expect("strip")
                    .contains(focused),
                "precondition: a floating window leaves its strip"
            );
            strip
        };
        let before = harness.world().get::<StripOffset>(strip).expect("offset").0;
        let outcome = harness
            .world()
            .run_system_once_with(reveal_focused_window, None::<PositionMode>)
            .expect("the system runs");
        assert!(outcome.is_ok(), "a floating focus has no strip to scroll");
        let after = harness.world().get::<StripOffset>(strip).expect("offset").0;
        assert_eq!(
            before, after,
            "the strip must not move for a floating focus"
        );
    }
}
