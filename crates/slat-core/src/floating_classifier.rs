//! Pure floating-layer classification and its per-window cache.

use crate::{LogicalWindowId, WindowClass, WindowLayer};
use std::collections::BTreeMap;

pub const STANDARD_WINDOW_SUBROLE: &str = concat!("AX", "StandardWindow");
pub const DIALOG_SUBROLE: &str = concat!("AX", "Dialog");
pub const SYSTEM_DIALOG_SUBROLE: &str = concat!("AX", "SystemDialog");
pub const OPEN_PANEL_IDENTIFIER: &str = "open-panel";
pub const SAVE_PANEL_IDENTIFIER: &str = "save-panel";

/// The pure classification facts read from a window: its layer, on-screen
/// state, and subrole string. Platform ports project their own window DTO into
/// this value before classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowClassificationFacts {
    pub layer: WindowLayer,
    pub is_on_screen: bool,
    pub subrole: Option<String>,
}

pub struct WindowClassifier;

impl WindowClassifier {
    pub fn local_classify(facts: WindowClassificationFacts) -> Option<WindowClass> {
        if facts.layer != WindowLayer::Normal || !facts.is_on_screen {
            return Some(WindowClass::Ignored);
        }
        match facts.subrole.as_deref() {
            Some(STANDARD_WINDOW_SUBROLE) | None | Some("") => None,
            Some(DIALOG_SUBROLE | SYSTEM_DIALOG_SUBROLE) => Some(WindowClass::Floating),
            Some(_) => Some(WindowClass::Floating),
        }
    }

    pub fn resolve(facts: WindowClassificationFacts, size_is_settable: bool) -> WindowClass {
        if let Some(settled) = Self::local_classify(facts.clone()) {
            return settled;
        }
        if facts.subrole.as_deref() == Some(STANDARD_WINDOW_SUBROLE) && size_is_settable {
            WindowClass::Tiled
        } else {
            WindowClass::Floating
        }
    }

    pub fn needs_size_probe(facts: WindowClassificationFacts) -> bool {
        Self::local_classify(facts).is_none()
    }
}

/// What Maximize does with a managed window that is not the maximized target.
/// Ordinary standard windows are moved to the configured offscreen corner;
/// sheets, dialogs, system dialogs and file panels stay where the user can
/// interact with them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeWindowDisposition {
    Offscreen,
    LeaveVisible,
}

/// Transitional classification cache owned beside the pure classifier.
///
/// Ordering and recency live in [`crate::CoreFloatingLayer`]; this cache only
/// keeps the last resolved class and the facts that decide when a transient
/// nil hiccup must not downgrade an existing classification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FloatingClassificationCache {
    cache: BTreeMap<LogicalWindowId, CachedClassification>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedClassification {
    class: WindowClass,
    size_is_settable: bool,
    subrole: Option<String>,
}

impl FloatingClassificationCache {
    pub fn classify(
        &mut self,
        window_id: LogicalWindowId,
        facts: WindowClassificationFacts,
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
        window_id: LogicalWindowId,
        class: WindowClass,
        facts: WindowClassificationFacts,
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

    pub fn remove(&mut self, window_id: LogicalWindowId) {
        self.cache.remove(&window_id);
    }
}

#[cfg(test)]
mod tests;
