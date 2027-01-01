mod memory;
mod mismatch;

pub(super) use memory::in_place;
pub use memory::{LayoutMemory, LayoutMemoryExt};
pub(super) use mismatch::{
    MismatchOutcome, MismatchReport, emit_window_error, handle_mismatch, report_clamped,
    report_error, report_frame_mismatch, report_standin_dismissal,
};
#[cfg(test)]
pub(super) use slat_core::CLAMPED_RETRY_LIMIT;
pub(super) use slat_core::MismatchProgress;
