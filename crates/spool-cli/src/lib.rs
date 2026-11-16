//! Spool command-line interface.

#![forbid(unsafe_code)]

mod config;

use spool_ipc::{RPCRequest, RpcClient};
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
        "quit" => quit(),
        "config" => config::run(&args[1..]),
        unknown => {
            eprintln!("Unknown command: '{unknown}'");
            print_help();
            2
        }
    }
}

fn status() -> i32 {
    let client = RpcClient::new(socket_path());
    if !client.is_live() {
        println!("Daemon State (via Local IPC):      ⚪️ Not Running (start with 'spool run')");
        return 0;
    }

    let response = match client.call(request("status"), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(error) => {
            eprintln!("❌ Failed to query spool daemon: {error}");
            return 1;
        }
    };
    if !response.success {
        eprintln!("❌ Failed: {}", response.error.unwrap_or_default());
        return 1;
    }
    let data = response.data.unwrap_or_default();
    println!("Daemon State (via Local IPC):      🟢 Active");
    println!(
        "  - Version:         {}",
        data.get("version")
            .and_then(|value| value.as_str())
            .unwrap_or("?")
    );
    println!(
        "  - Tiling State:    {}",
        if data.get("tilingEnabled").and_then(|value| value.as_bool()) == Some(true) {
            "Enabled"
        } else {
            "Paused"
        }
    );
    println!(
        "  - Managed Windows: {}",
        data.get("managedWindows")
            .and_then(|value| value.as_str())
            .unwrap_or("0")
    );
    println!(
        "  - Focused Window:  #{}",
        data.get("focusedWindowID")
            .and_then(|value| value.as_str())
            .unwrap_or("none")
    );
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
    println!("Spool lifecycle migration CLI");
    println!("Usage: spool <run|status|quit|config>");
    println!();
    println!("Config Commands (no daemon needed):");
    println!("  spool config path       Print the config file path");
    println!("  spool config check      Evaluate the config without touching any file");
    println!(
        "  spool config reset      Back up the config and replace it with the bundled default"
    );
    println!("  spool config show       Print the bundled default config");
}
