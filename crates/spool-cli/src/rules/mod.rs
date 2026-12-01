//! `spool rules`: list the rules in effect, explain one window's decision, and
//! undo a rule move.
//!
//! `list` reads the same canonical config document the daemon reads and needs
//! no daemon: the order and the normalized `match`/`action` are static facts.
//! `explain` and `undo` ask the daemon, which owns the session Decision and the
//! live Space membership.

mod commands;
mod render;
#[cfg(test)]
mod tests;

pub(crate) use commands::run;
pub(crate) use render::render_rules;
