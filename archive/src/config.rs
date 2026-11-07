use arc_swap::{ArcSwap, Guard};
use bevy::ecs::resource::Resource;
#[cfg(feature = "lua")]
use objc2_core_foundation::{CFData, CFString};
use regex::Regex;
use serde::{Deserialize, Deserializer, de};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{collections::HashMap, sync::Arc};
#[cfg(feature = "lua")]
use std::{
    env,
    ffi::c_void,
    fs::{OpenOptions, create_dir_all},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::LazyLock,
};
use stdext::function_name;
use tracing::info;
#[cfg(feature = "lua")]
use tracing::{error, warn};

use self::swipe::SwipeGestureDirection;
use crate::column_tabs::ColumnDefaultMode;
#[cfg(test)]
use crate::commands::{Action, Operation, ResizeAxis, ResizeDirection};
use crate::errors::{Error, Result};
use crate::position::PositionMode;
use crate::{manager::ProcessApi, platform::Modifiers};
#[cfg(feature = "lua")]
use crate::{
    platform::{CFStringRef, OSStatus},
    util::{AXUIWrapper, MacResult},
};

pub mod column_tabs;
pub mod padding;
pub mod swipe;
#[cfg(feature = "lua")]
mod validation;

/// The default Lua init script, written on first launch when no script exists so the
/// file watcher always has a concrete path to observe for hot reloading.
#[cfg(feature = "lua")]
pub(crate) const DEFAULT_LUA_SCRIPT: &str = include_str!("../config/default.lua");

#[cfg(feature = "lua")]
fn default_lua_file() -> std::io::Result<PathBuf> {
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| {
            std::io::Error::new(
                ErrorKind::NotFound,
                "neither XDG_CONFIG_HOME nor HOME is set",
            )
        })?;

    Ok(config_home.join("spool").join("init.lua"))
}

/// Finds the first existing Lua init script. Honors `$SPOOL_LUA` first.
#[cfg(feature = "lua")]
pub fn discover_lua_file() -> Option<PathBuf> {
    if let Ok(path_str) = env::var("SPOOL_LUA") {
        let path = PathBuf::from(path_str);
        if path.exists() {
            return Some(path);
        }
        warn!(
            "{}: $SPOOL_LUA is set to {}, but the file does not exist. Falling back to default locations.",
            function_name!(),
            path.display()
        );
    }

    let standard_paths = [env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".spool.lua"))];

    let xdg_dirs = xdg::BaseDirectories::with_prefix("spool");
    let xdg_paths = xdg_dirs.find_config_files("init.lua");

    standard_paths
        .into_iter()
        .flatten()
        .chain(xdg_paths)
        .find(|path| path.exists())
}

/// Returns the path to the Lua init script, creating a default one at the XDG
/// location if none exists.
#[cfg(feature = "lua")]
pub fn ensure_lua_file() -> std::io::Result<PathBuf> {
    if let Some(path) = discover_lua_file() {
        return std::path::absolute(path);
    }
    let path = default_lua_file()?;
    if create_lua_file_at(&path)? {
        info!("Created default Lua script at {}", path.display());
    }
    std::path::absolute(path)
}

#[cfg(feature = "lua")]
fn create_lua_file_at(path: &Path) -> std::io::Result<bool> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "Lua script path has no parent")
    })?;
    create_dir_all(parent)?;

    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(DEFAULT_LUA_SCRIPT.as_bytes())?;
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// Parses a command argument vector into a [`Action`] (e.g. `["window",
/// "focus", "east"]`), mapping the shared vocabulary crate's parse error into
/// this crate's configuration error.
#[cfg(test)]
pub(crate) fn parse_action(argv: &[&str]) -> Result<Action> {
    spool_shared_types::commands::parse_action(argv)
        .map_err(|err| Error::InvalidConfig(format!("{}: {err}", function_name!())))
}

/// `Config` manages the application's configuration, including options, keybindings, and window-specific parameters.
/// It provides methods for loading, reloading, and querying configuration settings.
#[derive(Clone, Debug, Resource)]
pub struct Config {
    inner: Arc<ArcSwap<InnerConfig>>,
    /// Generations this handle has published. The handle is shared by design,
    /// so one counter names what every reader of it observes: 1 for the first
    /// configuration installed, and one more per swap. Cloning the handle
    /// clones the counter, so a reload seen through any clone reports the same
    /// generation.
    revision: Arc<AtomicU64>,
}

impl Config {
    /// Atomically adopts another config's inner data via a lock-free
    /// `ArcSwap::store`, so every shared handle to this `Config` observes the
    /// new settings. Used by the Lua hot-reload path.
    #[cfg(feature = "lua")]
    pub(crate) fn replace_inner_from(&self, other: &Config) {
        self.inner.store(other.inner.load_full());
        let _ = self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Which generation of the configuration this handle is publishing.
    ///
    /// A log record can name it, so a line written by a reloaded configuration
    /// is distinguishable from one written by the configuration it replaced.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// Returns a read guard to the inner `InnerConfig` for read-only access.
    ///
    /// # Returns
    ///
    /// A `Guard<Arc<InnerConfig>>` allowing read access to `InnerConfig`.
    fn inner(&self) -> Guard<Arc<InnerConfig>> {
        self.inner.load()
    }

    /// Returns a clone of the `MainOptions` from the current configuration.
    ///
    /// # Returns
    ///
    /// A `MainOptions` struct containing the main configuration options.
    pub fn options(&self) -> MainOptions {
        self.inner().options.clone()
    }

    pub fn bar_preferences(&self) -> crate::bar::BarPreferences {
        self.inner().bar.clone()
    }

    /// The `column_tabs` table: bar side, bar width, and icon size.
    pub fn column_tabs(&self) -> column_tabs::ColumnTabsPreferences {
        self.inner().column_tabs
    }

    // Envelope decay rate (per second). One number describes one thing across
    // both animation models: how long motion takes to settle.
    //
    // - First-order consumers (`animate_entities`, `animate_resize_entities`)
    //   use it directly as the ease-out rate:
    //   `x(t) - target = (x₀ - target)·e^(-rate·t)`.
    // - Window frames are a critically damped second-order spring with damping
    //   ratio one. Its envelope also decays as `e^(-ω·t)`, so ω = this rate:
    //   `u(t) = (u₀ + (v₀ + ω·u₀)·t)·e^(-ω·t)` for `u = position - target`.
    //
    // The initial response is therefore slower than a first-order ease-out at
    // the same value (the spring has to build speed); at ω = 8 after 0.125 s the
    // first-order model has covered 63% and the spring 26%. That is the cost of
    // a second-order, velocity-preserving animation.
    //
    // Higher values feel snappier; very large values collapse to an instant
    // snap (a committed endpoint), including for the spring. Suggested range:
    // 8..20 for a fluid feel. Unset = instant (no animation),
    pub fn animation_speed(&self) -> f64 {
        self.options()
            .animation_speed
            // If unset, set it to something high, so the move happens immediately,
            // effectively disabling animation.
            .unwrap_or(1_000_000.0)
            .max(0.0)
    }

    #[cfg(test)]
    pub fn find_window_properties(&self, title: &str, bundle_id: &str) -> Vec<WindowParams> {
        self.match_window_rules(Some(title), Some(bundle_id), None, None)
            .params
    }

    /// Higher priority wins per field; equal priorities use ascending rule names.
    /// Unknown metadata defers potentially matching rules, never matches an empty string.
    pub(crate) fn match_window_rules(
        &self,
        title: Option<&str>,
        bundle_id: Option<&str>,
        role: Option<&str>,
        subrole: Option<&str>,
    ) -> MatchedWindowRules {
        let inner = self.inner();
        let Some(windows) = &inner.windows else {
            return MatchedWindowRules::default();
        };
        let mut ordered = windows.iter().collect::<Vec<_>>();
        ordered.sort_by(|(a_name, a), (b_name, b)| {
            b.priority.cmp(&a.priority).then_with(|| a_name.cmp(b_name))
        });
        let mut matched = MatchedWindowRules::default();
        for (_, rule) in ordered {
            let predicates = [
                rule.title
                    .as_ref()
                    .map(|regex| title.map(|value| regex.is_match(value))),
                rule.bundle_id
                    .as_deref()
                    .map(|expected| bundle_id.map(|value| value == expected)),
                rule.role
                    .as_deref()
                    .map(|expected| role.map(|value| value == expected)),
                rule.subrole
                    .as_deref()
                    .map(|expected| subrole.map(|value| value == expected)),
            ];
            if predicates.contains(&Some(Some(false))) {
                continue;
            }
            if predicates.contains(&Some(None)) {
                matched.pending = true;
            } else {
                matched.params.push(rule.clone());
            }
        }
        // The same ordered match decides force-track, so a rule that names a
        // title or a role is seen here too. Rules that only defer (unknown
        // metadata) are absent from `params` and therefore never decide.
        if let Some(rule) = matched.params.iter().find(|rule| rule.track.is_some()) {
            matched.track = rule.track;
            // Only an explicit `bundle_id` predicate lets a rule widen process
            // observation (see `docs/WINDOW_POLICY.md`); a catch-all rule
            // applies to windows, not to a process that carries no metadata.
            matched.track_bundle_constrained = rule.bundle_id.is_some();
        }
        matched
    }

    /// Returns `true` if a window rule explicitly naming the process's bundle ID
    /// requests that the process be forcibly tracked even when macOS reports it
    /// as unobservable.
    ///
    /// This consumes the same [`Self::match_window_rules`] resolution the window
    /// path uses, so priority participates. A process carries no window metadata,
    /// so title/role/subrole are unknown here: rules that constrain them defer
    /// rather than match. Because `docs/WINDOW_POLICY.md` gives an explicit bundle
    /// the power to widen process observation, only a deciding rule that states a
    /// `bundle_id` constraint can force-track the process; a catch-all
    /// `track = true` (no bundle predicate) applies to windows, not to processes.
    pub fn should_force_track_process(&self, process: &dyn ProcessApi) -> bool {
        let bundle_id = process
            .application()
            .as_ref()
            .and_then(|app| app.bundleIdentifier())
            .map(|id| id.to_string());
        self.should_force_track_bundle(bundle_id.as_deref())
    }

    /// The bundle-only decision behind [`Self::should_force_track_process`].
    ///
    /// Split out so the decision can be exercised directly without a
    /// `ProcessApi` (whose `application()` needs a real `NSRunningApplication`).
    /// A missing bundle never force-tracks, and a rule only force-tracks the
    /// process when the rule that decided `track` stated an explicit
    /// `bundle_id` constraint.
    pub fn should_force_track_bundle(&self, bundle_id: Option<&str>) -> bool {
        let Some(bundle_id) = bundle_id else {
            return false;
        };
        let matched = self.match_window_rules(None, Some(bundle_id), None, None);
        matched.track == Some(true) && matched.track_bundle_constrained
    }

    pub fn sliver_height(&self) -> f64 {
        self.options().sliver_height.unwrap_or(1.0).clamp(0.1, 1.0)
    }

    pub fn sliver_width(&self) -> i32 {
        i32::from(self.options().sliver_width.unwrap_or(5)).max(1)
    }

    pub fn edge_padding(&self) -> (i32, i32, i32, i32) {
        let config = self.inner();
        let o = &config.options;
        let p = config.padding.as_ref();
        (
            i32::from(p.and_then(|p| p.top).or(o.padding_top).unwrap_or(0)),
            i32::from(p.and_then(|p| p.right).or(o.padding_right).unwrap_or(0)),
            i32::from(p.and_then(|p| p.bottom).or(o.padding_bottom).unwrap_or(0)),
            i32::from(p.and_then(|p| p.left).or(o.padding_left).unwrap_or(0)),
        )
    }

    /// Width presets used by `window width cycle`; the first is the shrink
    /// floor for tiled columns.
    pub fn window_width_presets(&self) -> Vec<f64> {
        self.options().window_width_presets
    }

    /// The default tiled width ratio used when no rule supplies one.
    pub fn default_column_width() -> f64 {
        DEFAULT_COLUMN_WIDTH
    }

    /// One grow/shrink step as a fraction of the relevant viewport axis.
    pub fn window_resize_step(&self) -> f64 {
        self.options()
            .window_resize_step
            .unwrap_or(DEFAULT_WINDOW_RESIZE_STEP)
            .max(f64::MIN_POSITIVE)
    }

    /// The next configured width preset after `current`, wrapping to the first.
    pub fn next_window_width_preset(&self, current: f64) -> f64 {
        let presets = self.window_width_presets();
        presets
            .iter()
            .copied()
            .find(|preset| *preset > current)
            .unwrap_or_else(|| presets.first().copied().unwrap_or(DEFAULT_COLUMN_WIDTH))
    }

    pub fn swipe_gesture_direction(&self) -> SwipeGestureDirection {
        let config = self.inner();
        config
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.gesture.as_ref())
            .and_then(|gesture| gesture.direction.clone())
            .clone()
            .or(config.options.swipe_gesture_direction.clone())
            .unwrap_or(SwipeGestureDirection::Natural)
    }

    pub fn swipe_gesture_fingers(&self) -> Option<usize> {
        let config = self.inner();
        config
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.gesture.as_ref())
            .and_then(|gesture| gesture.fingers_count)
            .or(config.options.swipe_gesture_fingers)
    }

    pub fn swipe_vertical(&self) -> bool {
        let config = self.inner();
        config
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.gesture.as_ref())
            .and_then(|gesture| gesture.vertical)
            // Enabled by default
            .is_none_or(|vertical| vertical)
    }

    pub fn menubar_height(&self) -> Option<i32> {
        self.options().menubar_height.map(i32::from)
    }

    pub fn swipe_sensitivity(&self) -> f64 {
        let config = self.inner();
        config
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.sensitivity)
            .or(config.options.swipe_sensitivity)
            .unwrap_or(0.35)
            .clamp(0.1, 2.0)
    }

    pub fn swipe_deceleration(&self) -> f64 {
        let config = self.inner();
        config
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.deceleration)
            .or(config.options.swipe_deceleration)
            .unwrap_or(4.0)
            .clamp(1.0, 10.0)
    }

    pub fn mouse_resize_modifier(&self) -> Option<Modifiers> {
        self.options().mouse_resize_modifier
    }

    /// How much accumulated scroll distance fires one discrete scroll binding.
    ///
    /// The unit is the scroll delta macOS reports, so a mouse wheel detent is a
    /// few units while a trackpad gesture accumulates continuously. A value of
    /// zero or less would fire on every event, so it falls back to the default.
    pub fn swipe_scroll_step(&self) -> f64 {
        self.inner()
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.step)
            .filter(|step| *step > 0.0)
            .unwrap_or(1.0)
    }

    /// Returns where a user-initiated focus change places the focused window.
    /// Defaults to [`PositionMode::Visible`].
    pub fn position_mode(&self) -> PositionMode {
        self.options().position_mode.unwrap_or_default()
    }

    pub fn stack_balance_on_enter(&self) -> bool {
        self.options().stack_balance_on_enter.unwrap_or(true)
    }

    /// Returns the mode every column without an override starts in.
    ///
    /// Kept as a configuration-only enum so parsing does not depend on the ECS
    /// layout types. The default is [`ColumnDefaultMode::Auto`], which derives
    /// each column's mode from its own content. There is exactly one spelling:
    /// the removed `tabs_runtime` and `deck_runtime` keys are rejected at load
    /// time rather than aliased.
    pub fn column_default_mode(&self) -> ColumnDefaultMode {
        self.options().column_default_mode.unwrap_or_default()
    }

    /// Returns the global Tabs scroll threshold, defaulting to one unit when
    /// no override is configured. Loaded configuration is validated as finite
    /// and positive before publication.
    pub fn tabs_scroll_threshold(&self) -> f64 {
        self.options().tabs_scroll_threshold.unwrap_or(1.0)
    }

    pub fn floating_window_move_step(&self) -> i32 {
        self.options()
            .floating_window_move_step
            .unwrap_or(20)
            .max(1)
    }

    pub fn horizontal_mouse_warp(&self) -> Option<i16> {
        self.options().horizontal_mouse_warp
    }

    /// Returns `true` if focus should follow the mouse based on the current configuration.
    /// If the configuration option is not set, it defaults to `true`.
    pub fn focus_follows_mouse(&self) -> bool {
        // Default is enabled.
        self.options().focus_follows_mouse.is_none_or(|ffm| ffm)
    }

    /// Returns `true` if the mouse cursor should follow the focused window based on the current configuration.
    /// If the configuration option is not set, it defaults to `true`.
    pub fn mouse_follows_focus(&self) -> bool {
        // Default is enabled.
        self.options().mouse_follows_focus.is_none_or(|mff| mff)
    }

    pub fn horizontal_mouse_warp_offset(&self) -> i32 {
        self.options().horizontal_mouse_warp_offset.unwrap_or(0)
    }

    /// Enables full inventory sweeps on the heartbeat and mouse-up.
    /// Frame/focus heartbeats, structural events and explicit requests remain
    /// enabled when this is false.
    pub fn automatic_reconcile(&self) -> bool {
        self.options()
            .automatic_reconcile
            .is_none_or(|enabled| enabled)
    }

    /// Enables the private, capability-probed Space control adapter.
    /// Off by default; observe-only Space state remains available.
    pub fn space_control_enabled(&self) -> bool {
        self.options()
            .experimental_space_control
            .is_some_and(|enabled| enabled)
    }

    /// Uses Mission Control's animated Control+Arrow transition when focusing
    /// a Space. Enabled by default; set the option to false for instant switching.
    pub fn space_switch_animation(&self) -> bool {
        self.options()
            .space_switch_animation
            .is_none_or(|enabled| enabled)
    }
}

impl Default for Config {
    /// Returns a default `Config` instance with an empty `InnerConfig`.
    fn default() -> Self {
        Config {
            inner: Arc::new(ArcSwap::from_pointee(InnerConfig::default())),
            revision: Arc::new(AtomicU64::new(1)),
        }
    }
}

#[cfg(test)]
impl TryFrom<&str> for Config {
    type Error = crate::errors::Error;

    fn try_from(input: &str) -> std::result::Result<Self, Self::Error> {
        Ok(Config {
            inner: Arc::new(ArcSwap::from_pointee(serde_json::from_str(input)?)),
            revision: Arc::new(AtomicU64::new(1)),
        })
    }
}

#[cfg(test)]
impl Config {
    /// Test seam: a configuration with both a `MainOptions` table and a
    /// `column_tabs` table, which the tuple constructor above cannot express.
    pub(crate) fn from_options_and_column_tabs(
        options: MainOptions,
        column_tabs: column_tabs::ColumnTabsPreferences,
    ) -> Self {
        Self {
            inner: Arc::new(ArcSwap::from_pointee(InnerConfig {
                options,
                column_tabs,
                ..Default::default()
            })),
            revision: Arc::new(AtomicU64::new(1)),
        }
    }
}

impl From<(MainOptions, Vec<WindowParams>)> for Config {
    fn from((options, params): (MainOptions, Vec<WindowParams>)) -> Self {
        Self {
            inner: Arc::new(ArcSwap::from_pointee(InnerConfig {
                options,
                windows: params
                    .into_iter()
                    .enumerate()
                    .map(|(nr, param)| Some((format!("param{nr:020}"), param)))
                    .collect(),
                ..Default::default()
            })),
            revision: Arc::new(AtomicU64::new(1)),
        }
    }
}

/// Configuration published atomically to the ECS and input handler.
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
struct InnerConfig {
    // Defaulted so a config may omit these; otherwise serde requires them.
    #[serde(default)]
    options: MainOptions,
    #[serde(default)]
    bar: crate::bar::BarPreferences,
    #[serde(default)]
    column_tabs: column_tabs::ColumnTabsPreferences,
    windows: Option<HashMap<String, WindowParams>>,
    swipe: Option<swipe::SwipeOptions>,
    padding: Option<padding::PaddingOptions>,
}

/// Options that were removed, and the key that replaced them.
///
/// These are rejected by name at load time instead of being ignored: a silently
/// dropped key would leave an operator believing a removed mode still applies.
#[cfg(feature = "lua")]
const REMOVED_OPTIONS: &[(&str, &str)] = &[
    (
        "tabs_runtime",
        "use options.column_default_mode = \"auto\" | \"stack\" | \"tabs\"",
    ),
    (
        "deck_runtime",
        "use options.column_default_mode = \"auto\" | \"stack\" | \"tabs\"",
    ),
    ("preset_column_widths", "use options.window_width_presets"),
    (
        "window_resize_cycle",
        "grow/shrink no longer wrap and use options.window_resize_step; use `window width cycle` for presets",
    ),
    (
        "floating_window_resize_step",
        "use options.window_resize_step for both floating axes",
    ),
];

/// The error text for one removed option.
#[cfg(feature = "lua")]
#[must_use]
fn removed_option_error(removed: &str, replacement: &str) -> String {
    format!("spool.setup: options.{removed} has been removed; {replacement}")
}

/// `MainOptions` represents the primary configuration options for the window manager.
/// These options control various behaviors such as mouse focus, gesture recognition, and window animation.
#[derive(Deserialize, Clone, Debug)]
pub struct MainOptions {
    /// Enables or disables focus follows mouse behavior.
    pub focus_follows_mouse: Option<bool>,
    /// Enables or disables mouse follows focus behavior.
    pub mouse_follows_focus: Option<bool>,
    /// Warps the mouse to the closest screen when at the edge.
    pub horizontal_mouse_warp: Option<i16>,
    /// Vertical pixel offset applied to the warp landing position, signed by
    /// warp direction. Use to compensate for physical desk arrangement
    /// differing from the macOS arrangement (e.g. portrait monitor sitting
    /// higher or lower than the laptop). When warping downward (target below
    /// source) the offset is added; when warping upward, subtracted.
    pub horizontal_mouse_warp_offset: Option<i32>,
    /// Width presets, as viewport-ratio points, used by `window width cycle`.
    /// The first preset is the non-cycling shrink floor for a tiled column;
    /// floating resize uses native limits and a 100 px policy floor. The
    /// list must be finite, positive, and strictly increasing.
    #[serde(default = "default_window_width_presets")]
    pub window_width_presets: Vec<f64>,
    /// The animation speed for window movements in pixels per second.
    pub animation_speed: Option<f64>,
    /// Where a user-initiated focus change places the focused window.
    pub position_mode: Option<PositionMode>,
    /// Full inventory sweeps on the one-second heartbeat and mouse-up, on by
    /// default. Disabling preserves frame/focus heartbeats, structural event
    /// sweeps (Space/display changes, wake and Mission Control exit), scoped
    /// notifications, suspension confirmations and explicit reconcile requests.
    pub automatic_reconcile: Option<bool>,
    /// Height of off-screen window slivers as a ratio (0.0–1.0) of the display height.
    /// Lower values hide the window's corner radius at screen edges.
    /// Default: 1.0 (full height).
    pub sliver_height: Option<f64>,
    /// Width of off-screen window slivers in pixels.
    /// Default: 5 pixels.
    pub sliver_width: Option<u16>,
    /// Legacy top-level padding (deprecated; use `[padding]`).
    pub padding_top: Option<u16>,
    pub padding_bottom: Option<u16>,
    pub padding_left: Option<u16>,
    pub padding_right: Option<u16>,
    /// Legacy top-level swipe options (deprecated; use `[swipe]`).
    pub swipe_gesture_fingers: Option<usize>,
    pub swipe_gesture_direction: Option<SwipeGestureDirection>,

    pub swipe_sensitivity: Option<f64>,
    pub swipe_deceleration: Option<f64>,
    /// The modifier key used for mouse-based window resizing.
    #[serde(default, deserialize_with = "deserialize_modifier")]
    pub mouse_resize_modifier: Option<Modifiers>,
    /// Override the system menubar height (in pixels).
    /// When set, this value is used instead of the height reported by macOS.
    pub menubar_height: Option<u16>,

    /// One grow/shrink step as a fraction of the viewport's measured axis.
    /// Default: 0.10.
    pub window_resize_step: Option<f64>,

    /// Pixel distance used by `window move <direction>` for floating windows.
    pub floating_window_move_step: Option<i32>,

    /// Opts into private Space control when the running macOS exposes
    /// the required bridged operation. Never disables SIP or injects Dock.
    pub experimental_space_control: Option<bool>,

    /// Use the native Mission Control animation when switching Spaces.
    /// Default: true.
    pub space_switch_animation: Option<bool>,

    /// Whether a stack starts in equal-height mode when an item enters it.
    /// Default: true. A manual height edit switches that column to custom mode.
    pub stack_balance_on_enter: Option<bool>,

    /// Default raw scroll delta needed to advance one Tabs item. Commands may
    /// override this per invocation. Default: 1.0.
    pub tabs_scroll_threshold: Option<f64>,

    /// The mode a column starts in when it carries no override of its own.
    /// Default: `auto`.
    ///
    /// `auto` derives each column's mode from its content: Stack while the
    /// content fits the viewport, Tabs once it overflows. `stack` and `tabs`
    /// pin every new column to that mode instead. A column mode set through
    /// `spool space layout column-mode` is an override and always wins.
    pub column_default_mode: Option<ColumnDefaultMode>,
}

impl Default for MainOptions {
    fn default() -> Self {
        Self {
            focus_follows_mouse: None,
            mouse_follows_focus: None,
            horizontal_mouse_warp: None,
            horizontal_mouse_warp_offset: None,
            window_width_presets: default_window_width_presets(),
            animation_speed: None,
            position_mode: None,
            sliver_height: None,
            sliver_width: None,
            padding_top: None,
            padding_bottom: None,
            padding_left: None,
            padding_right: None,
            swipe_gesture_fingers: None,
            swipe_gesture_direction: None,
            swipe_sensitivity: None,
            swipe_deceleration: None,
            mouse_resize_modifier: None,
            menubar_height: None,
            window_resize_step: None,
            floating_window_move_step: None,
            experimental_space_control: None,
            space_switch_animation: None,
            automatic_reconcile: None,
            stack_balance_on_enter: None,
            tabs_scroll_threshold: None,
            column_default_mode: None,
        }
    }
}

/// The width ratio a column falls back to when no rule supplies one.
///
/// It is the first entry of [`default_window_width_presets`]. Configuration
/// validation rejects an explicitly empty preset list.
const DEFAULT_COLUMN_WIDTH: f64 = 0.25;

/// Default grow/shrink step in viewport-ratio points.
const DEFAULT_WINDOW_RESIZE_STEP: f64 = 0.10;

/// Returns the default ordered width presets.
pub fn default_window_width_presets() -> Vec<f64> {
    vec![
        DEFAULT_COLUMN_WIDTH,
        0.33333,
        0.50,
        0.66667,
        0.75,
        1.0,
        1.5,
        2.0,
    ]
}

/// `WindowParams` defines rules and properties for specific windows based on their title or bundle ID.
/// These parameters can override default window management behavior, such as forcing a window to float or fixing its width.
#[derive(Clone, Debug, Deserialize)]
pub struct WindowParams {
    /// A regular expression to match against the window's title.
    #[serde(default, deserialize_with = "deserialize_title")]
    title: Option<Regex>,
    /// An optional bundle identifier to match against the application's bundle ID.
    bundle_id: Option<String>,
    role: Option<String>,
    subrole: Option<String>,
    #[serde(default)]
    priority: i32,
    /// If `true`, the tracked window starts floating instead of tiled.
    pub floating: Option<bool>,
    /// Explicit admission override. False excludes; true permits nonstandard
    /// independent windows, but cannot turn a menu/control/child into a window.
    pub track: Option<bool>,
    pub vertical_padding: Option<i32>,
    pub horizontal_padding: Option<i32>,
    pub dont_focus: Option<bool>,
    /// An optional positive initial width ratio relative to the display width.
    /// Values above 1.0 create an oversized, horizontally scrollable window.
    /// Overrides the default column width when the window is first tiled.
    pub width: Option<f64>,
    /// Grid placement for floating windows: "cols:rows:x:y:w:h".
    /// Divides the display into a grid and positions the window at the given cell/span.
    pub grid: Option<String>,
    /// Keyboard shortcuts that should be passed through to this app instead of
    /// being intercepted by spool. Uses the same plus-separated format as
    /// `spool.bind` (e.g. `"ctrl+alt+h"`).
    #[serde(default)]
    #[cfg_attr(not(feature = "lua"), allow(dead_code))]
    bindings_passthrough: Vec<String>,
    /// Resolved `(keycode, modifiers)` pairs from `bindings_passthrough`.
    #[serde(skip)]
    parsed_passthrough: Vec<(u8, Modifiers)>,
}

impl WindowParams {
    #![allow(unused)]
    pub fn new(title: &str, bundle_id: Option<String>) -> Self {
        Self {
            title: Some(Regex::new(title).unwrap()),
            bundle_id,
            role: None,
            subrole: None,
            priority: 0,
            floating: None,
            track: None,
            vertical_padding: None,
            horizontal_padding: None,
            dont_focus: None,
            width: None,
            grid: None,
            bindings_passthrough: Vec::new(),
            parsed_passthrough: Vec::new(),
        }
    }

    /// Returns the resolved passthrough keybindings for this window rule.
    pub fn passthrough_keys(&self) -> &[(u8, Modifiers)] {
        &self.parsed_passthrough
    }

    /// Parses six finite grid fields into `(x_ratio, y_ratio, w_ratio, h_ratio)`.
    pub fn grid_ratios(&self) -> Option<(f64, f64, f64, f64)> {
        let grid = self.grid.as_ref()?;
        let parts: Vec<f64> = grid
            .split(':')
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        let parts: [f64; 6] = parts.try_into().ok()?;
        if !parts.iter().all(|part| part.is_finite()) {
            return None;
        }
        let [cols, rows, x, y, width, height] = parts;
        if cols <= 0.0 || rows <= 0.0 {
            return None;
        }
        let ratios = [x / cols, y / rows, width / cols, height / rows];
        ratios
            .iter()
            .all(|ratio| ratio.is_finite())
            .then_some((ratios[0], ratios[1], ratios[2], ratios[3]))
    }
}

/// Deserializes a regular expression from a string for window titles.
fn deserialize_title<'de, D>(deserializer: D) -> std::result::Result<Option<Regex>, D::Error>
where
    D: Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    Regex::new(&s).map(Some).map_err(de::Error::custom)
}

#[derive(Default)]
pub(crate) struct MatchedWindowRules {
    pub(crate) params: Vec<WindowParams>,
    pub(crate) pending: bool,
    /// The force-track decision from the same ordered match: the highest-priority
    /// matched rule that stated a `track` value wins. `None` means no matched rule
    /// stated one (unknown-metadata rules only defer, they never decide).
    pub(crate) track: Option<bool>,
    /// Whether the rule that decided [`Self::track`] stated an explicit
    /// `bundle_id` constraint. Process-level force-track requires it, so a
    /// catch-all `track = true` cannot widen observation for every process.
    pub(crate) track_bundle_constrained: bool,
}

#[cfg(test)]
mod window_rule_tests {
    use super::*;

    #[test]
    fn window_rules_resolve_fields_by_priority_then_name() {
        let config = Config::try_from(
            r#"{"windows": {
            "z_default": {"floating": true, "track": true, "width": 0.4, "priority": -100},
            "b_tie": {"title": ".*", "floating": true, "priority": 10},
            "a_override": {"bundle_id": "test", "floating": false, "track": false, "priority": 10}
        }}"#,
        )
        .unwrap();
        for _ in 0..20 {
            let matched = config.match_window_rules(Some("Settings"), Some("test"), None, None);
            assert!(!matched.pending);
            assert_eq!(matched.params.iter().find_map(|p| p.floating), Some(false));
            assert_eq!(matched.params.iter().find_map(|p| p.track), Some(false));
            assert!(
                matched
                    .params
                    .iter()
                    .find_map(|p| p.width)
                    .is_some_and(|width| (width - 0.4).abs() < f64::EPSILON)
            );
        }
    }

    #[test]
    fn window_rules_match_roles_without_requiring_a_title() {
        let config = Config::try_from(
            r#"{"windows": {
            "dialog": {"role": "AXWindow", "subrole": "AXDialog", "floating": true},
            "other_app": {"title": ".*", "bundle_id": "other", "track": false}
        }}"#,
        )
        .unwrap();
        let matched =
            config.match_window_rules(None, Some("test"), Some("AXWindow"), Some("AXDialog"));
        assert!(
            !matched.pending,
            "a definite bundle mismatch must beat an unknown title"
        );
        assert_eq!(matched.params.len(), 1);
        assert_eq!(matched.params[0].floating, Some(true));
    }

    #[test]
    fn window_rules_do_not_turn_failed_reads_into_empty_strings() {
        let config = Config::try_from(
            r#"{"windows": {
            "untitled": {"title": "^$", "floating": true}
        }}"#,
        )
        .unwrap();
        let unknown = config.match_window_rules(None, None, None, None);
        assert!(unknown.pending);
        assert!(unknown.params.is_empty());
        let empty = config.match_window_rules(Some(""), None, None, None);
        assert!(!empty.pending);
        assert_eq!(empty.params.len(), 1);
    }

    /// The force-track decision comes from the same match as everything else, so
    /// a rule that names a title or a role can request it. The old
    /// `should_force_track_process` matched `bundle_id` alone and could not see
    /// either rule.
    #[test]
    fn window_rules_resolve_track_from_title_and_role_matches() {
        let config = Config::try_from(
            r#"{"windows": {
            "by_title": {"title": "^Terminal$", "track": true},
            "by_role": {"role": "AXDialog", "track": true}
        }}"#,
        )
        .unwrap();

        let by_title = config.match_window_rules(
            Some("Terminal"),
            Some("test"),
            Some("AXWindow"),
            Some("AXStandardWindow"),
        );
        assert!(!by_title.pending);
        assert_eq!(by_title.track, Some(true));

        let by_role = config.match_window_rules(
            Some("Untitled"),
            Some("test"),
            Some("AXDialog"),
            Some("AXStandardWindow"),
        );
        assert!(!by_role.pending);
        assert_eq!(by_role.track, Some(true));
    }

    /// Force-track follows the ordered match like every other field: a
    /// higher-priority `track=false` wins over a lower-priority `track=true`.
    /// The old process check used `any`, so it would have force-tracked anyway.
    #[test]
    fn window_rules_resolve_track_by_priority() {
        let config = Config::try_from(
            r#"{"windows": {
            "allow": {"bundle_id": "test", "track": true, "priority": 5},
            "deny": {"bundle_id": "test", "track": false, "priority": 10}
        }}"#,
        )
        .unwrap();
        let matched = config.match_window_rules(None, Some("test"), None, None);
        assert!(!matched.pending);
        assert_eq!(matched.track, Some(false));
    }

    /// A rule that only constrains unknown window metadata defers and does not
    /// decide force-track: the process path has no title to offer.
    #[test]
    fn window_rules_deferring_rule_does_not_decide_track() {
        let config = Config::try_from(
            r#"{"windows": {
            "by_title": {"bundle_id": "test", "title": "Never Read", "track": true}
        }}"#,
        )
        .unwrap();
        let matched = config.match_window_rules(None, Some("test"), None, None);
        assert!(matched.pending);
        assert_eq!(matched.track, None);
    }

    /// Process-level force-track needs the deciding rule to name the bundle
    /// explicitly; that is the documented way to widen process observation.
    #[test]
    fn force_track_process_requires_an_explicit_bundle_rule() {
        let config = Config::try_from(
            r#"{"windows": {
            "track_app": {"bundle_id": "test", "track": true}
        }}"#,
        )
        .unwrap();
        assert!(config.should_force_track_bundle(Some("test")));
        assert!(!config.should_force_track_bundle(Some("other")));
    }

    /// A catch-all `track = true` (no bundle predicate) applies to windows, not
    /// to a process. Widening it to every process is the behavior this guards
    /// against, so this test must fail if the decision drops the bundle check.
    #[test]
    fn force_track_process_ignores_catch_all_track_rules() {
        let config = Config::try_from(
            r#"{"windows": {
            "catch_all": {"track": true}
        }}"#,
        )
        .unwrap();
        assert!(!config.should_force_track_bundle(Some("test")));
        assert!(!config.should_force_track_bundle(Some("anything")));
    }

    /// A rule that names a different bundle cannot force-track this process,
    /// even though the process path only asks about `test`.
    #[test]
    fn force_track_process_ignores_other_bundles() {
        let config = Config::try_from(
            r#"{"windows": {
            "track_other": {"bundle_id": "other", "track": true}
        }}"#,
        )
        .unwrap();
        assert!(!config.should_force_track_bundle(Some("test")));
        assert!(config.should_force_track_bundle(Some("other")));
    }

    /// Force-track follows the ordered match: a higher-priority `track = false`
    /// beats a lower-priority `track = true`, and a higher-priority catch-all
    /// `track = true` is still not an explicit bundle rule.
    #[test]
    fn force_track_process_lets_priority_decide() {
        let config = Config::try_from(
            r#"{"windows": {
            "allow": {"bundle_id": "test", "track": true, "priority": 5},
            "deny": {"bundle_id": "test", "track": false, "priority": 10}
        }}"#,
        )
        .unwrap();
        assert!(!config.should_force_track_bundle(Some("test")));

        let catch_all_wins = Config::try_from(
            r#"{"windows": {
            "catch_all": {"track": true, "priority": 10},
            "track_app": {"bundle_id": "test", "track": true, "priority": 5}
        }}"#,
        )
        .unwrap();
        assert!(!catch_all_wins.should_force_track_bundle(Some("test")));
    }

    /// A process without a bundle never force-tracks.
    #[test]
    fn force_track_process_without_bundle_is_false() {
        let config = Config::try_from(
            r#"{"windows": {
            "track_app": {"bundle_id": "test", "track": true}
        }}"#,
        )
        .unwrap();
        assert!(!config.should_force_track_bundle(None));
    }

    #[test]
    fn window_rules_absent_bundle_does_not_defer_unrelated_preferences() {
        let config = Config::try_from(
            r#"{"windows": {
            "settings": {"bundle_id": "com.apple.systempreferences", "floating": true}
        }}"#,
        )
        .unwrap();
        let matched = config.match_window_rules(
            Some("Untitled"),
            Some(""),
            Some("AXWindow"),
            Some("AXStandardWindow"),
        );
        assert!(!matched.pending);
        assert!(matched.params.is_empty());
    }

    #[cfg(feature = "lua")]
    #[test]
    fn window_rules_shipped_preferences_are_editable_lua_not_core_defaults() {
        let lua = mlua::Lua::new();
        let source = format!(
            "local config; spool = {{setup = function(c) config = c end}}; {}\nreturn config",
            include_str!("../config/default.lua")
        );
        let value = lua.load(source).eval().unwrap();
        let shipped = config_from_lua(&lua, value).unwrap();
        let rules = shipped.match_window_rules(
            None,
            Some("com.apple.systempreferences"),
            Some("AXWindow"),
            Some("AXStandardWindow"),
        );
        assert!(!rules.pending);
        assert_eq!(rules.params.iter().find_map(|p| p.floating), Some(true));
        assert!(
            Config::default()
                .match_window_rules(
                    None,
                    Some("com.apple.systempreferences"),
                    Some("AXWindow"),
                    Some("AXStandardWindow")
                )
                .params
                .is_empty()
        );
    }
}

fn deserialize_modifier<'de, D>(deserializer: D) -> std::result::Result<Option<Modifiers>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(s) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    parse_modifiers(&s)
        .map(Some)
        .map_err(|e: Error| serde::de::Error::custom(e.to_string()))
}

/// Rejects a load that still names a removed option.
///
/// `MainOptions` ignores unknown keys, so a removed key would otherwise be
/// dropped without a word. The check reads the table before deserialization so
/// the operator sees which key is gone and which key replaced it.
///
/// # Errors
///
/// Returns the [`removed_option_error`] text for the first removed key present.
#[cfg(feature = "lua")]
fn reject_removed_options(value: &mlua::Value) -> mlua::Result<()> {
    let mlua::Value::Table(table) = value else {
        return Ok(());
    };
    let Ok(mlua::Value::Table(options)) = table.raw_get::<mlua::Value>("options") else {
        return Ok(());
    };
    for (removed, replacement) in REMOVED_OPTIONS {
        if options.contains_key(*removed).unwrap_or(false) {
            return Err(mlua::Error::RuntimeError(removed_option_error(
                removed,
                replacement,
            )));
        }
    }
    Ok(())
}

/// Builds a [`Config`] from the Lua table passed to `spool.setup{...}`,
/// Keybindings are registered separately through `spool.bind`.
///
/// # Errors
///
/// Returns an error if `value` is not a table, fails to deserialize, or contains
/// a non-finite numeric setting.
#[cfg(feature = "lua")]
pub(crate) fn config_from_lua(lua: &mlua::Lua, value: mlua::Value) -> mlua::Result<Config> {
    use mlua::LuaSerdeExt;

    if !value.is_table() {
        return Err(mlua::Error::RuntimeError(
            "spool.setup: expected a table".to_string(),
        ));
    }

    reject_removed_options(&value)?;

    let mut inner: InnerConfig = lua
        .from_value(value)
        .map_err(|err| mlua::Error::RuntimeError(format!("spool.setup: {err}")))?;
    inner.validate().map_err(mlua::Error::RuntimeError)?;

    // Resolve window passthrough chords into keycodes. `parsed_passthrough` is `#[serde(skip)]`, so it starts empty.
    let needs_keys = inner.windows.as_ref().is_some_and(|windows| {
        windows
            .values()
            .any(|params| !params.bindings_passthrough.is_empty())
    });
    if needs_keys {
        // The primed keymap, not a fresh one: this runs on the Lua worker, and
        // generating it goes through Carbon/TIS. See [`prime_virtual_keymap`].
        let virtual_keys = virtual_keymap();
        if let Some(windows) = &mut inner.windows {
            for params in windows.values_mut() {
                for chord in &params.bindings_passthrough {
                    match resolve_keybinding_str(chord, virtual_keys) {
                        Ok(pair) => params.parsed_passthrough.push(pair),
                        Err(err) => error!("spool.setup passthrough: {err}"),
                    }
                }
            }
        }
    }

    Ok(Config {
        inner: Arc::new(ArcSwap::from_pointee(inner)),
        revision: Arc::new(AtomicU64::new(1)),
    })
}

/// Stable names for a configuration generation record.
///
/// Configuration that changes without a record is indistinguishable from
/// configuration that never loaded, so each generation is named. The names live
/// beside the counter they name, so a reader filters on a constant rather than
/// on message text.
pub(crate) mod name {
    pub(crate) const LOADED: &str = "spool.config.loaded";
    pub(crate) const RELOADED: &str = "spool.config.reloaded";
}

/// Records which generation of the configuration this handle is publishing.
///
/// `source` says where the generation came from, so a record from the first
/// install is distinguishable from a later reload without reading the script.
/// The revision is the handle's own counter, which every clone of that handle
/// shares, so any reader that observed the swap reports the same generation.
pub(crate) fn record_revision(config: &Config, source: &str, reloaded: bool) {
    let revision = config.revision();
    if reloaded {
        info!(name: name::RELOADED, revision, source, "config reloaded");
    } else {
        info!(name: name::LOADED, revision, source, "config loaded");
    }
}

/// Resolves a keybinding chord string like `"ctrl+alt+h"` into a `(keycode, Modifiers)`
/// pair, generating the layout-aware virtual keymap on demand.
///
/// This is the entry point used by the Lua runtime's `spool.bind`, so scripted
/// keybinds use the same chord syntax as window passthrough rules.
#[cfg(feature = "lua")]
pub(crate) fn resolve_chord(input: &str) -> Result<(u8, Modifiers)> {
    // Fast path: avoids the virtual keymap for common chords, keeping this
    // testable headlessly.
    if let Ok(resolved) = resolve_keybinding_str(input, &[]) {
        return Ok(resolved);
    }
    resolve_keybinding_str(input, virtual_keymap())
}

/// The layout-aware virtual keymap, computed once.
///
/// `generate_virtual_keymap` goes through Carbon/TIS, which is main-thread/
/// GUI-session sensitive, but `spool.bind` runs on the Lua worker thread. So
/// the daemon primes this from the main thread at startup; the worker only
/// ever reads what was left behind.
#[cfg(feature = "lua")]
static VIRTUAL_KEYMAP: std::sync::OnceLock<Vec<(String, u8)>> = std::sync::OnceLock::new();

/// Computes the virtual keymap now, on the calling thread. Call once from the
/// main thread before anything can reach [`resolve_chord`].
#[cfg(feature = "lua")]
pub(crate) fn prime_virtual_keymap() {
    let _ = VIRTUAL_KEYMAP.set(generate_virtual_keymap());
}

/// The primed keymap. Falls back to computing it in place if priming never
/// happened (harmless in unit tests, rare elsewhere).
#[cfg(feature = "lua")]
fn virtual_keymap() -> &'static [(String, u8)] {
    VIRTUAL_KEYMAP.get_or_init(generate_virtual_keymap)
}

/// What a chord binds: a physical key, or a scroll direction.
///
/// A scroll direction is not a keycode, so it cannot live in the keycode table.
/// The chord spelling is identical (`alt+scrollup`), which is what lets one
/// `spool.bind` surface carry both kinds (ADR 0058).
#[cfg(feature = "lua")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ChordTrigger {
    Key {
        code: u8,
        modifiers: Modifiers,
    },
    Scroll {
        trigger: crate::platform::ScrollTrigger,
        modifiers: Modifiers,
    },
}

/// Resolves a chord into the trigger it names.
#[cfg(feature = "lua")]
pub(crate) fn resolve_trigger(input: &str) -> Result<ChordTrigger> {
    let (key, modifiers) = parse_chord_parts(input)?;
    if let Some(trigger) = crate::platform::ScrollTrigger::from_trigger(key) {
        return Ok(ChordTrigger::Scroll { trigger, modifiers });
    }
    let (code, modifiers) = resolve_chord(input)?;
    Ok(ChordTrigger::Key { code, modifiers })
}

/// Resolves a keybinding string like `"ctrl+alt+h"` into a `(keycode, Modifiers)` pair.
#[cfg(feature = "lua")]
fn resolve_keybinding_str(input: &str, virtual_keys: &[(String, u8)]) -> Result<(u8, Modifiers)> {
    let (key, modifiers) = parse_chord_parts(input)?;

    let code = keycode_for_key_name(key, virtual_keys).ok_or_else(|| {
        Error::InvalidConfig(format!("Unknown key '{key}' in keybinding: {input:?}"))
    })?;

    Ok((code, modifiers))
}

/// Splits a chord whose last token is the physical key and whose preceding
/// tokens are modifiers. The single `+` separator keeps chord spelling
/// identical: `alt+shift+minus`.
#[cfg(feature = "lua")]
fn parse_chord_parts(input: &str) -> Result<(&str, Modifiers)> {
    if input.contains('-') {
        return Err(Error::InvalidConfig(format!(
            "Invalid keybinding {input:?}: use '+' between modifiers and the key"
        )));
    }

    let mut parts = input.split('+').map(str::trim).collect::<Vec<_>>();
    if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
        return Err(Error::InvalidConfig(format!(
            "Invalid keybinding: {input:?}"
        )));
    }

    let key = parts
        .pop()
        .ok_or_else(|| Error::InvalidConfig("Empty keybinding string".to_string()))?;
    let modifiers = if parts.is_empty() {
        Modifiers::empty()
    } else {
        parse_modifiers(&parts.join("+"))?
    };
    Ok((key, modifiers))
}

#[cfg(feature = "lua")]
fn keycode_for_key_name(key: &str, virtual_keys: &[(String, u8)]) -> Option<u8> {
    virtual_keys
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, c)| *c)
        .or_else(|| virtual_keycode().find(|(k, _)| *k == key).map(|(_, c)| *c))
        .or_else(|| literal_keycode().find(|(k, _)| *k == key).map(|(_, c)| *c))
}

/// Parses a string containing modifier names (e.g., "alt", "shift", "cmd", "ctrl") separated by "+", and returns their combined bitmask.
///
/// # Arguments
///
/// * `input` - The string containing modifier names (e.g., "ctrl+alt").
///
/// # Returns
///
/// `Ok(Modifiers)` with the combined modifier bitmask if parsing is successful, otherwise `Err(String)` with an error message for an invalid modifier.
fn parse_modifiers(input: &str) -> Result<Modifiers> {
    let mut out = Modifiers::empty();

    let modifiers = input.split('+').map(str::trim).collect::<Vec<_>>();
    for modifier in &modifiers {
        out |= match *modifier {
            "alt" => Modifiers::ALT,
            "lalt" => Modifiers::LALT,
            "ralt" => Modifiers::RALT,
            "shift" => Modifiers::SHIFT,
            "lshift" => Modifiers::LSHIFT,
            "rshift" => Modifiers::RSHIFT,
            "cmd" => Modifiers::CMD,
            "lcmd" => Modifiers::LCMD,
            "rcmd" => Modifiers::RCMD,
            "ctrl" => Modifiers::CTRL,
            "lctrl" => Modifiers::LCTRL,
            "rctrl" => Modifiers::RCTRL,
            "fn" => Modifiers::FN,
            _ => {
                return Err(Error::InvalidConfig(format!(
                    "{}: Invalid modifier: {modifier}",
                    function_name!()
                )));
            }
        }
    }
    Ok(out)
}

#[cfg(feature = "lua")]
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    /// Returns a reference to the currently selected keyboard layout input source that is ASCII-capable.
    ///
    /// # Returns
    ///
    /// A raw pointer to the `TISInputSourceRef` (a `c_void` pointer) if successful, otherwise `null_mut()`.
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *mut c_void;

    /// Retrieves a specified property of an input source.
    ///
    /// # Arguments
    ///
    /// * `keyboard` - The raw pointer to the `TISInputSourceRef`.
    /// * `property` - The `CFStringRef` representing the property to retrieve (e.g., `kTISPropertyUnicodeKeyLayoutData`).
    ///
    /// # Returns
    ///
    /// A raw pointer to `CFData` containing the property value.
    fn TISGetInputSourceProperty(keyboard: *const c_void, property: CFStringRef) -> *mut CFData;

    /// Translates a virtual key code to a Unicode string according to the specified keyboard layout.
    ///
    /// # Arguments
    ///
    /// * `keyLayoutPtr` - A pointer to the keyboard layout data.
    /// * `virtualKeyCode` - The virtual key code to translate.
    /// * `keyAction` - The key action (e.g., `UCKeyAction::Down`).
    /// * `modifierKeyState` - The state of the modifier keys (e.g., `kUCKeyModifierAlphaLockBit`).
    /// * `keyboardType` - The type of keyboard, typically obtained from `LMGetKbdType()`.
    /// * `keyTranslateOptions` - Options for the translation process.
    /// * `deadKeyState` - A mutable reference to a `u32` representing the dead key state.
    /// * `maxStringLength` - The maximum length of the output Unicode string buffer.
    /// * `actualStringLength` - A mutable reference to an `isize` to store the actual length of the output Unicode string.
    /// * `unicodeString` - A mutable pointer to the buffer to store the resulting Unicode string.
    ///
    /// # Returns
    ///
    /// An `OSStatus` indicating success or failure.
    fn UCKeyTranslate(
        keyLayoutPtr: *mut u8,
        virtualKeyCode: u16,
        keyAction: u16,
        modifierKeyState: u32,
        keyboardType: u32,
        keyTranslateOptions: u32,
        deadKeyState: &mut u32,
        maxStringLength: usize,
        actualStringLength: &mut isize,
        unicodeString: *mut u16,
    ) -> OSStatus;

    /// Returns the keyboard type for the system.
    ///
    /// # Returns
    ///
    /// A `u8` representing the keyboard type.
    fn LMGetKbdType() -> u8;

    /// A constant `CFStringRef` representing the property key for Unicode keyboard layout data.
    static kTISPropertyUnicodeKeyLayoutData: CFStringRef;

}

/// Returns an iterator over static tuples of virtual key names and their corresponding keycodes.
/// These keycodes identify physical keys on an ANSI-standard US keyboard layout.
///
/// # Returns
///
/// An iterator yielding references to `(&'static str, u8)` tuples.
#[cfg(feature = "lua")]
fn virtual_keycode() -> impl Iterator<Item = &'static (&'static str, u8)> {
    /*
     *  Summary:
     *    Virtual keycodes
     *
     *  Discussion:
     *    These constants are the virtual keycodes defined originally in
     *    Inside Mac Volume V, pg. V-191. They identify physical keys on a
     *    keyboard. Those constants with "ANSI" in the name are labeled
     *    according to the key position on an ANSI-standard US keyboard.
     *    For example, kVK_ANSI_A indicates the virtual keycode for the key
     *    with the letter 'A' in the US keyboard layout. Other keyboard
     *    layouts may have the 'A' key label on a different physical key;
     *    in this case, pressing 'A' will generate a different virtual
     *    keycode.
     */
    static VIRTUAL_KEYCODE: LazyLock<Vec<(&'static str, u8)>> = LazyLock::new(|| {
        vec![
            ("a", 0x00),
            ("s", 0x01),
            ("d", 0x02),
            ("f", 0x03),
            ("h", 0x04),
            ("g", 0x05),
            ("z", 0x06),
            ("x", 0x07),
            ("c", 0x08),
            ("v", 0x09),
            ("section", 0x0a), // iso keyboards only.
            ("b", 0x0b),
            ("q", 0x0c),
            ("w", 0x0d),
            ("e", 0x0e),
            ("r", 0x0f),
            ("y", 0x10),
            ("t", 0x11),
            ("1", 0x12),
            ("2", 0x13),
            ("3", 0x14),
            ("4", 0x15),
            ("6", 0x16),
            ("5", 0x17),
            ("equal", 0x18),
            ("9", 0x19),
            ("7", 0x1a),
            ("minus", 0x1b),
            ("8", 0x1c),
            ("0", 0x1d),
            ("rightbracket", 0x1e),
            ("o", 0x1f),
            ("u", 0x20),
            ("leftbracket", 0x21),
            ("i", 0x22),
            ("p", 0x23),
            ("l", 0x25),
            ("j", 0x26),
            ("quote", 0x27),
            ("k", 0x28),
            ("semicolon", 0x29),
            ("backslash", 0x2a),
            ("comma", 0x2b),
            ("slash", 0x2c),
            ("n", 0x2d),
            ("m", 0x2e),
            ("period", 0x2f),
            ("grave", 0x32),
            ("keypaddecimal", 0x41),
            ("keypadmultiply", 0x43),
            ("keypadplus", 0x45),
            ("keypadclear", 0x47),
            ("keypaddivide", 0x4b),
            ("keypadenter", 0x4c),
            ("keypadminus", 0x4e),
            ("keypadequals", 0x51),
            ("keypad0", 0x52),
            ("keypad1", 0x53),
            ("keypad2", 0x54),
            ("keypad3", 0x55),
            ("keypad4", 0x56),
            ("keypad5", 0x57),
            ("keypad6", 0x58),
            ("keypad7", 0x59),
            ("keypad8", 0x5b),
            ("keypad9", 0x5c),
        ]
    });
    VIRTUAL_KEYCODE.iter()
}

/// Returns an iterator over static tuples of literal key names and their corresponding keycodes.
/// These keycodes are for keys that are independent of the keyboard layout (e.g., Return, Tab, Space).
///
/// # Returns
///
/// An iterator yielding references to `(&'static str, u8)` tuples.
#[cfg(feature = "lua")]
fn literal_keycode() -> impl Iterator<Item = &'static (&'static str, u8)> {
    /* keycodes for keys that are independent of keyboard layout*/
    static LITERAL_KEYCODE: LazyLock<Vec<(&'static str, u8)>> = LazyLock::new(|| {
        vec![
            ("return", 0x24),
            ("tab", 0x30),
            ("space", 0x31),
            ("delete", 0x33),
            ("escape", 0x35),
            ("command", 0x37),
            ("shift", 0x38),
            ("capslock", 0x39),
            ("option", 0x3a),
            ("control", 0x3b),
            ("rightcommand", 0x36),
            ("rightshift", 0x3c),
            ("rightoption", 0x3d),
            ("rightcontrol", 0x3e),
            ("function", 0x3f),
            ("f17", 0x40),
            ("volumeup", 0x48),
            ("volumedown", 0x49),
            ("mute", 0x4a),
            ("f18", 0x4f),
            ("f19", 0x50),
            ("f20", 0x5a),
            ("f5", 0x60),
            ("f6", 0x61),
            ("f7", 0x62),
            ("f3", 0x63),
            ("f8", 0x64),
            ("f9", 0x65),
            ("f11", 0x67),
            ("f13", 0x69),
            ("f16", 0x6a),
            ("f14", 0x6b),
            ("f10", 0x6d),
            ("contextualmenu", 0x6e),
            ("f12", 0x6f),
            ("f15", 0x71),
            ("help", 0x72),
            ("home", 0x73),
            ("pageup", 0x74),
            ("forwarddelete", 0x75),
            ("f4", 0x76),
            ("end", 0x77),
            ("f2", 0x78),
            ("pagedown", 0x79),
            ("f1", 0x7a),
            ("leftarrow", 0x7b),
            ("rightarrow", 0x7c),
            ("downarrow", 0x7d),
            ("uparrow", 0x7e),
        ]
    });
    LITERAL_KEYCODE.iter()
}

/// Represents the action of a key, used in `UCKeyTranslate`.
#[cfg(feature = "lua")]
enum UCKeyAction {
    /// The key is going down.
    Down = 0, // key is going down
              /*
              Up = 1,      // key is going up
              AutoKey = 2, // auto-key down
              Display = 3, // get information for key display (as in Key Caps)
              */
}

/// Generates a vector of (`key_name`, keycode) tuples for virtual keys based on the current ASCII-capable keyboard layout.
/// This involves using macOS Carbon API functions to translate virtual keycodes to Unicode characters.
///
/// # Returns
///
/// A `Vec<(String, u8)>` containing the translated key names and their keycodes. Returns an empty vector if an error occurs during keyboard layout fetching.
#[cfg(feature = "lua")]
fn generate_virtual_keymap() -> Vec<(String, u8)> {
    let keyboard = AXUIWrapper::from_retained(unsafe {
        TISCopyCurrentASCIICapableKeyboardLayoutInputSource()
    })
    .ok();
    let keyboard_layout = keyboard
        .and_then(|keyboard| {
            NonNull::new(unsafe {
                TISGetInputSourceProperty(
                    keyboard.as_ptr::<c_void>(),
                    kTISPropertyUnicodeKeyLayoutData,
                )
            })
        })
        .and_then(|uchr| NonNull::new(unsafe { CFData::byte_ptr(uchr.as_ref()).cast_mut() }));
    let Some(keyboard_layout) = keyboard_layout else {
        error!(
            "{}: problem fetching current virtual keyboard layout.",
            function_name!()
        );
        return vec![];
    };

    let mut state = 0u32;
    let mut chars = vec![0u16; 256];
    let mut got: isize = 0;
    virtual_keycode()
        .filter_map(|(_, keycode)| {
            unsafe {
                UCKeyTranslate(
                    keyboard_layout.as_ptr(),
                    (*keycode).into(),
                    UCKeyAction::Down as u16,
                    0,
                    LMGetKbdType().into(),
                    1,
                    &mut state,
                    chars.len(),
                    &mut got,
                    chars.as_mut_ptr(),
                )
            }
            .to_result(function_name!())
            .ok()
            .map(|()| {
                let name = unsafe { CFString::with_characters(None, chars.as_ptr(), got) }
                    .map(|chars| chars.to_string());
                name.zip(Some(*keycode))
            })
        })
        .flatten()
        .collect()
}

#[test]
fn test_parse_resize_commands() {
    assert!(matches!(
        parse_action(&["window", "width", "grow"]).unwrap(),
        Action::Window(Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow
        })
    ));
    assert!(matches!(
        parse_action(&["window", "width", "shrink"]).unwrap(),
        Action::Window(Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Shrink
        })
    ));
    assert!(matches!(
        parse_action(&["window", "width", "cycle"]).unwrap(),
        Action::Window(Operation::CycleWidth)
    ));
    assert!(matches!(
        parse_action(&["window", "grow", "height"]).unwrap(),
        Action::Window(Operation::Resize {
            axis: ResizeAxis::Height,
            direction: ResizeDirection::Grow
        })
    ));
    assert!(matches!(
        parse_action(&["window", "shrink", "height"]).unwrap(),
        Action::Window(Operation::Resize {
            axis: ResizeAxis::Height,
            direction: ResizeDirection::Shrink
        })
    ));
    assert!(parse_action(&["window", "resize"]).is_err());
    assert!(parse_action(&["window", "grow"]).is_err());
    assert!(parse_action(&["window", "shrink"]).is_err());
    assert!(parse_action(&["window", "grow", "width"]).is_err());
    assert!(parse_action(&["window", "shrink", "width"]).is_err());
}

#[test]
fn test_parse_restart_command() {
    assert!(matches!(
        parse_action(&["service", "restart"]).unwrap(),
        Action::Restart
    ));
}

#[test]
#[allow(clippy::float_cmp)]
fn test_grid_ratios() {
    use regex::Regex;

    let make = |grid: Option<&str>| WindowParams {
        title: Some(Regex::new(".*").unwrap()),
        bundle_id: None,
        role: None,
        subrole: None,
        priority: 0,
        floating: None,
        track: None,
        vertical_padding: None,
        horizontal_padding: None,
        dont_focus: None,
        width: None,
        grid: grid.map(Into::into),
        bindings_passthrough: vec![],
        parsed_passthrough: vec![],
    };

    // Standard 2x2 grid, cell (1,1), span 1x1 → bottom-right quarter.
    assert_eq!(
        make(Some("2:2:1:1:1:1")).grid_ratios(),
        Some((0.5, 0.5, 0.5, 0.5))
    );

    // 3x3 grid, cell (0,0), span 2x1 → top-left, 2/3 width, 1/3 height.
    assert_eq!(
        make(Some("3:3:0:0:2:1")).grid_ratios(),
        Some((0.0, 0.0, 2.0 / 3.0, 1.0 / 3.0))
    );

    // Full screen: 1x1 grid, cell (0,0), span 1x1.
    assert_eq!(
        make(Some("1:1:0:0:1:1")).grid_ratios(),
        Some((0.0, 0.0, 1.0, 1.0))
    );

    // Invalid: too few parts.
    assert_eq!(make(Some("2:2:1:1")).grid_ratios(), None);

    // Invalid: zero columns.
    assert_eq!(make(Some("0:2:0:0:1:1")).grid_ratios(), None);

    // No grid set.
    assert_eq!(make(None).grid_ratios(), None);
}

#[test]
fn grid_rejects_invalid_fields_and_non_finite_ratios() {
    for grid in [
        "2:bad:2:1:1:1:1",
        "2::2:1:1:1:1",
        "NaN:2:0:0:1:1",
        "2:inf:0:0:1:1",
        "2:2:0:0:NaN:1",
        "5e-324:2:1:0:1:1",
    ] {
        let mut params = WindowParams::new(".*", None);
        params.grid = Some(grid.to_string());
        assert_eq!(params.grid_ratios(), None, "{grid}");
    }
}

#[test]
#[allow(clippy::float_cmp)]
fn test_config_defaults() {
    let config = Config::default();
    assert_eq!(config.menubar_height(), None);
    assert_eq!(config.tabs_scroll_threshold(), 1.0);
    assert_eq!(config.window_width_presets().first(), Some(&0.25));
    assert_eq!(config.window_width_presets().last(), Some(&2.0));
    assert_eq!(config.window_resize_step(), 0.10);
}

#[test]
fn removed_edge_input_setting_is_absent_from_defaults_and_has_no_effect() {
    const REMOVED_EDGE_SETTING: &str = concat!("hot", "zone_width");
    let input = format!(r#"{{"options": {{"{REMOVED_EDGE_SETTING}": 0}}}}"#);

    assert!(!include_str!("../config/default.lua").contains(REMOVED_EDGE_SETTING));
    let legacy = Config::try_from(input.as_str())
        .expect("an obsolete option must not prevent configuration loading");
    assert_eq!(legacy.sliver_width(), Config::default().sliver_width());
}

#[test]
fn omitted_window_width_presets_use_the_default_list() {
    let omitted = Config::try_from("{}").expect("omitted presets are valid configuration");
    assert_eq!(
        omitted.window_width_presets(),
        default_window_width_presets()
    );
    assert_eq!(
        Config::default().window_width_presets(),
        default_window_width_presets()
    );
}

#[test]
fn test_window_rules_track() {
    let input = r#"{"windows": {
    "btt_main": {"bundle_id": "com.hegenberg.BetterTouchTool", "title": "BetterTouchTool", "track": true},
    "btt_floating": {"bundle_id": "com.hegenberg.BetterTouchTool", "title": "Screenshot.*", "floating": true}
}}"#;
    let config = Config::try_from(input).expect("config should parse");

    // Main window should match the canonical track rule.
    let props = config.find_window_properties("BetterTouchTool", "com.hegenberg.BetterTouchTool");
    assert_eq!(props.len(), 1);
    assert_eq!(props[0].track, Some(true));

    // Screenshot window matches the floating rule.
    let props = config.find_window_properties("Screenshot 1", "com.hegenberg.BetterTouchTool");
    assert_eq!(props.len(), 1);
    assert_eq!(props[0].floating, Some(true));
}

#[test]
fn removed_restore_configuration_is_rejected() {
    let error = Config::try_from(r#"{"restore": {"enabled": true}}"#)
        .expect_err("removed automatic restore configuration must not silently succeed");
    assert!(error.to_string().contains("unknown field `restore`"));
}

#[cfg(all(test, feature = "lua"))]
mod lua_setup_tests {
    use super::*;
    use mlua::Lua;

    /// Runs a `spool.setup`-style table (as a Lua chunk that returns it) through
    /// the same `config_from_lua` path `spool.setup` uses.
    fn config_from_source(source: &str) -> Config {
        let lua = Lua::new();
        let value: mlua::Value = lua.load(source).eval().expect("lua chunk should evaluate");
        config_from_lua(&lua, value).expect("config_from_lua should succeed")
    }

    #[test]
    fn column_default_mode_defaults_to_auto_and_accepts_each_explicit_value() {
        assert_eq!(
            Config::default().column_default_mode(),
            ColumnDefaultMode::Auto
        );
        assert_eq!(
            config_from_source("return {}").column_default_mode(),
            ColumnDefaultMode::Auto
        );

        for (value, expected) in [
            ("auto", ColumnDefaultMode::Auto),
            ("stack", ColumnDefaultMode::Stack),
            ("tabs", ColumnDefaultMode::Tabs),
        ] {
            let config = config_from_source(&format!(
                "return {{ options = {{ column_default_mode = \"{value}\" }} }}"
            ));
            assert_eq!(config.column_default_mode(), expected);
        }
    }

    #[test]
    fn column_default_mode_rejects_unknown_values() {
        let lua = Lua::new();
        let value: mlua::Value = lua
            .load("return { options = { column_default_mode = 'sometimes' } }")
            .eval()
            .expect("valid Lua");
        let error = config_from_lua(&lua, value).expect_err("an unknown mode must be rejected");
        let message = error.to_string();
        assert!(
            message.contains("unknown variant `sometimes`"),
            "the error must identify the unknown value: {message}"
        );
        assert!(
            message.contains("spool.setup") && message.contains("auto`, `stack`, `tabs"),
            "the error must identify the configuration source and choices: {message}"
        );
    }

    #[test]
    fn the_removed_runtime_mode_keys_are_rejected_by_name() {
        let lua = Lua::new();
        for removed in ["tabs_runtime", "deck_runtime"] {
            for value in ["off", "diagnostic", "enabled"] {
                let source = format!("return {{ options = {{ {removed} = '{value}' }} }}");
                let value: mlua::Value = lua.load(&source).eval().expect("valid Lua");
                let error = config_from_lua(&lua, value)
                    .expect_err("a removed runtime mode key must not load");
                let message = error.to_string();
                assert!(
                    message.contains(&format!("options.{removed} has been removed")),
                    "the error must name the removed key: {message}"
                );
                assert!(
                    message.contains("options.column_default_mode")
                        && message.contains("auto")
                        && message.contains("stack")
                        && message.contains("tabs"),
                    "the error must name the replacement key and its values: {message}"
                );
            }
        }
    }

    #[test]
    fn a_removed_runtime_mode_key_is_rejected_even_when_it_is_empty() {
        let lua = Lua::new();
        let value: mlua::Value = lua
            .load("return { options = { tabs_runtime = {} } }")
            .eval()
            .expect("valid Lua");
        let error = config_from_lua(&lua, value)
            .expect_err("presence alone of a removed key must be rejected");
        assert!(
            error
                .to_string()
                .contains("options.tabs_runtime has been removed"),
            "the error must name the removed key: {error}"
        );
    }

    #[test]
    fn column_tabs_defaults_to_an_inside_right_bar_sized_from_its_icons() {
        let preferences = Config::default().column_tabs();
        assert_eq!(
            preferences.bar_position,
            crate::config::column_tabs::TabsBarPosition::Right
        );
        assert_eq!(
            preferences.bar_alignment,
            crate::config::column_tabs::TabsBarAlignment::Center
        );
        assert!((preferences.bar_inset - 2.0).abs() < f64::EPSILON);
        assert!((preferences.icon_size - 16.0).abs() < f64::EPSILON);
        assert!((preferences.icon_padding - 4.0).abs() < f64::EPSILON);
        assert!((preferences.icon_spacing - 2.0).abs() < f64::EPSILON);
        assert!((preferences.bar_padding - 3.0).abs() < f64::EPSILON);
        assert!((preferences.cell_size() - 24.0).abs() < f64::EPSILON);
        assert!((preferences.bar_thickness() - 30.0).abs() < f64::EPSILON);
        assert!((preferences.corner_radius - 6.0).abs() < f64::EPSILON);
        assert_eq!(
            preferences.background_color,
            crate::util::Color::from_u8(0x0F, 0x0F, 0x0F, 0x8C)
        );
        assert_eq!(
            preferences.active_color,
            crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x38)
        );
        assert_eq!(
            preferences.hover_color,
            crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x24)
        );
        assert_eq!(
            preferences.pressed_color,
            crate::util::Color::from_u8(0xFF, 0xFF, 0xFF, 0x40)
        );
        assert!(
            preferences.tooltip,
            "the title tooltip is on unless it is switched off"
        );
        assert_eq!(
            config_from_source("return {}").column_tabs(),
            preferences,
            "an omitted column_tabs table must keep the built-in defaults"
        );
    }

    #[test]
    fn column_tabs_accepts_all_four_sides_and_a_reload_changes_nothing_else() {
        for spelling in ["left", "right", "top", "bottom"] {
            let config = config_from_source(&format!(
                "return {{ column_tabs = {{ bar_position = \"{spelling}\", icon_size = 18 }} }}"
            ));
            let preferences = config.column_tabs();
            assert_eq!(
                preferences.bar_position.as_str(),
                spelling,
                "the configured bar side must survive the load"
            );
            assert!((preferences.icon_size - 18.0).abs() < f64::EPSILON);
            assert!((preferences.cell_size() - 26.0).abs() < f64::EPSILON);
        }

        let config = config_from_source("return { column_tabs = { bar_position = 'left' } }");
        let before = config.column_tabs();
        assert_eq!(before.bar_position.as_str(), "left");
        // A hot update publishes the new table atomically; a reader that clones
        // between stores sees one complete configuration, never a mix.
        config.replace_inner_from(&config_from_source(
            "return { column_tabs = { bar_position = 'right', bar_alignment = 'start', bar_inset = 4, icon_size = 18 } }",
        ));
        let after = config.column_tabs();
        assert_eq!(after.bar_position.as_str(), "right");
        assert_eq!(after.bar_alignment.as_str(), "start");
        assert!((after.bar_inset - 4.0).abs() < f64::EPSILON);
        assert!((after.icon_size - 18.0).abs() < f64::EPSILON);
        assert!((after.cell_size() - 26.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_removed_additive_bar_keys_are_rejected_instead_of_ignored() {
        let lua = Lua::new();
        for (source, expected) in [
            (
                "return { column_tabs = { bar_width = 28 } }",
                "unknown field `bar_width`",
            ),
            (
                "return { column_tabs = { bar_height = 28 } }",
                "unknown field `bar_height`",
            ),
            (
                "return { column_tabs = { bar_position = 'left', bar_width = 40, bar_thickness = 40 } }",
                "unknown field `bar_",
            ),
        ] {
            let value: mlua::Value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value)
                .expect_err("a removed additive bar key must be rejected by name");
            assert!(
                error.to_string().contains(expected),
                "the error must name the rejected key ({expected}): {error}"
            );
        }
    }

    #[test]
    fn a_column_tabs_bar_with_an_unusable_icon_cell_or_plate_is_rejected() {
        let lua = Lua::new();
        for source in [
            "return { column_tabs = { icon_size = 6, icon_padding = 0 } }",
            "return { column_tabs = { icon_size = 48, icon_padding = 14 } }",
            "return { column_tabs = { icon_size = 2 } }",
            "return { column_tabs = { icon_size = 6, icon_padding = 0 } }",
            "return { column_tabs = { icon_size = 48, icon_padding = 13 } }",
            "return { column_tabs = { unknown_key = 1 } }",
        ] {
            let value: mlua::Value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value)
                .expect_err("a bar that cannot hold its icon must be rejected");
            assert!(
                error.to_string().contains("column_tabs")
                    || error.to_string().contains("unknown field"),
                "the error must name the rejected table: {error}"
            );
        }
    }

    #[test]
    fn column_tabs_accepts_colors_padding_and_the_tooltip_switch() {
        let config = config_from_source(
            r##"return { column_tabs = {
                background_color = "#10203040",
                active_color = "#506070",
                hover_color = "#90A0B0C0",
                pressed_color = "#D0E0F020",
                icon_padding = 3,
                tooltip = false,
            } }"##,
        );
        let preferences = config.column_tabs();
        assert_eq!(
            preferences.background_color,
            crate::util::Color::from_u8(0x10, 0x20, 0x30, 0x40)
        );
        assert_eq!(
            preferences.active_color,
            crate::util::Color::from_u8(0x50, 0x60, 0x70, 0xFF)
        );
        assert_eq!(
            preferences.hover_color,
            crate::util::Color::from_u8(0x90, 0xA0, 0xB0, 0xC0)
        );
        assert_eq!(
            preferences.pressed_color,
            crate::util::Color::from_u8(0xD0, 0xE0, 0xF0, 0x20)
        );
        assert!((preferences.icon_padding - 3.0).abs() < f64::EPSILON);
        assert!(!preferences.tooltip);
        // A reload republishes the appearance without touching anything layout
        // owns: only the color, padding and tooltip fields change.
        config.replace_inner_from(&config_from_source(
            "return { column_tabs = { background_color = '#000000' } }",
        ));
        let after = config.column_tabs();
        assert_eq!(after.background_color, crate::util::Color::BLACK);
        assert!(
            after.tooltip,
            "an omitted tooltip returns to its default on reload"
        );
        assert!((after.icon_padding - 4.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_malformed_color_or_icon_padding_rejects_the_whole_column_tabs_table() {
        let lua = Lua::new();
        for source in [
            "return { column_tabs = { background_color = \"broken\" } }",
            "return { column_tabs = { active_color = \"#FFF\" } }",
            "return { column_tabs = { hover_color = 42 } }",
            "return { column_tabs = { pressed_color = \"#GGGGGG\" } }",
            "return { column_tabs = { icon_padding = -1 } }",
            "return { column_tabs = { icon_padding = 0/0 } }",
            "return { column_tabs = { icon_padding = -3 } }",
            "return { column_tabs = { tooltip = \"yes\" } }",
            "return { column_tabs = { tooltip = 1 } }",
        ] {
            let value: mlua::Value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value)
                .expect_err("a malformed appearance value must be rejected");
            let message = error.to_string();
            assert!(
                message.contains("column_tabs")
                    || message.contains("color")
                    || message.contains("icon_padding")
                    || message.contains("tooltip")
                    || message.contains("deserialize error"),
                "the error must reject the value: {message}"
            );
        }
    }

    #[test]
    fn default_lua_adds_preferences_without_changing_other_builtin_defaults() {
        let source = format!(
            "local configured; spool = {{ setup = function(value) configured = value end }};\n{DEFAULT_LUA_SCRIPT}\nreturn configured"
        );
        let lua = Lua::new();
        let table: mlua::Table = lua.load(&source).eval().unwrap();
        let generated = config_from_lua(&lua, mlua::Value::Table(table.clone())).unwrap();
        let defaults = Config::default();
        assert_eq!(generated.bar_preferences(), defaults.bar_preferences());
        assert!(generated.inner().windows.is_some());
        assert!(defaults.inner().windows.is_none());
        table.set("windows", mlua::Nil).unwrap();
        let without_preferences = config_from_lua(&lua, mlua::Value::Table(table)).unwrap();
        assert_eq!(
            format!("{:?}", without_preferences.inner()),
            format!("{:?}", defaults.inner()),
        );
        let omitted = config_from_source("return {}");
        assert_eq!(
            omitted.window_width_presets(),
            default_window_width_presets()
        );
    }

    #[test]
    fn first_launch_creates_lua_without_overwriting_existing_configuration() {
        let directory = std::env::temp_dir().join(format!(
            "spool-default-lua-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let legacy = directory.join("spool.toml");
        std::fs::write(&legacy, "legacy configuration left untouched").unwrap();
        let path = directory.join("init.lua");
        assert!(create_lua_file_at(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_LUA_SCRIPT);
        let custom = "spool.setup { bar = { show_workspace_labels = false } }";
        std::fs::write(&path, custom).unwrap();
        assert!(!create_lua_file_at(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), custom);
        assert_eq!(
            std::fs::read_to_string(legacy).unwrap(),
            "legacy configuration left untouched"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_generation_is_counted_once_and_shared_by_every_handle() {
        let base = config_from_source("return { options = { sliver_width = 9 } }");
        let shared = base.clone();
        assert_eq!(
            base.revision(),
            1,
            "a new handle starts at the first generation"
        );
        assert_eq!(
            shared.revision(),
            1,
            "a clone shares the counter, so it cannot observe a different generation"
        );
        base.replace_inner_from(&config_from_source("return {}"));
        assert_eq!(shared.revision(), 2);
        base.replace_inner_from(&config_from_source(
            "return { options = { sliver_width = 3 } }",
        ));
        assert_eq!(shared.revision(), 3);
        assert_eq!(
            shared.sliver_width(),
            3,
            "the newest generation is the one every reader observes"
        );
    }

    #[test]
    fn a_generation_record_names_its_revision_and_its_source() {
        use std::collections::BTreeMap;
        use std::sync::Mutex;
        use tracing_subscriber::prelude::*;

        /// One captured record: its stable name, then its fields.
        type Record = (String, BTreeMap<String, String>);

        #[derive(Clone, Default)]
        struct Records(Arc<Mutex<Vec<Record>>>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Records {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                struct Fields(BTreeMap<String, String>);
                impl tracing::field::Visit for Fields {
                    fn record_debug(
                        &mut self,
                        field: &tracing::field::Field,
                        value: &dyn std::fmt::Debug,
                    ) {
                        self.0.insert(field.name().to_owned(), format!("{value:?}"));
                    }
                    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                        self.0.insert(field.name().to_owned(), value.to_owned());
                    }
                }
                let mut fields = Fields(BTreeMap::new());
                event.record(&mut fields);
                self.0
                    .lock()
                    .unwrap()
                    .push((event.metadata().name().to_owned(), fields.0));
            }
        }

        let config = config_from_source("return { options = { sliver_width = 9 } }");
        let records = Records::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                super::record_revision(&config, "startup", false);
                config.replace_inner_from(&config_from_source("return {}"));
                super::record_revision(&config, "lua reload", true);
            },
        );

        let captured = records.0.lock().unwrap();
        assert_eq!(captured.len(), 2, "one record per generation published");
        let (loaded_name, loaded) = &captured[0];
        let (reloaded_name, reloaded) = &captured[1];
        assert_eq!(loaded_name, super::name::LOADED);
        assert_eq!(reloaded_name, super::name::RELOADED);
        assert_eq!(loaded.get("revision").map(String::as_str), Some("1"));
        assert_eq!(loaded.get("source").map(String::as_str), Some("startup"));
        assert_eq!(reloaded.get("revision").map(String::as_str), Some("2"));
        assert_eq!(
            reloaded.get("source").map(String::as_str),
            Some("lua reload")
        );
    }

    #[test]
    fn bar_settings_share_configuration_and_reset_when_omitted() {
        let config = config_from_source(
            "return { options = { sliver_width = 9 }, bar = { show_workspace_labels = false, icon_size = 18 } }",
        );
        let shared = config.clone();
        assert!(!shared.bar_preferences().show_workspace_labels);
        assert_eq!(shared.bar_preferences().background_color, "#00000000");
        assert!((shared.bar_preferences().icon_size - 18.0).abs() < f64::EPSILON);
        config.replace_inner_from(&config_from_source("return {}"));
        assert_eq!(
            shared.bar_preferences(),
            crate::bar::BarPreferences::default()
        );
        assert_eq!(shared.sliver_width(), Config::default().sliver_width());
    }

    #[test]
    fn invalid_bar_settings_are_rejected() {
        let lua = Lua::new();
        let value = lua
            .load("return { bar = { show_workspace_labels = 'no' } }")
            .eval()
            .unwrap();
        assert!(config_from_lua(&lua, value).is_err());
        for source in [
            "return { bar = { corner_radius = 0/0 } }",
            "return { bar = { icon_size = math.huge } }",
        ] {
            let value = lua.load(source).eval().unwrap();
            assert!(config_from_lua(&lua, value).is_err());
        }
    }

    #[test]
    fn removed_window_width_configuration_is_rejected_by_name() {
        let lua = Lua::new();
        for (removed, value) in [
            ("preset_column_widths", "{ 0.5, 1.0 }"),
            ("window_resize_cycle", "true"),
            ("floating_window_resize_step", "40"),
        ] {
            let source = format!("return {{ options = {{ {removed} = {value} }} }}");
            let value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value).expect_err("removed key must be rejected");
            assert!(
                error
                    .to_string()
                    .contains(&format!("options.{removed} has been removed")),
                "the error must name the removed key: {error}"
            );
        }
    }

    #[test]
    fn invalid_window_width_presets_are_rejected() {
        let lua = Lua::new();
        for presets in [
            "{}",
            "{ 0.5, 0.5 }",
            "{ 0.75, 0.5 }",
            "{ 0, 0.5 }",
            "{ -0.5, 0.5 }",
            "{ 0.5, 0/0 }",
            "{ 0.5, math.huge }",
        ] {
            let source = format!("return {{ options = {{ window_width_presets = {presets} }} }}");
            let value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value).expect_err("invalid preset list");
            assert!(
                error.to_string().contains("window_width_presets"),
                "the error must name the preset list: {error}"
            );
        }
    }

    #[test]
    fn non_finite_settings_are_rejected_before_publication() {
        let lua = Lua::new();
        for field in [
            "swipe = { sensitivity = NUMBER }",
            "swipe = { deceleration = NUMBER }",
            "options = { swipe_sensitivity = NUMBER }",
            "options = { swipe_deceleration = NUMBER }",
            "options = { animation_speed = NUMBER }",
            "options = { sliver_height = NUMBER }",
            "options = { tabs_scroll_threshold = NUMBER }",
            "options = { window_width_presets = { 0.5, NUMBER, 2.0 } }",
            "windows = { example = { width = NUMBER } }",
        ] {
            for number in ["0/0", "math.huge", "-math.huge"] {
                let source = format!("return {{ {} }}", field.replace("NUMBER", number));
                let value = lua.load(&source).eval().expect("valid Lua");
                assert!(
                    config_from_lua(&lua, value).is_err(),
                    "non-finite configuration was accepted: {source}"
                );
            }
        }
    }

    #[test]
    #[allow(clippy::float_cmp)]
    fn tabs_scroll_threshold_must_be_finite_and_positive() {
        let config = config_from_source("return { options = { tabs_scroll_threshold = 0.75 } }");
        assert_eq!(config.tabs_scroll_threshold(), 0.75);

        let lua = Lua::new();
        for source in [
            "return { options = { tabs_scroll_threshold = 0 } }",
            "return { options = { tabs_scroll_threshold = -1 } }",
            "return { options = { tabs_scroll_threshold = 0/0 } }",
            "return { options = { tabs_scroll_threshold = math.huge } }",
        ] {
            let value = lua.load(source).eval().expect("valid Lua");
            let error = config_from_lua(&lua, value).expect_err("invalid threshold");
            assert!(
                error.to_string().contains("options.tabs_scroll_threshold"),
                "error must name the invalid setting: {error}"
            );
        }
    }

    #[test]
    #[allow(
        clippy::float_cmp,
        reason = "clamp endpoints are exact configuration constants"
    )]
    fn finite_settings_keep_existing_clamps_and_oversized_widths() {
        let config = config_from_source(
            r"return {
                options = {
                    animation_speed = -1,
                    sliver_height = 0,
                    window_width_presets = { 0.5, 1, 2 },
                },
                swipe = { sensitivity = -1, deceleration = 100 },
                windows = { example = { width = 2.0 } },
            }",
        );
        assert_eq!(config.animation_speed(), 0.0);
        assert_eq!(config.sliver_height(), 0.1);
        assert_eq!(config.swipe_sensitivity(), 0.1);
        assert_eq!(config.swipe_deceleration(), 10.0);
        assert_eq!(config.window_width_presets(), vec![0.5, 1.0, 2.0]);
        assert_eq!(
            config.inner().windows.as_ref().unwrap()["example"].width,
            Some(2.0)
        );
    }

    #[test]
    fn bar_customization_is_loaded_through_lua() {
        let config = config_from_source(
            r##"return { bar = {
            notch_side = "left",
            icon_size = 20, label_font_size = 13, foreground_color = "#112233FF",
            inactive_workspace_color = "#00000010", workspace_corner_radius = 6,
            show_mission_control = false, show_desktop = true,
            auto_hide = false, reveal_on_focus_change = false, corner_radius = 6,
        } }"##,
        );
        let preferences = config.bar_preferences();
        assert!(!preferences.show_mission_control);
        assert!(preferences.show_desktop);
        assert_eq!(preferences.foreground_color, "#112233FF");
        assert_eq!(preferences.inactive_workspace_color, "#00000010");
        assert!((preferences.toolbar_width() - 38.0).abs() < f64::EPSILON);
        assert!(!preferences.auto_hide, "autohide is a plain bool switch");
        assert!(
            !preferences.reveal_on_focus_change,
            "focus reveal is a plain bool switch too"
        );
        assert!((preferences.corner_radius - 6.0).abs() < f64::EPSILON);
    }

    #[test]
    fn bar_autohide_defaults_to_on() {
        // The F panel's resting state is the sliver, not the pill.
        let config = config_from_source("return { bar = { } }");
        assert!(config.bar_preferences().auto_hide);
        assert!(config.bar_preferences().reveal_on_focus_change);
    }

    #[test]
    fn retired_bar_geometry_keys_are_ignored_rather_than_rejected() {
        // The Bar is a floating pill now, so these keys have no meaning. An
        // existing init.lua that still sets them must keep loading.
        let config = config_from_source(
            r"return { bar = {
            embed_in_menu_bar = false, height = 40, top_offset = 8,
            max_width = 900, screen_padding = 20, show_workspace_labels = false,
            handle_height = 12, handle_radius = 6,
        } }",
        );
        let preferences = config.bar_preferences();
        assert!(!preferences.show_workspace_labels);
        assert!(
            preferences.height.abs() < f64::EPSILON,
            "height comes from the menu bar"
        );
        assert_eq!(
            preferences,
            crate::bar::BarPreferences {
                show_workspace_labels: false,
                ..crate::bar::BarPreferences::default()
            }
        );
    }

    #[test]
    fn a_misspelled_bar_key_rejects_the_whole_candidate() {
        let lua = Lua::new();
        let value = lua
            .load(
                r"return {
                    options = { sliver_width = 11 },
                    bar = { show_workspace_labels = false, toolbar_icon_scal = 0.8 },
                }",
            )
            .eval()
            .expect("the chunk itself runs");
        let error = config_from_lua(&lua, value)
            .expect_err("a misspelled bar key must reject the configuration");
        assert!(
            error
                .to_string()
                .contains("unknown field `toolbar_icon_scal`"),
            "the error must name the misspelled key: {error}"
        );
    }

    #[test]
    fn bar_appearance_options_load_values_and_reject_bad_ones() {
        let config = config_from_source(
            r##"return { bar = {
                collapsed_icon_step = 7,
                toolbar_icon_scale = 0.8,
                hover_color = "#11223344",
                hover_corner_radius = 8,
                press_scale = 0.7,
                selection_fill_opacity = 0.5,
                tooltip_delay_ms = 0,
                tooltip_background_color = "#010203C8",
                tooltip_foreground_color = "#FEDCBA",
                tooltip_corner_radius = 4,
                workspace_label_min_width = 30,
                workspace_label_max_width = 90,
            } }"##,
        );
        let preferences = config.bar_preferences();
        assert!((preferences.collapsed_icon_step - 7.0).abs() < f64::EPSILON);
        assert!((preferences.toolbar_icon_scale - 0.8).abs() < f64::EPSILON);
        assert_eq!(
            preferences.hover_color,
            crate::util::Color::from_u8(0x11, 0x22, 0x33, 0x44)
        );
        assert!((preferences.hover_corner_radius - 8.0).abs() < f64::EPSILON);
        assert!((preferences.press_scale - 0.7).abs() < f64::EPSILON);
        assert!((preferences.selection_fill_opacity - 0.5).abs() < f64::EPSILON);
        assert_eq!(preferences.tooltip_delay_ms, 0);
        assert_eq!(
            preferences.tooltip_background_color,
            crate::util::Color::from_u8(0x01, 0x02, 0x03, 0xC8)
        );
        assert_eq!(
            preferences.tooltip_foreground_color,
            crate::util::Color::from_u8(0xFE, 0xDC, 0xBA, 0xFF)
        );
        assert!((preferences.tooltip_corner_radius - 4.0).abs() < f64::EPSILON);
        assert!((preferences.workspace_label_min_width - 30.0).abs() < f64::EPSILON);
        assert!((preferences.workspace_label_max_width - 90.0).abs() < f64::EPSILON);

        // An untouched `bar` table keeps the shipped look and timing.
        let shipped = config_from_source("return { bar = { } }");
        assert_eq!(
            shipped.bar_preferences(),
            crate::bar::BarPreferences {
                height: 0.0,
                ..crate::bar::BarPreferences::default()
            }
        );

        // Every rejected value takes the whole reload with it: the previous
        // configuration stays live rather than half-applying.
        let lua = Lua::new();
        // A malformed colour is refused while the table is deserialized, so the
        // error names the colour rather than one `bar` field.
        for source in [
            r##"return { bar = { hover_color = "#12345" } }"##,
            r#"return { bar = { tooltip_foreground_color = "white" } }"#,
        ] {
            let value: mlua::Value = lua.load(source).eval().expect("the chunk itself runs");
            let error = config_from_lua(&lua, value).expect_err("the reload must be refused");
            assert!(error.to_string().contains("color"), "{source}: {error}");
        }
        for source in [
            "return { bar = { collapsed_icon_step = 30 } }",
            "return { bar = { toolbar_icon_scale = 2 } }",
            "return { bar = { hover_corner_radius = -1 } }",
            "return { bar = { press_scale = 0 } }",
            "return { bar = { selection_fill_opacity = 1.5 } }",
            "return { bar = { tooltip_delay_ms = 5001 } }",
            "return { bar = { tooltip_corner_radius = 40 } }",
            "return { bar = { workspace_label_min_width = 100, workspace_label_max_width = 40 } }",
        ] {
            let value: mlua::Value = lua.load(source).eval().expect("the chunk itself runs");
            let error = config_from_lua(&lua, value).expect_err("the reload must be refused");
            let text = error.to_string();
            assert!(text.contains("bar."), "{source}: {text}");
        }
    }

    #[test]
    fn setup_table_populates_accessors() {
        let config = config_from_source(
            r"return {
                options = {
                    sliver_width = 9,
                    focus_follows_mouse = false,
                    experimental_space_control = true,
                    space_switch_animation = false,
                },
                padding = { top = 10, bottom = 4 },
            }",
        );
        assert_eq!(config.sliver_width(), 9);
        assert!(!config.focus_follows_mouse());
        assert!(config.space_control_enabled());
        assert!(!config.space_switch_animation());
        let (top, _right, bottom, _left) = config.edge_padding();
        assert_eq!((top, bottom), (10, 4));
    }

    #[test]
    fn missing_options_and_bindings_are_ok() {
        // Regression guard for the `#[serde(default)]` fix: a table that omits
        // `options` and `bindings` must still deserialize.
        let config = config_from_source(r"return { padding = { top = 4 } }");
        assert_eq!(config.edge_padding().0, 4);
        assert!(config.space_switch_animation());
    }

    #[test]
    fn window_rule_passthrough_is_resolved() {
        let config = config_from_source(
            r#"return {
                windows = { term = { title = "kitty", bindings_passthrough = { "ctrl+alt+h" } } },
            }"#,
        );
        let rules = config.find_window_properties("kitty", "");
        assert_eq!(rules.len(), 1);
        assert!(
            !rules[0].passthrough_keys().is_empty(),
            "passthrough chords should resolve to keycodes"
        );
    }

    #[test]
    fn non_table_argument_is_rejected() {
        let lua = Lua::new();
        assert!(config_from_lua(&lua, mlua::Value::Integer(3)).is_err());
    }
}
