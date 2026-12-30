//! Non-blocking, tick-driven batch write settlement confirmer.
//!
//! Accessibility frame writes are asynchronous: the AX call returns before the
//! application finishes applying (or clamping / tweening) the new frame in
//! WindowServer. This state machine absorbs that platform uncertainty inside
//! `slat-engine` without sleeping or spawning an async runtime:
//!
//! - Callers submit writes via [`WriteSettlementConfirmer::submit`] (per-window
//!   replace, never clearing unrelated windows).
//! - Each engine tick samples one batched visible-frame read for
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
//!
//! The confirmer only knows opaque [`PlatformWindow`] handles; the daemon's
//! identity registry is the sole translator to logical window identity.

use slat_platform_api::PlatformWindow;
use std::collections::BTreeMap;

/// Tolerance for deciding whether two frames are the same settled frame.
pub const SIZE_TOLERANCE: f64 = 2.0;
/// Origin tolerance for deciding whether two frames are the same settled frame.
pub const ORIGIN_TOLERANCE: f64 = 1.0;

/// Default maximum number of tick rounds before a pending write is declared
/// [`WriteOutcome::Unstable`]. At 60 Hz (~16.7 ms/tick), 20 rounds covers
/// ~330 ms, comfortably above the ~270 ms macOS app-tween bound.
pub const DEFAULT_MAX_SETTLE_ROUNDS: u32 = 20;

/// One submitted window frame write awaiting visible-frame settlement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingWrite {
    pub window: PlatformWindow,
    /// The window's frame before the write, when known. Used to prevent
    /// declaring false settlement while a slow app still reports its pre-write
    /// frame across consecutive ticks.
    pub before: Option<slat_core::Rect>,
    /// The frame requested by the write.
    pub target: slat_core::Rect,
    /// Whether the caller already knows the window is size-constrained.
    pub constrained: bool,
}

/// Deterministic four-state outcome emitted once a submitted write settles or
/// exhausts its round budget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WriteOutcome {
    /// The platform reported a frame matching `target` within tolerance.
    Landed(slat_core::Rect),
    /// The platform came to rest at a frame whose size differs from `target`
    /// (or the write was marked constrained).
    Clamped(slat_core::Rect),
    /// The platform came to rest at a frame different from `target` (origin
    /// shifted, e.g. display clamping) with two consecutive identical readings.
    Stable(slat_core::Rect),
    /// Round budget exhausted while the window was still moving, stuck at
    /// `before`, or unreadable.
    Unstable(slat_core::Rect),
}

impl WriteOutcome {
    /// The actual frame observed (or fallback target when unreadable).
    pub const fn frame(self) -> slat_core::Rect {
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
    pub window: PlatformWindow,
    pub outcome: WriteOutcome,
    pub rounds: u32,
}

#[derive(Debug, Clone, Copy)]
struct PendingEntry {
    before: Option<slat_core::Rect>,
    target: slat_core::Rect,
    constrained: bool,
    last_observed: Option<slat_core::Rect>,
    consecutive_same: u32,
    rounds: u32,
}

/// Tick-driven batch settlement confirmer keyed only by [`PlatformWindow`].
#[derive(Debug, Clone)]
pub struct WriteSettlementConfirmer {
    pending: BTreeMap<PlatformWindow, PendingEntry>,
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

    pub fn is_pending(&self, window: PlatformWindow) -> bool {
        self.pending.contains_key(&window)
    }

    pub fn pending_window_ids(&self) -> Vec<PlatformWindow> {
        self.pending.keys().copied().collect()
    }

    /// Submit one or more writes for settlement tracking. Replaces any prior
    /// pending entry for the same handle while preserving unrelated windows'
    /// in-flight confirmations.
    pub fn submit(&mut self, writes: impl IntoIterator<Item = PendingWrite>) {
        for write in writes {
            self.pending.insert(
                write.window,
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
    pub fn forget(&mut self, window: PlatformWindow) {
        self.pending.remove(&window);
    }

    /// Advance all pending entries by one tick using a single batched
    /// visible-frame snapshot.
    pub fn advance(
        &mut self,
        observed: &BTreeMap<PlatformWindow, slat_core::Rect>,
    ) -> Vec<WriteSettlement> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let mut settled = Vec::new();
        let mut finished = Vec::new();

        for (&window, entry) in &mut self.pending {
            entry.rounds = entry.rounds.saturating_add(1);
            let Some(&obs) = observed.get(&window) else {
                if entry.rounds >= self.max_rounds {
                    let fallback = entry.last_observed.unwrap_or(entry.target);
                    settled.push(WriteSettlement {
                        window,
                        outcome: WriteOutcome::Unstable(fallback),
                        rounds: entry.rounds,
                    });
                    finished.push(window);
                }
                continue;
            };

            if rectangles_within_tolerance(entry.target, obs) {
                settled.push(WriteSettlement {
                    window,
                    outcome: WriteOutcome::Landed(obs),
                    rounds: entry.rounds,
                });
                finished.push(window);
                continue;
            }

            // False-settlement guard: if the window is still sitting at its
            // pre-write frame, a slow app has not applied the write yet.
            let still_at_before = entry
                .before
                .is_some_and(|before| rectangles_within_tolerance(before, obs));
            if still_at_before {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
                if entry.rounds >= self.max_rounds {
                    settled.push(WriteSettlement {
                        window,
                        outcome: WriteOutcome::Unstable(obs),
                        rounds: entry.rounds,
                    });
                    finished.push(window);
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
                        window,
                        outcome,
                        rounds: entry.rounds,
                    });
                    finished.push(window);
                    continue;
                }
            } else {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
            }

            if entry.rounds >= self.max_rounds {
                settled.push(WriteSettlement {
                    window,
                    outcome: WriteOutcome::Unstable(obs),
                    rounds: entry.rounds,
                });
                finished.push(window);
            }
        }

        for window in finished {
            self.pending.remove(&window);
        }
        settled
    }

    /// Advance pending entries from one batched `observe_frames` result.
    ///
    /// The map carries every handle the platform returned in this read:
    /// - a pending handle **absent** from the map disappeared; confirmation
    ///   stops without settling and without touching membership;
    /// - a present handle with `None` is invisible (hidden/minimized/another
    ///   Space), not Gone: it neither settles nor spends the round budget;
    /// - a present handle with `Some(frame)` advances the normal settlement
    ///   state machine.
    pub fn advance_visible_frames(
        &mut self,
        present: &BTreeMap<PlatformWindow, Option<slat_core::Rect>>,
    ) -> Vec<WriteSettlement> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let mut settled = Vec::new();
        let mut finished = Vec::new();

        for (&window, entry) in &mut self.pending {
            let Some(sample) = present.get(&window) else {
                // The requested handle is missing from the answer: it is Gone.
                // Stop confirming, but membership is the core/desired's call.
                finished.push(window);
                continue;
            };
            let Some(obs) = *sample else {
                // Invisible is not Gone; it cannot settle a frame write.
                continue;
            };
            entry.rounds = entry.rounds.saturating_add(1);

            if rectangles_within_tolerance(entry.target, obs) {
                settled.push(WriteSettlement {
                    window,
                    outcome: WriteOutcome::Landed(obs),
                    rounds: entry.rounds,
                });
                finished.push(window);
                continue;
            }

            let still_at_before = entry
                .before
                .is_some_and(|before| rectangles_within_tolerance(before, obs));
            if still_at_before {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
                if entry.rounds >= self.max_rounds {
                    settled.push(WriteSettlement {
                        window,
                        outcome: WriteOutcome::Unstable(obs),
                        rounds: entry.rounds,
                    });
                    finished.push(window);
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
                        window,
                        outcome,
                        rounds: entry.rounds,
                    });
                    finished.push(window);
                    continue;
                }
            } else {
                entry.last_observed = Some(obs);
                entry.consecutive_same = 0;
            }

            if entry.rounds >= self.max_rounds {
                settled.push(WriteSettlement {
                    window,
                    outcome: WriteOutcome::Unstable(obs),
                    rounds: entry.rounds,
                });
                finished.push(window);
            }
        }

        for window in finished {
            self.pending.remove(&window);
        }
        settled
    }
}

fn classify_settled_deviation(entry: &PendingEntry, observed: slat_core::Rect) -> WriteOutcome {
    let size_differs = (entry.target.size.width - observed.size.width).abs() > SIZE_TOLERANCE
        || (entry.target.size.height - observed.size.height).abs() > SIZE_TOLERANCE;
    if entry.constrained || size_differs {
        WriteOutcome::Clamped(observed)
    } else {
        WriteOutcome::Stable(observed)
    }
}

/// Whether two frames agree on both origin and size within tolerance.
pub fn rectangles_within_tolerance(lhs: slat_core::Rect, rhs: slat_core::Rect) -> bool {
    let origin_close = (lhs.origin.x - rhs.origin.x).abs() <= ORIGIN_TOLERANCE
        && (lhs.origin.y - rhs.origin.y).abs() <= ORIGIN_TOLERANCE;
    let size_close = (lhs.size.width - rhs.size.width).abs() <= SIZE_TOLERANCE
        && (lhs.size.height - rhs.size.height).abs() <= SIZE_TOLERANCE;
    origin_close && size_close
}
