use std::collections::HashMap;

pub(crate) const DIRECTIONAL_HOTKEY_OPERATION: &str = "directionalHotkey";
pub(crate) const RATIO_CYCLE_OPERATION: &str = "ratioCycle";
pub(crate) const RATIO_GROW_OPERATION: &str = "ratioGrow";
pub(crate) const RATIO_SHRINK_OPERATION: &str = "ratioShrink";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwapRequest {
    Direction(spool_domain::FocusDirection),
    WindowDirection(spool_domain::FocusDirection),
    Containers(spool_domain::ContainerId, spool_domain::ContainerId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LayoutRequest {
    Swap(spool_domain::FocusDirection),
    DirectionalHotkey(spool_domain::FocusDirection),
    InsertWindow {
        window_id: spool_domain::WindowId,
        slot: usize,
    },
    InsertFocused(spool_domain::ChainEdge),
    ProfileSet {
        slot: usize,
        ratio: f64,
    },
    Ratio(spool_domain::LayoutRatioAction),
    ProfileReset,
    ProfileUndoReset,
}

pub(crate) fn parse_layout_request(
    params: Option<&HashMap<String, String>>,
) -> Option<LayoutRequest> {
    let params = params?;
    match (params.get("operation").map(String::as_str), params.len()) {
        (Some("swap"), 2) => params
            .get("direction")
            .and_then(|direction| spool_domain::FocusCommand::parse(direction))
            .and_then(spool_domain::FocusCommand::direction)
            .map(LayoutRequest::Swap),
        (Some(DIRECTIONAL_HOTKEY_OPERATION), 2) => params
            .get("direction")
            .and_then(|direction| spool_domain::FocusCommand::parse(direction))
            .and_then(spool_domain::FocusCommand::direction)
            .map(LayoutRequest::DirectionalHotkey),
        (Some("insert"), 3) => {
            let window_id = spool_domain::WindowId(params.get("windowId")?.parse().ok()?);
            let slot = params.get("slot")?.parse().ok()?;
            Some(LayoutRequest::InsertWindow { window_id, slot })
        }
        (Some("insert"), 2) => match params.get("edge").map(String::as_str) {
            Some("first") => Some(LayoutRequest::InsertFocused(spool_domain::ChainEdge::First)),
            Some("last") => Some(LayoutRequest::InsertFocused(spool_domain::ChainEdge::Last)),
            _ => None,
        },
        (Some("profileSet"), 3) => {
            let slot = params.get("slot")?.parse().ok()?;
            let ratio = params.get("ratio")?.parse().ok()?;
            spool_domain::SlotProfile::is_valid_ratio(ratio)
                .then_some(LayoutRequest::ProfileSet { slot, ratio })
        }
        (Some(RATIO_CYCLE_OPERATION), 1) => {
            Some(LayoutRequest::Ratio(spool_domain::LayoutRatioAction::Cycle))
        }
        (Some(RATIO_GROW_OPERATION), 1) => {
            Some(LayoutRequest::Ratio(spool_domain::LayoutRatioAction::Grow))
        }
        (Some(RATIO_SHRINK_OPERATION), 1) => Some(LayoutRequest::Ratio(
            spool_domain::LayoutRatioAction::Shrink,
        )),
        (Some("reset"), 1) => Some(LayoutRequest::ProfileReset),
        (Some("undoReset"), 1) => Some(LayoutRequest::ProfileUndoReset),
        _ => None,
    }
}

pub(crate) fn parse_swap_request(params: Option<&HashMap<String, String>>) -> Option<SwapRequest> {
    let params = params?;
    if params.len() == 1
        && let Some(direction) = params.get("direction")
    {
        return spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(SwapRequest::Direction);
    }
    if params.len() == 2
        && params.get("scope").map(String::as_str) == Some("window")
        && let Some(direction) = params.get("direction")
    {
        return spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(SwapRequest::WindowDirection);
    }
    if params.len() == 2
        && let Some(container_a) = params.get("containerA")
        && let Some(container_b) = params.get("containerB")
    {
        return Some(SwapRequest::Containers(
            container_a.parse().ok()?,
            container_b.parse().ok()?,
        ));
    }
    None
}

pub(crate) fn parse_space_target(
    params: Option<&HashMap<String, String>>,
    allow_follow: bool,
) -> Option<spool_domain::SpaceTarget> {
    let params = params?;
    if params.keys().any(|key| {
        !(matches!(key.as_str(), "direction" | "spaceId" | "index" | "wrap")
            || allow_follow && key == "follow")
    }) {
        return None;
    }
    let wrap = match params.get("wrap").map(String::as_str) {
        None => None,
        Some("true") => Some(true),
        Some("false") => Some(false),
        Some(_) => return None,
    };
    let direction = params.get("direction");
    let space_id = params.get("spaceId");
    let index = params.get("index");
    match (direction, space_id, index) {
        (Some(direction), None, None) => match direction.as_str() {
            "next" => Some(spool_domain::SpaceTarget::step(
                spool_domain::SpaceStep::Next,
                wrap.unwrap_or(false),
            )),
            "prev" => Some(spool_domain::SpaceTarget::step(
                spool_domain::SpaceStep::Prev,
                wrap.unwrap_or(false),
            )),
            _ => None,
        },
        (None, Some(space_id), None) if wrap.is_none() => space_id
            .parse::<u64>()
            .ok()
            .map(|id| spool_domain::SpaceTarget::Id(spool_domain::SpaceId(id))),
        (None, None, Some(index)) if wrap.is_none() => index
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(spool_domain::SpaceTarget::Index),
        _ => None,
    }
}

pub(crate) fn parse_display_target(
    params: Option<&HashMap<String, String>>,
    allow_follow: bool,
) -> Option<spool_domain::DisplayTarget> {
    let params = params?;
    if params.keys().any(|key| {
        !(matches!(key.as_str(), "direction" | "displayId") || allow_follow && key == "follow")
    }) {
        return None;
    }
    let direction = params.get("direction");
    let display_id = params.get("displayId");
    match (direction, display_id) {
        (Some(direction), None) => spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(spool_domain::DisplayTarget::Direction),
        (None, Some(display_id)) if !display_id.is_empty() => Some(
            spool_domain::DisplayTarget::Id(spool_domain::DisplayId(display_id.clone())),
        ),
        _ => None,
    }
}

pub(crate) fn parse_window_id(
    params: Option<&HashMap<String, String>>,
) -> Option<spool_domain::WindowId> {
    let params = params?;
    if params.keys().any(|key| key != "windowId") {
        return None;
    }
    params
        .get("windowId")?
        .parse::<u32>()
        .ok()
        .map(spool_domain::WindowId)
}

pub(crate) fn parse_follow(params: Option<&HashMap<String, String>>) -> Option<bool> {
    parse_follow_with_default(params, false)
}

pub(crate) fn parse_follow_with_default(
    params: Option<&HashMap<String, String>>,
    default: bool,
) -> Option<bool> {
    match params
        .and_then(|params| params.get("follow"))
        .map(String::as_str)
    {
        None => Some(default),
        Some("false") => Some(false),
        Some("true") => Some(true),
        Some(_) => None,
    }
}

pub(crate) fn parse_floating_move(
    params: Option<&HashMap<String, String>>,
) -> Result<spool_ipc::FloatingMove, String> {
    let params = params.ok_or_else(|| {
        "floatingMove requires exactly two finite numbers: 'dx' and 'dy'".to_string()
    })?;
    if params.len() != 2
        || params
            .keys()
            .any(|key| !matches!(key.as_str(), "dx" | "dy"))
    {
        return Err("floatingMove requires exactly two finite numbers: 'dx' and 'dy'".into());
    }
    let dx = params
        .get("dx")
        .ok_or_else(|| "floatingMove is missing 'dx'".to_string())?
        .parse::<f64>()
        .map_err(|_| "floatingMove 'dx' must be a finite number".to_string())?;
    let dy = params
        .get("dy")
        .ok_or_else(|| "floatingMove is missing 'dy'".to_string())?
        .parse::<f64>()
        .map_err(|_| "floatingMove 'dy' must be a finite number".to_string())?;
    spool_ipc::FloatingMove::new(dx, dy)
        .ok_or_else(|| "floatingMove 'dx' and 'dy' must be finite numbers".to_string())
}

pub(crate) fn parse_destroy_space_target(
    params: Option<&HashMap<String, String>>,
) -> Option<spool_domain::DestroySpaceTarget> {
    let Some(params) = params.filter(|params| !params.is_empty()) else {
        return Some(spool_domain::DestroySpaceTarget::Current);
    };
    if params
        .keys()
        .any(|key| !matches!(key.as_str(), "spaceId" | "index"))
    {
        return None;
    }
    let space_id = params.get("spaceId");
    let index = params.get("index");
    match (space_id, index) {
        (Some(space_id), None) => space_id
            .parse::<u64>()
            .ok()
            .map(|id| spool_domain::DestroySpaceTarget::SpaceId(spool_domain::SpaceId(id))),
        (None, Some(index)) => index
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(spool_domain::DestroySpaceTarget::Index),
        _ => None,
    }
}

pub(crate) fn parse_move_space_target(
    params: Option<&HashMap<String, String>>,
) -> Option<spool_domain::MoveSpaceTarget> {
    let params = params?;
    if params
        .keys()
        .any(|key| !matches!(key.as_str(), "direction" | "index"))
    {
        return None;
    }
    let direction = params.get("direction");
    let index = params.get("index");
    match (direction.map(String::as_str), index) {
        (Some("prev"), None) => Some(spool_domain::MoveSpaceTarget::Prev),
        (Some("next"), None) => Some(spool_domain::MoveSpaceTarget::Next),
        (None, Some(index)) => index
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(spool_domain::MoveSpaceTarget::Index),
        _ => None,
    }
}
