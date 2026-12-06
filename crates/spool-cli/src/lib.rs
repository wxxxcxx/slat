#![cfg_attr(test, allow(clippy::expect_used, clippy::panic))]
//! CLI presentation layer: stdout/stderr output is the product, and the render
//! helpers `writeln!`/`write!` into in-memory `String` sinks whose `fmt::Write`
//! impl is infallible; the pervasive `.unwrap()` documents that invariant.
//! Real fallible paths (IPC) surface errors through `run()`'s exit codes.
#![allow(clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used)]
//! Spool command-line interface.

#![forbid(unsafe_code)]

mod cli;
mod commands;
mod config;
mod dump;
mod rpc_helpers;
mod rules;
mod status;
#[cfg(test)]
mod tests;

pub(crate) use rpc_helpers::{request, socket_path};

/// Parse with clap, then dispatch. Help and version go to stdout with exit 0;
/// every other clap error (usage, unknown command, invalid value) goes to
/// stderr with exit 1 so the process never exits 2.
pub fn run(args: &[String]) -> i32 {
    use clap::Parser as _;
    let parsed =
        cli::Cli::try_parse_from(std::iter::once("spool").chain(args.iter().map(String::as_str)));
    match parsed {
        Ok(cli) if cli.version => {
            println!("{}", cli::VERSION_LINE);
            0
        }
        Ok(cli) => commands::dispatch(cli.command),
        Err(error) => match error.kind() {
            clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => {
                print!("{error}");
                0
            }
            _ => {
                eprint!("{error}");
                1
            }
        },
    }
}
