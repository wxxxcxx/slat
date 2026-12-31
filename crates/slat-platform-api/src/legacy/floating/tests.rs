use super::classifier::{DIALOG_SUBROLE, STANDARD_WINDOW_SUBROLE, SYSTEM_DIALOG_SUBROLE};
use super::{
    FloatingClassificationCache, MaximizeWindowDisposition, WindowClass, WindowClassifier,
    WindowFacts, maximize_window_disposition,
};
use crate::legacy::{FocusDirection, LiveWindow, LogicalWindowId, WindowLayer};
use slat_core::CoreFloatingLayer;

const UNKNOWN_SUBROLE: &str = concat!("AX", "Unknown");
const SHEET_SUBROLE: &str = concat!("AX", "Sheet");
const FLOATING_WINDOW_SUBROLE: &str = concat!("AX", "FloatingWindow");
const SYSTEM_FLOATING_WINDOW_SUBROLE: &str = concat!("AX", "SystemFloatingWindow");

#[test]
fn floating_stack_and_recency_are_independent() {
    let mut layer = CoreFloatingLayer::new();
    layer.add(LogicalWindowId(1));
    layer.add(LogicalWindowId(2));
    layer.add(LogicalWindowId(3));
    layer.touch_recency(LogicalWindowId(1));

    assert_eq!(
        layer.order(),
        &[LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
    assert_eq!(
        layer.recency(),
        &[LogicalWindowId(1), LogicalWindowId(3), LogicalWindowId(2)]
    );
    assert_eq!(layer.entry_point(), Some(LogicalWindowId(1)));
    assert_eq!(
        layer.raise_sequence(),
        &[LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
}

#[test]
fn adding_an_existing_float_raises_it_without_duplication() {
    let mut layer = CoreFloatingLayer::new();
    layer.add(LogicalWindowId(1));
    layer.add(LogicalWindowId(2));
    layer.add(LogicalWindowId(1));
    assert_eq!(layer.order(), &[LogicalWindowId(2), LogicalWindowId(1)]);
}

#[test]
fn horizontal_navigation_wraps_and_vertical_is_a_noop() {
    let mut layer = CoreFloatingLayer::new();
    layer.add(LogicalWindowId(1));
    layer.add(LogicalWindowId(2));
    layer.add(LogicalWindowId(3));

    assert_eq!(
        layer.neighbour(LogicalWindowId(3), FocusDirection::Right),
        Some(LogicalWindowId(1))
    );
    assert_eq!(
        layer.neighbour(LogicalWindowId(1), FocusDirection::Left),
        Some(LogicalWindowId(3))
    );
    assert_eq!(
        layer.neighbour(LogicalWindowId(1), FocusDirection::Up),
        None
    );
    assert_eq!(
        layer.neighbour(LogicalWindowId(1), FocusDirection::Down),
        None
    );
}

#[test]
fn classifier_applies_layer_and_on_screen_gates_before_subrole() {
    let standard = WindowFacts {
        layer: WindowLayer::Normal,
        is_on_screen: true,
        subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
    };
    assert_eq!(WindowClassifier::local_classify(standard.clone()), None);

    for layer in [
        WindowLayer::Desktop,
        WindowLayer::MainMenu,
        WindowLayer::Dock,
        WindowLayer::Floating,
        WindowLayer::Other(42),
    ] {
        assert_eq!(
            WindowClassifier::local_classify(WindowFacts {
                layer,
                ..standard.clone()
            }),
            Some(WindowClass::Ignored)
        );
    }
    assert_eq!(
        WindowClassifier::local_classify(WindowFacts {
            is_on_screen: false,
            subrole: Some(DIALOG_SUBROLE.into()),
            ..standard.clone()
        }),
        Some(WindowClass::Ignored)
    );
}

#[test]
fn dialogs_and_unknown_roles_are_floating_without_a_size_probe() {
    for subrole in [
        DIALOG_SUBROLE,
        SYSTEM_DIALOG_SUBROLE,
        UNKNOWN_SUBROLE,
        SHEET_SUBROLE,
        FLOATING_WINDOW_SUBROLE,
        SYSTEM_FLOATING_WINDOW_SUBROLE,
    ] {
        let facts = WindowFacts {
            layer: WindowLayer::Normal,
            is_on_screen: true,
            subrole: Some(subrole.into()),
        };
        assert_eq!(
            WindowClassifier::local_classify(facts.clone()),
            Some(WindowClass::Floating),
            "{subrole}"
        );
        assert!(
            !WindowClassifier::needs_size_probe(facts.clone()),
            "{subrole}"
        );
    }
}

#[test]
fn only_a_resizable_standard_window_can_become_tiled() {
    let standard = WindowFacts {
        layer: WindowLayer::Normal,
        is_on_screen: true,
        subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
    };
    assert!(WindowClassifier::needs_size_probe(standard.clone()));
    assert_eq!(
        WindowClassifier::resolve(standard.clone(), true),
        WindowClass::Tiled
    );
    assert_eq!(
        WindowClassifier::resolve(standard.clone(), false),
        WindowClass::Floating
    );

    for subrole in [None, Some(String::new())] {
        let unidentified = WindowFacts {
            subrole,
            ..standard.clone()
        };
        assert_eq!(
            WindowClassifier::resolve(unidentified, true),
            WindowClass::Floating,
            "an unidentified window must not receive a tiling slot"
        );
    }
}

#[test]
fn classification_cache_tracks_subrole_changes_without_downgrading_on_nil_hiccups() {
    let mut layer = FloatingClassificationCache::default();
    let id = LogicalWindowId(7);
    let standard = WindowFacts {
        layer: WindowLayer::Normal,
        is_on_screen: true,
        subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
    };
    assert_eq!(
        layer.classify(id, standard.clone(), true),
        WindowClass::Tiled
    );
    assert_eq!(
        layer.classify(id, standard.clone(), true),
        WindowClass::Tiled
    );
    let hiccup = WindowFacts {
        subrole: None,
        ..standard.clone()
    };
    assert_eq!(
        layer.classify(id, hiccup, true),
        WindowClass::Tiled,
        "a transient AX nil must not downgrade a tiled window"
    );
    let dialog = WindowFacts {
        subrole: Some(DIALOG_SUBROLE.into()),
        ..standard.clone()
    };
    assert_eq!(layer.classify(id, dialog, true), WindowClass::Floating);
    assert_eq!(
        layer.classify(id, standard.clone(), false),
        WindowClass::Floating,
        "a subrole change back to a non-resizable standard window re-probes"
    );
    assert_eq!(
        layer.classify(
            id,
            WindowFacts {
                subrole: Some(DIALOG_SUBROLE.into()),
                ..standard.clone()
            },
            true,
        ),
        WindowClass::Floating
    );
    assert_eq!(
        layer.classify(id, standard.clone(), true),
        WindowClass::Tiled
    );
    layer.record_class(id, WindowClass::Floating, standard, true);
    assert_eq!(
        layer.classify(
            id,
            WindowFacts {
                layer: WindowLayer::Normal,
                is_on_screen: true,
                subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
            },
            true,
        ),
        WindowClass::Floating,
        "a user's explicit tree-to-float move survives reconciliation"
    );
}

#[test]
fn an_unidentified_new_window_stays_floating() {
    let mut layer = FloatingClassificationCache::default();
    assert_eq!(
        layer.classify(
            LogicalWindowId(8),
            WindowFacts {
                layer: WindowLayer::Normal,
                is_on_screen: true,
                subrole: None,
            },
            true,
        ),
        WindowClass::Floating
    );
}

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
    let facts = WindowFacts::from(&live);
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
        MaximizeWindowDisposition::Park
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
        MaximizeWindowDisposition::Park,
        "an already-parked window stays the same idempotent target"
    );
    live.window.is_on_screen = true;
    live.window.layer = WindowLayer::Dock;
    assert_eq!(
        maximize_window_disposition(&live),
        MaximizeWindowDisposition::LeaveVisible
    );
}
