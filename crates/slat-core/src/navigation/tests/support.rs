use crate::{DisplayId, DisplayInfo, Rect, SpaceId, SpaceInfo, SpaceType};

pub(super) fn display(id: &str, x: f64, width: f64, spaces: Vec<SpaceInfo>) -> DisplayInfo {
    let current_space = spaces.first().map(|space| space.id);
    DisplayInfo {
        id: DisplayId(id.into()),
        frame: Rect::new(x, 0.0, width, 900.0),
        visible_frame: Rect::new(x, 25.0, width, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(spaces),
        current_space,
        name: id.into(),
        is_active: id == "main",
    }
}

pub(super) fn space(id: u64, kind: SpaceType) -> SpaceInfo {
    SpaceInfo {
        id: SpaceId(id),
        kind,
    }
}
