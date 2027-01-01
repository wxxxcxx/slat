use super::{
    DIALOG_SUBROLE, FloatingClassificationCache, STANDARD_WINDOW_SUBROLE, SYSTEM_DIALOG_SUBROLE,
    WindowClass, WindowClassificationFacts, WindowClassifier,
};
use crate::{CoreFloatingLayer, FocusDirection, LogicalWindowId, WindowLayer};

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
    let standard = WindowClassificationFacts {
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
            WindowClassifier::local_classify(WindowClassificationFacts {
                layer,
                ..standard.clone()
            }),
            Some(WindowClass::Ignored)
        );
    }
    assert_eq!(
        WindowClassifier::local_classify(WindowClassificationFacts {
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
        let facts = WindowClassificationFacts {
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
    let standard = WindowClassificationFacts {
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
        let unidentified = WindowClassificationFacts {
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
    let standard = WindowClassificationFacts {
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
    let hiccup = WindowClassificationFacts {
        subrole: None,
        ..standard.clone()
    };
    assert_eq!(
        layer.classify(id, hiccup, true),
        WindowClass::Tiled,
        "a transient AX nil must not downgrade a tiled window"
    );
    let dialog = WindowClassificationFacts {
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
            WindowClassificationFacts {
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
            WindowClassificationFacts {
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
            WindowClassificationFacts {
                layer: WindowLayer::Normal,
                is_on_screen: true,
                subrole: None,
            },
            true,
        ),
        WindowClass::Floating
    );
}
