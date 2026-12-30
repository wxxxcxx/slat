//! Non-blocking, tick-driven batch write settlement confirmer.
//!
//! macOS Accessibility frame writes are asynchronous: the AX call returns
//! before the application finishes applying (or clamping / tweening) the new
//! frame in WindowServer. This state machine absorbs that platform
//! uncertainty inside `slat-platform` without sleeping or spawning an async
//! runtime:
//!
//! - Callers submit writes via [`WriteSettlementConfirmer::submit`] (per-window
//!   replace, never clearing unrelated windows).
//! - Each engine tick reads one batched `CGWindowList` snapshot for
//!   [`WriteSettlementConfirmer::pending_window_ids`] and passes the observed
//!   bounds to [`WriteSettlementConfirmer::advance`].
//! - Settlement is defined as *coming to rest*, not necessarily reaching the
//!   requested target:
//!   - `observed ≈ target` immediately resolves as [`WriteOutcome::Landed`].
//!   - `observed ≈ before` is **not** settled (false-settlement guard: slow
//!     apps may still show the pre-write frame for several ticks).
//!   - Once the window leaves `before`, two consecutive identical readings
//!     resolve as [`WriteOutcome::Clamped`] (size differs or constrained) or
//!     [`WriteOutcome::Stable`].
//!   - Exhausting the round budget resolves as [`WriteOutcome::Unstable`].

use slat_domain::{Rect, SIZE_TOLERANCE, WindowId, rectangles_within_tolerance};
use std::collections::BTreeMap;

/// Default maximum number of tick rounds before a pending write is declared
/// [`WriteOutcome::Unstable`]. At 60 Hz (~16.7 ms/tick), 20 rounds covers
/// ~330 ms, comfortably above the ~270 ms macOS app-tween bound.
pub const DEFAULT_MAX_SETTLE_ROUNDS: u32 = 20;

/// One submitted window frame write awaiting WindowServer settlement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingWrite {
    pub window_id: WindowId,
    /// The window's frame before the write, when known. Used to prevent
    /// declaring false settlement while a slow app still reports its pre-write
    /// frame across consecutive ticks.
    pub before: Option<Rect>,
    /// The frame requested by the write.
    pub target: Rect,
    /// Whether the caller already knows the window is size-constrained.
    pub constrained: bool,
}

/// Deterministic four-state outcome emitted once a submitted write settles or
/// exhausts its round budget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WriteOutcome {
    /// WindowServer reported a frame matching `target` within tolerance.
    Landed(Rect),
    /// WindowServer came to rest at a frame whose size differs from `target`
    /// (or the write was marked constrained).
    Clamped(Rect),
    /// WindowServer came to rest at a frame different from `target` (origin
    /// shifted, e.g. display clamping) with two consecutive identical readings.
    Stable(Rect),
    /// Round budget exhausted while the window was still moving, stuck at
    /// `before`, or unreadable.
    Unstable(Rect),
}

impl WriteOutcome {
    /// The actual frame observed (or fallback target when unreadable).
    pub const fn frame(self) -> Rect {
        match self {
            Self::Landed(rect)
            | Self::Clamped(rect)
            | Self::Stable(rect)
            | Self::Unstable(rect) => rect,
        }
    }

    /// Short diagnostic label for bucketing shadow/telemetry logs.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Landed(_) => "landed",
            Self::Clamped(_) => "clamped",
            Self::Stable(_) => "stable",
            Self::Unstable(_) => "unstable",
        }
    }
}

/// One completed settlement result, including how many poll rounds it took.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WriteSettlement {
    pub window_id: WindowId,
    pub outcome: WriteOutcome,
    pub rounds: u32,
}

#[derive(Debug, Clone, Copy)]
struct PendingEntry {
    before: Option<Rect>,
    target: Rect,
    constrained: bool,
    last_observed: Option<Rect>,
    consecutive_same: u32,
    rounds: u32,
}

/// Tick-driven batch settlement confirmer for macOS AX window writes.
#[derive(Debug, Clone)]
pub struct WriteSettlementConfirmer {
    pending: BTreeMap<WindowId, PendingEntry>,
    max_rounds: u32,
}

impl Default for WriteSettlementConfirmer {
    fn default() -> Self {
        Self::new()
    }
}

impl WriteSettlementConfirmer {
    pub fn new() -> Self {
        Self::with_max_rounds(DEFAULT_MAX_SETTLE_ROUNDS)
    }

    pub fn with_max_rounds(max_rounds: u32) -> Self {
        Self {
            pending: BTreeMap::new(),
            max_rounds: max_rounds.max(1),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn is_pending(&self, window_id: WindowId) -> bool {
        self.pending.contains_key(&window_id)
    }

    pub fn pending_window_ids(&self) -> Vec<WindowId> {
        self.pending.keys().copied().collect()
    }

    /// Submit one or more writes for settlement tracking. Replaces any prior
    /// pending entry for the same `window_id` while preserving unrelated
    /// windows' in-flight confirmations.
    pub fn submit(&mut self, writes: impl IntoIterator<Item = PendingWrite>) {
        for write in writes {
            self.pending.insert(
                write.window_id,
                PendingEntry {
                    before: write.before,
                    target: write.target,
                    constrained: write.constrained,
                    last_observed: None,
                    consecutive_same: 0,
                    rounds: 0,
                },
            );
        }
    }

    /// Stop tracking a window (e.g. surface retired or window vanished).
    pub fn forget(&mut self, window_id: WindowId) {
        self.pending.remove(&window_id);
    }

    /// Advance all pending entries by one tick using a single batched
    /// WindowServer bounds snapshot.
    pub fn advance(&mut self, observed: &BTreeMap<WindowId, Rect>) -> Vec<WriteSettlement> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let mut settled = Vec::new();
        let mut finished = Vec::new();

        for (&window_id, entry) in &mut self.pending {
            entry.rounds = entry.rounds.saturating_add(1);
            let Some(&obs) = observed.get(&window_id) else {
                if entry.rounds >= self.max_rounds {
                    let fallback = entry.last_observed.unwrap_or(entry.target);
                    settled.push(WriteSettlement {
                        window_id,
                        outcome: WriteOutcome::Unstable(fallback),
                        rounds: entry.rounds,
                    });
                    finished.push(window_id);
                }
                continue;
            };

            if rectangles_within_tolerance(entry.target, obs) {
                settled.push(WriteSettlement {
                    window_id,
                    outcome: WriteOutcome::Landed(obs),
                    rounds: entry.rounds,
                });
                finished.push(window_id);
                continue;
            }

            // False-settlement guard: if the window is still sitting at its
            // pre-write frame, a slow app has not applied the AX write yet.
            let still_at_before = entry
                .before
                .is_some_and(|before| rectangles_within_tolerance(before, obs));
            if still_at_before {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
                if entry.rounds >= self.max_rounds {
                    settled.push(WriteSettlement {
                        window_id,
                        outcome: WriteOutcome::Unstable(obs),
                        rounds: entry.rounds,
                    });
                    finished.push(window_id);
                }
                continue;
            }

            let same_as_previous = entry
                .last_observed
                .is_some_and(|prev| rectangles_within_tolerance(prev, obs));
            if same_as_previous {
                entry.consecutive_same = entry.consecutive_same.saturating_add(1);
                if entry.consecutive_same >= 1 {
                    let outcome = classify_settled_deviation(entry, obs);
                    settled.push(WriteSettlement {
                        window_id,
                        outcome,
                        rounds: entry.rounds,
                    });
                    finished.push(window_id);
                    continue;
                }
            } else {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
            }

            if entry.rounds >= self.max_rounds {
                settled.push(WriteSettlement {
                    window_id,
                    outcome: WriteOutcome::Unstable(obs),
                    rounds: entry.rounds,
                });
                finished.push(window_id);
            }
        }

        for window_id in finished {
            self.pending.remove(&window_id);
        }
        settled
    }
}

fn classify_settled_deviation(entry: &PendingEntry, observed: Rect) -> WriteOutcome {
    let size_differs = (entry.target.size.width - observed.size.width).abs() > SIZE_TOLERANCE
        || (entry.target.size.height - observed.size.height).abs() > SIZE_TOLERANCE;
    if entry.constrained || size_differs {
        WriteOutcome::Clamped(observed)
    } else {
        WriteOutcome::Stable(observed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn obs(pairs: &[(WindowId, Rect)]) -> BTreeMap<WindowId, Rect> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn immediate_target_match_resolves_as_landed_on_first_round() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(5);
        let id = WindowId(1);
        let before = rect(0.0, 0.0, 500.0, 500.0);
        let target = rect(100.0, 50.0, 600.0, 700.0);
        confirmer.submit([PendingWrite {
            window_id: id,
            before: Some(before),
            target,
            constrained: false,
        }]);

        let settled = confirmer.advance(&obs(&[(id, rect(100.5, 50.5, 601.0, 699.0))]));
        assert_eq!(settled.len(), 1);
        assert!(matches!(settled[0].outcome, WriteOutcome::Landed(_)));
        assert_eq!(settled[0].rounds, 1);
        assert!(confirmer.is_empty());
    }

    #[test]
    fn pre_write_frame_across_consecutive_rounds_does_not_false_settle() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
        let id = WindowId(2);
        let before = rect(0.0, 0.0, 500.0, 500.0);
        let target = rect(200.0, 50.0, 600.0, 700.0);
        confirmer.submit([PendingWrite {
            window_id: id,
            before: Some(before),
            target,
            constrained: false,
        }]);

        // Slow app still reports `before` for 3 ticks: must NOT settle as Stable(before).
        assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
        assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
        assert!(confirmer.advance(&obs(&[(id, before)])).is_empty());
        assert!(confirmer.is_pending(id));

        // On tick 4 it finally lands at target.
        let settled = confirmer.advance(&obs(&[(id, target)]));
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0].outcome, WriteOutcome::Landed(target));
        assert_eq!(settled[0].rounds, 4);
    }

    #[test]
    fn two_consecutive_identical_clamped_frames_resolve_as_clamped() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
        let id = WindowId(3);
        let before = rect(0.0, 0.0, 800.0, 600.0);
        let target = rect(100.0, 50.0, 300.0, 600.0);
        let clamped = rect(100.0, 50.0, 420.0, 600.0);
        confirmer.submit([PendingWrite {
            window_id: id,
            before: Some(before),
            target,
            constrained: false,
        }]);

        // First observation at clamped frame: not settled yet.
        assert!(confirmer.advance(&obs(&[(id, clamped)])).is_empty());
        // Second consecutive identical observation: Clamped!
        let settled = confirmer.advance(&obs(&[(id, clamped)]));
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0].outcome, WriteOutcome::Clamped(clamped));
        assert_eq!(settled[0].rounds, 2);
    }

    #[test]
    fn two_consecutive_identical_shifted_origin_frames_resolve_as_stable() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(6);
        let id = WindowId(4);
        let before = rect(0.0, 0.0, 500.0, 500.0);
        let target = rect(100.0, 10.0, 500.0, 500.0);
        let shifted = rect(100.0, 38.0, 500.0, 500.0); // menu-bar clamped origin
        confirmer.submit([PendingWrite {
            window_id: id,
            before: Some(before),
            target,
            constrained: false,
        }]);

        assert!(confirmer.advance(&obs(&[(id, shifted)])).is_empty());
        let settled = confirmer.advance(&obs(&[(id, shifted)]));
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0].outcome, WriteOutcome::Stable(shifted));
    }

    #[test]
    fn budget_exhaustion_while_moving_resolves_as_unstable() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(3);
        let id = WindowId(5);
        confirmer.submit([PendingWrite {
            window_id: id,
            before: Some(rect(0.0, 0.0, 400.0, 400.0)),
            target: rect(300.0, 0.0, 400.0, 400.0),
            constrained: false,
        }]);

        assert!(
            confirmer
                .advance(&obs(&[(id, rect(50.0, 0.0, 400.0, 400.0))]))
                .is_empty()
        );
        assert!(
            confirmer
                .advance(&obs(&[(id, rect(120.0, 0.0, 400.0, 400.0))]))
                .is_empty()
        );
        let last = rect(180.0, 0.0, 400.0, 400.0);
        let settled = confirmer.advance(&obs(&[(id, last)]));
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0].outcome, WriteOutcome::Unstable(last));
        assert!(confirmer.is_empty());
    }

    #[test]
    fn per_window_replace_preserves_other_pending_windows() {
        let mut confirmer = WriteSettlementConfirmer::with_max_rounds(5);
        let a = WindowId(10);
        let b = WindowId(11);
        let target_a1 = rect(100.0, 0.0, 400.0, 400.0);
        let target_a2 = rect(200.0, 0.0, 400.0, 400.0);
        let target_b = rect(600.0, 0.0, 400.0, 400.0);
        confirmer.submit([
            PendingWrite {
                window_id: a,
                before: None,
                target: target_a1,
                constrained: false,
            },
            PendingWrite {
                window_id: b,
                before: None,
                target: target_b,
                constrained: false,
            },
        ]);

        // New write for `a` only: `b` stays pending.
        confirmer.submit([PendingWrite {
            window_id: a,
            before: Some(target_a1),
            target: target_a2,
            constrained: false,
        }]);
        assert!(confirmer.is_pending(a));
        assert!(confirmer.is_pending(b));

        let settled = confirmer.advance(&obs(&[(a, target_a2), (b, target_b)]));
        assert_eq!(settled.len(), 2);
        assert!(confirmer.is_empty());
    }
}
