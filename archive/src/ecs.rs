use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use bevy::MinimalPlugins;
use bevy::app::App as BevyApp;
use bevy::app::{First, Last, PostStartup, PostUpdate, PreStartup, PreUpdate, Startup};
use bevy::ecs::change_detection::DetectChanges as _;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::lifecycle::RemovedComponents;
use bevy::ecs::query::{Added, Changed, Or, With};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::common_conditions::{not, resource_exists};
use bevy::ecs::schedule::{ScheduleLabel as _, SingleThreadedExecutor, SystemCondition as _};
use bevy::ecs::system::{Commands, EntityCommands, Query, Res, SystemId};
use bevy::prelude::Event as BevyEvent;
use bevy::time::Timer;
use bevy::time::common_conditions::on_timer;
use bevy::time::{Time, Virtual};
use bevy::{
    app::Update,
    ecs::{component::Component, entity::Entity, schedule::IntoScheduleConfigs},
};
use derive_more::{Deref, DerefMut};
#[cfg(feature = "lua")]
use tracing::error;
use tracing::{Level, instrument, warn};

/// Whether a process is this daemon itself.
///
/// Spool must never track its own windows: they are its Bar and overlay
/// panels, not user windows. Auditing them costs a full accessibility
/// inventory of this process on every lifecycle heartbeat, and nothing about
/// them is actionable.
pub(crate) fn is_own_process(pid: Pid) -> bool {
    u32::try_from(pid).is_ok_and(|pid| pid == std::process::id())
}

type ChangedNativeSpaces<'w, 's> = Query<
    'w,
    's,
    (),
    Or<(
        Added<native_space::NativeSpace>,
        Changed<native_space::NativeSpace>,
    )>,
>;

use crate::bar::BarManager;
use crate::commands::register_commands;
use crate::config::{Config, WindowParams};
use crate::ecs::layout::LayoutStrip;
use crate::errors::Result;
use crate::events::{Event, EventSender, FocusObservation, InputEvent};
#[cfg(feature = "lua")]
use crate::lua;
use crate::manager::discovery::WindowDiscovery;
use crate::manager::{
    Application, Display, Origin, ProcessApi, Size, Window, WindowManager, WindowManagerApi,
    WindowManagerOS, WindowSizeRange,
};
use crate::overlay::FlashMessageManager;
use crate::platform::{Modifiers, Pid, PlatformCallbacks, WorkspaceId};

pub(crate) mod alignment;
pub(crate) mod attention;
pub(crate) mod column_tabs_presentation;
pub(crate) mod defaults;
pub(crate) mod diff;
pub mod display;
pub(crate) mod display_attribution;
pub(crate) mod exit_restore;
pub mod focus;
pub(crate) mod handover;
pub mod layout;
#[cfg(feature = "lua")]
pub mod layout_ops;
pub(crate) mod layout_snapshot;
pub(crate) mod membership;
pub mod mouse;
pub mod native_space;
pub mod params;
pub(crate) mod participation;
pub(crate) mod placement;
pub(crate) mod present;
pub(crate) mod reconcile;
pub(crate) mod render;
pub mod script_state;
pub mod scroll;
pub mod state;
pub(crate) mod systems;
pub mod tabs_bar;
pub(crate) mod tiled_visibility;
pub(crate) mod tiling_state;
pub(crate) mod topology;
mod triggers;
pub mod window_frame;
pub(crate) mod window_geometry;
pub mod workspace;
pub(crate) mod write;

pub(crate) use tiling_state::Tiling;
pub use window_frame::{
    DesiredWindowFrame, PresentedWindowFrame, WindowFrameCommitSuspended, WindowFrameMotion,
};

// Shared by the Lua reload system so a `spool.setup{...}` reload applies the
// menubar/passthrough side effects after a successful Lua reload.
#[cfg(feature = "lua")]
pub(crate) use triggers::apply_config_side_effects;

type BarGained = Or<(
    Added<native_space::VisibleNativeSpaceMarker>,
    Added<FocusedMarker>,
    Added<Floating>,
)>;
type BarAvailabilityChanged = Or<(
    Changed<WindowVisibility>,
    Added<reconcile::WindowUnavailable>,
)>;

/// Whether anything the Bar draws has changed since this last ran.
///
/// Deliberately not `Changed<Window>`: systems that tick a window's cached
/// frame or a lifecycle timer re-mark that component without changing anything
/// the Bar renders, and that alone made the Bar re-extract the whole native
/// Space projection at the frame rate.
///
/// The terms are the Bar's own projection: its strips and Spaces, the focused,
/// floating, hidden and unavailable states of the windows it lists, the app
/// identity behind an icon, the display frames it is placed in, and the config
/// it is drawn from. A window's cached frame and title are carried in the
/// snapshot but never drawn, so they deliberately do not appear.
#[allow(
    clippy::too_many_arguments,
    reason = "Bevy injects independent change readers as system parameters"
)]
pub(crate) fn bar_projection_dirty(
    layout_changed: Query<(), Changed<LayoutStrip>>,
    native_space_changed: ChangedNativeSpaces,
    gained: Query<(), BarGained>,
    hidden_or_unavailable: Query<(), BarAvailabilityChanged>,
    app_changed: Query<(), Changed<Application>>,
    display_changed: Query<(), Changed<Display>>,
    focus: Option<Res<focus::FocusCoordinator>>,
    config: Option<Res<Config>>,
    mission_control: Option<Res<crate::ecs::MissionControlActive>>,
    mut visible_space_lost: RemovedComponents<native_space::VisibleNativeSpaceMarker>,
    mut focus_lost: RemovedComponents<FocusedMarker>,
    mut floating_lost: RemovedComponents<Floating>,
    mut unavailable_lost: RemovedComponents<reconcile::WindowUnavailable>,
    mut visibility_lost: RemovedComponents<WindowVisibility>,
    mut native_space_removed: RemovedComponents<native_space::NativeSpace>,
    mut window_removed: RemovedComponents<Window>,
) -> bool {
    !layout_changed.is_empty()
        || !native_space_changed.is_empty()
        || !gained.is_empty()
        || !hidden_or_unavailable.is_empty()
        || !app_changed.is_empty()
        || !display_changed.is_empty()
        // A request the Bar draws before confirmation moves the indicator; it
        // is not a component change, so it has to be watched explicitly.
        || focus.is_some_and(|focus| focus.is_changed())
        || config.is_some_and(|config| config.is_changed())
        // The overview's arrival and departure change what a band click means,
        // so the Bar has to republish its click claim on that edge rather than
        // waiting for the one-second heartbeat.
        || mission_control.is_some_and(|state| state.is_changed())
        || visible_space_lost.read().next().is_some()
        || focus_lost.read().next().is_some()
        || floating_lost.read().next().is_some()
        || unavailable_lost.read().next().is_some()
        || visibility_lost.read().next().is_some()
        || native_space_removed.read().next().is_some()
        || window_removed.read().next().is_some()
}

/// Registers the Bevy systems for the `WindowManager`.
/// This function adds various systems to the `Update` schedule, including event dispatchers,
/// process/application/window lifecycle management, animation, and periodic watchers.
///
/// # Arguments
///
/// * `app` - The Bevy application to register the systems with.
#[allow(clippy::too_many_lines)]
pub fn register_systems(app: &mut bevy::app::App) {
    const LOW_POWER_MODE_CHECK_SEC: u64 = 60;

    app.init_resource::<column_tabs_presentation::ColumnTabsDiagnostics>();
    app.init_resource::<column_tabs_presentation::TabsSelectionState>();
    app.init_resource::<column_tabs_presentation::TabsScrollState>();
    app.init_resource::<column_tabs_presentation::TabsPresentationState>();
    app.init_resource::<column_tabs_presentation::TabsRaiseState>();
    app.init_resource::<reconcile::WindowStateSync>();
    app.init_resource::<systems::FrameFailureStreaks>();
    app.init_resource::<native_space::SpaceTransitionFailures>();
    app.init_resource::<focus::ActivationSubmissionFailures>();
    app.init_resource::<alignment::RealizationAlignments>();
    app.init_resource::<window_geometry::WindowGeometrySettling>();
    app.init_resource::<topology::NativeTopology>();
    app.init_resource::<layout_snapshot::LayoutSession>();
    app.init_resource::<attention::AttentionTracker>();
    app.init_resource::<attention::AttentionInbox>();
    app.init_resource::<defaults::DefaultRetries>();
    app.init_resource::<native_space::SpaceControl>();

    let not_swiping = |scrolling: Query<&Scrolling, With<ActiveWorkspaceMarker>>| {
        scrolling
            .iter()
            .next()
            .is_none_or(|marker| !marker.is_user_swiping)
    };
    let bar_dirty = bar_projection_dirty.or_eager(on_timer(Duration::from_secs(1)));

    app.add_systems(
        Startup,
        (
            topology::gather_initial_topology,
            systems::gather_displays,
            native_space::reconcile_native_spaces,
            native_space::publish_space_control,
            systems::gather_initial_processes,
        )
            .chain(),
    );
    // Registered with `add_message`, not `init_resource`, so the buffer is
    // double-buffered and dropped after a frame like any other message stream.
    app.add_message::<InputEvent>();
    app.add_systems(
        PreUpdate,
        (
            systems::window_creation_event,
            systems::pump_events,
            systems::demux_input_events.after(systems::pump_events),
            exit_restore::begin_exit.after(systems::pump_events),
        ),
    );
    app.add_systems(
        Update,
        (
            column_tabs_presentation::diagnose_active_column_tabs,
            column_tabs_presentation::maintain_tabs_owned
                .after(column_tabs_presentation::diagnose_active_column_tabs),
            column_tabs_presentation::request_tabs_focus
                .after(column_tabs_presentation::maintain_tabs_owned)
                .after(crate::ecs::layout::position_layout_windows),
            (
                defaults::refresh_default_retries.after(native_space::reconcile_native_spaces),
                triggers::apply_window_defaults,
                systems::commit_default_window_frames,
                triggers::apply_window_positions,
                triggers::retry_pending_retiles,
                triggers::retry_pending_size_entries,
            )
                .chain()
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            (
                systems::add_existing_process,
                systems::add_existing_application,
                systems::advance_window_discovery,
                systems::finish_setup.run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            )
                .chain()
                .run_if(resource_exists::<Initializing>),
            systems::add_launched_process,
            systems::add_launched_application,
            systems::fresh_marker_cleanup,
            native_space::publish_space_control,
            systems::timeout_ticker,
            systems::retry_front_switch.after(triggers::front_switched_trigger),
            systems::update_low_power_state
                .run_if(resource_exists::<LowPowerMode>)
                .run_if(on_timer(Duration::from_secs(LOW_POWER_MODE_CHECK_SEC))),
            (
                window_geometry::observe_external_window_geometry,
                window_geometry::settle_external_window_geometry.run_if(not_swiping),
            )
                .chain(),
            reconcile::reconcile_windows
                .after(window_geometry::settle_external_window_geometry)
                // Audit the confirmed focus, not an older application between
                // direct focus resolution and its resulting observation.
                .after(triggers::window_focused_trigger)
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            // Decided after the lifecycle audit, which is what produces a
            // suspension, and after handover::reconcile, which is what extends
            // one. Never before: a decision made earlier in the frame would be
            // made stale by the audit in the same frame.
            reconcile::resolve_presentation_holds
                .after(reconcile::reconcile_windows)
                .after(handover::reconcile),
            reconcile::confirm_unavailable_windows,
            systems::refresh_window_notifications,
            script_state::periodic_script_state_save.run_if(on_timer(Duration::from_mins(5))),
            script_state::script_state_cleanup_on_exit,
        ),
    );
    // The Column Tabs bar planner reads the same state the layout projection just
    // produced, so it runs after it, in its own registration: the Update tuple
    // above is already at Bevy's element limit.
    app.add_systems(
        Update,
        tabs_bar::update_tabs_bars
            .after(column_tabs_presentation::maintain_tabs_owned)
            .after(crate::ecs::layout::position_layout_windows),
    );
    app.add_systems(
        PostUpdate,
        (
            systems::animate_entities.run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            systems::animate_resize_entities
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            window_frame::resume_suspended_window_frame_commits
                .before(present::present_window_frames),
            present::present_window_frames
                .after(systems::animate_entities)
                .after(systems::animate_resize_entities)
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            systems::commit_window_frame
                .after(present::present_window_frames)
                .run_if(not(resource_exists::<Initializing>))
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            systems::verify_window_position
                .after(present::present_window_frames)
                .before(systems::commit_window_frame)
                .run_if(not(resource_exists::<Initializing>))
                .run_if(not(resource_exists::<exit_restore::ExitInProgress>)),
            systems::update_flash_messages,
            (
                attention::emit_attention_transitions,
                crate::bar::update_bar.run_if(bar_dirty),
                crate::bar::apply_bar_requests,
                crate::bar::drain_attention_inbox,
                crate::bar::animate_bar,
            )
                .chain(),
        ),
    );
    app.add_systems(Last, exit_restore::restore_launch_windows);
}

/// Registers all the event triggers for the window manager.
pub fn register_triggers(app: &mut bevy::app::App) {
    app.init_resource::<handover::SurfaceAdmissions>();
    app.add_observer(tiled_visibility::added)
        .add_observer(tiled_visibility::removed);
    app.add_systems(
        Update,
        (
            triggers::front_switched_trigger,
            triggers::window_focused_trigger.after(triggers::front_switched_trigger),
            triggers::mission_control_trigger,
            triggers::application_event_trigger,
            triggers::dispatch_application_messages,
            handover::reconcile
                .before(triggers::window_destroyed_trigger)
                .before(triggers::window_focused_trigger),
            triggers::window_destroyed_trigger,
            triggers::invalidate_window_title,
            triggers::window_resize_verifier,
        ),
    );
    app.add_observer(triggers::window_floating_trigger)
        .add_observer(triggers::window_floating_removed_trigger)
        .add_observer(triggers::window_visibility_trigger)
        .add_observer(triggers::window_visibility_removed_trigger)
        .add_observer(triggers::retile_window_trigger)
        .add_observer(triggers::spawn_window_trigger)
        .add_observer(triggers::send_message_trigger)
        .add_observer(triggers::window_removal_trigger)
        .add_observer(triggers::cleanup_timeout_trigger);
}

/// Projection of the tracked window most recently confirmed focused by macOS.
/// Only the focus coordinator's projection system may add or remove it.
#[derive(Component)]
pub struct FocusedMarker;

/// The one layout strip that is the active Space's projection.
///
/// Exactly one strip holds it when the observation is known: the strip for the
/// Space the active display shows, whose parent is the display carrying
/// [`ActiveDisplayMarker`]. It is a projection of that observation, never of
/// focus — the focus path only requests a re-read, it does not write this marker.
/// When the observation cannot establish the active display or its visible
/// Space, the last known holder is retained rather than guessed at or cleared.
/// The single writer is the native-Space reconciliation pass.
#[derive(Component)]
pub struct ActiveWorkspaceMarker;

#[derive(Component)]
pub struct FlashMessage(pub String);

/// The display macOS currently puts the menu bar on — the display showing the
/// active Space.
///
/// A projection of the native topology observation, not of focus. The holder is
/// always a `Display`, and at most one holds it; with a known epoch exactly one
/// does. When the active-display read is unavailable the last known holder is
/// retained rather than guessed at or cleared. The sole writer is the
/// native-Space reconciliation pass, so the set is empty only while the startup
/// read has failed or between the holder's destruction and the next epoch (at
/// most two frames).
#[derive(Component)]
pub struct ActiveDisplayMarker;

/// Marker component signifying a freshly created process, application, or window.
#[derive(Component)]
pub struct FreshMarker;

/// A concrete AX window moved to a different Application entity. Systems that
/// derive rules and layout from the owning bundle treat this like a fresh
/// window without changing its stable ECS identity.
#[derive(Component)]
pub(crate) struct WindowOwnershipChanged;

/// Keeps default window rules pending until their AX geometry readback and the
/// corresponding layout insertion both succeed. Transient AX failures leave
/// this marker in place so the next update retries the complete operation.
#[derive(Component)]
pub(crate) struct WindowDefaultsPending;

/// The window-rule/default phase completed successfully and the window may
/// now be inserted into its layout strip. Kept separate from
/// [`WindowDefaultsPending`] so a later successful probe cannot bypass a
/// transient AX failure from the defaults phase in the same update.
#[derive(Component)]
pub(crate) struct WindowDefaultsApplied;

/// A startup window is still owned by a native fullscreen Space, so its
/// physical fullscreen frame must not be captured as tiled layout state.
#[derive(Component)]
pub(crate) struct FullscreenDefaultsDeferred;

/// Marker component used to gather existing processes and windows during initialization.
#[derive(Component)]
pub struct ExistingMarker;

/// Marks a window discovered during startup so deferred default application
/// cannot mistake it for a newly opened window after initialization ends.
#[derive(Component)]
pub struct InitialWindowMarker;

/// Component representing a request to reposition a window.
#[derive(Component, Debug, Deref, DerefMut)]
pub struct RepositionMarker(pub Origin);

/// Component representing a request to resize a window.
#[derive(Component, Debug, Deref, DerefMut)]
pub struct ResizeMarker(pub Size);

/// Marker component indicating that windows around the marked entity need to be reshuffled.
#[derive(Component)]
pub struct ReshuffleAroundMarker;

/// Marker component requesting that the strip scroll *minimally* to keep the
/// entity's NEW layout position inside the viewport. Unlike
/// [`ReshuffleAroundMarker`], this does not anchor the entity to its old visual
/// position — if the new layout slot is already on-screen, the strip is left
/// alone and the entity is free to slide there. Only when the new slot would
/// fall off the edge does the strip scroll just enough to expose it.
#[derive(Component)]
pub struct EnsureVisibleMarker;

/// A scroll gesture in progress on a strip.
///
/// The gesture edits the strip's offset directly (the raw set): the offset is
/// the only state, and a scroll is *not* restored on settle. This component
/// only carries what the gesture needs to keep moving — the remaining
/// velocity — and the bookkeeping that decides when it ends.
#[derive(Component, Debug)]
pub struct Scrolling {
    /// Remaining gesture velocity, carried across frames for momentum.
    pub velocity: f64,
    /// When true, the user's fingers are on the trackpad.
    pub is_user_swiping: bool,
    /// Last time a physical swipe event was received.
    pub last_event: Duration,
}

/// A manual vertical column scroll is in progress. Automatic vertical reveal
/// yields ownership of the column offset until this marker times out.
#[derive(Component, Debug)]
pub struct ColumnScrolling {
    pub last_event: Duration,
}

#[derive(Component, Clone, Debug, Default, Deref, DerefMut)]
pub struct LayoutPosition(pub Origin);

/// Compatibility origin used by the current `LayoutStrip` math.
/// [`DesiredWindowFrame`] is the canonical rendered target.
#[derive(Component, Clone, Debug, Deref, DerefMut)]
pub struct Position(pub Origin);

/// Logical size input used by the current `LayoutStrip` math.
/// It is neither animation progress nor confirmed macOS geometry.
#[derive(Component, Clone, Debug, Deref, DerefMut)]
pub struct Bounds(pub Size);

/// The latest `WindowServer` answer about this window's outer-frame size limits.
///
/// This is a native observation, not layout intent. `Unknown` means no usable
/// answer has been accepted yet and must block projections that would otherwise
/// assume an unbounded window; `KnownUnbounded` is a valid native declaration
/// with no bounds. `Undeclared` is the `WindowServer`'s "this window declares no
/// constraint package" answer: it is not a gap and it is not a bound, so the
/// only size the projector may trust for that window is its own current size.
/// Missing, malformed, or failed reads never become `KnownUnbounded`.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NativeWindowSizeRange {
    #[default]
    Unknown,
    KnownUnbounded,
    Known(WindowSizeRange),
    /// The window declares no outer-frame constraint package at all. No bound is
    /// stated and none may be inferred; see ADR 0032.
    Undeclared,
}

impl NativeWindowSizeRange {
    /// Whether this answer and the window's current bounds are stable evidence
    /// that a first layout admission may use. `Unknown` (including an unusable
    /// native record) is a gap, not a size answer. `Undeclared` is an answer, but
    /// the column can pin itself only to a current frame with positive extent;
    /// without one it must be held exactly like `Unknown` (ADR 0032).
    pub(crate) const fn confirms_layout_entry(self, bounds: Option<Size>) -> bool {
        match (self, bounds) {
            (Self::Unknown, _) | (Self::Undeclared, None) => false,
            (Self::Undeclared, Some(size)) => size.x > 0 && size.y > 0,
            (Self::KnownUnbounded | Self::Known(_), _) => true,
        }
    }
}

/// Where a Space's strip rests, in global coordinates: the one value every
/// movement edits, and the only state a scroll keeps.
///
/// [`Position`] on the same entity is the *presented* value, animated toward
/// this one. A scroll writes this field directly (clamped into the range its
/// position mode derives), so a gesture is state rather than an overlay that is
/// restored on settle.
///
/// One function writes this field ([`SpawnCommandsExt::set_strip_offset`]), so
/// "what decides where the strip rests" has a single answer: every reveal states
/// a request to
/// [`apply_reveal`](crate::ecs::scroll::apply_reveal), which derives one target
/// from the published column projection and hands it to
/// [`set_strip_offset_clamped`](crate::ecs::scroll::set_strip_offset_clamped).
/// The clamped write is the only place the range is applied, and the write itself
/// is gated on the value it would write, so a repeated target is a no-op.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Deref, DerefMut)]
pub struct StripOffset(pub Origin);

/// The most recent window frame successfully read back from macOS.
///
/// During animation or when an application constrains a write this may differ
/// from both the desired and presented projections. Consumers that must follow
/// the real surface, such as hit testing, use this projection instead of
/// optimistic layout state or `WindowOS`'s write-through cache.
#[derive(Component, Clone, Copy, Debug, Deref, DerefMut, PartialEq, Eq)]
pub struct ObservedWindowFrame(pub bevy::math::IRect);

/// A tracked window macOS has taken into a native fullscreen Space.
///
/// The window has left every `LayoutStrip`: the platform owns its Space and its
/// geometry. This is a window component, so native fullscreen is never inferred
/// from the shape of a strip. It is the one fact that suppresses layout writes
/// and placement while the window is out.
#[derive(Clone, Component, Debug)]
pub struct NativeFullscreen;

/// Marks the one transition back from native fullscreen to ordinary admission.
///
/// The column width a fullscreen window returns to is the width of the frame
/// macOS restored, not a value remembered on the way in. The marker says "this
/// admission is the fullscreen exit", so only that path reads the restored
/// frame width instead of the configured column policy.
#[derive(Clone, Copy, Component, Debug)]
pub struct FullscreenReturn;

#[derive(Component)]
pub struct FullWidthMarker {
    pub width_ratio: f64,
    /// Original floating frame restored by a second maximize action. Tiled
    /// windows keep using `width_ratio` and leave this empty.
    pub floating_frame: Option<bevy::math::IRect>,
}

/// Marks a tracked window that does not participate in the tiling layout.
#[derive(Component, Debug)]
pub struct Floating;

// The sticky tiling policy record is `tiling_state::Tiling`, not a marker here.
// Presence of `Tiling` means tabs policy holds a sticky decision (its reason,
// axes and diagnostic phase) for the item; `Floating` stays the placement fact
// beside it.

/// Visibility state for a tracked window that is not currently visible.
#[derive(Component, Debug)]
pub enum WindowVisibility {
    /// The window is minimized.
    Minimized,
    /// The window is hidden.
    Hidden,
}

#[derive(BevyEvent)]
pub struct RetileWindow(pub Entity);

/// A tile request waiting for trustworthy capability or native state reads.
#[derive(Component)]
pub(crate) struct RetilePending(pub Duration);

#[derive(Clone, Component, Copy, Debug)]
pub struct PreviousTiledStrip {
    pub workspace_id: WorkspaceId,
    pub index: usize,
}

/// Wrapper component for a `ProcessApi` trait object, enabling dynamic dispatch for process-related operations within Bevy.
#[derive(Component, Deref, DerefMut)]
pub struct BProcess(pub Box<dyn ProcessApi>);

/// Component to manage a timeout, often used for delaying actions or retries.
#[derive(Component)]
pub struct Timeout {
    /// The Bevy timer instance.
    pub timer: Timer,
    /// An optional system to execute on timeout.
    pub system_id: Option<SystemId>,
}

impl Timeout {
    /// Creates a new `Timeout` with a specified duration and an optional message.
    /// The timer is set to run once.
    ///
    /// # Arguments
    ///
    /// * `duration` - The `Duration` for the timeout.
    /// * `message` - An `Option<String>` containing a message to associate with the timeout.
    ///
    /// # Returns
    ///
    /// A new `Timeout` instance.
    pub fn new(duration: Duration, message: Option<String>, commands: &mut Commands) -> Self {
        let timer = Timer::new(duration, bevy::time::TimerMode::Once);
        if let Some(message) = message {
            let callback = move || {
                tracing::debug!("{message}");
            };
            let system_id = Some(commands.register_system(callback));

            Self { timer, system_id }
        } else {
            Self {
                timer,
                system_id: None,
            }
        }
    }
}

/// Component used as a retry mechanism for stray focus events that arrive before the target window is fully created.
#[derive(Component)]
pub struct StrayFocusEvent(pub FocusObservation);

/// Component used as a retry mechanism when `focused_window_id()` fails during
/// an `ApplicationFrontSwitched` event (e.g. transient `kAXErrorCannotComplete`).
#[derive(Component)]
pub struct RetryFrontSwitch {
    pub app_entity: Entity,
    pub generation: u64,
    pub timer: Timer,
    pub probe: Timer,
}

impl RetryFrontSwitch {
    pub fn new(app_entity: Entity, generation: u64, duration: Duration) -> Self {
        Self {
            app_entity,
            generation,
            timer: Timer::from_seconds(duration.as_secs_f32(), bevy::time::TimerMode::Once),
            probe: Timer::new(Duration::from_millis(100), bevy::time::TimerMode::Repeating),
        }
    }
}

#[derive(Clone, Component, Copy, Debug, Eq, PartialEq)]
pub enum DockPosition {
    Bottom(i32),
    Left(i32),
    Right(i32),
    Hidden,
}

#[derive(Component)]
pub struct RefreshWindowSizes(pub Instant);

impl Default for RefreshWindowSizes {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl RefreshWindowSizes {
    pub fn ready(&self) -> bool {
        const REFRESH_WINDOW_SIZE_DELAY_SEC: u64 = 5;
        self.0.elapsed() > Duration::from_secs(REFRESH_WINDOW_SIZE_DELAY_SEC)
    }
}

#[derive(Component)]
pub struct VerifyWindowPosition {
    remaining: u8,
}

impl Default for VerifyWindowPosition {
    fn default() -> Self {
        Self { remaining: 3 }
    }
}

impl VerifyWindowPosition {
    pub fn tick(&mut self) -> bool {
        self.remaining = self.remaining.saturating_sub(1);
        self.remaining == 0
    }
}

#[derive(Deref, DerefMut, Resource)]
pub struct LowPowerMode(pub bool);

/// Component recording that the pointer button is held on a window.
///
/// It marks a native drag/resize gesture: while it exists, that window's
/// observed geometry is adopted as explicit intent, and other windows wait out
/// the gesture before settling. Spawned with a `Timeout` so it auto-despawns if
/// the mouse-up event is lost. It no longer defers the strip: a click's focus
/// change scrolls the strip into view immediately.
#[derive(Component)]
pub struct MouseHeldMarker(pub Entity);

/// Resource indicating whether Mission Control is currently active.
#[derive(Resource)]
pub struct MissionControlActive(pub bool);

#[derive(Resource)]
pub struct Initializing;

/// Bevy event trigger for spawning new windows.
#[derive(BevyEvent)]
pub struct SpawnWindowTrigger {
    windows: Vec<Window>,
    application: Option<Entity>,
    admission_ready: bool,
}

impl SpawnWindowTrigger {
    pub fn new(windows: Vec<Window>) -> Self {
        Self {
            windows,
            application: None,
            admission_ready: false,
        }
    }

    pub(crate) fn admitted(application: Entity, windows: Vec<Window>) -> Self {
        Self {
            windows,
            application: Some(application),
            admission_ready: true,
        }
    }

    pub(crate) fn for_application(application: Entity, windows: Vec<Window>) -> Self {
        Self {
            windows,
            application: Some(application),
            admission_ready: false,
        }
    }
}

#[derive(BevyEvent)]
pub struct ReadDisplayProperties(pub Entity);

#[derive(BevyEvent)]
pub struct SendMessageTrigger(pub Event);

#[derive(BevyEvent)]
pub struct RaiseWindow {
    pub entity: Entity,
    pub with_strip: bool,
}

pub trait SpawnCommandsExt {
    fn reposition_entity(&mut self, entity: Entity, origin: Origin);

    /// Decides where a Space's strip rests.
    ///
    /// This is the **only** writer of [`StripOffset`]: every rule that has an
    /// opinion about the strip's resting place comes through here, so the
    /// retained offset has one home and one set of callers. It also requests the
    /// presentation, because the strip animates toward its new offset rather
    /// than jumping.
    fn set_strip_offset(&mut self, strip_entity: Entity, origin: Origin);

    fn resize_entity(&mut self, entity: Entity, size: Size);

    fn reshuffle_around(&mut self, entity: Entity);

    fn ensure_visible(&mut self, entity: Entity);

    /// Requests focus as a command's intent: a keybinding's action, an IPC
    /// command, a script, or a Tabs selection. The user or a program asked for
    /// this window by name from somewhere other than the pointer's position.
    fn focus_entity(&mut self, entity: Entity, raise: bool);

    /// Requests focus because the pointer moved onto the window
    /// (`focus_follows_mouse`).
    ///
    /// The source says the pointer caused this, so nothing reveals the window and
    /// nothing warps the pointer: it is already there
    /// ([`crate::ecs::focus::FocusRequestSource`]).
    fn hover_focus_entity(&mut self, entity: Entity, raise: bool);

    /// Requests focus because a pointer button went down on the window.
    ///
    /// A click is a location intent of its own
    /// ([ADR 0034](../docs/adr/0034-click-intent-owns-reveal.md)); here it only
    /// labels the focus request the click also makes.
    fn click_focus_entity(&mut self, entity: Entity, raise: bool);

    /// Requests focus for a window that just arrived (ADR 0056).
    ///
    /// The arrival is Spool's intent, not a platform observation: it owns the
    /// commands aimed at that window even while the platform has not reported it
    /// as focused yet.
    fn arrival_focus_entity(&mut self, entity: Entity, raise: bool);

    /// Restores focus without superseding a pending native follow.
    ///
    /// The source is an automatic restoration, so the confirmation changes state
    /// and reveals nothing ([ADR 0036](../docs/adr/0036-active-visible-space-gates-reveal.md)).
    fn restore_focus_entity(&mut self, entity: Entity, raise: bool);
    #[cfg(feature = "lua")]
    fn flash_message(&mut self, message: String, duration: Duration);

    // Spawns a layout strip in a single place, to properly insert all components.
    fn spawn_layout_strip(
        &mut self,
        layout_strip: LayoutStrip,
        origin: Origin,
        display_entity: Entity,
        active: bool,
    ) -> EntityCommands<'_>;
}

/// The one place a focus request is triggered, whatever asked for it.
///
/// Every caller names its [`focus::FocusRequestSource`] instead of starting a request of
/// its own, so the request carries one answer to "why did focus move onto this
/// window" and admission derives the explicit/automatic classification from it.
fn trigger_focus_request(
    commands: &mut Commands,
    entity: Entity,
    raise: bool,
    source: focus::FocusRequestSource,
) {
    if commands.get_entity(entity).is_ok() {
        commands.trigger(focus::FocusWindow {
            entity,
            raise,
            source,
            allow_native_activation: false,
            native_space: None,
            tabs_raise: None,
        });
    }
}

impl SpawnCommandsExt for Commands<'_, '_> {
    #[instrument(level = Level::TRACE, skip(self))]
    fn reposition_entity(&mut self, entity: Entity, origin: Origin) {
        if let Ok(mut entity_commands) = self.get_entity(entity) {
            entity_commands.try_insert(RepositionMarker(origin));
        }
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn set_strip_offset(&mut self, strip_entity: Entity, origin: Origin) {
        if let Ok(mut entity_commands) = self.get_entity(strip_entity) {
            entity_commands.try_insert((StripOffset(origin), RepositionMarker(origin)));
        }
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn resize_entity(&mut self, entity: Entity, size: Size) {
        if size.x <= 0 || size.y <= 0 {
            return;
        }
        if let Ok(mut entity_commands) = self.get_entity(entity) {
            entity_commands.try_insert(ResizeMarker(size));
        }
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn reshuffle_around(&mut self, entity: Entity) {
        if let Ok(mut entity_commands) = self.get_entity(entity) {
            entity_commands.try_insert(ReshuffleAroundMarker);
        }
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn ensure_visible(&mut self, entity: Entity) {
        if let Ok(mut entity_commands) = self.get_entity(entity) {
            entity_commands.try_insert(EnsureVisibleMarker);
        }
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn focus_entity(&mut self, entity: Entity, raise: bool) {
        trigger_focus_request(self, entity, raise, focus::FocusRequestSource::Command);
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn hover_focus_entity(&mut self, entity: Entity, raise: bool) {
        trigger_focus_request(self, entity, raise, focus::FocusRequestSource::PointerHover);
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn click_focus_entity(&mut self, entity: Entity, raise: bool) {
        trigger_focus_request(self, entity, raise, focus::FocusRequestSource::PointerClick);
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn arrival_focus_entity(&mut self, entity: Entity, raise: bool) {
        trigger_focus_request(self, entity, raise, focus::FocusRequestSource::Arrival);
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn restore_focus_entity(&mut self, entity: Entity, raise: bool) {
        trigger_focus_request(
            self,
            entity,
            raise,
            focus::FocusRequestSource::AutomaticRestore,
        );
    }

    #[cfg(feature = "lua")]
    #[instrument(level = Level::TRACE, skip(self))]
    fn flash_message(&mut self, message: String, duration: Duration) {
        let timeout = Timeout::new(duration, None, self);
        self.spawn((timeout, FlashMessage(message)));
    }

    #[instrument(level = Level::TRACE, skip(self))]
    fn spawn_layout_strip(
        &mut self,
        layout_strip: LayoutStrip,
        origin: Origin,
        display_entity: Entity,
        active: bool,
    ) -> EntityCommands<'_> {
        let mut spawned = self.spawn((
            layout_strip,
            Position(origin),
            StripOffset(origin),
            ChildOf(display_entity),
        ));
        if active {
            spawned.insert(ActiveWorkspaceMarker);
        }
        spawned
    }
}

/// Rebuilds the Lua watcher after an atomic save or symlink replacement.
#[cfg(feature = "lua")]
pub(crate) fn rewatch_configs(
    window_manager: &WindowManager,
    path: &std::path::Path,
) -> Option<Box<dyn notify::Watcher>> {
    window_manager
        .setup_config_watcher(path)
        .inspect_err(|err| error!("watching the config '{}': {err}", path.display()))
        .ok()
}

pub fn setup_bevy_app(
    sender: EventSender,
    receiver: Receiver<Event>,
    // Only the Lua worker's startup handshake consumes it; the parameter stays
    // unconditional so `main` has one call shape either way.
    #[cfg_attr(not(feature = "lua"), allow(unused_variables))]
    lifecycle: crate::lifecycle::Lifecycle,
) -> Result<BevyApp> {
    let window_manager: Box<dyn WindowManagerApi> = Box::new(WindowManagerOS::new(sender.clone())?);

    #[cfg(feature = "lua")]
    let lua_path = crate::config::ensure_lua_file()?;
    #[cfg(feature = "lua")]
    let watcher = window_manager.setup_config_watcher(&lua_path)?;

    let mut app = BevyApp::new();

    app.add_plugins(MinimalPlugins)
        // `add_message`, not `init_resource`: the latter never registers the
        // buffer with bevy's `MessageRegistry`, so it's never double-buffered
        // and grows unbounded instead — every event lived for the process's
        // lifetime. Messages now live two frames, which every reader here
        // tolerates: readers gated on `not_swiping` or IPC subscribers would
        // rather drop a missed frame than act on a backlog.
        .add_message::<Event>()
        .insert_resource(Time::<Virtual>::from_max_delta(Duration::from_secs(10)))
        .insert_resource(WindowManager(window_manager))
        .insert_resource(MissionControlActive(false))
        .insert_resource(Initializing)
        .add_plugins(mouse::MouseEventsPlugin)
        .add_plugins(scroll::ScrollEventsPlugin)
        .add_plugins(workspace::WorkspaceEventsPlugin)
        .add_plugins(layout::LayoutEventsPlugin)
        .add_plugins(focus::FocusEventsPlugin)
        .add_plugins(display::DisplayEventsPlugin)
        .add_plugins((register_triggers, register_systems, register_commands));

    #[cfg(feature = "lua")]
    app.insert_non_send(watcher);

    // Run every schedule inline rather than fanning systems out across the task
    // pool: the task-pool handoff measured ~45% of main-thread time against
    // ~16% actually spent on accessibility calls, dropping to ~10% once
    // inlined. The expensive systems here all take `&mut Window` and are
    // already mutually exclusive, so the fan-out bought little. Startup must
    // also remain inline: inventory touches AppKit, CoreGraphics, and AX.
    configure_main_thread_schedules(&mut app);

    let bar_events = sender.clone();
    let tabs_bar_events = sender.clone();
    let mut platform_callbacks = PlatformCallbacks::new(sender);
    platform_callbacks.setup_handlers()?;
    let mtm = platform_callbacks.main_thread_marker;
    let flash_message_manager = FlashMessageManager::new(mtm);
    let bar_manager = BarManager::new(mtm, bar_events);
    let tabs_bar_manager = crate::ecs::tabs_bar::TabsBarManager::new(mtm, tabs_bar_events);
    app.insert_non_send(platform_callbacks)
        .insert_non_send(WindowDiscovery::new(mtm))
        .insert_non_send(flash_message_manager)
        .insert_non_send(bar_manager)
        .insert_non_send(tabs_bar_manager)
        .insert_non_send(receiver);

    // Overwrites the empty store `register_commands` put there, which is what
    // the mock harness keeps: only the real app reads the user's file.
    app.insert_resource(script_state::ScriptStateStore::load());

    // Do not insert this in mocks.
    app.insert_resource(LowPowerMode(false));

    // Start the Lua worker and install its hot-reload plugin (kept out of the
    // mock harness). A missing/broken script falls back to an empty runtime so
    // the watcher can still pick up a later fix. `spawn` waits for the script
    // to finish loading — so its keybinds are published before the event tap
    // can see a keypress — or for the session to start stopping, whichever
    // comes first; in the second case nothing is published.
    #[cfg(feature = "lua")]
    {
        let path = lua_path;
        // `spool.bind` resolves chords on the worker, and the layout-aware
        // keymap behind that goes through Carbon/TIS — must capture it here,
        // on the main thread, before the worker can ask for it.
        crate::config::prime_virtual_keymap();
        // The worker caches the script state store and watches this stamp to
        // know when its copy is stale — including when the writer was a client
        // rather than the script itself.
        let revision = app
            .world()
            .resource::<script_state::ScriptStateStore>()
            .revision_handle();
        // The worker's startup handshake is cancellable: a script that never
        // finishes loading stops blocking startup once the session is
        // stopping, so the process can still exit.
        let worker = lua::LuaWorker::spawn(lua::LuaSource::Path(path.clone()), revision, lifecycle);
        // Publish Lua settings before Startup; the input tap retains the same
        // shared config handle in gather_initial_processes.
        if let Some(config) = worker.built_config() {
            app.insert_resource(config);
        }
        app.insert_resource(worker);
        app.insert_resource(lua::LuaScriptPath(path));
        app.add_plugins(lua::LuaPlugin {});
    }

    Ok(app)
}

fn configure_main_thread_schedules(app: &mut BevyApp) {
    for label in [
        PreStartup.intern(),
        Startup.intern(),
        PostStartup.intern(),
        First.intern(),
        PreUpdate.intern(),
        Update.intern(),
        PostUpdate.intern(),
        Last.intern(),
    ] {
        app.edit_schedule(label, |schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        });
    }
}

struct WindowProperties {
    params: Vec<WindowParams>,
    pending: bool,
    default_floating: bool,
    standard_window: Option<bool>,
}

impl WindowProperties {
    pub fn new(app: &Application, window: &Window, config: &Config) -> Self {
        let bundle_id = app.bundle_id().unwrap_or_default();
        let title = window.title().ok();
        let role = window.role().ok();
        let subrole = window.subrole().ok();
        let standard_window = subrole
            .as_deref()
            .map(|subrole| subrole == "AXStandardWindow");
        let matched = config.match_window_rules(
            title.as_deref(),
            Some(&bundle_id),
            role.as_deref(),
            subrole.as_deref(),
        );
        Self {
            params: matched.params,
            pending: matched.pending,
            default_floating: window.default_floating(),
            standard_window,
        }
    }

    pub fn layout_decision(&self, window: &Window) -> crate::window_policy::LayoutDecision {
        if self.pending {
            crate::window_policy::LayoutDecision::Defer
        } else {
            window.layout_decision(self.placement_preference(), self.standard_window)
        }
    }

    pub(crate) fn standard_window(&self) -> Option<bool> {
        self.standard_window
    }

    /// What the spawn path may act on itself: the admission default, unless a
    /// rule asked for tiling. A *stated* float stays with the defaults
    /// transaction, which owns rule placement until it completes.
    pub fn spawn_preference(&self, window: &Window) -> Option<bool> {
        match self.params.iter().find_map(|props| props.floating) {
            Some(false) => Some(false),
            _ => window.default_floating().then_some(true),
        }
    }

    /// The placement preference the layout decision receives: `Some` only when
    /// somebody stated one — a rule, or the default the admission decision
    /// handed over. `None` lets the chrome-less preference apply (see
    /// [`crate::window_policy::layout`]).
    pub fn placement_preference(&self) -> Option<bool> {
        self.params
            .iter()
            .find_map(|props| props.floating)
            .or_else(|| self.default_floating.then_some(true))
    }

    pub fn floating(&self) -> bool {
        self.params
            .iter()
            .find_map(|props| props.floating)
            .unwrap_or(self.default_floating)
    }

    pub fn dont_focus(&self) -> bool {
        self.params
            .iter()
            .find_map(|props| props.dont_focus)
            .unwrap_or(false)
    }

    pub fn grid_ratios(&self) -> Option<(f64, f64, f64, f64)> {
        self.params.iter().find_map(WindowParams::grid_ratios)
    }

    pub fn passthrough_keys(&self) -> Vec<(u8, Modifiers)> {
        self.params
            .iter()
            .flat_map(|p| p.passthrough_keys().to_vec())
            .collect::<Vec<_>>()
    }

    pub fn width_ratio(&self) -> Option<f64> {
        self.params.iter().find_map(|props| props.width)
    }

    /// The padding the matched rules give this window, as one pair: the two
    /// axes are always applied together, so they cannot drift apart.
    pub fn padding(&self) -> crate::manager::WindowPadding {
        crate::manager::WindowPadding::new(
            self.params
                .iter()
                .find_map(|props| props.horizontal_padding)
                .unwrap_or(0),
            self.params
                .iter()
                .find_map(|props| props.vertical_padding)
                .unwrap_or(0),
        )
    }
}

#[cfg(test)]
mod main_thread_tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn timeouts_preserve_duration_boundaries_without_float_round_trips() {
        let mut world = bevy::ecs::world::World::new();
        for duration in [Duration::ZERO, Duration::from_nanos(1), Duration::MAX] {
            for message in [None, Some("timeout".to_owned())] {
                let has_callback = message.is_some();
                let timeout = Timeout::new(duration, message, &mut world.commands());
                assert_eq!(timeout.timer.duration(), duration);
                assert_eq!(timeout.system_id.is_some(), has_callback);
                world.flush();
            }
        }
    }

    #[test]
    fn startup_schedules_execute_on_the_calling_thread() {
        let caller = std::thread::current().id();
        let mut app = BevyApp::new();
        app.add_plugins(MinimalPlugins);
        configure_main_thread_schedules(&mut app);

        for label in [PreStartup.intern(), Startup.intern(), PostStartup.intern()] {
            let threads = Arc::new(Mutex::new(Vec::new()));
            for _ in 0..32 {
                let threads = threads.clone();
                app.add_systems(label, move || {
                    threads.lock().unwrap().push(std::thread::current().id());
                    std::thread::sleep(Duration::from_millis(1));
                });
            }
            app.world_mut().run_schedule(label);
            let threads = threads.lock().unwrap();
            assert_eq!(threads.len(), 32);
            assert!(
                threads.iter().all(|thread| *thread == caller),
                "{label:?} dispatched platform-capable startup work off its caller: {threads:?}"
            );
        }
    }
}
