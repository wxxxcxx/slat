use bevy::app::{App, Plugin, Update};
use bevy::ecs::entity::Entity;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::{With, Without};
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
    ActiveWorkspaceMarker, Bounds, DockPosition, MissionControlActive, ObservedWindowFrame,
    Position, Scrolling, SpawnCommandsExt,
};
use bevy::ecs::schedule::common_conditions::on_message;

use crate::events::{Event, InputEvent};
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
                )
                    .run_if(mission_control_inactive),
                mouse_up_trigger.after(super::window_geometry::observe_external_window_geometry),
                horizontal_warp_mouse_trigger,
            )
                .run_if(on_message::<InputEvent>),
        );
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
/// This function finds the window at the click point and treats the click as
/// reveal intent: a tracked tiled window is asked to come fully into view
/// without waiting for its focus to be confirmed (ADR 0034). A click that lands
/// on a native surface Spool does not manage — a sheet, a drawer, an
/// application's own panel — is forwarded to the tracked window the platform
/// says owns that surface, and to nothing else.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the mouse down event.
/// * `windows` - A query for all windows.
/// * `strips` - The Space strips, to tell an active Space from a hidden one.
/// * `main_cid` - The main connection ID resource.
/// * `untracked_surfaces` - The bounded record of untracked surfaces already
///   reported, so a repeated click cannot repeat the diagnostic.
/// * `commands` - Bevy commands to trigger a reshuffle.
#[derive(SystemParam)]
struct MouseDownCtx<'w, 's> {
    windows: Windows<'w, 's>,
    strips: Query<
        'w,
        's,
        (
            Entity,
            &'static LayoutStrip,
            Option<&'static ActiveWorkspaceMarker>,
        ),
    >,
    active_workspace:
        Query<'w, 's, (Entity, Option<&'static Scrolling>), With<ActiveWorkspaceMarker>>,
    window_manager: Res<'w, WindowManager>,
    mouse_held: Query<'w, 's, Entity, With<MouseHeldMarker>>,
    focus: ResMut<'w, FocusCoordinator>,
    /// The Bar's own panels, when a Bar is running. Its clicks are the Bar's,
    /// not a window's: the tap sees them either way.
    bar: Option<NonSend<'w, crate::bar::BarManager>>,
    commands: Commands<'w, 's>,
}

/// Why a click on an untracked native surface could not be forwarded to a
/// tracked window.
///
/// Each variant records a distinct absence of evidence, so one diagnostic says
/// which read was missing instead of "nothing happened".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceOwnerGap {
    /// The `WindowServer` inventory named no owning process for the surface, so
    /// "same process" could not be checked at all.
    OwnerUnknown,
    /// No tracked window lists the surface among its associated windows.
    NotAssociated,
    /// Only windows of another process list the surface as associated.
    OtherProcess,
    /// The associated window is floating, unavailable, or otherwise not tiled.
    NotTiled,
    /// The associated window lives in a Space that is not the active one.
    OtherSpace,
    /// More than one tracked tiled window claims the surface.
    Ambiguous,
}

/// What a click on an untracked native surface belongs to.
enum ClickedSurfaceOwner {
    /// The tracked window the platform named as the surface's owner.
    Parent(Entity),
    /// Nothing may move, because no single tracked window was evidenced.
    Unresolved(SurfaceOwnerGap),
}

/// Attributes a clicked native surface to the tracked window that owns it.
///
/// A save sheet has its own window number and its own on-screen surface, so
/// clicking it never resolves to the window underneath it. It is not a window
/// Spool manages, and it must not become one (ADR 0034); the click is still
/// reveal intent for the window it belongs to. The only evidence accepted here
/// is the platform's own association list together with the surface's owning
/// process: the surface must appear in `SLSCopyAssociatedWindows` of a tracked
/// window, and that window must be in the same process, be tiled and available,
/// and live in the active Space. Geometry, titles and the frontmost application
/// are deliberately not evidence — a wrong guess scrolls a column the user did
/// not click.
///
/// Only a click that resolved to no tracked window reaches this, and it costs one
/// session owner inventory plus one association read per tracked window. That is
/// the price of never guessing.
fn resolve_clicked_surface_owner(
    windows: &Windows,
    strips: &Query<(Entity, &LayoutStrip, Option<&ActiveWorkspaceMarker>)>,
    window_manager: &WindowManager,
    surface_id: WinID,
) -> ClickedSurfaceOwner {
    let Some(owner_pid) = window_manager
        .window_owners_in_session()
        .and_then(|owners| owners.get(&surface_id).copied())
    else {
        return ClickedSurfaceOwner::Unresolved(SurfaceOwnerGap::OwnerUnknown);
    };

    let mut same_process = Vec::new();
    let mut other_process = 0;
    for (window, entity) in windows.iter() {
        if !window_manager
            .get_associated_windows(window.id())
            .contains(&surface_id)
        {
            continue;
        }
        if window.pid().ok() == Some(owner_pid) {
            same_process.push(entity);
        } else {
            other_process += 1;
        }
    }
    if same_process.is_empty() {
        return ClickedSurfaceOwner::Unresolved(if other_process > 0 {
            SurfaceOwnerGap::OtherProcess
        } else {
            SurfaceOwnerGap::NotAssociated
        });
    }

    let tiled = same_process
        .into_iter()
        .filter(|entity| {
            windows
                .get_tracked(*entity)
                .is_some_and(|(_, _, state)| state.is_tiled())
        })
        .collect::<Vec<_>>();
    if tiled.is_empty() {
        return ClickedSurfaceOwner::Unresolved(SurfaceOwnerGap::NotTiled);
    }

    let mut in_active_space = tiled.into_iter().filter(|entity| {
        strips
            .iter()
            .any(|(_, strip, active)| active.is_some() && strip.contains(*entity))
    });
    match (in_active_space.next(), in_active_space.next()) {
        (Some(parent), None) => ClickedSurfaceOwner::Parent(parent),
        (Some(_), Some(_)) => ClickedSurfaceOwner::Unresolved(SurfaceOwnerGap::Ambiguous),
        (None, _) => ClickedSurfaceOwner::Unresolved(SurfaceOwnerGap::OtherSpace),
    }
}

/// Native surfaces whose click already produced a diagnostic, most recent last.
///
/// Bounded on purpose: a click on an unmanaged surface is rare, a few of them
/// are enough to attribute the next report, and a session-long log stream about
/// the same panel is not worth the memory it would take to suppress.
#[derive(Default)]
struct UntrackedSurfaceDiagnostics {
    reported: Vec<WinID>,
}

const UNTRACKED_SURFACE_DIAGNOSTIC_LIMIT: usize = 8;

impl UntrackedSurfaceDiagnostics {
    /// True the first time this surface is seen, and only while the bound has
    /// room left.
    fn record(&mut self, surface_id: WinID) -> bool {
        if self.reported.contains(&surface_id)
            || self.reported.len() >= UNTRACKED_SURFACE_DIAGNOSTIC_LIMIT
        {
            return false;
        }
        self.reported.push(surface_id);
        true
    }
}

fn mouse_down_trigger(
    mut messages: MessageReader<InputEvent>,
    mut ctx: MouseDownCtx,
    mut untracked_surfaces: Local<UntrackedSurfaceDiagnostics>,
) {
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
            // The click landed on a native surface Spool does not manage: a
            // save sheet, a drawer, an application's own panel. It is not a
            // window and must not become one (ADR 0034). The click is still
            // reveal intent for the window it belongs to, and the sheet that
            // covers that window is exactly what stops a focus request from
            // ever confirming — so this path must not wait for one.
            ctx.focus.observe(FocusSignal::Untracked {
                generation: None,
                pid: None,
                window_id: Some(window_id),
            });
            match resolve_clicked_surface_owner(
                &ctx.windows,
                &ctx.strips,
                &ctx.window_manager,
                window_id,
            ) {
                ClickedSurfaceOwner::Parent(parent) => {
                    debug!(
                        surface = window_id,
                        "click on an untracked surface reveals the tracked window that owns it"
                    );
                    ctx.commands.ensure_visible(parent);
                }
                ClickedSurfaceOwner::Unresolved(gap) => {
                    // Nothing is moved, because nothing was evidenced. One
                    // bounded line per surface says which read was missing,
                    // which is what the next live report needs.
                    if untracked_surfaces.record(window_id) {
                        debug!(
                            surface = window_id,
                            ?gap,
                            "click on an untracked surface has no single tracked parent to reveal"
                        );
                    }
                }
            }
            continue;
        };
        ctx.focus.observe(FocusSignal::Resolve {
            pid: window.pid().ok(),
            candidate: Some(window_id),
        });

        // Stop any ongoing scroll. The click then enters the standard explicit
        // focus path, which also ends manual column-scroll ownership.
        for (entity, scroll) in &ctx.active_workspace {
            if scroll.is_some()
                && let Ok(mut entity_commands) = ctx.commands.get_entity(entity)
            {
                entity_commands.try_remove::<Scrolling>();
            }
        }
        ctx.commands.focus_entity(entity, false);
        // Click intent owns reveal (ADR 0034): the user pointed at this column,
        // so it comes into view now, without waiting for the focus request above
        // to be confirmed — a sheet holding `AXFocusedWindow` can stop that
        // confirmation for as long as the sheet is open. This is not a second
        // focus request, and `ensure_visible_in_strip` moves the strip only by
        // the shortfall, so a fully visible window moves nothing.
        //
        // The effect belongs to the Space that owns the window (ADR 0036): if
        // that Space is not the active one yet — the click that switches to it
        // is exactly how this happens — the intent is parked on its strip and
        // consumed on the first frame the Space is active. Writing it now would
        // animate a Space nobody can see and the arrival would then correct it.
        if ctx
            .windows
            .get_tracked(entity)
            .is_some_and(|(_, _, state)| state.is_tiled())
        {
            match ctx
                .strips
                .iter()
                .find(|(_, strip, _)| strip.contains(entity))
            {
                Some((_, _, Some(_))) => ctx.commands.ensure_visible(entity),
                Some((strip_entity, _, None)) => {
                    debug!(
                        window_id = window_id,
                        ?strip_entity,
                        "click reveal parked until that Space is the active one"
                    );
                    ctx.commands
                        .entity(strip_entity)
                        .insert(crate::ecs::focus::PendingReveal(entity));
                }
                // A tiled window in no strip has no column to reveal.
                None => continue,
            }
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
    fn mouse_down_focus_clears_column_scrolling_ownership() {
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

        // A click on a tracked window is an explicit mouse focus path.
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
}
