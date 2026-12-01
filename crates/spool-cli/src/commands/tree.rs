use crate::rpc_helpers::{request, requests_help, socket_path};
use spool_ipc::{RPCMethod, RpcClient};
use std::time::Duration;

pub(crate) fn tree(args: &[String]) -> i32 {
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
