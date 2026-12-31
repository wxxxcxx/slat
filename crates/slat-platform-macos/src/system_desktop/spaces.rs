use super::desktop::SystemDesktop;
use crate::accessibility;
use crate::appkit;
use crate::cg;
use crate::skylight;
use crate::window_snapshot::InvalidationScope;
use crate::window_space_worker;
use slat_platform_api::legacy::{
    DisplayAndSpaceReading, DisplayId, DisplayInfo, PermissionReading, PermissionStatus,
    PointerReading, PointerWriting, ReadError, SpaceId, SpaceInfo, SpaceSwitchOutcome,
    SpaceSwitching, WindowId, WindowSpaceMoveOutcome, WindowSpaceMoving,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

impl PermissionReading for SystemDesktop {
    fn permissions(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: accessibility::accessibility_granted(),
            screen_capture_granted: cg::screen_capture_granted(),
        }
    }
}

impl DisplayAndSpaceReading for SystemDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let screens = appkit::displays().map_err(ReadError::Unavailable)?;
        let managed = skylight::managed_display_spaces().ok();
        let managed_by_id: HashMap<_, _> = managed
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| (entry.display_id.0.clone(), entry))
                    .collect()
            })
            .unwrap_or_default();
        Ok(screens
            .into_iter()
            .map(|screen| {
                let screen_id = screen.display_id.clone();
                let matched = screen_id
                    .as_ref()
                    .and_then(|id| managed_by_id.get(&id.0).copied())
                    .or_else(|| {
                        screen
                            .is_main
                            .then(|| managed_by_id.get("Main").copied())
                            .flatten()
                    });
                let spaces = matched.map(|entry| {
                    entry
                        .spaces
                        .iter()
                        .map(|(space_id, kind)| SpaceInfo {
                            id: *space_id,
                            kind: *kind,
                        })
                        .collect::<Vec<_>>()
                });
                DisplayInfo {
                    id: matched
                        .map(|entry| entry.display_id.clone())
                        .or(screen_id)
                        .unwrap_or_else(|| DisplayId(screen.name.clone())),
                    frame: screen.frame,
                    visible_frame: screen.visible_frame,
                    menu_bar_height: screen.menu_bar_height,
                    spaces,
                    current_space: matched.and_then(|entry| entry.current_space),
                    name: screen.name,
                    is_active: screen.is_main,
                }
            })
            .collect())
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| {
                candidate
                    .spaces
                    .map(|spaces| spaces.into_iter().map(|space| space.id).collect())
            }))
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| candidate.current_space))
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .map(|candidate| candidate.menu_bar_height))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        skylight::active_space().map(Some)
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        skylight::spaces_for_window(window_id).map(Some)
    }
}

impl PointerReading for SystemDesktop {
    fn pointer_location(&self) -> Result<slat_platform_api::legacy::Point, ReadError> {
        appkit::pointer_location().map_err(ReadError::Unavailable)
    }
}

impl PointerWriting for SystemDesktop {
    fn warp_pointer(&self, point: slat_platform_api::legacy::Point) -> Result<(), ReadError> {
        let result = objc2_core_graphics::CGWarpMouseCursorPosition(
            objc2_core_foundation::CGPoint::new(point.x, point.y),
        );
        if result == objc2_core_graphics::CGError::Success {
            Ok(())
        } else {
            Err(ReadError::Platform(format!(
                "CGWarpMouseCursorPosition returned {result:?}"
            )))
        }
    }
}

impl WindowSpaceMoving for SystemDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let outcome = window_space_worker::move_windows_to_space(window_ids, space);
        self.invalidate_window_snapshot(InvalidationScope::Inventory);
        outcome
    }
}

impl SpaceSwitching for SystemDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: slat_platform_api::legacy::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let outcome = match &self.switch_interrupt {
            Some(flag) => {
                skylight::switch_space(space, display, mode, duration_ms, origin, &|| {
                    flag.load(Ordering::Relaxed)
                })
            }
            None => skylight::switch_space(space, display, mode, duration_ms, origin, &|| false),
        };
        self.invalidate_window_snapshot(InvalidationScope::Inventory);
        outcome
    }
}

pub(super) fn rects_intersect(
    display: slat_platform_api::legacy::Rect,
    window: Option<slat_platform_api::legacy::Rect>,
) -> bool {
    let Some(window) = window else {
        return false;
    };
    window.origin.x < display.origin.x + display.size.width
        && window.origin.x + window.size.width > display.origin.x
        && window.origin.y < display.origin.y + display.size.height
        && window.origin.y + window.size.height > display.origin.y
}
