//! Transitional 1:1 bridge between OS surface identity and logical identity.
//! Ticket 02 replaces these with `WindowIdentityRegistry` resolution.

use slat_platform_api::legacy::{LogicalWindowId, WindowId};

pub(crate) fn legacy_surface_to_logical(surface: WindowId) -> LogicalWindowId {
    LogicalWindowId(u64::from(surface.0))
}

pub(crate) fn legacy_logical_to_surface(logical: LogicalWindowId) -> WindowId {
    debug_assert!(
        logical.0 <= u64::from(u32::MAX),
        "logical window id exceeds the transitional surface range"
    );
    WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
}
