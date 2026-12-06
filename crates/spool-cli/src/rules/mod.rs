//! `spool rules`: list the rules in effect (offline), and the daemon-backed
//! `explain` / `undo` actions.
//!
//! `list` reads the same canonical config document the daemon reads and needs
//! no daemon: the order and the normalized `match`/`action` are static facts.
//! `explain` and `undo` ask the daemon, which owns the session Decision and the
//! live Space membership.

mod commands;
mod render;
#[cfg(test)]
mod tests;

pub(crate) use commands::{explain, list, undo};
pub(crate) use render::render_rules;
