mod gaps;
mod generation;
mod reads;

#[cfg(test)]
pub(in crate::window_snapshot) use gaps::SKIP_OFFSCREEN_AX_ENUMERATION;
#[cfg(test)]
pub(in crate::window_snapshot) use gaps::{
    enumeration_gap, on_screen_window_counts, real_window_counts, skips_ax_enumeration,
};
#[cfg(test)]
pub(in crate::window_snapshot) use generation::{capture_generation, capture_with};
#[cfg(all(test, debug_assertions))]
pub(in crate::window_snapshot) use reads::{CAPTURE_STALL_ENV, system_probe_capture_stall};
#[cfg(test)]
pub(in crate::window_snapshot) use reads::{GenerationReads, focused_snapshot};
pub(in crate::window_snapshot) use reads::{capture, capture_focused_within};
