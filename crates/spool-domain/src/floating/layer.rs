use super::classifier::{WindowClass, WindowClassifier, WindowFacts};
use crate::{FocusDirection, LogicalWindowId};
use std::collections::BTreeMap;

/// The flat floating layer. `order` is bottom-to-top; `recency` is most-recent-first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FloatingLayer {
    order: Vec<LogicalWindowId>,
    recency: Vec<LogicalWindowId>,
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
            order: Vec::new(),
            recency: Vec::new(),
            cache: BTreeMap::new(),
        }
    }

    pub fn order(&self) -> &[LogicalWindowId] {
        &self.order
    }

    pub fn recency(&self) -> &[LogicalWindowId] {
        &self.recency
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn contains(&self, window_id: LogicalWindowId) -> bool {
        self.order.contains(&window_id)
    }

    pub fn add(&mut self, window_id: LogicalWindowId) {
        self.order.retain(|current| *current != window_id);
        self.order.push(window_id);
        self.touch_recency(window_id);
    }

    pub fn remove(&mut self, window_id: LogicalWindowId) {
        self.order.retain(|current| *current != window_id);
        self.recency.retain(|current| *current != window_id);
        self.cache.remove(&window_id);
    }

    pub fn prune(&mut self, live: &[LogicalWindowId]) {
        self.order.retain(|window_id| live.contains(window_id));
        self.recency.retain(|window_id| live.contains(window_id));
        self.cache.retain(|window_id, _| live.contains(window_id));
    }

    pub fn touch_recency(&mut self, window_id: LogicalWindowId) {
        self.recency.retain(|current| *current != window_id);
        self.recency.insert(0, window_id);
    }

    pub fn entry_point(&self) -> Option<LogicalWindowId> {
        self.recency
            .first()
            .copied()
            .or_else(|| self.order.last().copied())
    }

    pub fn raise_sequence(&self) -> &[LogicalWindowId] {
        &self.order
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
