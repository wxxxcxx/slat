//! Spool command-line interface.

#![forbid(unsafe_code)]

mod config;
mod status;

use spool_domain::{RescueOutcome, RescueSummary, SplitOrientation};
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
        "status" => status(),
        "focus" => focus(&args[1..]),
        "swap" => swap(&args[1..]),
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

const SWAP_USAGE: &str = "Usage:\n  spool swap <dir>              Swap the focused window with the nearest window in that\n                                direction: left | right | up | down (aliases h | l | k | j)\n  spool swap <id1> <id2>        Swap positions of two explicit window IDs";

fn swap(args: &[String]) -> i32 {
    if args.len() >= 2 {
        let mut request = request(RPCMethod::Swap);
        request.params = Some(std::collections::HashMap::from([
            ("windowA".into(), args[0].clone()),
            ("windowB".into(), args[1].clone()),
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
            println!("✅ Swapped windows #{} and #{}.", args[0], args[1]);
        } else {
            println!(
                "❌ Failed: {}",
                response.error.unwrap_or_else(|| "Unknown error".into())
            );
        }
        return 0;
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
    if data.get("outcome").and_then(serde_json::Value::as_str) == Some("noNeighbour") {
        println!("↔️  Swap {word}: no window in that direction.");
    } else {
        let window_a = data
            .get("windowA")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let window_b = data
            .get("windowB")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        println!("✅ Swapped windows #{window_a} and #{window_b} ({word}).");
    }
    0
}

fn focus(args: &[String]) -> i32 {
    let Some(direction) = args.first() else {
        println!(
            "Error: Missing direction. Expected: left, right, up, down, parent, child, next, prev"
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

fn status() -> i32 {
    let socket = socket_path();
    let desktop = SystemDesktop::new();
    let local = collect_local(&desktop);
    let client = RpcClient::new(&socket);
    let daemon = if client.is_live() {
        match client.call(request(RPCMethod::Status), Duration::from_secs(3)) {
            Ok(response) => daemon_from_response(response),
            Err(error) => DaemonStatus::Active(Err(error.to_string())),
        }
    } else {
        DaemonStatus::NotRunning
    };
    print!(
        "{}",
        render_status(&local, &daemon, &socket.display().to_string())
    );
    0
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
  spool layout <orient>         Flip the focused container's orientation chain:
                                horizontal | vertical";

fn layout(args: &[String]) -> i32 {
    let Some(word) = args.first() else {
        println!("{LAYOUT_USAGE}");
        return 1;
    };
    if args.len() != 1 || SplitOrientation::parse(word).is_none() {
        println!("{LAYOUT_USAGE}");
        return 1;
    }

    let mut request = request(RPCMethod::Layout);
    request.params = Some(std::collections::HashMap::from([(
        "orientation".into(),
        word.clone(),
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
        let data = response.data.unwrap_or_default();
        let status = data
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let orientation = data
            .get("orientation")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(word);
        if status == "unchanged" {
            println!(
                "↔️  Layout unchanged: focused container's ancestor split is already {orientation}."
            );
        } else {
            println!("✅ Flipped orientation chain for focused container (target: {orientation}).");
        }
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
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
    if unrestored > 0 {
        println!(
            "⚠️  Spool daemon terminated, but {unrestored} window(s) could not be moved back on screen."
        );
        println!(
            "   See `log show --predicate 'subsystem == \"com.spool\"'` for which ones and why."
        );
    } else {
        println!("✅ Spool daemon terminated.");
    }
    0
}

fn request(method: RPCMethod) -> RPCRequest {
    RPCRequest::with_method(format!("cli-{}", std::process::id()), method)
}

fn socket_path() -> PathBuf {
    std::env::var_os("SPOOL_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/spool.sock"))
}

const BUILD_NAME: &str = "Spool (i3wm-style Tiling Window Manager for macOS)";

fn print_help() {
    println!(
        r#"Spool - Modern macOS Tiling Window Manager (Rust + i3wm)

Usage: spool <command> [arguments]

Daemon Commands:
  run               Start the Spool core daemon with Local IPC / RPC server (default)

CLI -> Local IPC / RPC Commands (interacts with running daemon):
  status            Check daemon status, system permissions, and managed window constraints
  focus <dir>       Move focus: left | right | up | down | parent | child | next | prev
  focus floating    Move focus into the floating layer (most recently used float)
  focus tiling      Move focus back to the tiling layer
  move <dir>        Nudge the focused floating window 20px: left | right | up | down
  resize <dir>      Grow/shrink the focused floating window 20px: left | right | up | down
  reconcile         Reconcile system facts without rebuilding the existing layout (default: ⌥⌘R)
  toggle            Toggle tiling on/off (enable / pause)
  toggleFloating    Toggle the focused window between the tiling tree and the floating layer
  rescue            Recall all offscreen windows back to screen center
  swap <dir>        Swap the focused window with the nearest window in that
                    direction: left | right | up | down (aliases h | l | k | j)
  swap <id1> <id2>  Swap positions of two windows in the container tree
  layout <orient>   Flip the focused container's orientation chain: horizontal | vertical
  quit              Gracefully terminate the running daemon
  rpc <method> [k:v] Send a custom JSON-RPC request over the local IPC socket

Config Commands (operate on ~/.config/spool/init.lua, no daemon needed):
  config path       Print the config file path
  config check      Evaluate the config without touching any file
  config reset      Back up the current config and replace it with the bundled default
  config show       Print the bundled default config

Application:
  SpoolApp          Run the staged MenuBar status item GUI application:
                    $ ./scripts/build && .build/product/SpoolApp"#
    );
}
