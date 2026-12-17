//! Transitional 1:1 bridge between OS surface identity and logical identity.
//! Ticket 02 replaces these with `WindowIdentityRegistry` resolution.

use spool_domain::{LogicalWindowId, WindowId};
use std::collections::BTreeSet;

pub(crate) fn legacy_surface_to_logical(id: WindowId) -> LogicalWindowId {
    LogicalWindowId(u64::from(id.0))
}

pub(crate) fn legacy_logical_to_surface(id: LogicalWindowId) -> WindowId {
    debug_assert!(
        id.0 <= u64::from(u32::MAX),
        "logical window id exceeds the transitional surface range"
    );
    WindowId(u32::try_from(id.0).unwrap_or(u32::MAX))
}

pub(crate) fn surface_set(ids: &BTreeSet<LogicalWindowId>) -> BTreeSet<WindowId> {
    ids.iter()
        .map(|id| legacy_logical_to_surface(*id))
        .collect()
}

pub(crate) fn logical_vec(ids: &[WindowId]) -> Vec<LogicalWindowId> {
    ids.iter()
        .map(|id| legacy_surface_to_logical(*id))
        .collect()
}

pub(crate) fn surface_vec(ids: &[LogicalWindowId]) -> Vec<WindowId> {
    ids.iter()
        .map(|id| legacy_logical_to_surface(*id))
        .collect()
}

pub(crate) fn surface_pass_writes<T: Copy>(writes: &[(LogicalWindowId, T)]) -> Vec<(WindowId, T)> {
    writes
        .iter()
        .map(|(id, value)| (legacy_logical_to_surface(*id), *value))
        .collect()
}
