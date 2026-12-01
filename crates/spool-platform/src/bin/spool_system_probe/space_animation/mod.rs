//! `RM-SPACE-003`: real-machine evidence for the three Space Switch modes.
//!
//! The sampler is probe-only. Every switch goes through
//! [`SystemDesktop::switch_space`], so the mode's event construction, 2 s
//! deadline and ADR-0033 readback (current Space reached + no stale
//! WindowServer menu bar) are exactly the production ones. The sampling
//! thread only *observes* the WindowServer's per-Space menu bar (owner
//! `Window Server`, layer 24) at ~16 ms, as prototype.md specifies.
//!
//! Each scenario uses a fresh temporary daemon with a config file in the
//! probe's own temp directory. No user config is read or written.

mod daemon;
mod probe;
mod sampler;

pub(super) use probe::probe_space_animation_modes;
