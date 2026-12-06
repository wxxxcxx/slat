pub(super) const BUILD_NAME: &str = "Spool (i3wm-style Tiling Window Manager for macOS)";

pub(crate) const HELP: &str = r#"Spool - Modern macOS Tiling Window Manager (Rust + i3wm)

Usage: spool <command> [arguments]

Daemon Commands:
  run               Start the Spool core daemon with Local IPC / RPC server (default)

CLI -> Local IPC / RPC Commands (interacts with running daemon):
  status [--windows] [--json]
                    Check daemon status, system permissions, and managed window constraints.
                    --windows prints the full display/Space/window layout (the former
                    standalone layout command); --json emits a machine-readable payload
                    and, with --windows, includes the layout snapshot.
  focus <dir>       Move focus: left | right | up | down | first | last | next | prev
  focus floating    Move focus into the floating layer (most recently used float)
  focus tiling      Move focus back to the tiling layer
  move <dir>        Nudge the focused floating window 20px: left | right | up | down
  resize <dir>      Grow/shrink the focused floating window 20px: left | right | up | down
  reconcile         Reconcile system facts without rebuilding the existing layout (default: ⌥⌘R)
  toggle            Toggle tiling on/off (enable / pause)
  toggleFloating    Toggle the focused window between the Window Chain and Floating Layer
  rescue [--standalone]
                    Recall all offscreen standard windows back to their display. Asks
                    the running daemon; when no daemon is listening it rescues locally
                    across all Spaces instead and marks the output [standalone].
                    --standalone rescues locally without the daemon. Does not
                    return a window a rule moved to another Space; use rules undo
  swap <dir>        Swap the focused tiling container with its nearest directional neighbour
  swap <id1> <id2>  Swap two tiling container subtrees by ContainerID
  tree [--json]     Show initialized Spaces, ContainerIDs, focus, and trees
  space switch <t>  Switch Focus Display Space: next | prev | <space-id>
  space move <t>    Move Focused Container to a Space; optional --follow
  display focus <t> Focus a Display: left | right | up | down | <display-id>
  display move <t>  Move focused tiled window between displays; floating -> requiresTilingContainer
  floating move --dx N --dy M Move the focused floating window by signed pixels
  layout swap <dir> Swap focused window with its directional Window Chain neighbour
  layout insert <id> <slot> Move an existing Window Chain entry to an exact slot
  layout profile set <slot> <ratio> Set one current-Space slot ratio (0 < ratio < 1)
  layout reset       Reset the current Space Slot Profile
  layout undoReset   Restore the profile saved before the latest reset
  quit              Gracefully terminate the running daemon
  rpc <method> [k:v] Send a custom JSON-RPC request over the local IPC socket

Rules Commands (list reads the same config file, no daemon needed):
  rules list        Print the window rules in effect, in matching order
  rules explain <window-id>
                    Show one window's live facts, matched rule and application state
  rules undo <window-id>
                    Move a rule-moved window back to its visible Space and clear
                    its rule state (also works after a daemon restart)

Config Commands (read ~/.config/spool/config.toml, config.yaml, config.yml or
config.json, no daemon needed):
  config path       Print the selected config file and its format
  config check      Validate the config without touching any file
  config effective  Print the active config file, its format and resolved keybindings
  config reset      Back up the current config and replace it with the bundled default
  config show       Print the bundled default config
  config show --format json|toml|yaml
                    Render the bundled default in that format

Application:
  SpoolApp          Run the staged MenuBar status item GUI application:
                    $ ./scripts/build && .build/product/SpoolApp"#;

pub(super) fn print_help() {
    println!("{HELP}");
}
