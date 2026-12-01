use super::super::{DisplayInfo, SpaceInfo};
use crate::{DisplayId, Rect, SpaceId, SpaceType};

pub(super) fn display_named(
    id: &str,
    is_active: bool,
    current: Option<u64>,
    listed: &[u64],
) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId(id.into()),
        frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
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
        current_space: current.map(SpaceId),
        name: id.into(),
        is_active,
    }
}

/// A 1000x800 display at `origin_x`, so overlap-based hints are testable.
/// It lists only the Space it is currently showing, which is enough for
/// every ownership tier that consults a visible Space.
pub(super) fn display_at(
    id: &str,
    is_active: bool,
    current: Option<u64>,
    origin_x: f64,
) -> DisplayInfo {
    DisplayInfo {
        frame: Rect::new(origin_x, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(origin_x, 25.0, 1000.0, 750.0),
        ..display_named(
            id,
            is_active,
            current,
            &current.map(|space| [space]).unwrap_or_default(),
        )
    }
}
