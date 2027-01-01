use super::maximize_window_disposition;
use crate::legacy::{LiveWindow, WindowLayer};
use slat_core::{
    DIALOG_SUBROLE, MaximizeWindowDisposition, STANDARD_WINDOW_SUBROLE, SYSTEM_DIALOG_SUBROLE,
    WindowClassificationFacts,
};

const SHEET_SUBROLE: &str = concat!("AX", "Sheet");

#[test]
fn facts_projection_copies_only_layer_onscreen_and_subrole() {
    let live = LiveWindow {
        window: crate::legacy::Window {
            id: crate::legacy::WindowId(21),
            pid: crate::legacy::ProcessId(9),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        frame: None,
        title: None,
        subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    let facts = WindowClassificationFacts::from(&live);
    assert_eq!(facts.layer, WindowLayer::Normal);
    assert!(facts.is_on_screen);
    assert_eq!(facts.subrole.as_deref(), Some(STANDARD_WINDOW_SUBROLE));
}

#[test]
fn maximize_parks_standard_windows_and_leaves_auxiliary_panels_visible() {
    let mut live = LiveWindow {
        window: crate::legacy::Window {
            id: crate::legacy::WindowId(30),
            pid: crate::legacy::ProcessId(9),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        frame: Some(crate::legacy::Rect::new(0.0, 0.0, 400.0, 300.0)),
        title: Some("Standard".into()),
        subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::Offscreen
    );
    for subrole in [DIALOG_SUBROLE, SYSTEM_DIALOG_SUBROLE, SHEET_SUBROLE] {
        live.subrole = Some(subrole.into());
        assert_eq!(
            maximize_window_disposition(&live),
            MaximizeWindowDisposition::LeaveVisible,
            "{subrole}"
        );
    }
    for identifier in ["open-panel", "save-panel", "Open-Panel", "SAVE-PANEL"] {
        live.subrole = Some(STANDARD_WINDOW_SUBROLE.into());
        live.identifier = Some(identifier.into());
        assert_eq!(
            maximize_window_disposition(&live),
            MaximizeWindowDisposition::LeaveVisible,
            "{identifier}"
        );
    }
    live.identifier = None;
    live.subrole = None;
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::LeaveVisible,
        "an unreadable subrole stays visible instead of being parked"
    );
    live.subrole = Some(format!("{STANDARD_WINDOW_SUBROLE}Extra"));
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::LeaveVisible,
        "a suffix variation of the standard-window subrole is not a standard window"
    );
    live.subrole = Some(STANDARD_WINDOW_SUBROLE.into());
    live.window.is_on_screen = false;
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::Offscreen,
        "an already-parked window stays the same idempotent target"
    );
    live.window.is_on_screen = true;
    live.window.layer = WindowLayer::Dock;
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::LeaveVisible
    );
}
