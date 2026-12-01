#![cfg_attr(test, allow(clippy::expect_used, clippy::panic))]
// CLI presentation layer: stdout/stderr output is the product, and the render
// helpers `writeln!`/`write!` into in-memory `String` sinks whose `fmt::Write`
// impl is infallible; the pervasive `.unwrap()` documents that invariant.
// Real fallible paths (IPC) surface errors through `run()`'s exit codes.
#![allow(clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used)]
//! Spool command-line interface.

#![forbid(unsafe_code)]

mod commands;
mod config;
mod dump;
mod rpc_helpers;
mod rules;
mod status;
#[cfg(test)]
mod tests;

pub(crate) use rpc_helpers::{request, socket_path};

pub fn run(args: &[String]) -> i32 {
    commands::run(args)
}
