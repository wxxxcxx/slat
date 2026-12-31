//! Debug-only startup seams: the e2e fixtures and the restore probe seeds.
//!
//! Every item here is `#[cfg(debug_assertions)]`, and its callers in `wiring`
//! sit under the same gate, so a release build neither compiles these seeds
//! nor the branch that would call them. Nothing here needs a release fallback:
//! a release desktop has no fixture to answer with.

#[cfg(debug_assertions)]
pub(crate) fn restore_probe_window_ids() -> Option<Vec<slat_platform_api::legacy::WindowId>> {
    crate::debug_seam::system_probe_window_ids().map(|window_ids| window_ids.into_iter().collect())
}

#[cfg(debug_assertions)]
pub(crate) fn restore_probe_target_window() -> Option<(
    slat_platform_api::legacy::SpaceId,
    slat_platform_api::legacy::WindowId,
)> {
    let space = std::env::var("SLAT_SYSTEM_PROBE_TARGET_SPACE_ID")
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(slat_platform_api::legacy::SpaceId)?;
    let window_id = std::env::var("SLAT_SYSTEM_PROBE_TARGET_WINDOW_ID")
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
        .map(slat_platform_api::legacy::WindowId)?;
    Some((space, window_id))
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_focus_tree() -> bool {
    std::env::var_os("SLAT_E2E_FOCUS_TREE").is_some_and(|value| value == "1")
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_floating_tree() -> bool {
    std::env::var_os("SLAT_E2E_FLOATING_TREE").is_some_and(|value| value == "1")
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_geometry_outcomes() -> Vec<slat_platform_api::legacy::GeometryOutcome> {
    std::env::var("SLAT_E2E_FLOATING_GEOMETRY")
        .unwrap_or_default()
        .split(',')
        .filter_map(|word| match word.trim() {
            "applied" => Some(slat_platform_api::legacy::GeometryOutcome::Applied),
            "refused" => Some(slat_platform_api::legacy::GeometryOutcome::Refused),
            _ => None,
        })
        .collect()
}
