//! The single clap v4 parse tree for the `spool` CLI.
//!
//! Three layers: top-level native commands that never need a daemon by
//! default, `action` for every daemon-backed window/layout/rule verb, and
//! `daemon` for lifecycle and control switches. `commands/` consumes these
//! parsed types and never reads raw `&[String]` arguments again.
//!
//! Nothing here is `pub`: the crate façade stays `run(args) -> i32`.

use clap::{Args, Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "spool",
    about = "Modern macOS Tiling Window Manager (Rust + i3wm)",
    long_about = TOP_LONG_ABOUT,
    disable_help_subcommand = true,
    disable_version_flag = true,
    arg_required_else_help = false,
    after_help = AFTER_HELP,
)]
pub(crate) struct Cli {
    /// Print the version
    #[arg(short = 'v', long)]
    pub(crate) version: bool,

    #[command(subcommand)]
    pub(crate) command: Option<TopCommand>,
}

const TOP_LONG_ABOUT: &str = concat!(
    "Modern macOS Tiling Window Manager (Rust + i3wm)\n\n",
    "Native commands (work without a daemon by default):\n",
    "  run, status, rescue, config, rules\n\n",
    "Daemon actions (need the running daemon):\n",
    "  spool action <command>\n\n",
    "Daemon control (need the running daemon):\n",
    "  spool daemon <quit|toggle>",
);

const ACTION_LONG_ABOUT: &str = concat!(
    "Window, layout and rule actions against the running daemon.\n",
    "Focus, swap, tree, space, display, floating, move, resize, layout,\n",
    "reconcile, toggleFloating, fullscreen enter|exit|toggle, close-window, quit-app, rules explain|undo, rpc.",
);

const DAEMON_LONG_ABOUT: &str =
    "Daemon lifecycle and control: `quit` terminates it, `toggle` pauses or resumes tiling.";

/// What `spool version` and `spool -v` print, kept identical to the pre-clap output.
pub(crate) const VERSION_LINE: &str = concat!(
    "Spool (i3wm-style Tiling Window Manager for macOS) ",
    env!("CARGO_PKG_VERSION")
);

const AFTER_HELP: &str = "Layers:
  Native commands (run, status, rescue, config, rules) work without a daemon by default.
  `spool action <command>` talks to the running daemon: window, layout and rule actions.
  `spool daemon <quit|toggle>` controls the running daemon.
  Every command that needs the daemon exits 1 with the same diagnostic when it is unreachable.";

#[derive(Subcommand, Debug)]
pub(crate) enum TopCommand {
    /// Start the Spool core daemon with Local IPC / RPC server (default)
    Run,
    /// Check daemon status, system permissions, and managed window constraints
    Status(StatusArgs),
    /// Recall every offscreen standard window back to its display
    Rescue(RescueArgs),
    /// Read or validate the user config file (no daemon needed)
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Inspect the window rules in effect
    Rules {
        #[command(subcommand)]
        command: RulesCommand,
    },
    /// Interact with the running daemon: window, layout and rule actions
    #[command(long_about = ACTION_LONG_ABOUT)]
    Action {
        #[command(subcommand)]
        command: ActionCommand,
    },
    /// Control the running daemon: lifecycle and toggles
    #[command(long_about = DAEMON_LONG_ABOUT)]
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Print this message
    Help,
    /// Print the version
    Version,
}

#[derive(Args, Debug)]
pub(crate) struct StatusArgs {
    /// Print the full cached display/Space/window layout (read-only, no AX refresh)
    #[arg(long)]
    pub(crate) windows: bool,

    /// Print a machine-readable status payload
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(Args, Debug)]
pub(crate) struct RescueArgs {
    /// Rescue locally without asking the daemon, even when a daemon is running or hung
    #[arg(long)]
    pub(crate) standalone: bool,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ConfigCommand {
    /// Print the selected config file and its format
    Path,
    /// Validate the config without touching any file
    Check,
    /// Print the active config file, its format and resolved keybindings
    Effective,
    /// Back up the current config and replace it with the bundled default
    Reset,
    /// Print the bundled default config
    Show(ShowArgs),
}

#[derive(Args, Debug)]
pub(crate) struct ShowArgs {
    /// Render the bundled default in that format
    #[arg(long, value_name = "FORMAT", default_value = "toml")]
    pub(crate) format: String,
}

#[derive(Subcommand, Debug)]
pub(crate) enum RulesCommand {
    /// Print the window rules in effect, in matching order (no daemon needed)
    List,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DaemonCommand {
    /// Gracefully terminate the running daemon
    Quit,
    /// Toggle tiling on/off (enable / pause)
    Toggle,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ActionCommand {
    /// Move focus: left | right | up | down | first | last | next | prev, or floating / tiling
    Focus(FocusArgs),
    /// Swap the focused tiling container with its nearest directional neighbour, or two by ID
    Swap(SwapArgs),
    /// Show initialized Spaces, ContainerIDs, focus, and trees
    Tree(TreeArgs),
    /// Switch Space or move the focused container to another Space
    Space {
        #[command(subcommand)]
        command: SpaceCommand,
    },
    /// Focus a Display or move the focused tiled window between displays
    Display {
        #[command(subcommand)]
        command: DisplayCommand,
    },
    /// Move the focused floating window by signed pixels
    Floating(FloatingArgs),
    /// Nudge the focused floating window 20px: left | right | up | down
    Move(MoveArgs),
    /// Grow/shrink the focused floating window 20px: left | right | up | down
    Resize(ResizeArgs),
    /// Swap, insert, set slot ratios, reset or undo a reset of the Window Chain layout
    Layout {
        #[command(subcommand)]
        command: LayoutCommand,
    },
    /// Reconcile system facts without rebuilding the existing layout (default: ⌥⌘R)
    Reconcile,
    /// Toggle the focused window between the Window Chain and Floating Layer
    #[command(name = "toggleFloating")]
    ToggleFloating,
    /// Enter, exit, or toggle macOS native fullscreen for the focused window
    Fullscreen {
        #[command(subcommand)]
        command: FullscreenCommand,
    },
    /// Close the live system-focused window through its native close button
    #[command(name = "close-window")]
    CloseWindow,
    /// Gracefully quit the frontmost application (Finder and Spool protected)
    #[command(name = "quit-app")]
    QuitApp,
    /// Show one window's matched rule or undo a rule move (daemon needed)
    Rules {
        #[command(subcommand)]
        command: ActionRulesCommand,
    },
    /// Send a custom JSON-RPC request over the local IPC socket
    Rpc(RpcArgs),
}

#[derive(Args, Debug)]
pub(crate) struct FocusArgs {
    /// left | right | up | down | first | last | next | prev | floating | tiling
    pub(crate) direction: String,
}

#[derive(Args, Debug)]
pub(crate) struct SwapArgs {
    /// A direction (left | right | up | down, aliases h | l | k | j) or the first ContainerID
    #[arg(value_name = "DIR_OR_ID1")]
    pub(crate) first: String,

    /// The second ContainerID (t:<node>) when swapping two explicit subtrees
    #[arg(value_name = "ID2")]
    pub(crate) second: Option<String>,
}

#[derive(Args, Debug)]
pub(crate) struct TreeArgs {
    /// Print the tree as JSON
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(Subcommand, Debug)]
pub(crate) enum SpaceCommand {
    /// Switch Focus Display Space
    Switch(SpaceTargetArgs),
    /// Move Focused Container to a Space
    Move(SpaceTargetFollowArgs),
    /// Create a desktop Space on the focused display
    Create,
    /// Destroy a desktop Space: current | <space-id> | index:<n> (default: current)
    Destroy(SpaceDestroyArgs),
    /// Reorder the current desktop Space: prev | next | <index>
    Reorder(SpaceReorderArgs),
}

#[derive(Args, Debug)]
pub(crate) struct SpaceDestroyArgs {
    /// current | <space-id> | index:<n>
    #[arg(value_name = "TARGET")]
    pub(crate) target: Option<String>,
}

#[derive(Args, Debug)]
pub(crate) struct SpaceReorderArgs {
    /// prev | next | <index>
    #[arg(value_name = "TARGET")]
    pub(crate) target: String,
}

#[derive(Args, Debug)]
pub(crate) struct SpaceTargetArgs {
    /// next | prev | <space-id>
    #[arg(value_name = "TARGET")]
    pub(crate) target: String,
}

#[derive(Args, Debug)]
pub(crate) struct SpaceTargetFollowArgs {
    /// next | prev | <space-id>
    #[arg(value_name = "TARGET")]
    pub(crate) target: String,

    /// Follow the container into the target Space (default)
    #[arg(long, conflicts_with = "no_follow")]
    pub(crate) follow: bool,

    /// Stay on the current Space after moving the container
    #[arg(long)]
    pub(crate) no_follow: bool,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DisplayCommand {
    /// Focus a Display
    Focus(DisplayTargetArgs),
    /// Move focused tiled window between displays (floating -> requiresTilingContainer)
    Move(DisplayTargetFollowArgs),
}

#[derive(Args, Debug)]
pub(crate) struct DisplayTargetArgs {
    /// left | right | up | down | <display-id>
    #[arg(value_name = "TARGET")]
    pub(crate) target: String,
}

#[derive(Args, Debug)]
pub(crate) struct DisplayTargetFollowArgs {
    /// left | right | up | down | <display-id>
    #[arg(value_name = "TARGET")]
    pub(crate) target: String,

    /// Follow the window to the target display
    #[arg(long)]
    pub(crate) follow: bool,
}

#[derive(Args, Debug)]
pub(crate) struct FloatingArgs {
    /// Move the focused floating window (the only floating operation)
    #[command(subcommand)]
    pub(crate) command: FloatingCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum FloatingCommand {
    /// Move the focused floating window by signed pixels
    Move(FloatingMoveArgs),
}

#[derive(Args, Debug)]
pub(crate) struct FloatingMoveArgs {
    /// Horizontal offset in signed pixels
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) dx: f64,

    /// Vertical offset in signed pixels
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) dy: f64,
}

#[derive(Args, Debug)]
pub(crate) struct MoveArgs {
    /// left | right | up | down
    pub(crate) direction: String,
}

#[derive(Args, Debug)]
pub(crate) struct ResizeArgs {
    /// left | right | up | down
    pub(crate) direction: String,
}

#[derive(Subcommand, Debug)]
pub(crate) enum LayoutCommand {
    /// Swap focused window with its directional Window Chain neighbour
    Swap(LayoutDirectionArgs),
    /// Move an existing Window Chain entry to an exact slot
    Insert {
        /// The window to move
        #[arg(value_name = "WINDOW_ID")]
        window_id: u32,

        /// The exact slot index
        slot: usize,
    },
    /// Set one current-Space slot ratio where 0 < ratio < 1
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    /// Reset the current Space Slot Profile
    Reset,
    /// Undo the latest current-Space reset if still available
    #[command(name = "undoReset")]
    UndoReset,
}

#[derive(Args, Debug)]
pub(crate) struct LayoutDirectionArgs {
    /// left | right | up | down (aliases h | l | k | j)
    #[arg(value_name = "DIR")]
    pub(crate) direction: String,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ProfileCommand {
    /// Set one slot ratio
    Set(ProfileSetArgs),
}

#[derive(Args, Debug)]
pub(crate) struct ProfileSetArgs {
    /// The slot index
    pub(crate) slot: usize,

    /// The ratio, a finite number with 0 < ratio < 1
    pub(crate) ratio: String,
}

#[derive(Subcommand, Debug)]
pub(crate) enum FullscreenCommand {
    /// Put the focused window into macOS native fullscreen
    Enter,
    /// Take the focused window out of macOS native fullscreen
    Exit,
    /// Toggle macOS native fullscreen based on the focused window's live state
    Toggle,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ActionRulesCommand {
    /// Show one window's live facts, matched rule, application state and last error
    Explain(WindowIdArgs),
    /// Move a rule-moved window back to its visible Space and clear its rule state
    Undo(WindowIdArgs),
}

#[derive(Args, Debug)]
pub(crate) struct WindowIdArgs {
    /// A numeric window id (for example 1234)
    #[arg(value_name = "WINDOW_ID")]
    pub(crate) window_id: String,
}

#[derive(Args, Debug)]
pub(crate) struct RpcArgs {
    /// The RPC method name
    pub(crate) method: String,

    /// Parameters as key:value pairs
    #[arg(value_name = "KEY:VALUE")]
    pub(crate) params: Vec<String>,
}
