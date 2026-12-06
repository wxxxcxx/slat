//! Debug-only startup seams: the e2e fixtures and the restore probe seeds.
//!
//! Every item here is `#[cfg(debug_assertions)]`, and its callers in `wiring`
//! sit under the same gate, so a release build neither compiles these seeds
//! nor the branch that would call them. Nothing here needs a release fallback:
//! a release desktop has no fixture to answer with.

#[cfg(debug_assertions)]
pub(crate) fn restore_probe_window_ids() -> Option<Vec<spool_domain::WindowId>> {
    crate::debug_seam::system_probe_window_ids().map(|window_ids| window_ids.into_iter().collect())
}

#[cfg(debug_assertions)]
pub(crate) fn restore_probe_target_window()
-> Option<(spool_domain::SpaceId, spool_domain::WindowId)> {
    let space = std::env::var("SPOOL_SYSTEM_PROBE_TARGET_SPACE_ID")
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(spool_domain::SpaceId)?;
    let window_id = std::env::var("SPOOL_SYSTEM_PROBE_TARGET_WINDOW_ID")
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
        .map(spool_domain::WindowId)?;
    Some((space, window_id))
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_focus_tree() -> bool {
    std::env::var_os("SPOOL_E2E_FOCUS_TREE").is_some_and(|value| value == "1")
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_floating_tree() -> bool {
    std::env::var_os("SPOOL_E2E_FLOATING_TREE").is_some_and(|value| value == "1")
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_geometry_outcomes() -> Vec<spool_domain::GeometryOutcome> {
    std::env::var("SPOOL_E2E_FLOATING_GEOMETRY")
        .unwrap_or_default()
        .split(',')
        .filter_map(|word| match word.trim() {
            "applied" => Some(spool_domain::GeometryOutcome::Applied),
            "refused" => Some(spool_domain::GeometryOutcome::Refused),
            _ => None,
        })
        .collect()
}
