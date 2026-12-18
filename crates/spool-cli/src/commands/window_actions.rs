use crate::rpc_helpers::{call_outcome_string_at, socket_path};
use spool_ipc::RPCMethod;
use std::path::Path;

pub(super) fn close_window() -> i32 {
    close_window_at(&socket_path())
}

pub(crate) fn close_window_at(socket: &Path) -> i32 {
    window_action_outcome(RPCMethod::CloseWindow, "Close window", socket)
}

pub(super) fn quit_app() -> i32 {
    quit_app_at(&socket_path())
}

pub(crate) fn quit_app_at(socket: &Path) -> i32 {
    window_action_outcome(RPCMethod::QuitApp, "Quit app", socket)
}

fn window_action_outcome(method: RPCMethod, label: &str, socket: &Path) -> i32 {
    let Ok(outcome) = call_outcome_string_at(method, socket) else {
        return 1;
    };
    println!("{label}: {outcome}");
    0
}
