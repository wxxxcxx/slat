use super::*;
use slat_platform_api::legacy::WindowId;

fn surface(id: u32) -> SurfaceId {
    WindowId(id)
}

#[test]
fn allocation_is_monotonic_from_one_and_idempotent_per_surface() {
    let mut registry = WindowIdentityRegistry::new();
    let first = registry.resolve_or_register(surface(100), ProcessId(9));
    let second = registry.resolve_or_register(surface(200), ProcessId(9));
    assert_eq!(first, LogicalWindowId(1));
    assert_eq!(second, LogicalWindowId(2));
    assert_eq!(
        registry.resolve_or_register(surface(100), ProcessId(9)),
        first
    );
    assert_eq!(registry.next_id, 3);
}

#[test]
fn lookups_are_bidirectional() {
    let mut registry = WindowIdentityRegistry::default();
    let logical = registry.resolve_or_register(surface(42), ProcessId(7));
    assert_eq!(registry.logical_id_for_surface(surface(42)), Some(logical));
    assert_eq!(registry.active_surface(logical), Some(surface(42)));
    let binding = registry.binding(logical).unwrap();
    assert_eq!(binding.active_surface, surface(42));
    assert_eq!(binding.pid, ProcessId(7));
    assert_eq!(binding.tab_group_hash, None);
}

#[test]
fn update_tab_group_hash_updates_binding_only_when_present() {
    let mut registry = WindowIdentityRegistry::new();
    let logical = registry.resolve_or_register(surface(1), ProcessId(1));
    registry.update_tab_group_hash(logical, Some(0xabc));
    assert_eq!(
        registry.binding(logical).unwrap().tab_group_hash,
        Some(0xabc)
    );
    registry.update_tab_group_hash(LogicalWindowId(99), Some(1));
    assert!(registry.binding(LogicalWindowId(99)).is_none());
}

#[test]
fn rebind_moves_active_surface_and_retires_old_surface() {
    let mut registry = WindowIdentityRegistry::new();
    let logical = registry.resolve_or_register(surface(10), ProcessId(5));
    let now = Instant::now();
    let old = registry.rebind_surface(logical, surface(11), now);
    assert_eq!(old, Some(surface(10)));
    assert_eq!(registry.active_surface(logical), Some(surface(11)));
    assert_eq!(registry.logical_id_for_surface(surface(10)), None);
    assert_eq!(registry.logical_id_for_surface(surface(11)), Some(logical));
    assert!(registry.is_retired_surface(surface(10)));
    assert_eq!(registry.retired_logical_id(surface(10)), Some(logical));
    // Rebinding to the same surface is a no-op.
    assert_eq!(registry.rebind_surface(logical, surface(11), now), None);
    // Unknown logical ids report no previous surface.
    assert_eq!(
        registry.rebind_surface(LogicalWindowId(99), surface(12), now),
        None
    );
}

#[test]
fn rebinding_back_to_a_retired_surface_clears_retired_marker() {
    let mut registry = WindowIdentityRegistry::new();
    let logical = registry.resolve_or_register(surface(10), ProcessId(5));
    let now = Instant::now();
    registry.rebind_surface(logical, surface(11), now);
    assert!(registry.is_retired_surface(surface(10)));
    let old = registry.rebind_surface(logical, surface(10), now);
    assert_eq!(old, Some(surface(11)));
    assert!(!registry.is_retired_surface(surface(10)));
    assert!(registry.is_retired_surface(surface(11)));
    assert_eq!(registry.logical_id_for_surface(surface(10)), Some(logical));
}

#[test]
fn remove_logical_clears_bindings_and_associated_retired_surfaces() {
    let mut registry = WindowIdentityRegistry::new();
    let logical = registry.resolve_or_register(surface(10), ProcessId(5));
    let other = registry.resolve_or_register(surface(20), ProcessId(6));
    let now = Instant::now();
    registry.rebind_surface(logical, surface(11), now);
    let removed = registry.remove_logical(logical);
    assert_eq!(removed.unwrap().active_surface, surface(11));
    assert!(registry.active_surface(logical).is_none());
    assert_eq!(registry.logical_id_for_surface(surface(11)), None);
    assert!(!registry.is_retired_surface(surface(10)));
    assert_eq!(registry.retired_logical_id(surface(10)), None);
    // The other logical window's mappings are untouched.
    assert_eq!(registry.active_surface(other), Some(surface(20)));
    assert_eq!(registry.logical_id_for_surface(surface(20)), Some(other));
    assert!(registry.remove_logical(logical).is_none());
}

#[test]
fn purge_expired_retired_keeps_fresh_entries() {
    let mut registry = WindowIdentityRegistry::new();
    let logical = registry.resolve_or_register(surface(10), ProcessId(5));
    let t0 = Instant::now();
    registry.rebind_surface(logical, surface(11), t0);
    let ttl = Duration::from_secs(5);
    registry.purge_expired_retired(t0 + Duration::from_secs(4), ttl);
    assert!(registry.is_retired_surface(surface(10)));
    registry.purge_expired_retired(t0 + ttl, ttl);
    assert!(!registry.is_retired_surface(surface(10)));
    assert_eq!(registry.retired_logical_id(surface(10)), None);
}
