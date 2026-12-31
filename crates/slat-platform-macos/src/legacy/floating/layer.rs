use super::classifier::{WindowClass, WindowClassifier, WindowFacts};
use crate::legacy::{FocusDirection, LogicalWindowId};
use slat_core::CoreFloatingLayer;
use std::collections::BTreeMap;

/// Floating layer delegating pure ordering and recency to
/// [`slat_core::CoreFloatingLayer`] while keeping the transitional AX
/// classification cache below the core boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FloatingLayer {
    core: CoreFloatingLayer,
    cache: BTreeMap<LogicalWindowId, CachedClassification>,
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
            core: CoreFloatingLayer::new(),
            cache: BTreeMap::new(),
        }
    }

    pub fn order(&self) -> &[LogicalWindowId] {
        self.core.order()
    }

    pub fn recency(&self) -> &[LogicalWindowId] {
        self.core.recency()
    }

    pub fn is_empty(&self) -> bool {
        self.core.is_empty()
    }

    pub fn len(&self) -> usize {
        self.core.len()
    }

    pub fn contains(&self, window_id: LogicalWindowId) -> bool {
        self.core.contains(window_id)
    }

    pub fn add(&mut self, window_id: LogicalWindowId) {
        self.core.add(window_id);
    }

    pub fn remove(&mut self, window_id: LogicalWindowId) {
        self.core.remove(window_id);
        self.cache.remove(&window_id);
    }

    pub fn prune(&mut self, live: &[LogicalWindowId]) {
        self.core.prune(live);
        self.cache.retain(|window_id, _| live.contains(window_id));
    }

    pub fn touch_recency(&mut self, window_id: LogicalWindowId) {
        self.core.touch_recency(window_id);
    }

    pub fn entry_point(&self) -> Option<LogicalWindowId> {
        self.core.entry_point()
    }

    pub fn raise_sequence(&self) -> &[LogicalWindowId] {
        self.core.raise_sequence()
    }

    pub fn cached_class(&self, window_id: LogicalWindowId) -> Option<WindowClass> {
        self.cache.get(&window_id).map(|cached| cached.class)
    }

    pub fn classify(
        &mut self,
        window_id: LogicalWindowId,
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
        window_id: LogicalWindowId,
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

    pub fn neighbour(
        &self,
        current: LogicalWindowId,
        direction: FocusDirection,
    ) -> Option<LogicalWindowId> {
        self.core.neighbour(current, direction)
    }
}
