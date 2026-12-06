use super::daemon::{quit, reconcile, rpc, toggle};
use super::floating::{floating, move_floating, resize_floating, toggle_floating};
use super::help::{BUILD_NAME, print_help};
use super::layout::layout;
use super::navigation::{display, focus, space, swap};
use super::rescue::rescue;
use super::status_cmd::status;
use super::tree::tree;
use crate::{config, rules};

pub(crate) fn run(args: &[String]) -> i32 {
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
        "rescue" => rescue(&args[1..]),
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
