pub const DEFAULT_SLOT_RATIO: f64 = 0.618_033_988_749_894_9;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotProfile {
    ratios: Vec<f64>,
}

impl SlotProfile {
    pub fn is_valid_ratio(ratio: f64) -> bool {
        ratio.is_finite() && ratio > 0.0 && ratio < 1.0
    }

    pub fn from_ratios(ratios: Vec<f64>) -> Option<Self> {
        ratios
            .iter()
            .all(|ratio| Self::is_valid_ratio(*ratio))
            .then_some(Self { ratios })
    }

    pub fn ratios(&self) -> &[f64] {
        &self.ratios
    }

    pub fn into_ratios(self) -> Vec<f64> {
        self.ratios
    }

    pub fn ensure_len(&mut self, length: usize) {
        if self.ratios.len() < length {
            self.ratios.resize(length, DEFAULT_SLOT_RATIO);
        }
    }

    /// Shortens the stored profile to `length` slots. Used when an unpublished
    /// temporary slot is withdrawn so the original chain's ratios return.
    pub(crate) fn truncate_len(&mut self, length: usize) {
        self.ratios.truncate(length);
    }

    pub fn ratio(&self, slot: usize) -> f64 {
        self.ratios.get(slot).copied().unwrap_or(DEFAULT_SLOT_RATIO)
    }

    /// Sets one slot ratio without shortening any stored profile entries.
    pub fn set_ratio(&mut self, slot: usize, ratio: f64) -> bool {
        if !Self::is_valid_ratio(ratio) {
            return false;
        }
        self.ensure_len(slot + 1);
        if self.ratios[slot] == ratio {
            return false;
        }
        self.ratios[slot] = ratio;
        true
    }

    /// Applies a handle-drag delta to the slot's ratio. `minimum` is the
    /// container floor (`min_container_size`) expressed as a fraction of the
    /// dragged split's parent rect, so the split's ratio stops at the floor on
    /// both sides — the same clamp `ContainerTree::adjust_ratio` applied while
    /// the tree owned the ratios. A ratio already outside the floor (the
    /// profile editor is not bound by it) never gets dragged further out: such
    /// a drag is a no-op instead of a silent snap back inside. Degenerate
    /// floors (no parent extent, or a parent smaller than the floor) fall back
    /// to the user-editable ratio bounds.
    pub fn adjust_ratio(&mut self, slot: usize, delta: f64, minimum: f64) -> bool {
        if !delta.is_finite() {
            return false;
        }
        self.ensure_len(slot + 1);
        let current = self.ratios[slot];
        let (lo, hi) = if minimum > 0.0 && minimum < 0.5 {
            (minimum, 1.0 - minimum)
        } else {
            (0.001, 0.999)
        };
        let proposed = current + delta;
        let next = if (delta >= 0.0 && current >= hi) || (delta <= 0.0 && current <= lo) {
            current
        } else {
            proposed.clamp(lo, hi)
        };
        if next == current {
            return false;
        }
        self.ratios[slot] = next;
        true
    }

    /// Exposes the ratio as Container Tree child weights. The two normalized
    /// weights are `profile[k]` and `1 - profile[k]`.
    pub fn tree_weights(&self, slot: usize) -> [f64; 2] {
        let ratio = self.ratio(slot);
        [ratio / (1.0 - ratio), 1.0]
    }
}
