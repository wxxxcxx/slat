use crate::cli::FullscreenCommand;
use crate::rpc_helpers::{call_outcome_string_at, socket_path};
use spool_ipc::RPCMethod;
use std::path::Path;

fn method_and_label(command: FullscreenCommand) -> (RPCMethod, &'static str) {
    match command {
        FullscreenCommand::Enter => (RPCMethod::EnterFullscreen, "enter"),
        FullscreenCommand::Exit => (RPCMethod::ExitFullscreen, "exit"),
        FullscreenCommand::Toggle => (RPCMethod::ToggleFullscreen, "toggle"),
    }
}

pub(super) fn fullscreen(command: FullscreenCommand) -> i32 {
    fullscreen_at(command, &socket_path())
}

pub(crate) fn fullscreen_at(command: FullscreenCommand, socket: &Path) -> i32 {
    let (method, label) = method_and_label(command);
    let Ok(outcome) = call_outcome_string_at(method, socket) else {
        return 1;
    };
    println!("🖥️  Fullscreen {label}: {outcome}");
    0
}
