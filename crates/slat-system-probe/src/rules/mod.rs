//! RM-RULES-001: a real window rule places a newly created helper window into
//! a target Space and slot, and a rule that cannot resolve its target leaves
//! the window in place with a readable failure.

mod adopt;
mod common;
mod explain;
mod ignore_and_rules;
mod space_prep;
#[cfg(test)]
mod tests;
mod undo_and_disabled;

pub(super) use adopt::probe_window_rule_adopt_existing;
pub(super) use ignore_and_rules::{probe_window_rule_ignore, probe_window_rules};
pub(super) use space_prep::{ProbeSpacePrep, prepare_probe_space, restore_probe_space};
pub(super) use undo_and_disabled::{probe_window_rule_disabled, probe_window_rule_undo};
