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
//! - [`SlotHandlePresenter`]: the production interface over one handle's
//!   visibility verdict. It owns the hover state and the expensive half of a
//!   refresh (hit-test-order read, occluder filter, fail-closed pointer
//!   read); callers decide when to refresh and where the placement goes.

mod divider;
mod machine;
mod present;
mod slot;
mod target;
#[cfg(test)]
mod tests;

pub(crate) use divider::SplitDividerPresenter;
#[cfg(test)]
use machine::{HandleRevealMachine, RevealState};
pub(crate) use present::HandleFrameReading;
pub(crate) use present::{HandleRead, SlotHandlePresenter};
#[cfg(test)]
pub(crate) use slot::SlotHandleHover;
// The occlusion rules and the reveal-region predicate are facts about the
// carrier geometry, not about this module's presenter: `overlay_reveal`
// (ticket 147/01) re-uses them instead of restating them.
pub(crate) use slot::{occludes_below_normal_carrier, occludes_dragging_carrier, reveal_contains};
