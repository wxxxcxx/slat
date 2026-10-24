//! Window identity admission and layout capability, independent of application purpose.
//!
//! Two decisions live behind this module, in their own files because they
//! answer separate questions with separate inputs:
//!
//! - [`admission_with_fallback`]: is this native element a window Spool
//!   manages at all? Three-valued (`Track` / `Ignore` / `Defer`), driven by the
//!   element's identity and by window evidence. Its pure base rule (`admission`)
//!   sits beside it and is not part of the crate-facing surface.
//! - [`layout`]: for a managed window, tile or float? Driven by a placement
//!   preference, the standard subrole used for automatic tiling eligibility,
//!   and the application's AX capabilities.
//!
//! They meet at exactly one point, and it is data rather than a shared code
//! path: `Admission::Track` carries the `InitialPlacement` the window starts
//! from, and the layout decision is free to override it. The paths through both
//! are drawn in `docs/WINDOW_POLICY.md`.

mod admission;
mod layout;

pub(crate) use admission::{
    Admission, FallbackEvidence, InitialPlacement, Parent, admission_with_fallback,
    non_window_role, system_chrome,
};
pub(crate) use layout::{FloatReason, LayoutDecision, capability, placement};
