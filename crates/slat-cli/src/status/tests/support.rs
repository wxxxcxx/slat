use super::super::{DaemonDetails, StatusDisplay};
use slat_platform_api::legacy::{
    DisplayId, DisplayInfo, LiveWindow, PermissionReading, PermissionStatus, ReadError, Rect,
    SpaceId, SpaceInfo, SpaceType, Window, WindowFilterOptions, WindowId, WindowLayer,
    WindowLimits, WindowReading,
};

pub(super) struct FakeDesktop {
    pub(super) windows_result: Result<Vec<(Window, LiveWindow, WindowLimits)>, ReadError>,
    pub(super) accessibility: bool,
}

impl PermissionReading for FakeDesktop {
    fn permissions(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: self.accessibility,
            screen_capture_granted: false,
        }
    }
}

impl WindowReading for FakeDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        self.windows_result
            .as_ref()
            .map(|windows| {
                windows
                    .iter()
                    .map(|(window, _, _)| window.clone())
                    .collect()
            })
            .map_err(Clone::clone)
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        self.windows_result
            .as_ref()
            .map(|windows| {
                windows
                    .iter()
                    .find(|(window, _, _)| window.id == window_id)
                    .map(|(_, live, _)| live.clone())
            })
            .map_err(Clone::clone)
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        self.windows_result
            .as_ref()
            .map(|windows| {
                windows
                    .iter()
                    .find(|(window, _, _)| window.id == window_id)
                    .map(|(_, _, limits)| *limits)
                    .unwrap_or_default()
            })
            .map_err(Clone::clone)
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(
        &self,
        _point: slat_platform_api::legacy::Point,
    ) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

impl slat_platform_api::legacy::DisplayAndSpaceReading for FakeDesktop {
    fn displays(&self) -> Result<Vec<slat_platform_api::legacy::DisplayInfo>, ReadError> {
        Ok(vec![DisplayInfo {
            id: DisplayId("main-display".into()),
            frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(7)),
            name: "Built-in Display".into(),
            is_active: true,
        }])
    }

    fn spaces(
        &self,
        _display: &DisplayId,
    ) -> Result<Option<Vec<slat_platform_api::legacy::SpaceId>>, ReadError> {
        Ok(Some(vec![SpaceId(7), SpaceId(8)]))
    }

    fn current_space(
        &self,
        _display: &DisplayId,
    ) -> Result<Option<slat_platform_api::legacy::SpaceId>, ReadError> {
        Ok(Some(SpaceId(7)))
    }

    fn active_space(&self) -> Result<Option<slat_platform_api::legacy::SpaceId>, ReadError> {
        Ok(Some(SpaceId(7)))
    }

    fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(None)
    }

    fn spaces_of_window(
        &self,
        _window: WindowId,
    ) -> Result<Option<Vec<slat_platform_api::legacy::SpaceId>>, ReadError> {
        Ok(None)
    }
}

impl slat_platform_api::legacy::PointerReading for FakeDesktop {
    fn pointer_location(&self) -> Result<slat_platform_api::legacy::Point, ReadError> {
        Ok(slat_platform_api::legacy::Point::new(100.0, 200.0))
    }
}

pub(super) fn window() -> (Window, LiveWindow, WindowLimits) {
    let facts = Window {
        id: WindowId(42),
        pid: slat_platform_api::legacy::ProcessId(7),
        app_name: Some("Editor".into()),
        layer: WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
    };
    let live = LiveWindow {
        window: facts.clone(),
        frame: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
        title: Some("Notes".into()),
        subrole: Some("standard".into()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    (
        facts,
        live,
        WindowLimits {
            min_width: Some(320.0),
            min_height: Some(200.0),
            max_width: None,
            max_height: Some(1400.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        },
    )
}

pub(super) fn daemon_details(focus_display: Option<&str>) -> DaemonDetails {
    DaemonDetails {
        version: "0.5.0".into(),
        schema: slat_ipc::RPC_SCHEMA.into(),
        tiling_enabled: true,
        effective_tiling_enabled: true,
        pause_reason: None,
        managed_windows: "0".into(),
        focused_window: "none".into(),
        focus_display: focus_display.map(str::to_owned),
        engine_loop: None,
        hotkey_tap: None,
    }
}

pub(super) fn status_display(
    id: &str,
    name: &str,
    active: bool,
    current: u64,
    listed: Vec<u64>,
) -> StatusDisplay {
    StatusDisplay {
        display: DisplayInfo {
            id: DisplayId(id.into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(
                listed
                    .iter()
                    .map(|id| SpaceInfo {
                        id: SpaceId(*id),
                        kind: SpaceType::UserDesktop,
                    })
                    .collect(),
            ),
            current_space: Some(SpaceId(current)),
            name: name.into(),
            is_active: active,
        },
        spaces: Ok(Some(listed.into_iter().map(SpaceId).collect())),
        current_space: Ok(Some(SpaceId(current))),
    }
}
