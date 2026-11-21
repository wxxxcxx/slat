//! Floating-layer membership, ordering, and classification.

use crate::{FocusDirection, LiveWindow, WindowId, WindowLayer};
use std::collections::BTreeMap;

const STANDARD_WINDOW_SUBROLE: &str = concat!("AX", "StandardWindow");
const DIALOG_SUBROLE: &str = concat!("AX", "Dialog");
const SYSTEM_DIALOG_SUBROLE: &str = concat!("AX", "SystemDialog");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowClass {
    Ignored,
    Tiled,
    Floating,
}

impl WindowClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::Tiled => "tiled",
            Self::Floating => "floating",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowFacts {
    pub layer: WindowLayer,
    pub is_on_screen: bool,
    pub subrole: Option<String>,
}

impl From<&LiveWindow> for WindowFacts {
    fn from(live: &LiveWindow) -> Self {
        Self {
            layer: live.layer(),
            is_on_screen: live.is_on_screen(),
            subrole: live.subrole.clone(),
        }
    }
}

pub struct WindowClassifier;

impl WindowClassifier {
    pub fn local_classify(facts: WindowFacts) -> Option<WindowClass> {
        if facts.layer != WindowLayer::Normal || !facts.is_on_screen {
            return Some(WindowClass::Ignored);
        }
        match facts.subrole.as_deref() {
            Some(STANDARD_WINDOW_SUBROLE) | None | Some("") => None,
            Some(DIALOG_SUBROLE | SYSTEM_DIALOG_SUBROLE) => Some(WindowClass::Floating),
            Some(_) => Some(WindowClass::Floating),
        }
    }

    pub fn resolve(facts: WindowFacts, size_is_settable: bool) -> WindowClass {
        if let Some(settled) = Self::local_classify(facts.clone()) {
            return settled;
        }
        if facts.subrole.as_deref() == Some(STANDARD_WINDOW_SUBROLE) && size_is_settable {
            WindowClass::Tiled
        } else {
            WindowClass::Floating
        }
    }

    pub fn needs_size_probe(facts: WindowFacts) -> bool {
        Self::local_classify(facts).is_none()
    }
}

/// The flat floating layer. `order` is bottom-to-top; `recency` is most-recent-first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FloatingLayer {
    order: Vec<WindowId>,
    recency: Vec<WindowId>,
    cache: BTreeMap<WindowId, CachedClassification>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedClassification {
    class: WindowClass,
    size_is_settable: bool,
    subrole: Option<String>,
}

impl FloatingLayer {
    pub const fn new() -> Self {
        Self {
            order: Vec::new(),
            recency: Vec::new(),
            cache: BTreeMap::new(),
        }
    }

    pub fn order(&self) -> &[WindowId] {
        &self.order
    }

    pub fn recency(&self) -> &[WindowId] {
        &self.recency
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn contains(&self, window_id: WindowId) -> bool {
        self.order.contains(&window_id)
    }

    pub fn add(&mut self, window_id: WindowId) {
        self.order.retain(|current| *current != window_id);
        self.order.push(window_id);
        self.touch_recency(window_id);
    }

    pub fn remove(&mut self, window_id: WindowId) {
        self.order.retain(|current| *current != window_id);
        self.recency.retain(|current| *current != window_id);
        self.cache.remove(&window_id);
    }

    pub fn prune(&mut self, live: &[WindowId]) {
        self.order.retain(|window_id| live.contains(window_id));
        self.recency.retain(|window_id| live.contains(window_id));
        self.cache.retain(|window_id, _| live.contains(window_id));
    }

    pub fn touch_recency(&mut self, window_id: WindowId) {
        self.recency.retain(|current| *current != window_id);
        self.recency.insert(0, window_id);
    }

    pub fn entry_point(&self) -> Option<WindowId> {
        self.recency
            .first()
            .copied()
            .or_else(|| self.order.last().copied())
    }

    pub fn raise_sequence(&self) -> &[WindowId] {
        &self.order
    }

    pub fn cached_class(&self, window_id: WindowId) -> Option<WindowClass> {
        self.cache.get(&window_id).map(|cached| cached.class)
    }

    pub fn classify(
        &mut self,
        window_id: WindowId,
        facts: WindowFacts,
        size_is_settable: bool,
    ) -> WindowClass {
        if let Some(settled) = WindowClassifier::local_classify(facts.clone()) {
            self.record_class(window_id, settled, facts, size_is_settable);
            return settled;
        }

        if let Some(cached) = self.cache.get(&window_id) {
            let same_subrole = cached.subrole == facts.subrole;
            let transient_nil = cached.subrole.is_some() && facts.subrole.is_none();
            if same_subrole || transient_nil {
                return cached.class;
            }
        }

        let class = WindowClassifier::resolve(facts.clone(), size_is_settable);
        self.record_class(window_id, class, facts, size_is_settable);
        class
    }

    pub fn record_class(
        &mut self,
        window_id: WindowId,
        class: WindowClass,
        facts: WindowFacts,
        size_is_settable: bool,
    ) {
        self.cache.insert(
            window_id,
            CachedClassification {
                class,
                size_is_settable,
                subrole: facts.subrole,
            },
        );
    }

    pub fn neighbour(&self, current: WindowId, direction: FocusDirection) -> Option<WindowId> {
        if self.order.is_empty() {
            return None;
        }
        let previous = match direction {
            FocusDirection::Left => true,
            FocusDirection::Right => false,
            FocusDirection::Up | FocusDirection::Down => return None,
        };
        let Some(index) = self
            .order
            .iter()
            .position(|window_id| *window_id == current)
        else {
            return previous
                .then(|| self.order.last().copied())
                .flatten()
                .or_else(|| (!previous).then(|| self.order.first().copied()).flatten());
        };
        let next = if previous {
            index.checked_sub(1).unwrap_or(self.order.len() - 1)
        } else if index + 1 < self.order.len() {
            index + 1
        } else {
            0
        };
        self.order.get(next).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DIALOG_SUBROLE, FloatingLayer, STANDARD_WINDOW_SUBROLE, SYSTEM_DIALOG_SUBROLE, WindowClass,
        WindowClassifier, WindowFacts,
    };
    use crate::{FocusDirection, LiveWindow, WindowId, WindowLayer};

    const UNKNOWN_SUBROLE: &str = concat!("AX", "Unknown");
    const SHEET_SUBROLE: &str = concat!("AX", "Sheet");
    const FLOATING_WINDOW_SUBROLE: &str = concat!("AX", "FloatingWindow");
    const SYSTEM_FLOATING_WINDOW_SUBROLE: &str = concat!("AX", "SystemFloatingWindow");

    #[test]
    fn floating_stack_and_recency_are_independent() {
        let mut layer = FloatingLayer::new();
        layer.add(WindowId(1));
        layer.add(WindowId(2));
        layer.add(WindowId(3));
        layer.touch_recency(WindowId(1));

        assert_eq!(layer.order(), &[WindowId(1), WindowId(2), WindowId(3)]);
        assert_eq!(layer.recency(), &[WindowId(1), WindowId(3), WindowId(2)]);
        assert_eq!(layer.entry_point(), Some(WindowId(1)));
        assert_eq!(
            layer.raise_sequence(),
            &[WindowId(1), WindowId(2), WindowId(3)]
        );
    }

    #[test]
    fn adding_an_existing_float_raises_it_without_duplication() {
        let mut layer = FloatingLayer::new();
        layer.add(WindowId(1));
        layer.add(WindowId(2));
        layer.add(WindowId(1));
        assert_eq!(layer.order(), &[WindowId(2), WindowId(1)]);
    }

    #[test]
    fn horizontal_navigation_wraps_and_vertical_is_a_noop() {
        let mut layer = FloatingLayer::new();
        layer.add(WindowId(1));
        layer.add(WindowId(2));
        layer.add(WindowId(3));

        assert_eq!(
            layer.neighbour(WindowId(3), FocusDirection::Right),
            Some(WindowId(1))
        );
        assert_eq!(
            layer.neighbour(WindowId(1), FocusDirection::Left),
            Some(WindowId(3))
        );
        assert_eq!(layer.neighbour(WindowId(1), FocusDirection::Up), None);
        assert_eq!(layer.neighbour(WindowId(1), FocusDirection::Down), None);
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
        let mut layer = FloatingLayer::new();
        let id = WindowId(7);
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
        let mut layer = FloatingLayer::new();
        assert_eq!(
            layer.classify(
                WindowId(8),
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
            window: crate::Window {
                id: WindowId(21),
                pid: crate::ProcessId(9),
                app_name: Some("Synthetic".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            },
            frame: None,
            title: None,
            subrole: Some(STANDARD_WINDOW_SUBROLE.into()),
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        };
        let facts = WindowFacts::from(&live);
        assert_eq!(facts.layer, WindowLayer::Normal);
        assert!(facts.is_on_screen);
        assert_eq!(facts.subrole.as_deref(), Some(STANDARD_WINDOW_SUBROLE));
    }
}
