use accessibility_sys::kAXErrorNoValue;
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::{ChildOf, Children};
use bevy::ecs::lifecycle::{Add, Remove, RemovedComponents};
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::observer::On;
use bevy::ecs::query::Changed;
use bevy::ecs::query::{Has, With, Without};
use bevy::ecs::system::{Commands, Populated, Query, Res, ResMut, Single, SystemParam};
use bevy::math::IRect;
use bevy::time::Time;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tracing::{Level, debug, error, instrument, trace, warn};

use super::{
    ActiveDisplayMarker, BProcess, Floating, FreshMarker, MissionControlActive, PreviousTiledStrip,
    RetileWindow, RetryFrontSwitch, SpawnWindowTrigger, StrayFocusEvent, Tiling, Timeout,
    WindowVisibility,
};
use crate::config::Config;
use crate::ecs::focus::{FocusCoordinator, FocusRequestKind, FocusSignal};
use crate::ecs::layout::{EntryPlacement, LayoutStrip, WidthIntent, enter_layout};
use crate::ecs::membership::{self, Departure};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::{WindowCtx, Windows};
use crate::ecs::placement::{
    LandingOutcome, LandingStage, PlacementDecision, apply_layout_decision, apply_placement,
    finish_pending_window_defaults, lands_in_layout,
};
use crate::ecs::reconcile::{WindowStateSync, WindowUnavailable};
use crate::ecs::tiling_state::{TilingDecision, write_decision};
use crate::ecs::topology::ActiveDisplayRecheck;
use crate::ecs::window_frame::DefaultWindowFrame;
use crate::ecs::workspace::{PendingSpaceDestruction, WindowSpaceReassignmentPending};
use crate::ecs::{
    ActiveWorkspaceMarker, Bounds, DesiredWindowFrame, DockPosition, FullscreenDefaultsDeferred,
    FullscreenReturn, InitialWindowMarker, Initializing, LayoutPosition, NativeFullscreen,
    NativeWindowSizeRange, ObservedWindowFrame, Position, PresentedWindowFrame, RepositionMarker,
    ResizeMarker, RetilePending, Scrolling, SendMessageTrigger, SpawnCommandsExt,
    VerifyWindowPosition, WindowDefaultsApplied, WindowDefaultsPending, WindowFrameMotion,
    WindowOwnershipChanged, WindowProperties,
};
use crate::events::{DestroySource, Event, FocusObservation, FocusSource};
use crate::manager::{
    Application, Display, Origin, Process, Size, Window, WindowManager, WindowPadding,
    WindowSizeRangeObservation,
};
use crate::platform::{Pid, WinID, WindowIncarnation, WorkspaceId};
use crate::util::round_px;
use crate::window_policy::LayoutDecision;

/// The display currently in front, paired with the Dock's edge — together they
/// give the usable viewport a window has to be fitted into.
type ActiveDisplayViewport<'w, 's> =
    Single<'w, 's, (&'static Display, Option<&'static DockPosition>), With<ActiveDisplayMarker>>;

/// The layout strips a focus observation inspects: which Space owns the window,
/// whether that strip is already active, whether it is visible, and which
/// display it belongs to.
type FocusWorkspaces<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        Has<ActiveWorkspaceMarker>,
        Has<VisibleNativeSpaceMarker>,
        Option<&'static ChildOf>,
    ),
>;

type ResizeVerificationWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Window,
        &'static mut Position,
        &'static mut Bounds,
        &'static mut DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
        Option<&'static mut ObservedWindowFrame>,
        Has<Floating>,
    ),
    Without<WindowSpaceReassignmentPending>,
>;

type DefaultableWindows<'w, 's> = Populated<
    'w,
    's,
    (
        Entity,
        &'static mut Window,
        &'static mut Position,
        &'static mut Bounds,
        &'static mut DesiredWindowFrame,
        &'static mut PresentedWindowFrame,
        Option<&'static mut ObservedWindowFrame>,
        &'static ChildOf,
    ),
    (
        With<WindowDefaultsPending>,
        Without<WindowDefaultsApplied>,
        Without<DefaultWindowFrame>,
        Without<FullscreenDefaultsDeferred>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

type PositionedWindows<'w, 's> = Populated<
    'w,
    's,
    (
        Entity,
        Has<InitialWindowMarker>,
        Has<FullscreenReturn>,
        Has<Tiling>,
        &'static ObservedWindowFrame,
    ),
    (
        With<WindowDefaultsPending>,
        With<WindowDefaultsApplied>,
        With<ObservedWindowFrame>,
        Without<FullscreenDefaultsDeferred>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

#[derive(SystemParam)]
pub(super) struct SpawnWindowCtx<'w, 's> {
    windows: Query<'w, 's, (Entity, &'static Window, &'static ChildOf)>,
    apps: Query<'w, 's, (Entity, &'static mut Application)>,
    launch_capture: crate::ecs::exit_restore::LaunchCapture<'w, 's>,
    initializing: Option<Res<'w, Initializing>>,
    sync: ResMut<'w, WindowStateSync>,
    config: Res<'w, Config>,
    window_manager: Res<'w, WindowManager>,
    topology: Res<'w, super::topology::NativeTopology>,
    admissions: ResMut<'w, super::handover::SurfaceAdmissions>,
    time: Res<'w, Time>,
    commands: Commands<'w, 's>,
}

/// Computes the passthrough keybinding set for the given window/app and
/// publishes it to the input thread. Called on focus change and config reload.
fn update_passthrough(window: &Window, app: &Application, config: &Config) {
    let properties = WindowProperties::new(app, window, config);
    crate::platform::input::set_focused_passthrough(properties.passthrough_keys());
}

fn focus_query_failure_level(error: &crate::errors::Error) -> Level {
    if error.macos_code() == Some(kAXErrorNoValue) {
        Level::DEBUG
    } else {
        Level::WARN
    }
}

/// Reports one failed read of an application's focused window.
///
/// The process and the application name are part of the record, not decoration:
/// without them a run of these lines cannot be attributed to any application,
/// which is exactly what made the Chrome sheet report undecidable from its own
/// log. `ax_window_id` failing on the focused element (`InvalidInput`) stays a
/// WARN on purpose — it is the shape a sheet produces, and it must be visible.
fn log_focus_query_failure(error: &crate::errors::Error, pid: Pid, application: &str) {
    if focus_query_failure_level(error) == Level::DEBUG {
        debug!(
            pid,
            app = application,
            "focused window is not available yet: {error}"
        );
    } else {
        warn!(pid, app = application, "can not get current focus: {error}");
    }
}

/// Re-applies the configuration side effects that must follow any config change:
/// the per-display menubar-height override and the focused window's passthrough
/// keys after a successful Lua reload.
#[cfg(feature = "lua")]
pub(crate) fn apply_config_side_effects(
    config: &Config,
    displays: &mut Query<&mut Display>,
    windows: &Windows,
    applications: &Query<&Application>,
) {
    let height = config.menubar_height();
    for mut display in &mut *displays {
        display.set_menubar_height_override(height);
    }

    // Recompute passthrough keys for the currently focused window.
    if let Some((_, entity)) = windows.focused()
        && let Some((window, _, parent)) = windows.get_parent(entity)
        && let Ok(app) = applications.get(parent)
    {
        update_passthrough(window, app, config);
    }
}

/// Handles the event when an application switches to the front. It updates the focused window and PSN.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the application front switched event.
/// * `processes` - A query for all processes with their children.
/// * `applications` - A query for all applications.
/// * `focused_window` - A query for the focused window.
/// * `focus` - The focus coordinator, which records the observation.
/// * `commands` - Bevy commands to trigger events and manage components.
pub(super) fn front_switched_trigger(
    mut messages: MessageReader<Event>,
    processes: Query<(&BProcess, &Children)>,
    applications: Query<(Entity, &Application)>,
    mut focus: ResMut<FocusCoordinator>,
    mut commands: Commands,
) {
    const FRONT_SWITCH_RETRY_SEC: u64 = 2;
    for event in messages.read() {
        let (app_entity, app, app_name, source, front_switched) = match event {
            Event::ApplicationFrontSwitched { psn } => {
                let Some((BProcess(process), children)) =
                    processes.iter().find(|process| &process.0.psn() == psn)
                else {
                    debug!("Unable to find process with PSN {psn:?}");
                    continue;
                };

                if children.len() > 1 {
                    warn!("Multiple apps registered to process '{}'.", process.name());
                }
                let Some(&app_entity) = children.first() else {
                    error!("No application for process '{}'.", process.name());
                    continue;
                };
                let Ok((_, app)) = applications.get(app_entity) else {
                    error!("No application for process '{}'.", process.name());
                    continue;
                };
                (
                    app_entity,
                    app,
                    process.name().to_string(),
                    FocusSource::ApplicationFrontSwitch,
                    true,
                )
            }
            Event::FocusRevalidationRequested { pid, source } => {
                let mut uncertain = None;
                let mut current = None;
                for candidate @ (_, app) in applications.iter().filter(|(_, app)| app.pid() == *pid)
                {
                    match app.is_running() {
                        Ok(true) => {
                            current = Some(candidate);
                            break;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            debug!(pid, %error, "focus revalidation liveness check failed open");
                            uncertain.get_or_insert(candidate);
                        }
                    }
                }
                let Some((app_entity, app)) = current.or(uncertain) else {
                    debug!("Unable to revalidate focus for pid {pid} from {source:?}");
                    continue;
                };
                (app_entity, app, app.name().to_string(), *source, false)
            }
            _ => continue,
        };

        // AX focused UI elements are application-local. Background tab changes
        // must not invalidate global focus and retrigger tiled layer raises.
        if !front_switched && !app.is_frontmost() {
            continue;
        }
        debug!("resolving focused window for application: {app_name}");
        let generation = focus
            .observe(FocusSignal::Resolve {
                pid: Some(app.pid()),
                candidate: None,
            })
            .generation()
            .expect("starting focus resolution returns a generation");

        if let Ok(focused_id) = app.focused_window_id().inspect_err(|err| {
            log_focus_query_failure(err, app.pid(), &app_name);
        }) {
            // A front switch that happened while the cursor sits on another
            // window did not come from the pointer: it is a Cmd-Tab or an
            // application taking activation. No Spool request names this window,
            // so its source is `FocusRequestSource::Native` and the confirmation
            // reveals and may warp the pointer like any ordinary focus change.
            // Nothing is cleared here; the source is decided where the focus
            // change is recorded.
            commands.trigger(SendMessageTrigger(Event::resolved_focus(
                focused_id,
                app.pid(),
                source,
                generation,
            )));
        } else {
            // Transient AX error (e.g. kAXErrorCannotComplete during app transitions).
            // Schedule a retry to query the focused window once the app is ready.
            commands.spawn(RetryFrontSwitch::new(
                app_entity,
                generation,
                Duration::from_secs(FRONT_SWITCH_RETRY_SEC),
            ));
        }
    }
}

/// Handles the event when a window gains focus. It updates the focused window, PSN, and reshuffles windows.
/// It also centers the mouse on the focused window if focus-follows-mouse is enabled.
///
/// # Arguments
///
/// * `messages` - The event stream carrying the window focused event.
/// * `applications` - A query for all applications.
/// * `workspaces` - A query for the layout strips, to locate the owner and active strip.
/// * `focus` - Confirmed, requested, and per-Space navigation focus state.
/// * `global_state` - Focus-follows-mouse and reshuffle flags.
/// * `ctx` - Window queries, configuration and the command buffer.
fn confirm_tracked_focus_observation(
    observation: FocusObservation,
    entity: Entity,
    app: &Application,
    focus: &mut FocusCoordinator,
) -> bool {
    if !app.is_frontmost() {
        return false;
    }
    let Ok(focused_window_id) = app.focused_window_id().inspect_err(|error| {
        debug!(
            window_id = observation.window_id,
            %error,
            "focus observation deferred because AX focus is unavailable"
        );
    }) else {
        return false;
    };
    if focused_window_id != observation.window_id {
        return false;
    }
    let Some(generation) = focus
        .observe(FocusSignal::Candidate {
            generation: observation.generation,
            pid: observation.pid,
            window_id: observation.window_id,
        })
        .generation()
    else {
        return false;
    };
    focus
        .observe(FocusSignal::Tracked {
            generation,
            entity,
            window_id: observation.window_id,
        })
        .accepted()
}

fn queue_untracked_focus_observation(
    observation: FocusObservation,
    focus: &mut FocusCoordinator,
    commands: &mut Commands,
) {
    const RETRY_SEC: u64 = 2;
    let Some(generation) = focus
        .observe(FocusSignal::Candidate {
            generation: observation.generation,
            pid: observation.pid,
            window_id: observation.window_id,
        })
        .generation()
    else {
        return;
    };
    focus.observe(FocusSignal::Untracked {
        generation: Some(generation),
        pid: observation.pid,
        window_id: Some(observation.window_id),
    });
    let timeout = Timeout::new(Duration::from_secs(RETRY_SEC), None, commands);
    commands.spawn((
        timeout,
        StrayFocusEvent(FocusObservation {
            generation: Some(generation),
            ..observation
        }),
    ));
}

#[instrument(level = Level::DEBUG, skip_all)]
#[allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    reason = "focus evidence, the recheck request, and workspace projection share one ordered observer"
)]
pub(super) fn window_focused_trigger(
    mut messages: MessageReader<Event>,
    applications: Query<&Application>,
    workspaces: FocusWorkspaces,
    displays: Query<Entity, With<ActiveDisplayMarker>>,
    mut recheck: ResMut<ActiveDisplayRecheck>,
    mut focus: ResMut<FocusCoordinator>,
    mut ctx: WindowCtx,
) {
    for event in messages.read() {
        let Event::WindowFocused(observation) = *event else {
            continue;
        };
        let window_id = observation.window_id;
        if observation
            .generation
            .is_some_and(|generation| !focus.is_current(generation))
        {
            debug!(
                "Discarding stale focus observation for window {window_id} from {:?}.",
                observation.source
            );
            continue;
        }

        let Some((window, entity, parent)) =
            ctx.windows
                .find_parent_matching(window_id, |window, parent| {
                    applications.get(parent).is_ok_and(|app| {
                        observation.pid.is_none_or(|pid| app.pid() == pid)
                            && observation
                                .incarnation
                                .is_none_or(|incarnation| window.incarnation() == incarnation)
                            && app.is_frontmost()
                            && app.owns_window(window).is_ok_and(|owned| owned)
                    })
                })
        else {
            queue_untracked_focus_observation(observation, &mut focus, &mut ctx.commands);
            continue;
        };

        let Ok(app) = applications.get(parent) else {
            warn!("Unable to get parent for window {}.", window.id());
            continue;
        };

        let already_focused = ctx
            .windows
            .focused()
            .is_some_and(|(_, focused_entity)| focused_entity == entity);

        // Delayed cross-app and same-app events must not overwrite a newer
        // focus observation or its passthrough configuration.
        if !confirm_tracked_focus_observation(observation, entity, app, &mut focus) {
            continue;
        }

        // Always keep passthrough in sync. An internal focus_entity call races
        // with the OS WindowFocused event; without this the passthrough keys
        // remain stale from a previously focused window.
        update_passthrough(window, app, &ctx.config);

        let Some((_, _, window_state)) = ctx.windows.get_tracked(entity) else {
            continue;
        };
        if matches!(window_state.visibility(), Some(WindowVisibility::Hidden)) {
            if let Ok(mut entity_commands) = ctx.commands.get_entity(entity) {
                entity_commands.try_remove::<WindowVisibility>();
            }
            ctx.commands
                .trigger(SendMessageTrigger(Event::window_focused(window_id)));
            continue;
        }

        // Reactivate the owning Space before treating duplicate focus
        // as a no-op; the focus marker can lag a system Space transition.
        // Track the active workspace as a fallback so the coordinator can
        // retain a navigation anchor before the entity is routed into a strip.
        let mut owner = None;
        let mut owning_workspace_id = None;
        let mut active_workspace_id = None;
        for (_strip_entity, strip, active, visible, child) in &workspaces {
            if active {
                active_workspace_id = Some(strip.id());
            }
            if owner.is_none() && strip.contains(entity) {
                owning_workspace_id = Some(strip.id());
                owner = Some((active, visible, child.map(ChildOf::parent)));
            }
        }

        if owner.is_none() && window_state.is_tiled() {
            // The window just spawned and has not yet been inserted into the strip.
            continue;
        }

        // A focus observation is the only cross-display clue Spool gets: when
        // the focused window sits in a visible Space that belongs to a different
        // display than the active one, ask the topology path for one targeted
        // re-read. Focus never writes the active-Space marker itself — it only
        // requests the observation that lets the single writer move it.
        if let Some((active, visible, parent)) = owner
            && !active
            && visible
        {
            let mut active_displays = displays.iter();
            if let Some(active_display_entity) = active_displays.next()
                && active_displays.next().is_none()
                && Some(active_display_entity) != parent
            {
                recheck.request();
            }
        }

        // Record before the already-focused short-circuit below so tier and
        // per-Space navigation history also sees duplicate confirmations.
        if let Some(workspace_id) = owning_workspace_id.or(active_workspace_id)
            && let Some((_, _, state)) = ctx.windows.get_tracked(entity)
        {
            focus.record_navigation(workspace_id, entity, state.is_visible());
        }

        // A duplicate confirmation is not a focus change: the marker already
        // names this window, so re-deriving the strip here is what turned one
        // Space arrival into several targets
        // ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
        // A first confirmation may have preceded layout membership and therefore
        // had no column to reveal; the final landing compensates for that one
        // gap when it enters the active strip.
        if already_focused {
            continue;
        }

        debug!("window {} ({entity}) focused.", window.id());
    }
}

/// Handles Mission Control events, updating the `MissionControlActive` resource.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the Mission Control event.
/// * `mission_control_active` - The `MissionControlActive` resource.
#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
pub(super) fn mission_control_trigger(
    mut messages: MessageReader<Event>,
    windows: Windows,
    mut workspaces: Query<(
        Entity,
        &mut LayoutStrip,
        Has<ActiveWorkspaceMarker>,
        Option<&Scrolling>,
    )>,
    mut mission_control_active: ResMut<MissionControlActive>,
    window_manager: Res<WindowManager>,
    mut commands: Commands,
) {
    for event in messages.read() {
        match event {
            Event::MissionControlShowAllWindows
            | Event::MissionControlShowFrontWindows
            | Event::MissionControlShowDesktop => {
                mission_control_active.as_mut().0 = true;
                for (entity, _, _, scroll) in &workspaces {
                    if scroll.is_some()
                        && let Ok(mut entity_commands) = commands.get_entity(entity)
                    {
                        entity_commands.try_remove::<Scrolling>();
                    }
                }
            }
            Event::MissionControlExit => {
                mission_control_active.as_mut().0 = false;

                // Check if some windows disappeared from the current workspace
                // - e.g. they were moved away during mission control.
                if let Some(mut active_strip) = workspaces
                    .iter_mut()
                    .find_map(|(_, strip, active, _)| active.then_some(strip))
                    && let Ok(present_windows) =
                        window_manager.windows_in_workspace(active_strip.id())
                {
                    let moved_windows = active_strip
                        .all_windows()
                        .into_iter()
                        .filter_map(|entity| windows.get(entity).zip(Some(entity)))
                        .filter(|(window, _)| !present_windows.contains(&window.id()));
                    for (window, entity) in moved_windows {
                        debug!(
                            "window {} {entity} moved, removing from workspace {}",
                            window.id(),
                            active_strip.id(),
                        );
                        // Simply removing them from the current strip is enough,
                        // they will be re-detected during the workspace change.
                        membership::apply(
                            &mut active_strip,
                            membership::leave(entity, Departure::SpaceChange),
                        );
                    }
                }
            }
            _ => (),
        }
    }
}

/// Dispatches process-related messages, such as application launch and termination.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the application event.
/// * `processes` - A query for all processes.
/// * `commands` - Bevy commands to spawn or despawn entities.
pub(super) fn application_event_trigger(
    mut messages: MessageReader<Event>,
    processes: Query<(&BProcess, Entity)>,
    mut commands: Commands,
) {
    const PROCESS_READY_TIMEOUT_SEC: u64 = 5;
    let find_process = |psn| {
        processes
            .iter()
            .find(|(BProcess(process), _)| process.psn() == psn)
    };

    for event in messages.read() {
        match event {
            Event::ApplicationLaunched { psn, observer } if find_process(*psn).is_none() => {
                let process: BProcess = Process::new(psn, observer.clone()).into();
                if process.pid() == 0 {
                    debug!("Skipping process with PID 0 (likely kernel_task).");
                    continue;
                }
                if crate::ecs::is_own_process(process.pid()) {
                    debug!("Skipping Spool's own process in the window lifecycle");
                    continue;
                }
                let timeout = Timeout::new(
                    Duration::from_secs(PROCESS_READY_TIMEOUT_SEC),
                    Some(format!(
                        "Process '{}' did not become ready in {PROCESS_READY_TIMEOUT_SEC}s.",
                        process.name()
                    )),
                    &mut commands,
                );
                commands.spawn((FreshMarker, timeout, process));
            }

            Event::ApplicationTerminated { psn } => {
                if let Some((_, entity)) = find_process(*psn)
                    && let Ok(mut entity_commands) = commands.get_entity(entity)
                {
                    entity_commands.try_despawn();
                }
            }
            _ => (),
        }
    }
}

/// Dispatches application-related messages, such as window creation, destruction, and resizing.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the window event.
/// * `windows` - A query for all windows.
/// * `displays` - A query for the active display.
/// * `main_cid` - The main connection ID resource.
/// * `commands` - Bevy commands to spawn or despawn entities.
pub(super) fn dispatch_application_messages(
    mut messages: MessageReader<Event>,
    windows: Windows,
    applications: Query<(&Application, &Children)>,
    visibility_query: Query<&WindowVisibility>,
    mut commands: Commands,
) {
    let find_window = |window_id, incarnation| match incarnation {
        Some(incarnation) => windows.find_incarnation(window_id, incarnation),
        None => windows.find(window_id),
    };

    for event in messages.read() {
        match event {
            Event::WindowMinimized {
                window_id,
                incarnation,
            } => {
                if let Some((_, entity)) = find_window(*window_id, *incarnation)
                    && let Ok(mut entity_commands) = commands.get_entity(entity)
                {
                    entity_commands.try_insert(WindowVisibility::Minimized);
                }
            }

            Event::WindowDeminimized {
                window_id,
                incarnation,
            } => {
                if let Some((_, entity)) = find_window(*window_id, *incarnation)
                    && matches!(
                        visibility_query.get(entity),
                        Ok(WindowVisibility::Minimized)
                    )
                    && let Ok(mut entity_commands) = commands.get_entity(entity)
                {
                    entity_commands.try_remove::<WindowVisibility>();
                }
            }

            Event::ApplicationHidden { pid } => {
                let mut found = false;
                for (app, children) in applications.iter().filter(|(app, _)| app.pid() == *pid) {
                    match app.is_running() {
                        Ok(false) => continue,
                        Ok(true) => {}
                        Err(error) => {
                            debug!(pid, %error, "application hide liveness check failed open");
                        }
                    }
                    found = true;
                    for entity in children {
                        // Preserve a minimized state; layout mode is independent.
                        if visibility_query.get(*entity).is_err()
                            && let Ok(mut entity_commands) = commands.get_entity(*entity)
                        {
                            entity_commands.try_insert(WindowVisibility::Hidden);
                        }
                    }
                }
                if !found {
                    warn!("Unable to find with pid {pid}");
                }
            }

            Event::ApplicationVisible { pid } => {
                let mut found = false;
                for (app, children) in applications.iter().filter(|(app, _)| app.pid() == *pid) {
                    match app.is_running() {
                        Ok(false) => continue,
                        Ok(true) => {}
                        Err(error) => {
                            debug!(pid, %error, "application show liveness check failed open");
                        }
                    }
                    found = true;
                    for entity in children {
                        // Only restore windows that were hidden by the app hide/show cycle.
                        // Preserve layout mode and minimized state.
                        if matches!(visibility_query.get(*entity), Ok(WindowVisibility::Hidden))
                            && let Ok(mut entity_commands) = commands.get_entity(*entity)
                        {
                            entity_commands.try_remove::<WindowVisibility>();
                        }
                    }
                }
                if !found {
                    warn!("Unable to find application with pid {pid}");
                }
            }
            _ => (),
        }
    }
}

fn clamp_origin_to_bounds(origin: IRect, size: Size, bounds: IRect) -> IRect {
    let max = (bounds.max - size).max(bounds.min);
    let min = origin.min.clamp(bounds.min, max);
    IRect::from_corners(min, min + size)
}

type PendingFloating<'w, 's> = Query<
    'w,
    's,
    Has<RetilePending>,
    bevy::ecs::query::Or<(With<WindowDefaultsPending>, With<RetilePending>)>,
>;

#[derive(SystemParam)]
pub(super) struct FloatingTransactions<'w, 's> {
    pending: PendingFloating<'w, 's>,
    tiling: Query<'w, 's, (), With<Tiling>>,
}

impl FloatingTransactions<'_, '_> {
    fn handles_transition(&self, entity: Entity) -> bool {
        // Initial placement and retile own geometry; neither can race a
        // second cosmetic active-display grid or pop-out resize here.
        self.pending.get(entity).is_ok()
    }

    /// Whether tabs policy, not a user or capability choice, made this window
    /// float. The sticky record is the answer; `Floating` alone cannot tell the
    /// two apart.
    fn is_policy_floating(&self, entity: Entity) -> bool {
        self.tiling.contains(entity)
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
pub(super) fn window_floating_trigger(
    trigger: On<Add, Floating>,
    pending_defaults: FloatingTransactions,
    apps: Query<(Entity, &Application)>,
    mut workspaces: Query<(&mut LayoutStrip, Has<ActiveWorkspaceMarker>)>,
    // `Option<Single>` rather than `Single`: an unresolvable display would skip the
    // whole observer, but the strip removal below must still run without one.
    active_display: Option<ActiveDisplayViewport>,
    initializing: Option<Res<Initializing>>,
    mut ctx: WindowCtx,
) {
    const FLOATING_MAX_SCREEN_RATIO_NUM: i32 = 4;
    const FLOATING_MAX_SCREEN_RATIO_DEN: i32 = 5;
    const FLOATING_POP_OFFSET: i32 = 32;

    fn offset_frame_within_bounds(frame: IRect, bounds: IRect, offset: i32) -> IRect {
        let candidates = [
            (offset, offset),
            (offset, -offset),
            (-offset, offset),
            (-offset, -offset),
            (offset, 0),
            (-offset, 0),
            (0, offset),
            (0, -offset),
        ];

        for (dx, dy) in candidates {
            let moved = IRect::from_corners(
                Origin::new(frame.min.x + dx, frame.min.y + dy),
                Origin::new(frame.max.x + dx, frame.max.y + dy),
            );
            if moved.min.x >= bounds.min.x
                && moved.max.x <= bounds.max.x
                && moved.min.y >= bounds.min.y
                && moved.max.y <= bounds.max.y
            {
                return moved;
            }
        }

        frame
    }

    let entity = trigger.event().entity;
    let Some((_, _, state)) = ctx.windows.get_tracked(entity) else {
        return;
    };
    if !state.is_floating() {
        return;
    }

    debug!("Entity {entity} is floating.");

    // A window on a virtual row that isn't on screen is off-screen by design;
    // popping it onto the active display would paint it over the row the user
    // is actually looking at.
    let parked_out_of_view = workspaces
        .iter()
        .any(|(strip, active)| !active && strip.contains(entity));

    // Drop the strip membership first, before anything below can bail early —
    // a floating window still reserves column space in the strip otherwise,
    // leaving a gap that never closes on its own.
    for (mut strip, _) in &mut workspaces {
        membership::apply(&mut strip, membership::leave(entity, Departure::Placement));
    }

    // Tabs policy already removed the whole item and inserted this marker. The
    // floating observer must not add a cosmetic pop-out or grid placement on
    // top of an effect-free membership demotion.
    if pending_defaults.is_policy_floating(entity) {
        debug!("Entity {entity} is policy-floating; keeping its current frame.");
        return;
    }

    if pending_defaults.handles_transition(entity) {
        return;
    }

    let Some((display, dock)) = active_display.map(|display| *display) else {
        return;
    };
    let display_bounds = display.viewport(dock, &ctx.config);

    let Some((window, _, parent)) = ctx.windows.get_parent(entity) else {
        return;
    };
    // Capability fallback must not run the cosmetic "pop out" resize or a grid
    // write that the window cannot support (including a failed retile request).
    if window.capability_decision() != LayoutDecision::Tile {
        return;
    }
    let Some(frame) = ctx.windows.observed_frame(entity) else {
        return;
    };
    let Ok((_, app)) = apps.get(parent) else {
        return;
    };

    let properties = WindowProperties::new(app, window, &ctx.config);

    // Skip the active-display reposition/resize during init; the strip
    // removal below still has to run.
    if parked_out_of_view {
        debug!("Entity {entity} is floating on a hidden virtual row, keeping its frame.");
    } else if let Some((rx, ry, rw, rh)) = properties.grid_ratios() {
        let x = display_bounds.min.x + round_px(f64::from(display_bounds.width()) * rx);
        let y = display_bounds.min.y + round_px(f64::from(display_bounds.height()) * ry);
        let w = round_px(f64::from(display_bounds.width()) * rw);
        let h = round_px(f64::from(display_bounds.height()) * rh);
        ctx.commands.reposition_entity(entity, Origin::new(x, y));
        ctx.commands.resize_entity(entity, Size::new(w, h));
    } else if initializing.is_none() && !properties.floating() {
        let max_width =
            display_bounds.width() * FLOATING_MAX_SCREEN_RATIO_NUM / FLOATING_MAX_SCREEN_RATIO_DEN;
        let max_height =
            display_bounds.height() * FLOATING_MAX_SCREEN_RATIO_NUM / FLOATING_MAX_SCREEN_RATIO_DEN;
        let new_width = frame.width().min(max_width);
        let new_height = frame.height().min(max_height);

        let mut target_frame =
            IRect::from_corners(frame.min, frame.min + Origin::new(new_width, new_height));
        target_frame = clamp_origin_to_bounds(target_frame, target_frame.size(), display_bounds);
        target_frame =
            offset_frame_within_bounds(target_frame, display_bounds, FLOATING_POP_OFFSET);

        if target_frame.size() != frame.size() {
            ctx.commands.resize_entity(
                entity,
                Size::new(target_frame.width(), target_frame.height()),
            );
        }
        if target_frame.min != frame.min {
            ctx.commands.reposition_entity(entity, target_frame.min);
        }
    }
}

fn remember_tiled_strip(entity: Entity, strip: &LayoutStrip, commands: &mut Commands) {
    if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_insert(PreviousTiledStrip {
            workspace_id: strip.id(),
            index: strip.index_of(entity).unwrap_or(strip.len()),
        });
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
pub(super) fn window_visibility_trigger(
    trigger: On<Add, WindowVisibility>,
    windows: Windows,
    workspaces: Query<&mut LayoutStrip>,
    mut focus: ResMut<FocusCoordinator>,
    mut commands: Commands,
) {
    let entity = trigger.event().entity;
    if windows.get_tracked(entity).is_some() {
        debug!("Entity {entity} is minimized or hidden.");
        focus.observe(FocusSignal::Withdrawn { entity });

        for mut strip in workspaces {
            if strip.contains(entity) {
                remember_tiled_strip(entity, &strip, &mut commands);
                membership::apply(&mut strip, membership::leave(entity, Departure::Hidden));
            }
        }
    }
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
pub(super) fn window_floating_removed_trigger(
    trigger: On<Remove, Floating>,
    mut commands: Commands,
) {
    commands.trigger(RetileWindow(trigger.event().entity));
}

pub(super) fn window_visibility_removed_trigger(
    trigger: On<Remove, WindowVisibility>,
    windows: Query<Has<Floating>, With<Window>>,
    mut commands: Commands,
) {
    if windows
        .get(trigger.event().entity)
        .is_ok_and(|floating| !floating)
    {
        commands.trigger(RetileWindow(trigger.event().entity));
    }
}

#[derive(SystemParam)]
pub(super) struct RetileState<'w, 's> {
    previous_strips: Query<'w, 's, &'static PreviousTiledStrip>,
    tiling: Query<'w, 's, (), With<Tiling>>,
    pending_reassignments: Query<'w, 's, (), With<WindowSpaceReassignmentPending>>,
    pending_defaults: Query<'w, 's, (), With<WindowDefaultsPending>>,
    displays: Query<'w, 's, (&'static Display, Option<&'static DockPosition>)>,
    topology: Res<'w, super::topology::NativeTopology>,
    window_manager: Res<'w, WindowManager>,
    time: Res<'w, bevy::time::Time>,
}

impl RetileState<'_, '_> {
    fn destination(&self, window_id: WinID, config: &Config) -> Option<(WorkspaceId, IRect)> {
        let workspace_id = self
            .topology
            .observe_memberships(&self.window_manager)
            .ok()?
            .unique_space(window_id)?;
        if self.topology.is_fullscreen(workspace_id) {
            return None;
        }
        let owner = self
            .topology
            .known_displays()
            .find_map(|(display, spaces)| spaces.contains(&workspace_id).then_some(display.id()))?;
        let (display, dock) = self
            .displays
            .iter()
            .find(|(display, _)| display.id() == owner)?;
        Some((workspace_id, display.viewport(dock, config)))
    }
}

type PendingRetiles<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static RetilePending),
    (
        With<Window>,
        Without<WindowDefaultsPending>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
        Without<WindowVisibility>,
    ),
>;

type RetileWorkspaces<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut LayoutStrip,
        &'static mut Position,
        Has<ActiveWorkspaceMarker>,
    ),
    (Without<Window>, Without<PendingSpaceDestruction>),
>;

pub(super) fn retry_pending_retiles(
    pending: PendingRetiles,
    time: Res<bevy::time::Time>,
    mut commands: Commands,
) {
    for (entity, retry) in &pending {
        if time.elapsed() >= retry.0 {
            commands.trigger(RetileWindow(entity));
        }
    }
}

type PendingSizeEntries<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NativeWindowSizeRange,
        &'static super::Bounds,
    ),
    (
        Changed<NativeWindowSizeRange>,
        With<RetilePending>,
        With<Window>,
        Without<Tiling>,
        Without<WindowDefaultsPending>,
        Without<WindowUnavailable>,
        Without<WindowSpaceReassignmentPending>,
        Without<WindowVisibility>,
    ),
>;

/// A first-entry retry should not wait for the timer after the exact evidence it
/// was waiting for arrives. This observes only a committed native-size answer;
/// an unresolved answer leaves the existing retile latch and cadence alone.
pub(super) fn retry_pending_size_entries(changed: PendingSizeEntries, mut commands: Commands) {
    for (entity, range, bounds) in &changed {
        if range.confirms_layout_entry(Some(bounds.0)) {
            commands.trigger(RetileWindow(entity));
        }
    }
}

fn prepare_retile(
    entity: Entity,
    destination_ready: bool,
    already_member: bool,
    state: &RetileState,
    ctx: &mut WindowCtx,
) -> bool {
    let RetileState {
        previous_strips,
        tiling,
        pending_reassignments,
        pending_defaults,
        time,
        ..
    } = state;
    if tiling.contains(entity) {
        debug!(
            ?entity,
            "refusing retile for sticky tabs policy floating reason"
        );
        write_decision(&mut ctx.commands, &[entity], TilingDecision::Refuse);
        return false;
    }
    // Initial placement owns insertion. A window returning from visibility or
    // native fullscreen can already have a remembered route while defaults
    // remain deferred; preserve that route and still check capabilities below.
    if pending_defaults.contains(entity) && previous_strips.get(entity).is_err() {
        return false;
    }
    if pending_reassignments.get(entity).is_ok() {
        debug!(
            ?entity,
            "deferring retile until native Space reassignment settles"
        );
        if ctx
            .windows
            .get_tracked(entity)
            .is_some_and(|(_, _, state)| state.is_floating())
        {
            apply_placement(
                &mut ctx.commands,
                &[entity],
                PlacementDecision::Deferred {
                    retry_at: time.elapsed() + std::time::Duration::from_secs(5),
                },
            );
        }
        return false;
    }

    let Some(window) = ctx.windows.get(entity) else {
        return false;
    };
    // Size evidence gates only the first structural entry. A confirmed member
    // remains in its column while the native answer is temporarily unknown;
    // retiling it would leave every strip and re-enter as a new column.
    if !ctx.windows.has_first_entry_size_evidence(entity) {
        if already_member {
            debug!(
                ?entity,
                "preserving layout membership while native size evidence is unresolved"
            );
            return false;
        }
        apply_placement(
            &mut ctx.commands,
            &[entity],
            PlacementDecision::Deferred {
                retry_at: time.elapsed() + std::time::Duration::from_secs(5),
            },
        );
        return false;
    }
    let decision = if !destination_ready
        || window.role().is_err()
        || !matches!(window.try_is_full_screen(), Ok(false))
    {
        LayoutDecision::Defer
    } else {
        window.capability_decision()
    };
    match decision {
        LayoutDecision::Defer => {
            apply_placement(
                &mut ctx.commands,
                &[entity],
                PlacementDecision::Deferred {
                    retry_at: time.elapsed() + std::time::Duration::from_secs(5),
                },
            );
            return false;
        }
        LayoutDecision::Float(reason) => {
            debug!(?entity, ?reason, "refusing unsupported retile");
            apply_placement(&mut ctx.commands, &[entity], PlacementDecision::Float);
            return false;
        }
        LayoutDecision::Tile => {}
    }
    // Removing Floating invokes this observer too. Let that invocation own the
    // insertion so a deferred request cannot insert twice. The writer clears a
    // sticky record together with the placement, so an accepted retile never
    // leaves a demotion behind.
    if ctx
        .windows
        .get_tracked(entity)
        .is_some_and(|(_, _, state)| state.is_floating())
    {
        write_decision(&mut ctx.commands, &[entity], TilingDecision::Retile);
        return false;
    }
    // The window was already a member: the accepted retile only settles the
    // placement transaction, and the entry below stays the structural edit.
    apply_placement(&mut ctx.commands, &[entity], PlacementDecision::Tile);
    true
}

pub(super) fn retile_window_trigger(
    trigger: On<RetileWindow>,
    mut workspaces: RetileWorkspaces,
    state: RetileState,
    initializing: Option<Res<Initializing>>,
    focus: Res<FocusCoordinator>,
    mut ctx: WindowCtx,
) {
    let entity = trigger.event().0;
    // finish_setup owns the initial strip assignment.
    if initializing.is_some() {
        return;
    }
    // A retry may outlive a Space switch; only current native membership owns
    // the destination, including when a remembered tiled route is stale.
    let destination = ctx
        .windows
        .get(entity)
        .and_then(|window| state.destination(window.id(), &ctx.config))
        .filter(|(space, _)| {
            workspaces
                .iter()
                .any(|(_, strip, _, _)| strip.id() == *space)
        });
    let already_member = workspaces
        .iter()
        .any(|(_, strip, _, _)| strip.contains(entity));
    if !prepare_retile(
        entity,
        destination.is_some(),
        already_member,
        &state,
        &mut ctx,
    ) {
        return;
    }
    let Some((workspace_id, _display_bounds)) = destination else {
        return;
    };
    debug!("Entity {entity} is tiled again.");

    for (_, mut strip, _, _) in &mut workspaces {
        membership::apply(&mut strip, membership::leave(entity, Departure::Retile));
    }

    // The strip the window ended up in, and whether that strip is the one
    // currently on screen.
    let mut landed_in = None;
    if let Some((strip_entity, mut target_strip, _, active)) = workspaces
        .iter_mut()
        .find(|(_, strip, _, _)| strip.id() == workspace_id)
    {
        landed_in = Some((strip_entity, active));
        // Coming back into the layout takes the same place as arriving for the
        // first time: a new column after the column that held focus before this
        // window entered. A window that was already the focus when it re-entered
        // — the ordinary retile — has no displaced window, so it appends, and the
        // slot it left and the frame it currently sits in never decide.
        let placement = entry_placement(
            entity,
            false,
            false,
            &focus,
            &ctx.windows,
            &target_strip,
            &mut HashMap::new(),
        );
        enter_layout(&mut target_strip, entity, placement);
    }

    if let Ok(mut entity_commands) = ctx.commands.get_entity(entity) {
        entity_commands.try_remove::<PreviousTiledStrip>();
    }

    if let Some((strip_entity, false)) = landed_in {
        // This strip isn't on screen, so the window's current frame (possibly
        // popped onto the active display while floating) must not be kept.
        // Marking the strip's position changed forces the layout to re-derive
        // this window's frame from the strip's off-screen origin, instead of
        // painting it over the active row while it still belongs to the hidden one.
        if let Ok((_, _, mut position, _)) = workspaces.get_mut(strip_entity) {
            position.set_changed();
        }
        return;
    }

    if let Some(origin) = ctx.windows.origin(entity) {
        ctx.commands.reposition_entity(entity, origin);
    }
    if let Ok(mut entity_commands) = ctx.commands.get_entity(entity) {
        entity_commands.try_insert(VerifyWindowPosition::default());
    }
    ctx.commands.reshuffle_around(entity);
}

/// Handles the event when a window is destroyed. The windows itself is not removed from the layout
/// strip. This happens in the On<Remove, Window> trigger.
///
/// # Arguments
///
/// * `messages` - The event stream carrying the ID of the destroyed window.
/// * `active_display` - The active display and its layout strip.
/// * `apps` - A query for all applications.
/// * `global_state` - Focus-follows-mouse and reshuffle flags.
/// * `focus` - Confirmed, requested, and per-Space navigation focus state.
/// * `windows` - A query for all windows with their parent.
/// * `commands` - Bevy commands to despawn entities and trigger events.
#[derive(SystemParam)]
pub(super) struct DestroyWindowState<'w, 's> {
    focus: ResMut<'w, FocusCoordinator>,
    sync: ResMut<'w, WindowStateSync>,
    alignments: ResMut<'w, crate::ecs::alignment::RealizationAlignments>,
    /// Suspended windows, whose first departure instant a deferred disposal
    /// must reuse instead of starting its own grace period.
    holds: Query<'w, 's, &'static crate::ecs::reconcile::WindowUnavailable>,
    time: Res<'w, Time>,
}

#[instrument(level = Level::DEBUG, skip_all)]
pub(super) fn window_destroyed_trigger(
    mut messages: MessageReader<Event>,
    mut apps: Query<&mut Application>,
    state: DestroyWindowState,
    windows: Windows,
    mut admissions: ResMut<super::handover::SurfaceAdmissions>,
    mut commands: Commands,
) {
    let DestroyWindowState {
        mut focus,
        mut sync,
        mut alignments,
        holds,
        time,
    } = state;
    for event in messages.read() {
        let Event::WindowDestroyed {
            window_id,
            source,
            incarnation,
        } = event
        else {
            continue;
        };

        let Some(incarnation) = incarnation else {
            // SLS and WindowServer notifications only carry a recyclable
            // integer ID. The inventory reconciler resolves those against AX
            // and process ownership instead of risking deletion of a new use
            // of the same ID.

            continue;
        };
        let Some((window, entity, parent)) =
            windows.find_parent_incarnation_any(*window_id, *incarnation)
        else {
            debug!("Duplicate event: window {window_id} already destroyed.");
            continue;
        };

        // Native teardown can precede the Space pair. Disposal is bounded;
        // retaining a handle alone never establishes continuity. When a
        // suspension already recorded this entity's first departure, the
        // deferred disposal reuses that instant instead of starting a second
        // grace period for the same departure.
        let departure = holds.get(entity).map_or_else(
            |_| time.elapsed(),
            |held| held.suspended_at().min(time.elapsed()),
        );
        if admissions.defer_retirement(entity, window, *source, departure) {
            continue;
        }

        // Only the SLS notification is ambiguous — it also fires when a window merely leaves a
        // space, so it needs confirming. A `kAXUIElementDestroyedNotification` means the AX element
        // itself has been torn down and is taken at face value: confirming it against the app is
        // not just unnecessary but actively wrong, because both signals below lag the teardown.
        // `role()` keeps succeeding on the dead element for apps that outlive their windows, and
        // the app's AX window list is still warm for a moment after the close. Re-checking them
        // raced the window back to life, leaving the entity in the strip and a permanent gap where
        // the window had been.
        if matches!(source, DestroySource::SpaceNotification) && window.role().is_ok() {
            debug!(
                "Window {} still present, this was SLS workspace change.",
                window.id()
            );
            continue;
        }
        let Ok(mut app) = apps.get_mut(parent) else {
            error!("Window {} has no parent!", window.id());
            continue;
        };

        app.unobserve_window(window);
        sync.retire_window(parent, window);
        sync.forget_window(entity);
        alignments.forget(entity);

        focus.observe(FocusSignal::Invalidated { entity });
        focus.forget(entity);

        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_despawn();
        }

        // The window entity will be removed from the layout strip in the On<Remove> trigger.
    }
}

/// Drops a window's cached title when its app reports the title changed.
///
/// Must run before the broadcast handler reads titles in `PostUpdate`, so a
/// subscriber sees the new title in the same frame it changed.
pub(super) fn invalidate_window_title(mut messages: MessageReader<Event>, windows: Windows) {
    for event in messages.read() {
        let Event::WindowTitleChanged {
            window_id,
            incarnation,
        } = event
        else {
            continue;
        };
        let window = match incarnation {
            Some(incarnation) => windows.find_incarnation(*window_id, *incarnation),
            None => windows.find(*window_id),
        };
        if let Some((window, _)) = window {
            window.invalidate_title();
        }
    }
}

fn transfer_window_ownership(
    entity: Entity,
    application: Entity,
    window: Window,
    frame: IRect,
    ctx: &mut SpawnWindowCtx,
) {
    let window_id = window.id();
    let Ok((_, mut app)) = ctx.apps.get_mut(application) else {
        return;
    };
    match app.observe_window(&window) {
        Ok(true) => {}
        Ok(false) => debug!(window_id, "some window observers need retry"),
        Err(error) => warn!(window_id, %error, "unable to register window observers"),
    }
    ctx.sync.forget_window(entity);
    if let Ok(mut entity_commands) = ctx.commands.get_entity(entity) {
        entity_commands.try_insert((
            window,
            ChildOf(application),
            Position(frame.min),
            Bounds(frame.size()),
            ObservedWindowFrame(frame),
            WindowOwnershipChanged,
            WindowDefaultsPending,
        ));
        super::window_frame::seed_observed_window_frame(&mut entity_commands, frame);
        entity_commands.remove::<(
            PreviousTiledStrip,
            WindowUnavailable,
            RepositionMarker,
            ResizeMarker,
            WindowFrameMotion,
            FullscreenDefaultsDeferred,
            WindowDefaultsApplied,
        )>();
    }
}

fn reconcile_existing_window(
    mut window: Window,
    application: Entity,
    admission_ready: bool,
    ctx: &mut SpawnWindowCtx,
) -> Option<Window> {
    let window_id = window.id();
    let incarnation = window.incarnation();
    let Some((entity, existing, parent)) = ctx.windows.iter().find(|(_, existing, _)| {
        existing.id() == window_id && existing.incarnation() == incarnation
    }) else {
        if !admission_ready
            && ctx.initializing.is_none()
            && ctx
                .windows
                .iter()
                .any(|(_, _, owner)| owner.parent() == application)
        {
            ctx.admissions
                .stage(application, window, ctx.time.elapsed());
            return None;
        }
        return Some(window);
    };
    if parent.parent() != application {
        let Ok(frame) = window
            .update_frame()
            .inspect_err(|error| warn!(window_id, %error, "unable to transfer window ownership"))
        else {
            return None;
        };
        if let Ok((_, mut old_app)) = ctx.apps.get_mut(parent.parent()) {
            old_app.unobserve_window(existing);
        }
        transfer_window_ownership(entity, application, window, frame, ctx);
    }
    None
}

type SpawnCandidateBuckets = HashMap<(Entity, WinID), HashSet<WindowIncarnation>>;

fn collect_spawn_candidates(
    target_application: Option<Entity>,
    new_windows: Vec<Window>,
    ctx: &mut SpawnWindowCtx,
) -> (Vec<(Entity, Window)>, SpawnCandidateBuckets) {
    let mut candidates = Vec::new();
    let mut buckets = SpawnCandidateBuckets::new();
    // Whether the window server counts a surface as one of its Spaces' windows
    // is a per-batch question: one scan, and `None` stays fail-open.
    let mut server_windows = None;

    for window in new_windows {
        let window_id = window.id();
        let Ok(pid) = window.pid() else {
            trace!("Unable to get window pid for {window_id}");
            continue;
        };
        let Some(app_entity) = ctx
            .apps
            .iter_mut()
            .find(|(entity, app)| {
                app.pid() == pid
                    && target_application.is_none_or(|target| *entity == target)
                    && (target_application.is_some()
                        || app.owns_window(&window).is_ok_and(|owned| owned))
            })
            .map(|(entity, _)| entity)
        else {
            trace!("unable to find application with pid {pid}.");
            continue;
        };
        // Two refusals, from two sources, because neither alone is stable.
        //
        // An application that declares its element a *system* dialog and gives it
        // no system chrome is describing a system panel. That declaration does not
        // move when we touch the surface.
        let system_panel = window.system_chrome() != Some(true)
            && window.subrole().is_ok_and(|subrole| {
                matches!(
                    subrole.as_str(),
                    "AXSystemDialog" | "AXSystemFloatingWindow"
                )
            });
        if system_panel {
            debug!(window_id, "not admitting a system dialog surface");
            continue;
        }
        // Accessibility describes what an application says about an element; this
        // asks the window server what it is. The window server's answer describes
        // the surface's *current state*, and our own writes move it: while the
        // previous build was tiling the Spotlight panel, its record gained the
        // ordinary-window attribute and the presented bits (measured 2026-09-18:
        // `attributes` 0x0 -> 0x2, `tags` 0x2003000d0002 -> 0x2003000d2022, size
        // 640x467 -> 640x56). So it cannot be the only refusal — but it is the one
        // that recognizes a borderless application window, which no declaration
        // distinguishes from a panel. A system panel is in no Space's
        // window lists while a borderless or minimized application window is,
        // and the two are otherwise indistinguishable (same role, same subrole
        // family, no chrome, same writable frame).
        //
        // The scan is incomplete when any Space could not be read, and an
        // incomplete scan must not refuse a real window: only a complete scan
        // that lists the surface nowhere makes it a non-window.
        let server_windows = server_windows
            .get_or_insert_with(|| ctx.topology.window_server_windows(&ctx.window_manager));
        // A candidate here is a raw native `Window`, not an ECS entity: there is
        // no `ObservedWindowFrame` to read, and construction never fetched the
        // geometry, so `cached_frame()` is still the default rectangle. The
        // overlap test therefore fails open for a fresh candidate; the
        // window-server facts that matter are `presents`/`lists`. (Latent: see
        // read-path-consistency 04.)
        let counts_as_window = server_windows.as_ref().is_none_or(|facts| {
            !facts.covers(window.cached_frame())
                || facts.presents(window_id)
                || (window.is_minimized() && facts.lists(window_id))
        });
        // A fullscreen window lives in a fullscreen Space, whose lists answer a
        // different question; its own declaration settles it, and an unreadable
        // answer stays fail-open.
        if !counts_as_window && !window.try_is_full_screen().unwrap_or(true) {
            debug!(
                window_id,
                "not admitting a surface the window server does not count as a window"
            );
            continue;
        }
        // Prime the safety check only; chrome never establishes identity continuity.
        let _ = window.is_presenting();
        if ctx.sync.is_window_retired(app_entity, &window) {
            debug!(
                window_id,
                incarnation = window.incarnation(),
                ?app_entity,
                "ignoring retired AX window incarnation"
            );
            continue;
        }
        buckets
            .entry((app_entity, window_id))
            .or_default()
            .insert(window.incarnation());
        candidates.push((app_entity, window));
    }

    (candidates, buckets)
}

fn log_spawned_window(window: &Window) {
    if !tracing::enabled!(Level::DEBUG) {
        return;
    }
    let window_id = window.id();
    let title = window.title().unwrap_or_default();
    let role = window.role().unwrap_or_default();
    let subrole = window.subrole().unwrap_or_default();
    let element = window
        .element()
        .map(|element| format!("{element}"))
        .unwrap_or_default();
    debug!("created {window_id} title: {title} role: {role} subrole: {subrole} element: {element}",);
}

fn observe_native_size_range(manager: &WindowManager, window_id: WinID) -> NativeWindowSizeRange {
    match manager.window_size_ranges(&[window_id]) {
        Ok(mut ranges) => match ranges.remove(&window_id) {
            Some(WindowSizeRangeObservation::Bounded(range)) => NativeWindowSizeRange::Known(range),
            Some(WindowSizeRangeObservation::Unbounded) => NativeWindowSizeRange::KnownUnbounded,
            Some(WindowSizeRangeObservation::Undeclared) => {
                debug!(
                    window_id,
                    "the native record declares no size constraints; the column keeps the window's own size"
                );
                NativeWindowSizeRange::Undeclared
            }
            Some(WindowSizeRangeObservation::Unusable) => {
                debug!(
                    window_id,
                    "the native size-constraint record is malformed; keeping the window's constraints unknown"
                );
                NativeWindowSizeRange::Unknown
            }
            None => {
                debug!(
                    window_id,
                    "the native size-constraint record is missing; keeping the window's constraints unknown"
                );
                NativeWindowSizeRange::Unknown
            }
        },
        Err(error) => {
            debug!(window_id, %error, "unable to read native size constraints");
            NativeWindowSizeRange::Unknown
        }
    }
}

/// Handles the event when a new window is created. It adds the window to the manager and sets focus.
///
/// # Arguments
///
/// * `trigger` - The Bevy event trigger containing the new windows.
/// * `windows` - A query for all windows.
/// * `apps` - A query for all applications.
/// * `active_display` - A query for the active display.
/// * `main_cid` - The main connection ID resource.
/// * `commands` - Bevy commands to manage components and trigger events.
#[instrument(level = Level::DEBUG, skip_all)]
#[allow(
    clippy::too_many_lines,
    reason = "window spawn is one identity admission transaction covering AX, placement, and event publication"
)]
pub(super) fn spawn_window_trigger(mut trigger: On<SpawnWindowTrigger>, mut ctx: SpawnWindowCtx) {
    let admission_ready = trigger.event().admission_ready;
    let target_application = trigger.event().application;
    let new_windows = std::mem::take(&mut trigger.event_mut().windows);
    let (candidates, candidate_buckets) =
        collect_spawn_candidates(target_application, new_windows, &mut ctx);

    let mut processed_buckets = HashSet::new();
    for (app_entity, window) in candidates {
        let window_id = window.id();
        let bucket = (app_entity, window_id);
        let incarnation_count = candidate_buckets.get(&bucket).map_or(0, HashSet::len);
        if incarnation_count > 1 {
            if processed_buckets.insert(bucket) {
                debug!(
                    window_id,
                    ?app_entity,
                    count = incarnation_count,
                    "deferring ambiguous AX window candidates to inventory reconciliation"
                );
            }
            continue;
        }
        if !processed_buckets.insert(bucket) {
            continue;
        }
        let Ok(pid) = window.pid() else {
            trace!("Unable to get window pid for {window_id}");
            continue;
        };
        let Some(mut window) =
            reconcile_existing_window(window, app_entity, admission_ready, &mut ctx)
        else {
            continue;
        };

        let Ok((_, mut app)) = ctx.apps.get_mut(app_entity) else {
            continue;
        };

        // Pending capability/rule reads retain identity without reserving a
        // column. The defaults transaction will retry and decide placement.
        let properties = WindowProperties::new(&app, &window, &ctx.config);
        let native_size_range = observe_native_size_range(&ctx.window_manager, window_id);
        let placement_is_floating = properties.pending
            || window.layout_decision(
                properties.spawn_preference(&window),
                properties.standard_window(),
            ) != LayoutDecision::Tile;

        log_spawned_window(&window);

        match app.observe_window(&window) {
            Ok(true) => {}
            Ok(false) => debug!(window_id, "some window observers need retry"),
            Err(error) => warn!(window_id, %error, "unable to register window observers"),
        }

        // Seed the observed projection immediately. `apply_window_defaults`
        // refreshes it again after applying padding or frame rules. This read is
        // also first-entry evidence for an undeclared native range, whose column
        // may pin only to a current positive frame.
        let Ok(frame) = window.update_frame().inspect_err(|err| error!("{err}")) else {
            continue;
        };
        // Native capability, current rules, and stable size evidence govern
        // initial placement. Unknown evidence is a gap, not a size: retain the
        // identity outside the strip until the defaults transaction can decide
        // whether the window has a real column.
        let starts_floating =
            placement_is_floating || !native_size_range.confirms_layout_entry(Some(frame.size()));
        let position = Position(frame.min);
        let bounds = Bounds(frame.size());
        let launch_snapshot = ctx
            .initializing
            .as_ref()
            .and_then(|_| ctx.launch_capture.capture(&window, &app, frame));
        let layout_position = LayoutPosition::default();

        let title = window.title().unwrap_or_default();
        let app_name = app.name().to_string();
        let bundle_id = app.bundle_id().unwrap_or_default().clone();
        let window_frame = spool_shared_types::state::Frame {
            x: frame.min.x,
            y: frame.min.y,
            width: frame.width(),
            height: frame.height(),
        };

        // Insert the window into the internal Bevy state.
        // This insertion triggers window attributes observer.
        let mut entity_commands = ctx.commands.spawn((
            position,
            bounds,
            ObservedWindowFrame(frame),
            window,
            layout_position,
            ChildOf(app_entity),
            WindowDefaultsPending,
        ));
        let entity = entity_commands.id();
        super::window_frame::seed_observed_window_frame(&mut entity_commands, frame);
        entity_commands.insert(native_size_range);
        if ctx.initializing.is_some() {
            entity_commands.insert(InitialWindowMarker);
        }
        if let Some(snapshot) = launch_snapshot {
            entity_commands.insert(snapshot);
        }
        if starts_floating {
            // A fresh window holds no column yet; the writer still states the
            // placement so no entry point writes the fact on its own.
            apply_placement(&mut ctx.commands, &[entity], PlacementDecision::Float);
        }

        ctx.commands
            .trigger(SendMessageTrigger(Event::WindowSpawned {
                window_id,
                pid,
                app_name,
                bundle_id,
                title,
                frame: window_frame,
                floating: starts_floating,
            }));
    }
}

type DefaultFrameState<'a> = (
    &'a mut Position,
    &'a mut Bounds,
    &'a mut DesiredWindowFrame,
    &'a mut PresentedWindowFrame,
    Option<&'a mut ObservedWindowFrame>,
);

fn commit_default_frame(
    entity: Entity,
    frame: IRect,
    state: DefaultFrameState<'_>,
    commands: &mut Commands,
) {
    let (position, bounds, desired, presented, observed) = state;
    position.0 = frame.min;
    bounds.0 = frame.size();
    desired.0 = frame;
    presented.0 = frame;
    if let Some(observed) = observed {
        observed.0 = frame;
    } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_insert(ObservedWindowFrame(frame));
    }
}

fn invalidate_default_frame(entity: Entity, commands: &mut Commands) {
    if let Ok(mut entity_commands) = commands.get_entity(entity) {
        entity_commands.try_remove::<ObservedWindowFrame>();
    }
}

#[derive(SystemParam)]
pub(super) struct DefaultGeometry<'w, 's> {
    topology: Res<'w, super::topology::NativeTopology>,
    displays: Query<'w, 's, (&'static Display, Option<&'static DockPosition>)>,
    manager: Res<'w, WindowManager>,
    retries: ResMut<'w, super::defaults::DefaultRetries>,
    time: Res<'w, bevy::time::Time>,
}

impl DefaultGeometry<'_, '_> {
    fn viewport(&self, window_id: WinID, config: &Config) -> Option<IRect> {
        if !self.topology.is_complete() {
            return None;
        }
        // One scan answers both halves: which Space lists the window, and which
        // display owns that Space. A window listed by more than one Space, or a
        // Space claimed by more than one display, has no unique owner, and a
        // failed read is not an absent window.
        let memberships = self.topology.observe_memberships(&self.manager).ok()?;
        let space = memberships.unique_space(window_id)?;
        let mut claimants = self
            .topology
            .known_displays()
            .filter(|(_, spaces)| spaces.contains(&space));
        let owner = claimants.next()?.0.id();
        if claimants.next().is_some() {
            return None;
        }
        self.displays
            .iter()
            .find(|(display, _)| display.id() == owner)
            .map(|(display, dock)| display.viewport(dock, config))
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "default application is one retryable transaction across floating and tiled rules"
)]
pub(super) fn apply_window_defaults(
    added: DefaultableWindows,
    apps: Query<(Entity, &Application)>,
    mut geometry: DefaultGeometry,
    config: Res<Config>,
    initializing: Option<Res<Initializing>>,
    mut commands: Commands,
) {
    for (
        entity,
        ref mut window,
        mut position,
        mut bounds,
        mut desired,
        mut presented,
        mut observed,
        child,
    ) in added
    {
        let Ok((_, app)) = apps.get(child.parent()) else {
            continue;
        };

        let now = geometry.time.elapsed();
        if !geometry.retries.admit(entity, window.incarnation(), now) {
            continue;
        }

        // A startup fullscreen frame is physical state owned by macOS, not a
        // sensible tiling size. Keep the defaults transaction pending until
        // AX positively confirms that the window is windowed again.
        match window.try_is_full_screen() {
            Ok(true) => {
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_insert(FullscreenDefaultsDeferred);
                }
                continue;
            }
            Err(_) => continue,
            Ok(false) => {}
        }

        let properties = WindowProperties::new(app, window, &config);
        debug!("Applying window defaults for '{}'", window.id());

        let initializing = initializing.is_some();
        let decision = properties.layout_decision(window);
        // The frame work below is the defaults transaction's own half, and
        // whether it settled is what the landing needs before it may write the
        // applied latch. The landing states the placement even when the frame is
        // still pending: the placement half of a decision reads the same at both
        // stages.
        let mut frame_settled = false;
        'settle: {
            if decision == LayoutDecision::Defer {
                break 'settle;
            }
            // Do not add padding to floating windows.
            if let LayoutDecision::Float(reason) = decision {
                debug!(
                    window_id = window.id(),
                    ?reason,
                    "applying floating defaults"
                );
                let grid = properties.grid_ratios();
                let grid_capability = if !initializing && grid.is_some() {
                    window.capability_decision()
                } else {
                    decision
                };
                if grid_capability == LayoutDecision::Defer {
                    break 'settle;
                }
                // Skip grid_ratios during init: we don't know this window's display.
                frame_settled = if !initializing
                    && grid_capability == LayoutDecision::Tile
                    && let Some((rx, ry, rw, rh)) = grid
                {
                    let Some(viewport) = geometry.viewport(window.id(), &config) else {
                        break 'settle;
                    };
                    let x = viewport.min.x + round_px(f64::from(viewport.width()) * rx);
                    let y = viewport.min.y + round_px(f64::from(viewport.height()) * ry);
                    let w = round_px(f64::from(viewport.width()) * rw);
                    let h = round_px(f64::from(viewport.height()) * rh);
                    let target = IRect::from_corners(Origin::new(x, y), Origin::new(x + w, y + h));
                    commands.entity(entity).insert(DefaultWindowFrame {
                        target,
                        incarnation: window.incarnation(),
                    });
                    false
                } else if observed.is_none() {
                    match window.update_frame() {
                        Ok(frame) => {
                            commit_default_frame(
                                entity,
                                frame,
                                (
                                    &mut position,
                                    &mut bounds,
                                    &mut desired,
                                    &mut presented,
                                    None,
                                ),
                                &mut commands,
                            );
                            true
                        }
                        Err(error) => {
                            warn!(window_id = window.id(), %error, "unable to refresh floating window defaults");
                            invalidate_default_frame(entity, &mut commands);
                            false
                        }
                    }
                } else {
                    true
                };
                break 'settle;
            }
            let padding = properties.padding();
            window.set_padding(WindowPadding::new(
                padding.horizontal.clamp(0, 50),
                padding.vertical.clamp(0, 50),
            ));
            let Ok(frame) = window.update_frame() else {
                invalidate_default_frame(entity, &mut commands);
                break 'settle;
            };
            commit_default_frame(
                entity,
                frame,
                (
                    &mut position,
                    &mut bounds,
                    &mut desired,
                    &mut presented,
                    observed.as_deref_mut(),
                ),
                &mut commands,
            );

            // Tiled width rules are inherited column intent. Projection applies
            // them after placement, including on a background Space.
            frame_settled = true;
        }
        // Both stages land the decision through one entry: it states the
        // placement, and it is the only place that writes the defaults latch.
        // This stage may leave the window pending for a retry, and it may not
        // state a membership it cannot enter.
        apply_layout_decision(
            &mut commands,
            &[entity],
            decision,
            LandingStage::Defaults { frame_settled },
        );
    }
}

#[derive(SystemParam)]
pub(super) struct ApplyWindowPositionsCtx<'w, 's> {
    focus: Res<'w, FocusCoordinator>,
    topology: Res<'w, super::topology::NativeTopology>,
    window_manager: Res<'w, WindowManager>,
    time: Res<'w, Time>,
    window: WindowCtx<'w, 's>,
}

/// Where one arriving window enters its Space's strip: after the column that
/// held focus before this window arrived, or last when nothing anchors it.
///
/// The pre-arrival focus is read here and only here — the layout layer never
/// consults the coordinator. The arriving window is never its own anchor even
/// when the platform already focused it; [`FocusCoordinator::insertion_anchor`]
/// explains how the Space's focus history answers that case.
///
/// `anchored` carries this batch's earlier arrivals. One batch often carries
/// several windows macOS created in order, and the focus it recorded is the focus
/// as it stood before the first of them: anchoring each one on that same column
/// would place the second arrival *before* the first and invert the order. A
/// later arrival in the same strip therefore anchors on the arrival the batch
/// already placed, which is exactly the window it displaced.
///
/// Startup is the exception by design: it restores a whole batch in discovery
/// order, so those windows append and a drifting focus cannot reorder them.
fn entry_placement(
    entity: Entity,
    initial_window: bool,
    initializing: bool,
    focus: &FocusCoordinator,
    windows: &Windows,
    strip: &LayoutStrip,
    anchored: &mut HashMap<WorkspaceId, Entity>,
) -> EntryPlacement {
    if initial_window || initializing {
        return EntryPlacement::LastColumn;
    }
    let anchor = anchored
        .get(&strip.id())
        .copied()
        .filter(|previous| strip.contains(*previous))
        .or_else(|| {
            let snapshot = focus.snapshot();
            let current = snapshot
                .confirmed_entity()
                .or_else(|| snapshot.requested_entity())
                .or_else(|| windows.focused().map(|(_, focused)| focused));
            focus.insertion_anchor(strip.id(), entity, current)
        });
    let anchor = anchor
        // A floating, unavailable, destroyed, or other-Space window holds no
        // column in this strip, so it cannot anchor an insertion.
        .filter(|anchor| *anchor != entity && strip.contains(*anchor));
    match anchor {
        Some(anchor) => {
            anchored.insert(strip.id(), entity);
            EntryPlacement::AfterColumn(anchor)
        }
        None => EntryPlacement::LastColumn,
    }
}

#[instrument(level = Level::DEBUG, skip_all)]
#[allow(
    clippy::too_many_lines,
    reason = "placement is one ordered transaction covering rules, insertion, and focus"
)]
pub(super) fn apply_window_positions(
    added: PositionedWindows,
    mut workspaces: Query<
        (&mut LayoutStrip, Has<ActiveWorkspaceMarker>),
        Without<PendingSpaceDestruction>,
    >,
    fullscreen: Query<(), With<NativeFullscreen>>,
    apps: Query<&Application>,
    initializing: Option<Res<Initializing>>,
    ctx: ApplyWindowPositionsCtx,
) {
    let ApplyWindowPositionsCtx {
        focus,
        topology,
        window_manager,
        time,
        window: mut ctx,
    } = ctx;
    let mut memberships = None;
    // The last arrival this batch placed in each strip, so a later arrival of the
    // same batch follows it instead of jumping back in front of it.
    let mut anchored = HashMap::new();
    for (entity, initial_window, fullscreen_return, sticky_policy, observed) in added {
        if workspaces.iter().any(|(strip, _)| strip.tabbed(entity)) {
            debug!("Ignoring tabbed {entity} attributes.");
            finish_pending_window_defaults(&mut ctx.commands, &[entity]);
            continue;
        }

        let Some((window, _, parent)) = ctx.windows.get_parent(entity) else {
            continue;
        };
        let Ok(app) = apps.get(parent) else {
            continue;
        };

        if fullscreen.contains(entity) || window.try_is_full_screen().unwrap_or(true) {
            continue;
        }

        let properties = WindowProperties::new(app, window, &ctx.config);
        let decision = properties.layout_decision(window);
        // Both stages land the decision through one entry, and this is the final
        // one: it states the placement and retires the defaults latch. Tabs
        // policy, not the rule or capability decision, owns a demoted item's
        // placement (ADR 0024, ADR 0041), so the stage carries that fact.
        let already_member = workspaces.iter().any(|(strip, _)| strip.contains(entity));
        // A first entry needs a stable native size answer. A confirmed window
        // that later becomes unknown already holds its column and keeps it, so
        // this gate deliberately applies only to windows outside every strip.
        // Unknown lands through the ordinary one-decision entry with the shared
        // retile latch, rather than staying in the bounded defaults transaction.
        let awaiting_first_size = !sticky_policy
            && decision == LayoutDecision::Tile
            && !already_member
            && !ctx.windows.has_first_entry_size_evidence(entity);
        let stage = if awaiting_first_size {
            debug!(
                ?entity,
                "deferring first layout entry until native size evidence is stable"
            );
            LandingStage::Positions {
                policy_owns_placement: false,
                awaiting_size_retry_at: Some(time.elapsed() + std::time::Duration::from_secs(5)),
            }
        } else {
            LandingStage::Positions {
                policy_owns_placement: sticky_policy,
                awaiting_size_retry_at: None,
            }
        };
        let mut entered_active_strip = false;

        // Where the window enters is this caller's structural edit (ADR 0033),
        // so it happens before the landing states the member placement. A
        // non-member landing has no entry to make.
        if lands_in_layout(decision, stage) && !already_member {
            // Capability retries can finish after startup or a Space switch.
            // Place on the observed owner, never on whichever Space is active now.
            let membership =
                memberships.get_or_insert_with(|| topology.observe_memberships(&window_manager));
            let Some(workspace_id) = membership
                .as_ref()
                .ok()
                .and_then(|members| members.unique_space(window.id()))
                .filter(|space| !topology.is_fullscreen(*space))
            else {
                continue;
            };
            let Some((mut strip, active)) = workspaces.iter_mut().find_map(|(strip, active)| {
                (strip.id() == workspace_id).then_some((strip, active))
            }) else {
                continue;
            };
            let placement = entry_placement(
                entity,
                initial_window,
                initializing.is_some(),
                &focus,
                &ctx.windows,
                &strip,
                &mut anchored,
            );
            debug!("New window {entity} adding at {}", *strip);
            let placed = enter_layout(&mut strip, entity, placement);
            entered_active_strip = placed.is_some() && active;
            // A fresh column starts at the default width; a window coming back
            // from fullscreen instead gets the width of the frame macOS
            // restored, as an absolute value. Only this path reads the frame.
            if fullscreen_return && let Some(id) = placed {
                let _ = strip
                    .set_width_intent(id, WidthIntent::Absolute(f64::from(observed.0.width())));
            }
        }

        // The one landing states the member placement now, and it is what retires
        // the defaults latch. Anything else — a defer, a float, or a policy-held
        // item — is already outside the layout, so this arrival is over.
        if apply_layout_decision(&mut ctx.commands, &[entity], decision, stage)
            != LandingOutcome::Member
        {
            continue;
        }

        // A native confirmation can arrive before this window has a column, so
        // the focus reveal ran while `contains(entity)` was still false. Once the
        // final landing makes it a member of the visible strip, give that already
        // confirmed focus the same one-shot reveal a later focus change would use.
        // This adds an intent only: it never asks for focus or a raise, and it is
        // confined to the structural entry above rather than repeated per frame.
        // The landing already established membership; `Floating` is removed by a
        // deferred command and still describes the pre-landing world here, so it
        // must not veto this one-shot reveal.
        if entered_active_strip && initializing.is_none() {
            let snapshot = focus.snapshot();
            let source = snapshot.confirmed_source();
            let is_reveal_intent = snapshot.confirmed_entity() == Some(entity)
                && source.allows_reveal()
                && source.request_kind() == FocusRequestKind::Explicit
                && !super::focus::settles_instead_of_intent(&snapshot, entity)
                && ctx
                    .windows
                    .get_tracked(entity)
                    .is_some_and(|(_, _, state)| state.is_visible());
            if is_reveal_intent {
                ctx.commands.ensure_visible(entity);
            }
        }

        // During init, skip per-window reshuffles. finish_setup does a single
        // reshuffle after all windows are added.
        if !initial_window && initializing.is_none() {
            if properties.dont_focus() {
                let previous = focus
                    .snapshot()
                    .requested_entity()
                    .or_else(|| ctx.windows.focused().map(|(_, entity)| entity));
                if let Some(prev) = previous
                    && let Some(previous_window) = ctx.windows.get(prev)
                {
                    debug!(
                        "Not focusing new window {entity}, keeping focus on '{}'",
                        previous_window.title().unwrap_or_default()
                    );
                    ctx.commands.restore_focus_entity(prev, true);
                }
            } else if app.is_frontmost()
                && app
                    .focused_window_id()
                    .is_ok_and(|focused| focused != window.id())
            {
                // The arrival intends focus (ADR 0056), and this is the case the
                // synthesized observation below cannot serve: the frontmost
                // application answers with a different window, so the observation
                // would be dropped and nothing would retry it. Submitting the
                // request makes the arriving window the target of the commands
                // aimed at it, before the native effect lands (ADR 0006).
                //
                // An unreadable answer is not this case. Claiming focus while the
                // platform cannot say who has it would create a request that may
                // never be confirmed, so the failure keeps the observation path.
                debug!(
                    window_id = window.id(),
                    "Requesting focus for newly spawned window {entity}"
                );
                ctx.commands.arrival_focus_entity(entity, false);
            } else {
                debug!("Synthesizing WindowFocused for newly spawned window {entity}");
                ctx.commands
                    .trigger(SendMessageTrigger(Event::window_focused(window.id())));
            }
        }
    }
}

pub(super) fn window_removal_trigger(
    trigger: On<Remove, Window>,
    mut workspaces: Query<&mut LayoutStrip>,
    mut focus: ResMut<FocusCoordinator>,
) {
    let entity = trigger.event().entity;

    focus.observe(FocusSignal::Invalidated { entity });
    focus.forget(entity);
    for mut strip in workspaces.iter_mut().filter(|strip| strip.contains(entity)) {
        debug!(
            "Removing despawned entity {entity} from strip {}",
            strip.id()
        );
        membership::apply(&mut strip, membership::leave(entity, Departure::Retire));
    }
}

pub(super) fn send_message_trigger(
    trigger: On<SendMessageTrigger>,
    mut messages: MessageWriter<Event>,
) {
    let event = &trigger.event().0;
    messages.write(event.clone());
}

#[instrument(level = Level::DEBUG, skip_all, fields(trigger))]
pub(super) fn cleanup_timeout_trigger(
    trigger: On<Remove, Timeout>,
    all_timeouts: Query<&Timeout>,
    mut commands: Commands,
) {
    if let Ok(timeout) = all_timeouts.get(trigger.entity)
        && let Some(system_id) = timeout.system_id
    {
        commands.unregister_system(system_id);
    }
}

/// Seed ordinary new columns once from their admitted logical window frame.
/// Explicit rules take precedence; later rule refreshes never reseed intent.
/// Keep one source per column so stack/tab reordering cannot change the rule.
pub(super) fn refresh_column_width_defaults(
    mut strips: Query<&mut LayoutStrip>,
    windows: Windows,
    apps: Query<&Application>,
    config: Res<Config>,
) {
    for mut strip in &mut strips {
        let updates = strip
            .columns()
            .filter_map(|column| {
                let state = column.state();
                if state.config_source.is_some() && !config.is_changed() {
                    return None;
                }
                let source = state
                    .config_source
                    .or_else(|| column.window_iter().next())?;
                let (window, _, parent) = windows.get_parent_any(source)?;
                let app = apps.get(parent).ok()?;
                let width = WindowProperties::new(app, window, &config)
                    .width_ratio()
                    .map(WidthIntent::ViewportRatio);
                // The initial column width follows the layout intent, not the
                // write-through cache: this seeds a slot, not a physical read.
                let initial_width = windows.target_frame(source)?.width();
                Some((state.id, source, width, initial_width))
            })
            .collect::<Vec<_>>();
        for (id, source, width, initial_width) in updates {
            match strip
                .bypass_change_detection()
                .set_column_rule(id, source, width, initial_width)
            {
                Ok(true) => strip.set_changed(),
                Ok(false) => {}
                Err(error) => warn!(?id, %error, "invalid inherited column width"),
            }
        }
    }
}

pub(super) fn window_resize_verifier(
    mut removed: RemovedComponents<WindowFrameMotion>,
    mut windows: ResizeVerificationWindows,
    mut commands: Commands,
) {
    use std::cmp::Ordering;
    for entity in removed.read() {
        let Ok((
            mut window,
            mut position,
            mut bounds,
            mut desired,
            mut presented,
            observed,
            floating,
        )) = windows.get_mut(entity)
        else {
            continue;
        };
        if window.try_is_full_screen().unwrap_or(true) {
            continue;
        }
        let Ok(frame) = window.update_frame() else {
            if let Ok(mut entity_commands) = commands.get_entity(entity) {
                entity_commands.try_remove::<ObservedWindowFrame>();
            }
            continue;
        };
        if let Some(mut observed) = observed {
            if observed.0 != frame {
                observed.0 = frame;
            }
        } else {
            commands.entity(entity).insert(ObservedWindowFrame(frame));
        }

        if floating {
            position.0 = frame.min;
            bounds.0 = frame.size();
            desired.0 = frame;
            presented.0 = frame;
            continue;
        }

        let actual_size = frame.size();
        let expected_size = desired.0.size();

        // note: macOS loves to make window sizes to even numbers, so we treat actual+1 as equal.
        let width_ord = fuzzy_equal(actual_size.x, expected_size.x);
        let height_ord = fuzzy_equal(actual_size.y, expected_size.y);

        if width_ord == Ordering::Equal && height_ord == Ordering::Equal {
            continue;
        }
        debug!(
            "window '{}'({}) did not fully resized to {}, was {} instead",
            window.title().unwrap_or_default(),
            window.id(),
            expected_size,
            actual_size,
        );
        // Bounds is the tiled layout's desired size. Keep that intent intact
        // and ask the central reconciler to retry from the observed frame.
        commands.trigger(SendMessageTrigger(Event::WindowResized {
            window_id: window.id(),
            incarnation: window.incarnation(),
        }));
    }
}

fn fuzzy_equal<N>(actual_size: N, expected_size: N) -> Ordering
where
    N: std::ops::Sub<Output = N> + Ord + From<i8>,
{
    let diff = expected_size - actual_size;

    if diff < N::from(-1) {
        Ordering::Less
    } else if diff > N::from(1) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use accessibility_sys::{kAXErrorCannotComplete, kAXErrorNoValue};
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::World;

    use tracing_subscriber::prelude::*;

    use super::*;
    use crate::ecs::{EnsureVisibleMarker, FocusedMarker, StripOffset};
    use crate::tests::{
        TEST_DISPLAY_WIDTH, TEST_PROCESS_ID, TEST_WINDOW_HEIGHT, TEST_WINDOW_WIDTH,
        TEST_WORKSPACE_ID, TestHarness, find_window_entity,
    };
    use crate::util::MacResult as _;

    #[test]
    fn no_value_is_debug_but_other_ax_errors_still_warn() {
        let no_value = kAXErrorNoValue
            .to_result("focused window")
            .expect_err("NoValue must remain an error so focus is retried");
        let cannot_complete = kAXErrorCannotComplete
            .to_result("focused window")
            .expect_err("CannotComplete must remain an error so focus is retried");

        assert_eq!(focus_query_failure_level(&no_value), Level::DEBUG);
        assert_eq!(focus_query_failure_level(&cannot_complete), Level::WARN);
    }

    /// One captured record: the level plus every field of the event.
    #[derive(Clone, Default)]
    struct Records(Arc<Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::layer::Layer<S> for Records {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Fields(String);
            impl tracing::field::Visit for Fields {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if !self.0.is_empty() {
                        self.0.push(' ');
                    }
                    _ = write!(self.0, "{}={value:?}", field.name());
                }
            }
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0
                .lock()
                .unwrap()
                .push(format!("{} {}", event.metadata().level(), fields.0));
        }
    }

    /// A native focus confirmation can precede the window's first layout
    /// membership. The confirmation's own reveal then has no strip slot to
    /// target, and the later duplicate focus observation is a no-op because the
    /// marker is already present. The final landing must therefore supply that
    /// reveal intent once, without asking the platform to focus or raise again.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the regression follows one ordered native-focus and layout-landing transaction"
    )]
    fn a_confirmed_focus_that_lands_after_its_window_reveals_once() {
        const TARGET: WinID = 4;
        const WIDTH: f64 = 500.0;

        fn strip_for(harness: &mut TestHarness, space: WorkspaceId) -> Entity {
            harness
                .world()
                .query::<(Entity, &LayoutStrip)>()
                .iter(harness.world())
                .find_map(|(entity, strip)| (strip.id() == space).then_some(entity))
                .expect("the test Space has a strip")
        }

        fn pin_widths(world: &mut World, strip: Entity) {
            let mut layout = world.get_mut::<LayoutStrip>(strip).expect("strip");
            let ids = (0..layout.len())
                .map(|index| layout.column_state(index).expect("column state").id)
                .collect::<Vec<_>>();
            let width = WidthIntent::Absolute(WIDTH);
            for id in ids {
                layout.set_width_intent(id, width).expect("width intent");
            }
            layout.set_width_context(Some(TEST_DISPLAY_WIDTH), width);
        }

        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(30);
        let strip = strip_for(&mut harness, TEST_WORKSPACE_ID);
        pin_widths(harness.world(), strip);
        // Make the startup third column the pre-arrival anchor, so the new
        // column enters after it at x=1500 and is beyond the viewport edge.
        harness.mock_state.focus_window(2);
        harness.pump_frames(10);
        harness.mock_state.take_focus_requests();
        harness.mock_state.take_raise_requests();
        let focus_writes = harness.mock_state.focus_write_attempts();

        let window = harness.mock_state.spawn_window(
            TEST_PROCESS_ID,
            TEST_WORKSPACE_ID,
            TARGET,
            IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
        );
        harness
            .mock_state
            .update_window(TARGET, |window| window.is_full_screen = true);
        harness
            .world()
            .trigger(SpawnWindowTrigger::new(vec![window]));
        harness.pump_frames(2);
        let target = find_window_entity(TARGET, harness.world());
        assert!(
            !harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "precondition: the window has not entered the strip yet"
        );

        // The platform confirms focus while the window is still waiting for its
        // fullscreen hold to clear. This observation has no Spool request behind
        // it, so its source is Native. Projecting it leaves the marker present
        // but cannot reveal a window with no published column.
        harness.mock_state.focus_window(TARGET);
        harness.pump_frames(5);
        assert_eq!(
            harness
                .world()
                .resource::<FocusCoordinator>()
                .snapshot()
                .confirmed_entity(),
            Some(target),
            "precondition: focus is confirmed before layout membership"
        );
        assert!(
            harness.world().get::<FocusedMarker>(target).is_some(),
            "precondition: the focus marker moved while the window had no column"
        );
        assert!(
            !harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "precondition: the focus confirmation still precedes layout membership"
        );

        let intents = Arc::new(AtomicUsize::new(0));
        let observed = intents.clone();
        harness
            .app
            .add_observer(move |_: On<Add, EnsureVisibleMarker>| {
                observed.fetch_add(1, Ordering::Relaxed);
            });

        // The horizontal consumer only runs on a settled strip. Deliver the
        // startup hold release through the event path so the active marker is
        // no longer the newly-added one before the final placement.
        harness
            .world()
            .run_system_once(crate::ecs::native_space::reconcile_native_spaces)
            .expect("native Space projection runs");
        harness.world().flush();

        // Clear the startup hold and complete the real defaults and final
        // landing. The landing is the first moment this active strip holds the
        // already-confirmed window.
        harness
            .mock_state
            .update_window(TARGET, |window| window.is_full_screen = false);
        harness
            .world()
            .entity_mut(target)
            .remove::<FullscreenDefaultsDeferred>();
        // Let defaults settle first; on this pass the window is still outside
        // every strip and therefore has nowhere for a reveal to aim.
        harness
            .world()
            .run_system_once(apply_window_defaults)
            .expect("defaults run");
        harness.world().flush();
        assert!(
            !harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "precondition: defaults leave the window outside the strip"
        );
        harness
            .world()
            .run_system_once(apply_window_positions)
            .expect("positions run");
        harness.world().flush();

        {
            let world = harness.world();
            assert!(
                world
                    .get::<LayoutStrip>(strip)
                    .expect("strip")
                    .contains(target),
                "the window entered its active strip"
            );
            assert!(
                world.get::<EnsureVisibleMarker>(target).is_some(),
                "the final landing supplies the missed reveal intent"
            );
        }
        assert_eq!(
            intents.load(Ordering::Relaxed),
            1,
            "the landing adds exactly one reveal intent"
        );
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            focus_writes,
            "the compensating reveal may not write native focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "the compensating reveal may not request focus"
        );
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "the compensating reveal may not raise"
        );

        // Put the strip at its left rest. The window is the fourth column at
        // 500 points wide, so its slot begins at x=1500, outside the viewport.
        harness
            .world()
            .entity_mut(strip)
            .insert((
                StripOffset(Origin::new(0, 20)),
                Position(Origin::new(0, 20)),
            ))
            .remove::<RepositionMarker>();
        let before_reveal = Origin::new(0, 20);
        let (arrival_index, arrival_width) = {
            let world = harness.world();
            let layout = world.get::<LayoutStrip>(strip).expect("strip");
            let index = layout.index_of(target).expect("the arrival is a member");
            let width = layout.column_state(index).expect("column state").width;
            (index, width)
        };
        assert_eq!(
            (arrival_index, arrival_width),
            (3, WidthIntent::InheritConfig),
            "fixture: the arriving fourth column inherits the configured width"
        );

        // Let the existing consumer run through the real frame schedule. It
        // removes the landing's intent and derives the target from the now
        // published column projection.
        harness.pump_frames(20);
        let world = harness.world();
        assert!(
            world.get::<EnsureVisibleMarker>(target).is_none(),
            "the existing one-shot consumer owns the intent"
        );
        let revealed = world.get::<StripOffset>(strip).expect("strip offset").0;
        assert_ne!(
            revealed, before_reveal,
            "the arrival's one-shot intent moved the strip into view"
        );
        let strip_position = world.get::<Position>(strip).expect("strip position").0;
        let target_position = world
            .get::<LayoutPosition>(target)
            .expect("layout position")
            .0;
        let target_width = world.get::<Bounds>(target).expect("bounds").0.x;
        let left = strip_position.x + target_position.x;
        let right = left + target_width;
        assert!(
            left >= 0 && right <= TEST_DISPLAY_WIDTH,
            "the confirmed arrival's column is fully revealed at {left}..{right}"
        );

        harness.pump_frames(20);
        assert_eq!(
            harness
                .world()
                .get::<StripOffset>(strip)
                .expect("strip offset")
                .0,
            revealed,
            "later pumps do not repeat the reveal"
        );
        assert_eq!(
            intents.load(Ordering::Relaxed),
            1,
            "the reveal intent remains a one-shot landing fact"
        );
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            focus_writes,
            "repeat pumps write no new focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "repeat pumps request no new focus"
        );
    }

    /// Entering the layout removes `Floating` through deferred commands. The
    /// landing is already a member when it decides whether to compensate for a
    /// focus confirmed before membership, so it must not read the stale placement
    /// marker from the pre-flush world and skip the reveal.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the regression follows one ordered floating-focus-retile transaction"
    )]
    fn a_retiled_floating_window_reveals_its_confirmed_focus_once() {
        const TARGET: WinID = 4;
        const WIDTH: f64 = 500.0;

        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(30);
        let strip = harness
            .world()
            .query::<(Entity, &LayoutStrip)>()
            .iter(harness.world())
            .find_map(|(entity, strip)| (strip.id() == TEST_WORKSPACE_ID).then_some(entity))
            .expect("the test Space has a strip");
        {
            let mut layout = harness
                .world()
                .get_mut::<LayoutStrip>(strip)
                .expect("strip");
            let ids = (0..layout.len())
                .map(|index| layout.column_state(index).expect("column state").id)
                .collect::<Vec<_>>();
            let width = WidthIntent::Absolute(WIDTH);
            for id in ids {
                layout.set_width_intent(id, width).expect("width intent");
            }
            layout.set_width_context(Some(TEST_DISPLAY_WIDTH), width);
        }
        // The third startup column is the insertion anchor, so the arriving
        // fourth column rests beyond the viewport edge.
        harness.mock_state.focus_window(2);
        harness.pump_frames(10);

        let window = harness.mock_state.spawn_window(
            TEST_PROCESS_ID,
            TEST_WORKSPACE_ID,
            TARGET,
            IRect::new(0, 0, TEST_WINDOW_WIDTH, TEST_WINDOW_HEIGHT),
        );
        harness
            .mock_state
            .update_window(TARGET, |window| window.capabilities_available = false);
        harness
            .world()
            .trigger(SpawnWindowTrigger::new(vec![window]));
        harness.pump_frames(1);
        let target = find_window_entity(TARGET, harness.world());
        assert!(
            harness.world().get::<Floating>(target).is_some(),
            "precondition: the undecided window is floating"
        );
        assert!(
            !harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "precondition: the floating window is outside the strip"
        );

        harness
            .world()
            .run_system_once(move |mut commands: Commands| {
                commands.focus_entity(target, false);
            })
            .expect("the explicit focus request runs");
        harness.pump_frames(10);
        let snapshot = harness.world().resource::<FocusCoordinator>().snapshot();
        assert_eq!(
            snapshot.confirmed_entity(),
            Some(target),
            "precondition: the explicit focus is confirmed before membership"
        );
        assert_eq!(
            snapshot.confirmed_source().request_kind(),
            FocusRequestKind::Explicit,
            "precondition: the confirmation carries explicit intent"
        );
        harness.mock_state.take_focus_requests();
        harness.mock_state.take_raise_requests();
        let focus_writes = harness.mock_state.focus_write_attempts();

        let intents = Arc::new(AtomicUsize::new(0));
        let observed = intents.clone();
        harness
            .app
            .add_observer(move |_: On<Add, EnsureVisibleMarker>| {
                observed.fetch_add(1, Ordering::Relaxed);
            });

        // Capability settles between the two real landing stages. Defaults states
        // the tile decision without entering; positions performs the first entry.
        harness
            .mock_state
            .update_window(TARGET, |window| window.capabilities_available = true);
        harness
            .world()
            .insert_resource(crate::ecs::defaults::DefaultRetries::default());
        harness
            .world()
            .run_system_once(apply_window_defaults)
            .expect("defaults run");
        harness.world().flush();
        assert!(
            harness.world().get::<Floating>(target).is_some(),
            "precondition: the deferred tile removal has not flushed yet"
        );
        assert!(
            !harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "precondition: defaults leave the window outside the strip"
        );

        harness
            .world()
            .run_system_once(apply_window_positions)
            .expect("positions run");
        harness.world().flush();
        assert!(
            harness
                .world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .contains(target),
            "the retiled window entered its active strip"
        );
        assert_eq!(
            intents.load(Ordering::Relaxed),
            1,
            "the first tile landing adds exactly one reveal intent"
        );
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            focus_writes,
            "the compensating reveal may not write native focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "the compensating reveal may not request focus"
        );
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "the compensating reveal may not raise"
        );

        // Keep unrelated tiled-stacking maintenance out of this reveal fixture;
        // it has its own tests and otherwise rewrites native order after focus.
        harness.world().insert_resource(MissionControlActive(true));
        harness
            .world()
            .entity_mut(strip)
            .insert((
                StripOffset(Origin::new(0, 20)),
                Position(Origin::new(0, 20)),
            ))
            .remove::<RepositionMarker>();
        harness.pump_frames(20);
        let revealed = harness
            .world()
            .get::<StripOffset>(strip)
            .expect("strip offset")
            .0;
        assert_ne!(
            revealed,
            Origin::new(0, 20),
            "the landing reveal moved the strip"
        );
        assert!(
            harness.world().get::<EnsureVisibleMarker>(target).is_none(),
            "the one-shot consumer removed the landing intent"
        );

        harness.pump_frames(20);
        assert_eq!(
            harness
                .world()
                .get::<StripOffset>(strip)
                .expect("strip offset")
                .0,
            revealed,
            "later pumps do not repeat the reveal"
        );
        assert_eq!(
            intents.load(Ordering::Relaxed),
            1,
            "the reveal intent remains a one-shot landing fact"
        );
        assert_eq!(
            harness.mock_state.focus_write_attempts(),
            focus_writes,
            "repeat pumps write no new focus"
        );
        assert!(
            harness.mock_state.take_focus_requests().is_empty(),
            "repeat pumps request no new focus"
        );
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "repeat pumps raise nothing"
        );
    }

    /// A run of "can not get current focus" lines is only attributable if the
    /// process and the application are in the record. The live report that
    /// motivated this could not say which application produced ten of them.
    #[test]
    fn an_unreadable_focused_element_names_the_process_and_application() {
        let records = Records::default();
        let error = crate::errors::Error::InvalidInput(
            "ax_window_id: Unable to get window id from element 0x7569a08360.".into(),
        );
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                log_focus_query_failure(&error, 52808, "Google Chrome");
            },
        );

        let captured = records.0.lock().unwrap().clone();
        assert_eq!(captured.len(), 1, "exactly one record: {captured:?}");
        assert!(
            captured[0].starts_with("WARN"),
            "an element without a window number is evidence, not noise: {captured:?}"
        );
        assert!(
            captured[0].contains("pid=52808"),
            "the record must name the process: {captured:?}"
        );
        assert!(
            captured[0].contains("Google Chrome"),
            "the record must name the application: {captured:?}"
        );
    }
}
