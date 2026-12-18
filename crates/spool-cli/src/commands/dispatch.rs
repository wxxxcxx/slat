use super::daemon::{quit, reconcile, rpc, toggle};
use super::floating::{floating, move_floating, resize_floating, toggle_floating};
use super::fullscreen::fullscreen;
use super::help::print_help;
use super::layout::layout;
use super::navigation::{display, focus, space, swap};
use super::rescue::rescue;
use super::status_cmd::status;
use super::tree::tree;
use super::window_actions::{close_window, quit_app};
use crate::cli::{
    ActionCommand, ActionRulesCommand, DaemonCommand, FloatingCommand, RulesCommand, TopCommand,
};
use crate::{config, rules};

/// Dispatch one already-parsed command tree. Nothing here reads raw strings or
/// decides parse errors: clap owns argument shape, this owns effect.
pub(crate) fn dispatch(command: Option<TopCommand>) -> i32 {
    match command {
        None => status(crate::cli::StatusArgs {
            windows: false,
            json: false,
        }),
        Some(TopCommand::Run) => {
            // `crates/spool/src/main.rs` starts the daemon before calling the
            // CLI library, so reaching this arm means a library caller asked
            // the CLI to run a daemon it cannot start.
            eprintln!("spool: `run` starts the daemon from the `spool` binary, not the CLI");
            1
        }
        Some(TopCommand::Help) => {
            print_help();
            0
        }
        Some(TopCommand::Version) => {
            println!("{}", crate::cli::VERSION_LINE);
            0
        }
        Some(TopCommand::Status(args)) => status(args),
        Some(TopCommand::Rescue(args)) => rescue(args.standalone),
        Some(TopCommand::Config { command }) => config::run(command),
        Some(TopCommand::Rules { command }) => match command {
            RulesCommand::List => rules::list(),
        },
        Some(TopCommand::Action { command }) => match command {
            ActionCommand::Focus(args) => focus(args),
            ActionCommand::Swap(args) => swap(args),
            ActionCommand::Tree(args) => tree(args.json),
            ActionCommand::Space { command } => space(command),
            ActionCommand::Display { command } => display(command),
            ActionCommand::Floating(args) => match args.command {
                FloatingCommand::Move(move_args) => floating(move_args),
            },
            ActionCommand::Move(args) => move_floating(args.direction),
            ActionCommand::Resize(args) => resize_floating(args.direction),
            ActionCommand::Layout { command } => layout(command),
            ActionCommand::Reconcile => reconcile(),
            ActionCommand::ToggleFloating => toggle_floating(),
            ActionCommand::Fullscreen { command } => fullscreen(command),
            ActionCommand::CloseWindow => close_window(),
            ActionCommand::QuitApp => quit_app(),
            ActionCommand::Rules { command } => match command {
                ActionRulesCommand::Explain(args) => rules::explain(&args.window_id),
                ActionRulesCommand::Undo(args) => rules::undo(&args.window_id),
            },
            ActionCommand::Rpc(args) => rpc(args),
        },
        Some(TopCommand::Daemon { command }) => match command {
            DaemonCommand::Quit => quit(),
            DaemonCommand::Toggle => toggle(),
        },
    }
}
