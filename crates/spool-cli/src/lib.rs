#![cfg_attr(test, allow(clippy::expect_used, clippy::panic))]
// CLI presentation layer: stdout/stderr output is the product, and the render
// helpers `writeln!`/`write!` into in-memory `String` sinks whose `fmt::Write`
// impl is infallible; the pervasive `.unwrap()` documents that invariant.
// Real fallible paths (IPC) surface errors through `run()`'s exit codes.
#![allow(clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used)]
//! Spool command-line interface.

#![forbid(unsafe_code)]

mod config;
mod dump;
mod rules;
mod status;

use spool_domain::{ContainerId, RescueOutcome, RescueSummary};
use spool_ipc::{RPCMethod, RPCRequest, RpcClient};
use spool_platform::SystemDesktop;
use status::{DaemonStatus, collect_local, daemon_from_response, render_status};
use std::path::PathBuf;
use std::time::Duration;

pub fn run(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("status");
    match command {
        "--help" | "-h" | "help" => {
            print_help();
            0
        }
        "--version" | "-v" | "version" => {
            println!("{BUILD_NAME} {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "status" => status(&args[1..]),
        "focus" => focus(&args[1..]),
        "swap" => swap(&args[1..]),
        "tree" => tree(&args[1..]),
        "space" => space(&args[1..]),
        "display" => display(&args[1..]),
        "floating" => floating(&args[1..]),
        "move" => move_floating(&args[1..]),
        "resize" => resize_floating(&args[1..]),
        "toggle" => toggle(),
        "toggleFloating" => toggle_floating(),
        "layout" => layout(&args[1..]),
        "reconcile" => reconcile(),
        "rescue" => rescue(),
        "quit" => quit(),
        "rpc" => rpc(&args[1..]),
        "config" => config::run(&args[1..]),
        "rules" => rules::run(&args[1..]),
        unknown => {
            println!(
                "Unknown command: '{unknown}'
"
            );
            print_help();
            1
        }
    }
}

const SWAP_USAGE: &str = "Usage:\n  spool swap <dir>              Swap the focused tiling container with its nearest neighbour in that\n                                direction: left | right | up | down (aliases h | l | k | j)\n  spool swap <id1> <id2>        Swap two explicit tiling ContainerIDs (t:<node>)";

fn swap(args: &[String]) -> i32 {
    if args.len() == 2 {
        if args[0].parse::<ContainerId>().is_err() || args[1].parse::<ContainerId>().is_err() {
            println!("{SWAP_USAGE}");
            return 1;
        }
        let mut request = request(RPCMethod::Swap);
        request.params = Some(std::collections::HashMap::from([
            ("containerA".into(), args[0].clone()),
            ("containerB".into(), args[1].clone()),
        ]));
        let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
            Ok(response) => response,
            Err(_) => {
                println!(
                    "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
                );
                return 0;
            }
        };
        if !response.success {
            println!(
                "❌ Failed: {}",
                response.error.unwrap_or_else(|| "Unknown error".into())
            );
            return 1;
        }
        let data = response.data.unwrap_or_default();
        if data.get("status").and_then(serde_json::Value::as_str) == Some("swapped") {
            println!("✅ Swapped containers {} and {}.", args[0], args[1]);
            return 0;
        }
        let outcome = data
            .get("outcome")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("failed");
        println!("❌ Swap {} and {}: {outcome}", args[0], args[1]);
        return 1;
    }

    let Some(word) = args.first() else {
        println!("{SWAP_USAGE}");
        return 1;
    };
    let valid_direction = spool_domain::FocusCommand::parse(word)
        .and_then(spool_domain::FocusCommand::direction)
        .is_some();
    if !valid_direction {
        println!("{SWAP_USAGE}");
        return 1;
    }
    let mut request = request(RPCMethod::Swap);
    request.params = Some(std::collections::HashMap::from([(
        "direction".into(),
        word.clone(),
    )]));
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 0;
    }
    let data = response.data.unwrap_or_default();
    if data.get("status").and_then(serde_json::Value::as_str) == Some("swapped") {
        let container_a = data
            .get("containerA")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let container_b = data
            .get("containerB")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        println!("✅ Swapped containers {container_a} and {container_b} ({word}).");
        return 0;
    }
    let outcome = data
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("failed");
    if outcome == "noNeighbour" {
        println!("↔️  Swap {word}: no window in that direction.");
        0
    } else {
        println!("❌ Swap {word}: {outcome}");
        1
    }
}

fn focus(args: &[String]) -> i32 {
    let Some(direction) = args.first() else {
        println!(
            "Error: Missing direction. Expected: left, right, up, down, first, last, next, prev"
        );
        return 1;
    };
    let mut request = request(RPCMethod::Focus);
    request.params = Some(std::collections::HashMap::from([(
        "direction".into(),
        direction.clone(),
    )]));
    let client = RpcClient::new(socket_path());
    let response = match client.call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let focused = response
            .data
            .as_ref()
            .and_then(|data| data.get("focusedWindow"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("none");
        println!("✅ Focus shifted {direction}. Current focused window: #{focused}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

fn move_floating(args: &[String]) -> i32 {
    geometry_command(args, RPCMethod::MoveWindow, "Move", "↔️")
}

fn resize_floating(args: &[String]) -> i32 {
    geometry_command(args, RPCMethod::ResizeWindow, "Resize", "⤢")
}

const FLOATING_MOVE_USAGE: &str = "Usage:\n  spool floating move --dx N --dy M    Move the focused floating window by signed pixels";

fn floating(args: &[String]) -> i32 {
    if requests_help(args) {
        println!("{FLOATING_MOVE_USAGE}");
        return 0;
    }
    let Some((dx, dy)) = parse_floating_move_args(args) else {
        println!(
            "Invalid floating move: --dx and --dy must each be provided once as finite numbers."
        );
        println!("{FLOATING_MOVE_USAGE}");
        return 1;
    };
    // Invariant: both components were parsed as finite numbers above.
    #[allow(clippy::expect_used)]
    let command = spool_ipc::FloatingMove::new(dx, dy)
        .expect("finite CLI arguments produce a valid FloatingMove");
    let mut request = request(RPCMethod::FloatingMove);
    request.params = Some(std::collections::HashMap::from([
        ("dx".into(), command.dx.to_string()),
        ("dy".into(), command.dy.to_string()),
    ]));
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let outcome = response
            .data
            .as_ref()
            .and_then(|data| data.get("outcome"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");
        println!("↔️  Floating move: {outcome}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

fn parse_floating_move_args(args: &[String]) -> Option<(f64, f64)> {
    if args.first().map(String::as_str) != Some("move") {
        return None;
    }
    let mut dx = None;
    let mut dy = None;
    let mut index = 1;
    while index < args.len() {
        let slot = match args[index].as_str() {
            "--dx" if dx.is_none() => &mut dx,
            "--dy" if dy.is_none() => &mut dy,
            _ => return None,
        };
        let raw = args.get(index + 1)?;
        let value = raw.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        *slot = Some(value);
        index += 2;
    }
    Some((dx?, dy?))
}

fn geometry_command(args: &[String], method: RPCMethod, label: &str, icon: &str) -> i32 {
    let Some(direction) = args.first() else {
        println!("Error: Missing direction. Expected: left, right, up, down");
        return 1;
    };
    let mut request = request(method);
    request.params = Some(std::collections::HashMap::from([(
        "direction".into(),
        direction.clone(),
    )]));
    let client = RpcClient::new(socket_path());
    let response = match client.call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let outcome = response
            .data
            .as_ref()
            .and_then(|data| data.get("outcome"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");
        println!("{icon}  {label} {direction}: {outcome}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

fn requests_help(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
}

fn tree(args: &[String]) -> i32 {
    if requests_help(args) {
        println!("Usage: spool tree [--json]");
        return 0;
    }
    if args.len() > 1 || args.first().is_some_and(|arg| arg != "--json") {
        println!("Usage: spool tree [--json]");
        return 1;
    }
    let response = match RpcClient::new(socket_path())
        .call(request(RPCMethod::Tree), Duration::from_secs(3))
    {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let data = response.data.unwrap_or_default();
    if args.first().is_some_and(|arg| arg == "--json") {
        match serde_json::to_string_pretty(&data) {
            Ok(json) => println!("{json}"),
            Err(error) => {
                println!("❌ Failed to render tree JSON: {error}");
                return 1;
            }
        }
        return 0;
    }
    let Some(spaces) = data.get("spaces").and_then(serde_json::Value::as_array) else {
        println!("(No initialized Spaces)");
        return 0;
    };
    if spaces.is_empty() {
        println!("(No initialized Spaces)");
        return 0;
    }
    for space in spaces {
        let space_id = space
            .get("spaceId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let display_id = space
            .get("displayId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let current = space
            .get("current")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        println!(
            "Space #{space_id} on {display_id}{}",
            if current { " (current)" } else { "" }
        );
        if let Some(root) = space.get("tree").filter(|value| !value.is_null()) {
            print_container(root, 1);
        } else {
            println!("  (no tiling containers)");
        }
        if let Some(floating) = space.get("floating").and_then(serde_json::Value::as_array)
            && !floating.is_empty()
        {
            println!("  Floating:");
            for container in floating {
                println!(
                    "    {} window={}{}",
                    container
                        .get("containerId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("?"),
                    container
                        .get("windowId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("?"),
                    if container
                        .get("focused")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                    {
                        " (focused)"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    0
}

fn print_container(container: &serde_json::Value, depth: usize) {
    let indent = "  ".repeat(depth);
    let container_id = container
        .get("containerId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("?");
    let focused = if container
        .get("focused")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        " (focused)"
    } else {
        ""
    };
    match container
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
    {
        "leaf" => println!(
            "{indent}{container_id} window={}{focused}",
            container
                .get("windowId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?")
        ),
        "split" => {
            println!(
                "{indent}{container_id} split {} ratios={}{focused}",
                container
                    .get("orientation")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("?"),
                container.get("ratios").cloned().unwrap_or_default()
            );
            for child in container
                .get("children")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                print_container(child, depth + 1);
            }
        }
        _ => println!("{indent}{container_id}"),
    }
}

fn space(args: &[String]) -> i32 {
    const USAGE: &str = "Usage:\n  spool space switch <next|prev|space-id>\n  spool space move <next|prev|space-id> [--follow]";
    if requests_help(args) {
        println!("{USAGE}");
        return 0;
    }
    if args.len() < 2 {
        println!("{USAGE}");
        return 1;
    }
    let action = args[0].as_str();
    let target = args[1].as_str();
    let follow = args.iter().skip(2).any(|arg| arg == "--follow");
    let valid_tail = args
        .iter()
        .skip(2)
        .all(|arg| action == "move" && arg == "--follow");
    if !valid_tail || !matches!(action, "switch" | "move") {
        println!("{USAGE}");
        return 1;
    }
    let mut params = std::collections::HashMap::new();
    if matches!(target, "next" | "prev") {
        params.insert("direction".into(), target.into());
    } else if target.parse::<u64>().is_ok() {
        params.insert("spaceId".into(), target.into());
    } else {
        println!("{USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    let method = if action == "switch" {
        RPCMethod::SwitchSpace
    } else {
        RPCMethod::MoveContainerToSpace
    };
    call_outcome(method, params, "space", target)
}

fn display(args: &[String]) -> i32 {
    const USAGE: &str = "Usage:\n  spool display focus <left|right|up|down|display-id>\n  spool display move <left|right|up|down|display-id> [--follow]  # tiling only";
    if requests_help(args) {
        println!("{USAGE}");
        return 0;
    }
    if args.len() < 2 {
        println!("{USAGE}");
        return 1;
    }
    let action = args[0].as_str();
    let target = args[1].as_str();
    let follow = args.iter().skip(2).any(|arg| arg == "--follow");
    let valid_tail = args
        .iter()
        .skip(2)
        .all(|arg| action == "move" && arg == "--follow");
    if !valid_tail || !matches!(action, "focus" | "move") {
        println!("{USAGE}");
        return 1;
    }
    let mut params = std::collections::HashMap::new();
    if matches!(target, "left" | "right" | "up" | "down") {
        params.insert("direction".into(), target.into());
    } else if !target.is_empty() {
        params.insert("displayId".into(), target.into());
    } else {
        println!("{USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    let method = if action == "focus" {
        RPCMethod::FocusDisplay
    } else {
        RPCMethod::MoveContainerToDisplay
    };
    call_outcome(method, params, "display", target)
}

fn call_outcome(
    method: RPCMethod,
    params: std::collections::HashMap<String, String>,
    kind: &str,
    target: &str,
) -> i32 {
    let mut request = request(method);
    request.params = Some(params);
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(5)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let outcome = response
        .data
        .as_ref()
        .and_then(|data| data.get("outcome"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("failed");
    match outcome {
        "moved" | "switched" | "focused" => {
            println!("✅ {kind} {target}: {outcome}");
            0
        }
        "noop" => {
            println!("↔️  {kind} {target}: no change");
            0
        }
        "noNeighbour" | "noFocusedContainer" => {
            println!("↔️  {kind} {target}: {outcome}");
            0
        }
        other => {
            println!("❌ {kind} {target}: {other}");
            1
        }
    }
}

fn toggle_floating() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::ToggleFloating), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let layer = response
            .data
            .as_ref()
            .and_then(|data| data.get("layer"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("none");
        match layer {
            "tiled" => println!("✅ Focused window is now tiled."),
            "floating" => println!("✅ Focused window is now floating."),
            "none" => println!("↔️  Toggle floating: no switchable window is focused."),
            other => println!("⚠️  Toggle floating: daemon reported an unknown layer '{other}'."),
        }
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct StatusOptions {
    json: bool,
    windows: bool,
}

fn parse_status_options(args: &[String]) -> Option<StatusOptions> {
    let mut options = StatusOptions::default();
    for arg in args {
        match arg.as_str() {
            "--json" if !options.json => options.json = true,
            "--windows" if !options.windows => options.windows = true,
            _ => return None,
        }
    }
    Some(options)
}

fn print_status_usage() {
    println!("Usage: spool status [--json] [--windows]");
    println!();
    println!("  (no flags)  Summarize the daemon, permissions, displays/Spaces, and");
    println!("              visible system windows.");
    println!("  --windows   Print the full cached display/Space/window layout (the");
    println!("              former standalone layout command); read-only, no AX refresh.");
    println!("  --json      Print a machine-readable status payload. With --windows it");
    println!("              also carries the layout snapshot under the 'windows' key.");
    println!();
    println!("Window detail separates two visibility facts:");
    println!("  onscreen=  WindowServer's on-screen fact; it is not Space-scoped, so a");
    println!("             window on another Space can still print onscreen=yes.");
    println!("  visible=   Space-scoped: yes only when the window belongs to a Visible");
    println!("             Space and is on screen; unknown when the Space facts could");
    println!("             not be read.");
}

fn status(args: &[String]) -> i32 {
    if requests_help(args) {
        print_status_usage();
        return 0;
    }
    let Some(options) = parse_status_options(args) else {
        print_status_usage();
        return 1;
    };

    let socket = socket_path();
    let client = RpcClient::new(&socket);

    // `--windows` text output is the layout snapshot alone: it is the removed
    // standalone command's output, and it must stay a read-only view of cached
    // facts, so it never asks the daemon for the status payload or reads AX.
    if options.windows && !options.json {
        return match fetch_dump_snapshot(&client) {
            Ok(snapshot) => {
                print!("{}", status::render_windows(&snapshot));
                0
            }
            Err(error) => {
                println!("❌ {error}");
                1
            }
        };
    }

    let daemon_live = client.is_live();
    let mut daemon_payload = None;
    let daemon = if daemon_live {
        match client.call(request(RPCMethod::Status), Duration::from_secs(3)) {
            Ok(response) => {
                if response.success {
                    daemon_payload = response.data.clone();
                }
                daemon_from_response(response)
            }
            Err(error) => DaemonStatus::Active(Err(error.to_string())),
        }
    } else {
        DaemonStatus::NotRunning
    };

    let windows = if options.windows {
        match fetch_dump_snapshot(&client) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                if options.json {
                    print_status_error_json(daemon_payload, &daemon, &error);
                } else {
                    println!("❌ {error}");
                }
                return 1;
            }
        }
    } else {
        None
    };

    if options.json {
        return match status::render_status_json(daemon_payload, &daemon, windows.as_ref()) {
            Ok(payload) => match serde_json::to_string_pretty(&payload) {
                Ok(json) => {
                    println!("{json}");
                    0
                }
                Err(error) => {
                    println!("❌ Failed to render status JSON: {error}");
                    1
                }
            },
            Err(error) => {
                println!("❌ Failed to render status JSON: {error}");
                1
            }
        };
    }

    let desktop = SystemDesktop::new();
    let local = collect_local(&desktop);
    print!(
        "{}",
        render_status(&local, &daemon, &socket.display().to_string())
    );
    0
}

/// The `dump` RPC stays for probes and real-machine regression even though the
/// CLI no longer exposes a `dump` subcommand. It reads only cached daemon
/// facts: this helper must never fall back to a live AX read or a reconcile.
fn fetch_dump_snapshot(client: &RpcClient) -> Result<spool_ipc::DumpSnapshot, String> {
    let response = client
        .call(request(RPCMethod::Dump), Duration::from_secs(3))
        .map_err(|_| {
            "Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
                .to_string()
        })?;
    if !response.success {
        return Err(format!(
            "Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        ));
    }
    serde_json::from_value::<spool_ipc::DumpSnapshot>(response.data.unwrap_or_default())
        .map_err(|error| format!("Failed to decode dump snapshot: {error}"))
}

/// A `--json` invocation must stay parseable even when the layout snapshot is
/// unreachable; the failure is reported as an `error` key next to the status
/// payload rather than as plain text.
fn print_status_error_json(
    daemon_payload: Option<serde_json::Value>,
    daemon: &DaemonStatus,
    error: &str,
) {
    let mut payload = status::render_status_json(daemon_payload, daemon, None)
        .unwrap_or_else(|_| serde_json::json!({"daemon": "unknown"}));
    payload["error"] = serde_json::Value::String(error.into());
    match serde_json::to_string_pretty(&payload) {
        Ok(json) => println!("{json}"),
        Err(_) => println!("{{\"error\":\"Failed to render status JSON\"}}"),
    }
}

fn toggle() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Toggle), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let enabled = response
            .data
            .as_ref()
            .and_then(|data| data.get("tiling"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        println!(
            "✅ Tiling state toggled: {}",
            if enabled { "Enabled" } else { "Paused" }
        );
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

const LAYOUT_USAGE: &str = "Usage:
  spool layout swap <dir>              Swap focused window with its directional chain neighbour:
                                       left | right | up | down (aliases h | l | k | j)
  spool layout insert <window-id> <slot> Move an existing Window Chain entry to an exact slot
  spool layout profile set <slot> <ratio> Set one current-Space slot ratio where 0 < ratio < 1
  spool layout reset                   Reset the current Space Slot Profile
  spool layout undoReset               Undo the latest current-Space reset if still available";

fn parse_profile_ratio(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|ratio| spool_domain::SlotProfile::is_valid_ratio(*ratio))
}

fn layout(args: &[String]) -> i32 {
    if requests_help(args) {
        println!("{LAYOUT_USAGE}");
        return 0;
    }

    let Some(operation) = args.first().map(String::as_str) else {
        println!("{LAYOUT_USAGE}");
        return 1;
    };
    let mut request = request(RPCMethod::Layout);
    match operation {
        "swap" if args.len() == 2 => {
            let Some(direction) = spool_domain::FocusCommand::parse(&args[1])
                .and_then(spool_domain::FocusCommand::direction)
            else {
                println!("{LAYOUT_USAGE}");
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), direction.as_str().into()),
            ]));
        }
        "insert" if args.len() == 3 => {
            let Ok(window_id) = args[1].parse::<u32>() else {
                println!(
                    "Invalid window ID '{}'; expected an unsigned integer",
                    args[1]
                );
                return 1;
            };
            let Ok(slot) = args[2].parse::<usize>() else {
                println!("Invalid slot '{}'; expected an unsigned integer", args[2]);
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), window_id.to_string()),
                ("slot".into(), slot.to_string()),
            ]));
        }
        "profile" if args.len() == 4 && args[1] == "set" => {
            let Ok(slot) = args[2].parse::<usize>() else {
                println!("Invalid slot '{}'; expected an unsigned integer", args[2]);
                return 1;
            };
            let Some(ratio) = parse_profile_ratio(&args[3]) else {
                println!(
                    "Invalid ratio '{}'; expected a finite number with 0 < ratio < 1",
                    args[3]
                );
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), slot.to_string()),
                ("ratio".into(), ratio.to_string()),
            ]));
        }
        "reset" if args.len() == 1 => {
            request.params = Some(std::collections::HashMap::from([(
                "operation".into(),
                "reset".into(),
            )]));
        }
        "undoReset" if args.len() == 1 => {
            request.params = Some(std::collections::HashMap::from([(
                "operation".into(),
                "undoReset".into(),
            )]));
        }
        _ => {
            println!("{LAYOUT_USAGE}");
            return 1;
        }
    }
    let client = RpcClient::new(socket_path());
    let response = match client.call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }

    let data = response.data.unwrap_or_default();
    let status = data
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let outcome = data
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match (operation, status, outcome) {
        ("swap", "swapped", _) => {
            let container_a = data
                .get("containerA")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            let container_b = data
                .get("containerB")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            println!("✅ Swapped chain windows {container_a} and {container_b}.");
            0
        }
        ("swap", _, "noNeighbour") => {
            println!("↔️  Layout swap: no window in that direction.");
            0
        }
        ("insert", "inserted", _) => {
            let slot = data
                .get("slot")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            println!("✅ Inserted window #{} at slot {slot}.", args[1]);
            0
        }
        ("profile", "applied", _) => {
            println!("✅ Set slot {} ratio to {}.", args[2], args[3]);
            0
        }
        ("reset", "applied", _) => {
            println!("✅ Reset the current Space Slot Profile.");
            0
        }
        ("undoReset", "applied", _) => {
            println!("✅ Restored the Slot Profile saved before reset.");
            0
        }
        (_, _, outcome) if !outcome.is_empty() => {
            println!("❌ Layout {operation}: {outcome}");
            1
        }
        _ => {
            println!("❌ Layout {operation}: missing or invalid response status");
            1
        }
    }
}

fn reconcile() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Reconcile), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let status = response
        .data
        .as_ref()
        .and_then(|data| data.get("status"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match status {
        "ran" => println!("✅ Reconcile ran."),
        "queued" => println!("⏳ Reconcile queued until layout gates open."),
        "disabled" => println!("⏸ Reconcile disabled: tiling is paused."),
        "retrying" => {
            println!("⏳ Reconcile could not read the facts it needed; it did not finish.")
        }
        _ => {
            println!("❌ Invalid reconcile response: missing or unknown status");
            return 1;
        }
    }
    0
}

fn rescue() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Rescue), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 0;
    }
    let data = response.data.unwrap_or_default();
    let Some(scanned) = data.get("scanned").and_then(serde_json::Value::as_u64) else {
        println!(
            "❌ Failed: rescue returned no outcome counts (is the daemon or the CLI out of date? the rescue payload keys changed)"
        );
        return 1;
    };
    let Some(offscreen) = data.get("offscreen").and_then(serde_json::Value::as_u64) else {
        println!(
            "❌ Failed: rescue returned no outcome counts (is the daemon or the CLI out of date? the rescue payload keys changed)"
        );
        return 1;
    };
    let Some(moved) = data.get("moved").and_then(serde_json::Value::as_u64) else {
        println!(
            "❌ Failed: rescue returned no outcome counts (is the daemon or the CLI out of date? the rescue payload keys changed)"
        );
        return 1;
    };
    let Some(unreadable) = data.get("unreadable").and_then(serde_json::Value::as_u64) else {
        println!(
            "❌ Failed: rescue returned no outcome counts (is the daemon or the CLI out of date? the rescue payload keys changed)"
        );
        return 1;
    };
    let summary = RescueSummary::describe(RescueOutcome::new(
        scanned as usize,
        scanned.saturating_sub(unreadable) as usize,
        offscreen as usize,
        moved as usize,
    ));
    println!("{}", summary.message);
    if summary.is_failure { 1 } else { 0 }
}

fn rpc(args: &[String]) -> i32 {
    let Some(method) = args.first() else {
        println!("Usage: spool rpc <method> [key:value ...]");
        return 1;
    };

    let mut params = std::collections::HashMap::new();
    for parameter in &args[1..] {
        if let Some((key, value)) = parameter.split_once(':') {
            params.insert(key.to_owned(), value.to_owned());
        }
    }

    let mut request = RPCRequest {
        id: format!("cli-{}", std::process::id()),
        method: method.clone(),
        params: None,
    };
    request.params = (!params.is_empty()).then_some(params);
    match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
        Ok(response) => match serde_json::to_string(&response) {
            Ok(json) => println!("{json}"),
            Err(error) => println!("❌ RPC call failed: {error}"),
        },
        Err(error) => println!("❌ RPC call failed: {}", swift_style_io_error(&error)),
    }
    0
}

fn swift_style_io_error(error: &std::io::Error) -> String {
    let Some(code) = error.raw_os_error() else {
        return error.to_string();
    };
    let rendered = error.to_string();
    let message = rendered
        .split(" (os error ")
        .next()
        .unwrap_or("Unknown error");
    format!("Error Domain=NSPOSIXErrorDomain Code={code} \"{message}\"")
}

fn quit() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Quit), Duration::from_secs(30)) {
        Ok(response) => response,
        Err(_) => {
            println!("❌ Spool daemon is not running.");
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 0;
    }
    let unrestored = response
        .data
        .as_ref()
        .and_then(|data| data.get("unrestored"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    println!("{}", quit_message(unrestored));
    quit_exit_code(unrestored)
}

/// What `spool quit` prints for one shutdown result. The `unrestored` count
/// also includes a restore pass whose window inventory was unreadable, so a
/// failed enumeration shows up here instead of only in the daemon log.
fn quit_message(unrestored: u64) -> String {
    if unrestored > 0 {
        format!(
            "⚠️  Spool daemon terminated, but {unrestored} window(s) could not be moved back on screen.\n   See `log show --predicate 'subsystem == \"com.spool\"'` for which ones and why."
        )
    } else {
        "✅ Spool daemon terminated.".into()
    }
}

/// A clean quit is exit 0; an incomplete restore is exit 1 so scripts and
/// shell callers can see the failure the warning text describes.
fn quit_exit_code(unrestored: u64) -> i32 {
    i32::from(unrestored > 0)
}

pub(crate) fn request(method: RPCMethod) -> RPCRequest {
    RPCRequest::with_method(format!("cli-{}", std::process::id()), method)
}

pub(crate) fn socket_path() -> PathBuf {
    std::env::var_os("SPOOL_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/spool.sock"))
}

const BUILD_NAME: &str = "Spool (i3wm-style Tiling Window Manager for macOS)";

const HELP: &str = r#"Spool - Modern macOS Tiling Window Manager (Rust + i3wm)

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
  rescue            Recall all offscreen windows back to screen center (does not
                    return a window a rule moved to another Space; use rules undo)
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

fn print_help() {
    println!("{HELP}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample output from a run where the inventory read failed: the CLI
    /// reports the failed pass as a warning and a non-zero exit, never the
    /// clean "terminated" text with exit 0.
    #[test]
    fn quit_reports_an_incomplete_restore_as_a_failure() {
        assert_eq!(quit_exit_code(0), 0);
        assert_eq!(quit_exit_code(8), 1);
        assert_eq!(quit_exit_code(u64::MAX), 1);
    }

    #[test]
    fn quit_output_names_the_unrestored_count_and_not_a_clean_exit() {
        let failed = quit_message(8);
        assert_eq!(quit_exit_code(8), 1);
        assert_eq!(
            failed,
            "⚠️  Spool daemon terminated, but 8 window(s) could not be moved back on screen.\n   See `log show --predicate 'subsystem == \"com.spool\"'` for which ones and why."
        );
        assert!(!failed.contains("✅"));
        assert_eq!(quit_message(0), "✅ Spool daemon terminated.");
    }

    #[test]
    fn status_options_accept_each_flag_once_in_any_order() {
        let args = |raw: &[&str]| raw.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_status_options(&args(&[])),
            Some(StatusOptions::default())
        );
        assert_eq!(
            parse_status_options(&args(&["--json"])),
            Some(StatusOptions {
                json: true,
                windows: false,
            })
        );
        assert_eq!(
            parse_status_options(&args(&["--windows"])),
            Some(StatusOptions {
                json: false,
                windows: true,
            })
        );
        let combined = Some(StatusOptions {
            json: true,
            windows: true,
        });
        assert_eq!(
            parse_status_options(&args(&["--json", "--windows"])),
            combined
        );
        assert_eq!(
            parse_status_options(&args(&["--windows", "--json"])),
            combined
        );
    }

    #[test]
    fn status_options_reject_unknown_and_repeated_flags() {
        let args = |raw: &[&str]| raw.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        for invalid in [
            vec!["--json", "--json"],
            vec!["--windows", "--windows"],
            vec!["--json", "extra"],
            vec!["--windows", "--json", "--json"],
            vec!["--dump"],
        ] {
            assert_eq!(parse_status_options(&args(&invalid)), None, "{invalid:?}");
        }
    }

    #[test]
    fn status_help_and_argument_errors_do_not_need_a_daemon() {
        assert_eq!(status(&["--help".into()]), 0);
        for invalid in [vec!["--json", "--json"], vec!["unexpected"]] {
            let args = invalid
                .iter()
                .map(|arg| arg.to_string())
                .collect::<Vec<_>>();
            assert_eq!(status(&args), 1, "{invalid:?}");
        }
    }

    /// The standalone `dump` subcommand is gone; its layout output is reached
    /// through `status --windows`, and the help text must not offer `dump`.
    #[test]
    fn help_no_longer_lists_a_dump_subcommand() {
        assert!(
            !HELP
                .lines()
                .any(|line| line.trim_start().starts_with("dump")),
            "{HELP}"
        );
        assert!(HELP.contains("status [--windows] [--json]"), "{HELP}");
    }

    #[test]
    fn help_lists_the_rule_recovery_commands_and_distinguishes_rescue() {
        assert!(HELP.contains("rules explain <window-id>"), "{HELP}");
        assert!(HELP.contains("rules undo <window-id>"), "{HELP}");
        assert!(
            HELP.contains("does not\n                    return a window a rule moved"),
            "rescue must not claim rules-undo coverage: {HELP}"
        );
    }

    #[test]
    fn nested_space_and_display_help_do_not_require_a_daemon() {
        for help in ["--help", "-h", "help"] {
            assert_eq!(space(&[help.to_string()]), 0, "space {help}");
            assert_eq!(display(&[help.to_string()]), 0, "display {help}");
            assert_eq!(
                space(&["move".to_string(), help.to_string()]),
                0,
                "space move {help}"
            );
            assert_eq!(
                display(&["move".to_string(), help.to_string()]),
                0,
                "display move {help}"
            );
            assert_eq!(tree(&[help.to_string()]), 0, "tree {help}");
            assert_eq!(layout(&[help.to_string()]), 0, "layout {help}");
            assert_eq!(
                layout(&["swap".to_string(), help.to_string()]),
                0,
                "layout swap {help}"
            );
            assert_eq!(
                layout(&["profile".to_string(), "set".to_string(), help.to_string()]),
                0,
                "layout profile set {help}"
            );
            assert_eq!(floating(&[help.to_string()]), 0, "floating {help}");
            assert_eq!(
                floating(&["move".to_string(), help.to_string()]),
                0,
                "floating move {help}"
            );
        }
    }

    #[test]
    fn floating_move_arguments_require_one_finite_dx_and_dy_pair() {
        assert_eq!(
            parse_floating_move_args(&[
                "move".into(),
                "--dx".into(),
                "-24.5".into(),
                "--dy".into(),
                "13".into(),
            ]),
            Some((-24.5, 13.0))
        );
        assert_eq!(
            parse_floating_move_args(&[
                "move".into(),
                "--dy".into(),
                "13".into(),
                "--dx".into(),
                "-24.5".into(),
            ]),
            Some((-24.5, 13.0))
        );
        for args in [
            vec!["move", "--dx", "1"],
            vec!["move", "--dy", "1"],
            vec!["move", "--dx", "NaN", "--dy", "1"],
            vec!["move", "--dx", "1", "--dy", "inf"],
            vec!["move", "--dx", "1", "--dx", "2"],
            vec!["move", "--dx", "1", "--dy", "2", "extra"],
            vec!["not-move", "--dx", "1", "--dy", "2"],
        ] {
            let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
            assert_eq!(parse_floating_move_args(&args), None, "{args:?}");
        }
    }

    #[test]
    fn profile_ratio_validation_is_strict_and_finite() {
        assert_eq!(parse_profile_ratio("0.25"), Some(0.25));
        assert_eq!(parse_profile_ratio("0.000001"), Some(0.000001));
        assert_eq!(parse_profile_ratio("0.999999"), Some(0.999999));
        for invalid in ["0", "1", "-0.1", "1.1", "NaN", "inf", "not-a-number"] {
            assert_eq!(parse_profile_ratio(invalid), None, "{invalid}");
        }
    }
}
