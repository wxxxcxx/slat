use bevy::app::{App, Plugin, Update};
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, Local, NonSend, Query, Res, ResMut, SystemParam};
use bevy::math::IRect;
use bevy::time::Time;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tracing::{debug, trace, warn};

use super::{MouseHeldMarker, Timeout};
use crate::config::Config;
use crate::ecs::focus::{FocusCoordinator, FocusSignal};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::{GlobalState, Windows};
use crate::ecs::reconcile::WindowUnavailable;
use crate::ecs::window_frame::InteractiveWindowFrame;
use crate::ecs::workspace::WindowSpaceReassignmentPending;
use crate::ecs::{
    ActiveWorkspaceMarker, Bounds, ColumnScrolling, DockPosition, MissionControlActive,
    ObservedWindowFrame, Position, Scrolling, SpawnCommandsExt,
};
use bevy::ecs::schedule::common_conditions::on_message;

use crate::events::{Event, HotzoneEdge, InputEvent};
use crate::manager::{Display, Origin, Window, WindowManager, origin_from};
use crate::platform::WinID;
use crate::util::round_px;

/// Bottom-right corner region (`NxN` pixels) where focus events are suppressed.
/// Sized to a representative macOS title bar height — see karinushka/paneru#233:
/// macOS prevents windows from being moved further down than a fully visible
/// title bar, so an off-screen strip window's horizontal sliver can overlap
/// this region.
const CORNER_DEAD_ZONE_PX: i32 = 30;

pub struct MouseEventsPlugin;

impl Plugin for MouseEventsPlugin {
    fn build(&self, app: &mut App) {
        let mission_control_inactive = |mission_control: Option<Res<MissionControlActive>>| {
            mission_control.is_none_or(|active| !active.0)
        };

        // `run_if` also skips fetching each system's parameters (Windows
        // queries, config, window manager) when there's no input event, which
        // matters for perf.
        app.add_systems(
            Update,
            (
                (
                    mouse_moved_trigger,
                    mouse_resize_trigger,
                    mouse_down_trigger,
                    hotzone_click_trigger,
                )
                    .run_if(mission_control_inactive),
                mouse_up_trigger.after(super::window_geometry::observe_external_window_geometry),
                horizontal_warp_mouse_trigger,
            )
                .run_if(on_message::<InputEvent>),
        );
    }
}

/// Navigates from the confirmed focus to an actual adjacent item.
///
/// Left and right are strict column transitions: at the first or last column
/// there is no target and the click is a no-op. Top and bottom stay within the
/// focused column's stack. A resulting focus is an ordinary explicit
/// focus/reveal, so it ends any manual ownership that would suppress reveal.
fn hotzone_click_trigger(
    mut messages: MessageReader<InputEvent>,
    displays: Query<(Entity, &Display)>,
    strips: Query<(Entity, &LayoutStrip, &ChildOf, Has<ActiveWorkspaceMarker>)>,
    windows: Windows,
    focus: Res<FocusCoordinator>,
    mut commands: Commands,
) {
    for InputEvent(event) in messages.read() {
        let Event::HotzoneClick { point, edge } = event else {
            continue;
        };
        let pointer = origin_from(*point);
        let Some((display_entity, _display)) = displays
            .iter()
            .find(|(_, display)| display.screen_area().contains(pointer))
        else {
            continue;
        };
        let Some((strip_entity, strip, _, _)) = strips
            .iter()
            .find(|(_, _, parent, active)| *active && parent.parent() == display_entity)
        else {
            continue;
        };
        let focused = focus
            .snapshot()
            .confirmed_entity()
            .filter(|entity| strip.contains(*entity))
            .or_else(|| windows.focused().map(|(_, entity)| entity));
        let target = match edge {
            HotzoneEdge::Left => {
                focused.and_then(|entity| strip.left_neighbour(entity, Some(entity)))
            }
            HotzoneEdge::Right => {
                focused.and_then(|entity| strip.right_neighbour(entity, Some(entity)))
            }
            HotzoneEdge::Top => {
                focused.and_then(|entity| strip.vertical_neighbour(entity, true, Some(entity)))
            }
            HotzoneEdge::Bottom => {
                focused.and_then(|entity| strip.vertical_neighbour(entity, false, Some(entity)))
            }
        };
        if let Some(target) = target {
            // A hotzone is an input adapter over the standard focus/reveal path.
            // End manual column ownership first so that reveal is not suppressed.
            if let Ok(mut strip_commands) = commands.get_entity(strip_entity) {
                strip_commands.try_remove::<ColumnScrolling>();
            }
            commands.focus_entity(target, true);
        }
    }
}

/// True when `point` sits inside the bottom-right `CORNER_DEAD_ZONE_PX`-sized
/// square of the display's working area (excluding any Dock).
fn is_in_corner_dead_zone(
    point: Origin,
    display: &Display,
    dock: Option<&DockPosition>,
    config: &Config,
) -> bool {
    let bounds = display.viewport(dock, config);
    point.x >= bounds.max.x - CORNER_DEAD_ZONE_PX && point.y >= bounds.max.y - CORNER_DEAD_ZONE_PX
}

/// Whether the pointer sits unambiguously inside the focused window: within the
/// focused window's observed frame and within no other window's observed frame.
///
/// Reads `ObservedWindowFrame`, the physical projection, never the backend's
/// write-through cache: a pointer decision answers "what is on screen", which an
/// animation sample or an optimistic write would misstate.
pub(crate) fn pointer_unambiguously_inside(
    windows: &Windows,
    focused: Entity,
    pointer: Origin,
) -> bool {
    if !windows
        .observed_frame(focused)
        .is_some_and(|frame| frame.contains(pointer))
    {
        return false;
    }
    !windows.iter().any(|(_, entity)| {
        entity != focused
            && windows
                .observed_frame(entity)
                .is_some_and(|frame| frame.contains(pointer))
    })
}

/// Handles mouse moved events.
///
/// If "focus follows mouse" is enabled, this function finds the window under the cursor and
/// focuses it. It also handles child windows like sheets and drawers to ensure the correct
/// window receives focus.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the mouse moved event.
/// * `windows` - A query for all windows.
/// * `focused_window` - A query for the currently focused window.
/// * `main_cid` - The main connection ID resource.
/// * `config` - The optional configuration resource.
#[allow(clippy::too_many_arguments)]
fn mouse_moved_trigger(
    mut messages: MessageReader<InputEvent>,
    windows: Windows,
    displays: Query<(&Display, Option<&DockPosition>)>,
    window_manager: Res<WindowManager>,
    config: Res<Config>,
    time: Res<Time>,
    mut global_state: GlobalState,
    mut commands: Commands,
    mut last_find_query: Local<Option<Duration>>,
) {
    const FIND_WINDOW_THROTTLE: Duration = Duration::from_millis(50);

    for InputEvent(event) in messages.read() {
        let Event::MouseMoved { point, modifiers } = event else {
            continue;
        };

        if config
            .mouse_resize_modifier()
            .is_some_and(|modifier| modifier.matches(*modifiers))
        {
            // Resizing is handled by a separate trigger or logic.
            // For now, let's just intercept it here to prevent focus changes during resize.
            continue;
        }

        // Corner dead zone: suppress focus events when the cursor sits in
        // the bottom-right of any display where an off-screen strip sliver can
        // remain. See is_in_corner_dead_zone for details.
        let cursor = origin_from(*point);
        if displays.iter().any(|(display, dock)| {
            display.screen_area().contains(cursor)
                && is_in_corner_dead_zone(cursor, display, dock, &config)
        }) {
            trace!("mouse moved suppressed in corner dead-zone {point:?}");
            continue;
        }

        if !config.focus_follows_mouse() {
            continue;
        }
        if global_state.ffm_flag().is_some() {
            trace!("ffm_window_id > 0");
            continue;
        }
        let pointer = origin_from(*point);
        if let Some((_, focused_entity)) = windows.focused()
            && pointer_unambiguously_inside(&windows, focused_entity, pointer)
        {
            trace!("pointer unambiguously inside focused window.");
            continue;
        }

        let now = time.elapsed();
        if let Some(last_time) = *last_find_query
            && now.saturating_sub(last_time) < FIND_WINDOW_THROTTLE
        {
            trace!("find_window_at_point throttled.");
            continue;
        }
        *last_find_query = Some(now);

        let Ok(window_id) = window_manager.find_window_at_point(point) else {
            debug!("can not find window at point {point:?}");
            continue;
        };
        if windows
            .focused()
            .is_some_and(|(window, _)| window.id() == window_id)
        {
            trace!("allready focused {window_id}");
            continue;
        }
        let Some((window, entity)) = windows.find(window_id) else {
            trace!("can not find focused window: {window_id}");
            continue;
        };

        let child_window = window_manager
            .get_associated_windows(window_id)
            .into_iter()
            .find_map(|child_wid| {
                windows.find(child_wid).and_then(|(window, _)| {
                    window
                        .child_role()
                        .inspect_err(|err| {
                            warn!("getting role {window_id}: {err}");
                        })
                        .is_ok_and(|child| child)
                        .then_some(window)
                })
            });
        if let Some(child) = child_window {
            debug!("found child of {}: {}", child.id(), window.id());
        }

        // Do not reshuffle windows due to moved mouse focus.
        global_state.set_skip_reshuffle(true);
        global_state.set_ffm_flag(Some(window.id()));
        commands.focus_entity(entity, false);
    }
}

/// Handles mouse down events.
///
/// This function finds the window at the click point. If the window is not fully visible,
/// it triggers a reshuffle to expose it.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the mouse down event.
/// * `windows` - A query for all windows.
/// * `active_display` - A query for the active display.
/// * `main_cid` - The main connection ID resource.
/// * `commands` - Bevy commands to trigger a reshuffle.
#[derive(SystemParam)]
struct MouseDownCtx<'w, 's> {
    windows: Windows<'w, 's>,
    active_workspace:
        Query<'w, 's, (Entity, Option<&'static Scrolling>), With<ActiveWorkspaceMarker>>,
    strips: Query<'w, 's, (Entity, &'static LayoutStrip)>,
    window_manager: Res<'w, WindowManager>,
    mouse_held: Query<'w, 's, Entity, With<MouseHeldMarker>>,
    focus: ResMut<'w, FocusCoordinator>,
    /// The Bar's own panels, when a Bar is running. Its clicks are the Bar's,
    /// not a window's: the tap sees them either way.
    bar: Option<NonSend<'w, crate::bar::BarManager>>,
    commands: Commands<'w, 's>,
}

fn mouse_down_trigger(mut messages: MessageReader<InputEvent>, mut ctx: MouseDownCtx) {
    for InputEvent(event) in messages.read() {
        let Event::MouseDown { point, .. } = event else {
            continue;
        };
        trace!("{point:?}");

        // The global tap sees clicks on the Bar too. A panel only takes mouse
        // events while the pointer is on the Bar's own chrome, so this is the
        // same test AppKit uses to decide who receives the click: anything
        // else here would record the Bar's own surface as a window focus and
        // clear the focus the click is about to request.
        if ctx
            .bar
            .as_ref()
            .is_some_and(|bar| bar.pointer_is_on_chrome())
        {
            continue;
        }

        let Ok(window_id) = ctx.window_manager.find_window_at_point(point) else {
            continue;
        };
        let Some((window, entity)) = ctx.windows.find(window_id) else {
            ctx.focus.observe(FocusSignal::Untracked {
                generation: None,
                pid: None,
                window_id: Some(window_id),
            });
            continue;
        };
        ctx.focus.observe(FocusSignal::Resolve {
            pid: window.pid().ok(),
            candidate: Some(window_id),
        });

        // Stop any ongoing scroll. An explicit click also ends manual ownership
        // of the clicked window's column, so focus/reveal can run immediately.
        for (entity, scroll) in &ctx.active_workspace {
            if scroll.is_some()
                && let Ok(mut entity_commands) = ctx.commands.get_entity(entity)
            {
                entity_commands.try_remove::<Scrolling>();
            }
        }
        if let Some((strip_entity, _)) = ctx.strips.iter().find(|(_, strip)| strip.contains(entity))
            && let Ok(mut strip_commands) = ctx.commands.get_entity(strip_entity)
        {
            strip_commands.try_remove::<ColumnScrolling>();
        }

        // Clean up any stale marker from a previous click.
        for held in &ctx.mouse_held {
            if let Ok(mut entity_commands) = ctx.commands.get_entity(held) {
                entity_commands.try_despawn();
            }
        }

        // Record the button hold for the geometry gesture: while it lasts the
        // clicked window's native frames are adopted as an explicit drag. The
        // Timeout auto-despawns if mouse-up is lost. The click's focus change
        // is not deferred — it scrolls the strip into view immediately.
        let timeout = Timeout::new(Duration::from_secs(5), None, &mut ctx.commands);
        ctx.commands.spawn((MouseHeldMarker(entity), timeout));
    }
}

/// Handles mouse-up events by clearing the button-hold marker so window
/// geometry settles once the gesture has ended.
fn mouse_up_trigger(
    mut messages: MessageReader<InputEvent>,
    mouse_held: Query<Entity, With<MouseHeldMarker>>,
    mut commands: Commands,
) {
    for InputEvent(event) in messages.read() {
        if !matches!(event, Event::MouseUp { .. }) {
            continue;
        }

        for held_entity in &mouse_held {
            if let Ok(mut entity_commands) = commands.get_entity(held_entity) {
                entity_commands.try_despawn();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct MouseResizeState {
    last_point: Option<Origin>,
    window_id: Option<WinID>,
    identity: Option<(Entity, crate::platform::WindowIncarnation)>,
}

type MouseResizeWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static Window,
        Entity,
        &'static Position,
        &'static Bounds,
        Option<&'static ObservedWindowFrame>,
    ),
    (
        Without<LayoutStrip>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

#[derive(SystemParam)]
struct MouseResizeCtx<'w, 's> {
    windows: MouseResizeWindows<'w, 's>,
    window_manager: Res<'w, WindowManager>,
    config: Res<'w, Config>,
    commands: Commands<'w, 's>,
}

fn mouse_resize_trigger(
    mut messages: MessageReader<InputEvent>,
    ctx: MouseResizeCtx,
    mut state: Local<MouseResizeState>,
) {
    let MouseResizeCtx {
        windows,
        window_manager,
        config,
        mut commands,
    } = ctx;
    let mut requests: HashMap<Entity, InteractiveWindowFrame> = HashMap::new();
    for InputEvent(event) in messages.read() {
        let Event::MouseMoved { point, modifiers } = event else {
            continue;
        };

        if config
            .mouse_resize_modifier()
            .is_none_or(|modifier| !modifier.matches(*modifiers))
        {
            state.last_point = None;
            state.window_id = None;
            state.identity = None;
            continue;
        }
        let pointer = origin_from(*point);

        let Some(last_point) = state.last_point else {
            state.last_point = Some(pointer);
            continue;
        };
        state.last_point = Some(pointer);

        let dx = (pointer.x - last_point.x) * 5;
        if dx.abs() < 1 {
            continue;
        }

        let window_id = if let Some(window_id) = state.window_id {
            window_id
        } else {
            let Ok(window_id) = window_manager.find_window_at_point(point) else {
                continue;
            };
            state.window_id = Some(window_id);
            window_id
        };

        let Some((window, entity, position, bounds, observed)) =
            windows.iter().find(|(window, ..)| window.id() == window_id)
        else {
            continue;
        };

        let identity = (entity, window.incarnation());
        if state.identity.is_some_and(|original| original != identity) {
            continue;
        }
        state.identity = Some(identity);

        // A resize gesture starts from the last confirmed physical frame, not the
        // write-through cache: an external move or an unfinished animation must
        // be what the drag grows from. A request queued earlier in this frame
        // still wins, so a batch accumulates on its own pending geometry.
        let mut frame = match requests.get(&entity) {
            Some(request) => request.target,
            None => match observed.map(|frame| frame.0) {
                Some(observed) => observed,
                None => continue,
            },
        };
        let start = IRect::from_corners(position.0, position.0 + bounds.0);
        let center = frame.center();

        if pointer.x < center.x {
            frame.min.x += dx;
        } else {
            frame.max.x += dx;
        }
        if frame.width() <= 0 {
            continue;
        }

        requests.insert(
            entity,
            InteractiveWindowFrame {
                target: frame,
                start,
                incarnation: window.incarnation(),
            },
        );
    }
    for (entity, request) in requests {
        commands.entity(entity).insert(request);
    }
}

#[derive(Default)]
pub(super) struct WarpVelocityState {
    last: Option<(Origin, Instant)>,
}

fn horizontal_warp_mouse_trigger(
    mut messages: MessageReader<InputEvent>,
    displays: Query<&Display>,
    window_manager: Res<WindowManager>,
    config: Res<Config>,
    mut state: Local<WarpVelocityState>,
) {
    const EDGE_THRESHOLD: i32 = 3;
    /// Inset from the destination display's edge so the cursor doesn't land
    /// directly on the threshold and immediately re-warp back.
    const LANDING_INSET: i32 = 6;
    /// Extrapolate pre-warp horizontal motion by this duration so the cursor
    /// does not feel like it starts from rest on the target display.
    const CARRY_DURATION: Duration = Duration::from_millis(30);
    /// Cap on how far the carry-over can push past the inset, in pixels.
    const MAX_CARRY_PX: i32 = 80;
    /// Stale velocity samples (e.g. from a prior gesture) shouldn't carry.
    const VELOCITY_FRESHNESS: Duration = Duration::from_millis(80);

    for InputEvent(event) in messages.read() {
        let Event::MouseMoved { point, .. } = event else {
            continue;
        };

        let now = Instant::now();
        let point = origin_from(*point);

        // Compute velocity from the previous sample before deciding whether to
        // warp, then refresh the sample so subsequent events build on this one.
        let velocity_x = state.last.and_then(|(prev, t)| {
            let dt = now.saturating_duration_since(t);
            if dt.is_zero() || dt > VELOCITY_FRESHNESS {
                return None;
            }
            let dx = f64::from(point.x - prev.x);
            Some(dx / dt.as_secs_f64())
        });
        state.last = Some((point, now));

        let Some(warp_direction) = config.horizontal_mouse_warp() else {
            return;
        };
        if displays.count() < 2 {
            return;
        }

        let Some(current_display) = displays
            .iter()
            .find(|display| display.screen_area().contains(point))
        else {
            return;
        };

        let on_left_edge = (point.x - current_display.screen_area().min.x).abs() < EDGE_THRESHOLD;
        let on_right_edge = (current_display.screen_area().max.x - point.x).abs() < EDGE_THRESHOLD;
        if !on_left_edge && !on_right_edge {
            return;
        }

        let mut target_displays = displays
            .iter()
            .filter(|display| {
                let above = display.screen_area().min.y < current_display.screen_area().min.y;
                let below = display.screen_area().min.y > current_display.screen_area().min.y;
                if on_left_edge {
                    if warp_direction > 0 { below } else { above }
                } else if warp_direction > 0 {
                    above
                } else {
                    below
                }
            })
            .collect::<Vec<_>>();

        target_displays.sort_by_key(|display| {
            (display.screen_area().min.y - current_display.screen_area().min.y).abs()
        });
        let Some(warp_to) = target_displays.first() else {
            return;
        };
        let target = warp_to.screen_area();

        // Land at the *opposite* edge so the cursor flow is continuous: leaving
        // the right edge appears at the left edge of the target, and vice versa.
        // Carry over horizontal velocity so the cursor does not feel "stuck" at
        // the edge — extrapolate motion forward into the target display.
        let carry = velocity_x
            .map_or(0, |v| round_px(v * CARRY_DURATION.as_secs_f64()))
            .clamp(-MAX_CARRY_PX, MAX_CARRY_PX);
        let target_x = if on_left_edge {
            // Cursor was moving leftward; carry is negative. Push further from
            // the right edge of the target.
            (target.max.x - LANDING_INSET + carry).clamp(target.min.x + 1, target.max.x - 1)
        } else {
            // Cursor was moving rightward; carry is positive. Push further from
            // the left edge of the target.
            (target.min.x + LANDING_INSET + carry).clamp(target.min.x + 1, target.max.x - 1)
        };

        // Preserve relative Y offset from the source display's top so vertical
        // motion feels continuous (matches macOS's behavior for side-by-side
        // displays). Apply the configured offset signed by warp direction:
        // positive offset pushes the cursor lower when warping downward, and
        // raises it when warping upward — matching the user's physical desk
        // arrangement (e.g. monitor sitting below the laptop).
        // If the equivalent position falls outside the target's Y range (e.g. a
        // tall portrait monitor's bottom region maps off a shorter laptop's
        // bottom), skip the warp — matches macOS native side-by-side behavior
        // where the cursor can only cross at Y values where both displays exist.
        let relative_y = point.y - current_display.screen_area().min.y;
        let direction_sign = if target.min.y > current_display.screen_area().min.y {
            1
        } else {
            -1
        };
        let signed_offset = config.horizontal_mouse_warp_offset() * direction_sign;
        let target_y = target.min.y + relative_y + signed_offset;
        if target_y < target.min.y || target_y >= target.max.y {
            return;
        }

        let landing = Origin::new(target_x, target_y);
        window_manager.warp_mouse(landing);
        // Reset the velocity sample to the landing point so the next motion
        // event computes velocity from the new position, not the pre-warp one.
        state.last = Some((landing, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::ecs::DockPosition;
    use crate::manager::{Display, Origin};
    use bevy::math::IRect;

    fn make_display() -> Display {
        // 1024x768 test display with a 20px menubar, mirrors the values in src/tests.rs.
        Display::new(
            1,
            IRect {
                min: Origin::new(0, 0),
                max: Origin::new(1024, 768),
            },
            20,
        )
    }

    #[test]
    fn corner_dead_zone_no_dock() {
        let display = make_display();
        let config = Config::default();

        // Inside the 30x30 bottom-right corner.
        assert!(is_in_corner_dead_zone(
            Origin::new(1000, 750),
            &display,
            None,
            &config
        ));
        assert!(is_in_corner_dead_zone(
            Origin::new(1024, 768),
            &display,
            None,
            &config
        ));

        // Just outside the corner (one pixel above/left).
        assert!(!is_in_corner_dead_zone(
            Origin::new(993, 750),
            &display,
            None,
            &config
        ));
        assert!(!is_in_corner_dead_zone(
            Origin::new(1000, 737),
            &display,
            None,
            &config
        ));
    }

    #[test]
    fn corner_dead_zone_with_bottom_dock() {
        let display = make_display();
        let config = Config::default();
        let dock = DockPosition::Bottom(80);

        // With an 80px dock at the bottom, viewport.max.y = 768 - 80 = 688.
        // Corner zone is now y >= 658.
        assert!(is_in_corner_dead_zone(
            Origin::new(1000, 680),
            &display,
            Some(&dock),
            &config
        ));
        // Just outside the corner zone (point within display bounds but outside corner).
        assert!(!is_in_corner_dead_zone(
            Origin::new(1000, 657),
            &display,
            Some(&dock),
            &config
        ));
    }

    #[test]
    fn horizontal_hotzones_at_stack_ends_do_not_wrap_within_the_column() {
        use crate::tests::{TestHarness, find_window_entity};
        use objc2_core_foundation::CGPoint;

        let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
        harness.pump_frames(20);
        let first = find_window_entity(0, harness.world());
        let second = find_window_entity(1, harness.world());
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(first))
                .unwrap();
            strip.stack(second).unwrap();
        }

        // At the right edge of the last column, the last stack item is still the
        // focus. There is no neighbour, so the hotzone must not fall back to the
        // column representative (its first item).
        harness.mock_state.focus_window(1);
        harness.pump_frames(20);
        harness.mock_state.take_focus_requests();
        harness
            .world()
            .write_message(InputEvent(Event::HotzoneClick {
                point: CGPoint::new(1020.0, 400.0),
                edge: HotzoneEdge::Right,
            }));
        harness.pump_frames(2);
        assert!(
            harness
                .world()
                .get::<crate::ecs::FocusedMarker>(first)
                .is_none(),
            "the first stack item must not regain focus"
        );
        assert!(
            harness
                .world()
                .get::<crate::ecs::FocusedMarker>(second)
                .is_some(),
            "the last stack item must keep focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "a right-edge miss must not issue a focus request"
        );

        // The mirrored left-edge case is a no-op even though its old fallback
        // happened to name the already-focused first item.
        harness.mock_state.focus_window(0);
        harness.pump_frames(20);
        harness.mock_state.take_focus_requests();
        harness
            .world()
            .write_message(InputEvent(Event::HotzoneClick {
                point: CGPoint::new(0.0, 400.0),
                edge: HotzoneEdge::Left,
            }));
        harness.pump_frames(2);
        assert!(
            harness
                .world()
                .get::<crate::ecs::FocusedMarker>(first)
                .is_some(),
            "the first stack item must keep focus"
        );
        assert!(
            harness
                .world()
                .get::<crate::ecs::FocusedMarker>(second)
                .is_none(),
            "the last stack item must not regain focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "a left-edge miss must not issue a focus request"
        );
    }

    #[test]
    fn explicit_mouse_focus_paths_clear_column_scrolling_ownership() {
        use crate::ecs::ColumnScrolling;
        use crate::platform::Modifiers;
        use crate::tests::{TestHarness, find_window_entity};
        use objc2_core_foundation::CGPoint;

        let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
        harness.pump_frames(20);
        let focused_entity = find_window_entity(0, harness.world());
        let strip_entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .iter(world)
                .find(|(_, strip)| strip.contains(focused_entity))
                .expect("the active strip")
                .0
        };

        // Hotzone focus is an explicit focus/reveal request, not an extension of
        // the manual column gesture.
        let last_event = harness.world().resource::<Time>().elapsed();
        harness
            .world()
            .entity_mut(strip_entity)
            .insert(ColumnScrolling { last_event });
        harness
            .world()
            .write_message(InputEvent(Event::HotzoneClick {
                point: CGPoint::new(1020.0, 400.0),
                edge: HotzoneEdge::Right,
            }));
        harness.pump_frames(1);
        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_none(),
            "hotzone focus must end column-scroll ownership"
        );

        // A click on a tracked window is the other explicit mouse focus path.
        let point = harness
            .mock_state
            .actual_window_frame(0)
            .expect("the clicked window frame")
            .center();
        let last_event = harness.world().resource::<Time>().elapsed();
        harness
            .world()
            .entity_mut(strip_entity)
            .insert(ColumnScrolling { last_event });
        harness.world().write_message(InputEvent(Event::MouseDown {
            point: CGPoint::new(f64::from(point.x), f64::from(point.y)),
            modifiers: Modifiers::empty(),
        }));
        harness.pump_frames(1);
        assert!(
            harness
                .world()
                .get::<ColumnScrolling>(strip_entity)
                .is_none(),
            "a mouse-down focus must end column-scroll ownership"
        );
    }

    #[test]
    fn hotzone_click_focuses_the_next_column_then_the_next_stack_item() {
        use crate::tests::{TestHarness, find_window_entity};
        use objc2_core_foundation::CGPoint;

        let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
        harness.pump_frames(20);
        harness.mock_state.take_focus_requests();
        harness
            .world()
            .write_message(InputEvent(Event::HotzoneClick {
                point: CGPoint::new(1020.0, 400.0),
                edge: HotzoneEdge::Right,
            }));
        harness.pump_frames(10);
        assert!(harness.mock_state.take_focus_requests().contains(&1));

        let first = find_window_entity(0, harness.world());
        let second = find_window_entity(1, harness.world());
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.contains(first))
                .unwrap();
            strip.stack(second).unwrap();
        }
        harness.mock_state.focus_window(0);
        harness.pump_frames(15);
        harness.mock_state.take_focus_requests();
        harness
            .world()
            .write_message(InputEvent(Event::HotzoneClick {
                point: CGPoint::new(500.0, 765.0),
                edge: HotzoneEdge::Bottom,
            }));
        harness.pump_frames(10);
        assert!(harness.mock_state.take_focus_requests().contains(&1));
    }
}
