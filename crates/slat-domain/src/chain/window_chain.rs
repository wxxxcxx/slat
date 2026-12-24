use crate::LogicalWindowId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowChainEntry {
    pub window_id: LogicalWindowId,
    pub first_seen_seq: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowChain {
    entries: Vec<WindowChainEntry>,
}

impl WindowChain {
    pub fn from_entries(entries: Vec<WindowChainEntry>) -> Self {
        Self { entries }
    }

    pub fn entries(&self) -> &[WindowChainEntry] {
        &self.entries
    }

    pub fn window_ids(&self) -> Vec<LogicalWindowId> {
        self.entries.iter().map(|entry| entry.window_id).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn position(&self, window_id: LogicalWindowId) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.window_id == window_id)
    }

    pub fn contains(&self, window_id: LogicalWindowId) -> bool {
        self.position(window_id).is_some()
    }

    /// Adds ordered discoveries at the fallback end of the chain. Equal
    /// `first_seen_seq` values retain the desktop snapshot order supplied by
    /// the caller.
    pub fn append_discovered(&mut self, mut discovered: Vec<WindowChainEntry>) {
        discovered.sort_by_key(|entry| entry.first_seen_seq);
        for entry in discovered {
            if !self.contains(entry.window_id) {
                self.entries.push(entry);
            }
        }
    }

    /// Inserts a newly tiled window immediately after the focused window. With
    /// no tiling focus, the new window appends in the caller's discovery order.
    pub fn insert_after_focus(
        &mut self,
        entry: WindowChainEntry,
        focused: Option<LogicalWindowId>,
    ) -> usize {
        if let Some(existing) = self.position(entry.window_id) {
            self.entries.remove(existing);
        }
        let index = focused
            .and_then(|window_id| self.position(window_id))
            .map_or(self.entries.len(), |focused_index| focused_index + 1);
        self.entries.insert(index, entry);
        index
    }

    /// Inserts an entry at `slot`, clamped to the current chain bounds.
    pub fn insert_at(&mut self, entry: WindowChainEntry, slot: usize) -> usize {
        if let Some(existing) = self.position(entry.window_id) {
            self.entries.remove(existing);
        }
        let index = slot.min(self.entries.len());
        self.entries.insert(index, entry);
        index
    }

    pub fn remove(&mut self, window_id: LogicalWindowId) -> Option<usize> {
        let index = self.position(window_id)?;
        self.entries.remove(index);
        Some(index)
    }
}
