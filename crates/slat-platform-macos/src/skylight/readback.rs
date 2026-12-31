use super::api::{ManagedDisplaySpaces, spaces_for_window};
use slat_platform_api::legacy::{DisplayId, SpaceId};
use std::collections::BTreeSet;

/// The WindowServer's menu-bar window for one Space. Two of these on screen at
/// once, belonging to different Spaces, is the composite state this switch
/// must never leave behind.
const WINDOW_SERVER_OWNER: &str = "Window Server";
const MENU_BAR_LAYER: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompositeVerdict {
    /// Every on-screen menu bar belongs to a Space that is currently shown.
    Settled,
    /// A menu bar of a Space that is not currently shown is still on screen:
    /// the WindowServer is compositing both Spaces.
    Stale,
    /// The composite could not be read, so it cannot be called settled.
    Unreadable,
}

pub(super) fn readback_settled(
    inventory: &[ManagedDisplaySpaces],
    display: &DisplayId,
    target: SpaceId,
) -> bool {
    let Some(entry) = inventory
        .iter()
        .find(|candidate| &candidate.display_id == display)
    else {
        return false;
    };
    entry.current_space == Some(target) && composite_verdict(inventory) == CompositeVerdict::Settled
}

/// Whether the WindowServer is still compositing a Space that is not currently
/// shown on any display.
///
/// The per-Space menu bar is the WindowServer's own window (`layer` 24), so its
/// presence is a fact about the composite rather than about any application.
/// A menu bar whose Space list misses every currently shown Space means the
/// departed Space is still being drawn.
fn composite_verdict(inventory: &[ManagedDisplaySpaces]) -> CompositeVerdict {
    let visible = inventory
        .iter()
        .filter_map(|display| display.current_space)
        .collect::<BTreeSet<_>>();
    if visible.is_empty() {
        return CompositeVerdict::Unreadable;
    }
    let Ok(windows) = crate::cg::enumerate_on_screen() else {
        return CompositeVerdict::Unreadable;
    };
    for window in windows {
        let is_menu_bar = window.app_name.as_deref() == Some(WINDOW_SERVER_OWNER)
            && window
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.raw_layer == MENU_BAR_LAYER);
        if !is_menu_bar {
            continue;
        }
        let Ok(spaces) = spaces_for_window(window.id) else {
            // A menu bar whose membership cannot be read is not evidence that
            // the composite is clean (ADR-0032: unreadable is not healthy).
            return CompositeVerdict::Unreadable;
        };
        if menu_bar_is_stale(&spaces, &visible) {
            return CompositeVerdict::Stale;
        }
    }
    CompositeVerdict::Settled
}

pub(super) fn menu_bar_is_stale(menu_bar_spaces: &[SpaceId], visible: &BTreeSet<SpaceId>) -> bool {
    !menu_bar_spaces.is_empty() && menu_bar_spaces.iter().all(|space| !visible.contains(space))
}
