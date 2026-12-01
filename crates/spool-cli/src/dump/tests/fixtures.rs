use spool_ipc::{
    DumpDisplay, DumpLayer, DumpOwnerRule, DumpRect, DumpSnapshot, DumpSpace, DumpSpaceKind,
    DumpWindow,
};

pub(super) fn rect(x: f64, y: f64, width: f64, height: f64) -> DumpRect {
    DumpRect::new(x, y, width, height)
}

pub(crate) fn tiling_window(window_id: u32, slot: usize, focused: bool) -> DumpWindow {
    DumpWindow {
        window_id,
        space_id: 1,
        display_id: Some("main".into()),
        owner_rule: Some(DumpOwnerRule::Showing),
        live_spaces: Some(vec![1]),
        standin_real_window_id: None,
        slot: Some(slot),
        layer: DumpLayer::Tiling,
        app_name: Some("Terminal".into()),
        pid: Some(4242),
        title: Some(format!("shell {window_id}")),
        layout: Some(rect(0.0, 25.0, 960.0, 1055.0)),
        real: Some(rect(0.0, 25.0, 960.0, 1055.0)),
        parked_frame: None,
        parked: false,
        standin: false,
        onscreen: true,
        facts_age: None,
        visible: Some(true),
        focused,
        slot_ratios: vec![0.618],
        ignore_reason: None,
        rule: None,
        rule_application: None,
        rule_detail: None,
        rule_source: None,
    }
}

pub(crate) fn floating_window(window_id: u32) -> DumpWindow {
    DumpWindow {
        window_id,
        space_id: 1,
        display_id: Some("main".into()),
        owner_rule: Some(DumpOwnerRule::Showing),
        live_spaces: Some(vec![1]),
        standin_real_window_id: None,
        slot: None,
        layer: DumpLayer::Floating,
        app_name: Some("Preview".into()),
        pid: Some(5151),
        title: Some("picture".into()),
        layout: Some(rect(100.0, 100.0, 640.0, 480.0)),
        real: Some(rect(100.0, 100.0, 640.0, 480.0)),
        parked_frame: None,
        parked: false,
        standin: false,
        onscreen: true,
        facts_age: None,
        visible: Some(true),
        focused: false,
        slot_ratios: vec![0.618],
        ignore_reason: None,
        rule: None,
        rule_application: None,
        rule_detail: None,
        rule_source: None,
    }
}

pub(crate) fn single_space(windows: Vec<DumpWindow>) -> DumpSnapshot {
    let mut space = DumpSpace {
        id: 1,
        current: true,
        engine_current: true,
        display_id: Some("main".into()),
        kind: Some(DumpSpaceKind::UserDesktop),
        owner_rule: Some(DumpOwnerRule::Showing),
        windows,
    };
    space.sort_windows();
    DumpSnapshot {
        schema: "spool-rpc-v1".into(),
        displays_readable: true,
        displays: vec![DumpDisplay {
            display_id: "main".into(),
            name: "Main".into(),
            frame: rect(0.0, 0.0, 1920.0, 1080.0),
            active: true,
            main: true,
            spaces_readable: true,
            spaces: vec![space],
        }],
        unowned_spaces: Vec::new(),
    }
}

pub(super) fn space(
    id: u64,
    display_id: Option<&str>,
    current: bool,
    kind: Option<DumpSpaceKind>,
    rule: Option<DumpOwnerRule>,
    windows: Vec<DumpWindow>,
) -> DumpSpace {
    let mut space = DumpSpace {
        id,
        current,
        engine_current: current,
        display_id: display_id.map(str::to_owned),
        kind,
        owner_rule: rule,
        windows,
    };
    space.sort_windows();
    space
}

pub(super) fn display(
    id: &str,
    name: &str,
    x: f64,
    width: f64,
    active: bool,
    spaces: Vec<DumpSpace>,
) -> DumpDisplay {
    DumpDisplay {
        display_id: id.into(),
        name: name.into(),
        frame: rect(x, 0.0, width, 1080.0),
        active,
        main: active,
        spaces_readable: true,
        spaces,
    }
}

pub(crate) fn dual_display_snapshot() -> DumpSnapshot {
    let mut left_window = tiling_window(4, 0, true);
    left_window.space_id = 1;
    left_window.display_id = Some("left".into());
    let mut fullscreen_window = tiling_window(5, 0, false);
    fullscreen_window.space_id = 3;
    fullscreen_window.display_id = Some("left".into());
    fullscreen_window.owner_rule = Some(DumpOwnerRule::ListedOnly);
    fullscreen_window.live_spaces = None;
    let mut right_window = floating_window(6);
    right_window.space_id = 2;
    right_window.display_id = Some("right".into());
    let mut unowned_window = floating_window(7);
    unowned_window.space_id = 9;
    unowned_window.display_id = None;
    unowned_window.owner_rule = None;
    unowned_window.live_spaces = Some(vec![]);

    DumpSnapshot {
        schema: "spool-rpc-v1".into(),
        displays_readable: true,
        displays: vec![
            display(
                "left",
                "Left",
                0.0,
                1000.0,
                true,
                vec![
                    space(
                        1,
                        Some("left"),
                        true,
                        Some(DumpSpaceKind::UserDesktop),
                        Some(DumpOwnerRule::Showing),
                        vec![left_window],
                    ),
                    space(
                        3,
                        Some("left"),
                        false,
                        Some(DumpSpaceKind::FullscreenApp),
                        Some(DumpOwnerRule::ListedOnly),
                        vec![fullscreen_window],
                    ),
                ],
            ),
            display(
                "right",
                "Right",
                1000.0,
                1200.0,
                false,
                vec![space(
                    2,
                    Some("right"),
                    true,
                    Some(DumpSpaceKind::UserDesktop),
                    Some(DumpOwnerRule::Showing),
                    vec![right_window],
                )],
            ),
        ],
        unowned_spaces: vec![space(9, None, false, None, None, vec![unowned_window])],
    }
}
