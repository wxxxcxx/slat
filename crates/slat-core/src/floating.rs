//! Pure floating-layer membership, stacking order, recency, and window class.

use crate::{FocusDirection, LogicalWindowId};

/// Layout classification of a managed or ignored window.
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

/// Pure per-Space floating layer: `order` is bottom-to-top stacking order;
/// `recency` is most-recent-first for focus entry fallback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreFloatingLayer {
    order: Vec<LogicalWindowId>,
    recency: Vec<LogicalWindowId>,
}

impl CoreFloatingLayer {
    pub const fn new() -> Self {
        Self {
            order: Vec::new(),
            recency: Vec::new(),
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
    }

    pub fn prune(&mut self, live: &[LogicalWindowId]) {
        self.order.retain(|window_id| live.contains(window_id));
        self.recency.retain(|window_id| live.contains(window_id));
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
