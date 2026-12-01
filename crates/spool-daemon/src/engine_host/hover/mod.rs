//! Slot Drag Handle hover reveal (ADR-0043 §5).
//!
//! Two pieces live here:
//!
//! - [`HandleRevealMachine`]: the pure reveal state machine. It consumes
//!   pointer-membership events ("the pointer is / is not inside the handle's
//!   visible region") and an injected clock, and owns only the debounce
//!   timing. The constants come from `spool-domain::presentation` — the
//!   single source for the 80 ms enter and 150 ms exit baselines.
//! - [`SlotHandleHover`]: the daemon's per-handle hover state: the last
//!   computed visible difference (ADR-0043 §2), the machine, and the dirty
//!   flag the recompute triggers (placement change, window-stack change,
//!   layout pass) converge on.

mod machine;
mod slot;
#[cfg(test)]
mod tests;

#[cfg(test)]
use machine::{HandleRevealMachine, RevealState};
pub(crate) use slot::{SlotHandleHover, occludes_slot_handle};
