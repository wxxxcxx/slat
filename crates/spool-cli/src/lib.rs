//! Spool command-line interface.

#![forbid(unsafe_code)]

mod config;
mod status;

use spool_domain::SplitOrientation;
use spool_ipc::{RPCRequest, RpcClient};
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
            println!("spool {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "status" => status(),
        "focus" => focus(&args[1..]),
        "toggle" => toggle(),
        "layout" => layout(&args[1..]),
        "reconcile" => reconcile(),
        "quit" => quit(),
        "config" => config::run(&args[1..]),
        unknown => {
            eprintln!("Unknown command: '{unknown}'");
            print_help();
            2
        }
    }
}

fn focus(args: &[String]) -> i32 {
    let Some(direction) = args.first() else {
        println!(
            "Error: Missing direction. Expected: left, right, up, down, parent, child, next, prev"
        );
        return 1;
    };
    let mut request = request("focus");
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

fn status() -> i32 {
    let socket = socket_path();
    let desktop = SystemDesktop::new();
    let local = collect_local(&desktop);
    let client = RpcClient::new(&socket);
    let daemon = if client.is_live() {
        match client.call(request("status"), Duration::from_secs(3)) {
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
    let response = match client.call(request("toggle"), Duration::from_secs(3)) {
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

    let mut request = request("layout");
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
    let response = match client.call(request("reconcile"), Duration::from_secs(3)) {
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
        other => {
            println!("❌ Invalid reconcile response status '{other}'");
            return 1;
        }
    }
    0
}

fn quit() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request("quit"), Duration::from_secs(30)) {
        Ok(response) => response,
        Err(error) => {
            eprintln!("❌ Spool daemon is not running ({error}).");
            return 1;
        }
    };
    if !response.success {
        eprintln!("❌ Failed: {}", response.error.unwrap_or_default());
        return 1;
    }
    println!("✅ Spool daemon terminated.");
    0
}

fn request(method: &str) -> RPCRequest {
    RPCRequest {
        id: format!("cli-{}", std::process::id()),
        method: method.into(),
        params: None,
    }
}

fn socket_path() -> PathBuf {
    std::env::var_os("SPOOL_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/spool.sock"))
}

fn print_help() {
    println!("Spool CLI");
    println!("Usage: spool <run|status|focus|reconcile|toggle|layout|quit|config>");
    println!(
        "  spool focus <dir>       Move focus: left | right | up | down | parent | child | next | prev | floating | tiling"
    );
    println!("  spool reconcile         Reconcile system facts without rebuilding the tree");
    println!("  spool toggle            Toggle tiling on/off (enable / pause)");
    println!("  spool layout <orient>   Flip the focused container's orientation chain");
    println!();
    println!("Config Commands (no daemon needed):");
    println!("  spool config path       Print the config file path");
    println!("  spool config check      Evaluate the config without touching any file");
    println!(
        "  spool config reset      Back up the config and replace it with the bundled default"
    );
    println!("  spool config show       Print the bundled default config");
}
