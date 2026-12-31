//! Pure pairing state machine for SkyLight `1325`/`1326` Space handovers.
//!
//! A native tab switch retires one window surface and presents another on the
//! same Space within tens of microseconds. Pairing is deliberately
//! conservative: only one unambiguous join and one unambiguous leave of the
//! same application and Space inside the pairing window produce a handover.
//! Ambiguity and events around a Space switch are dropped without guessing.

use slat_platform_api::legacy::{ProcessId, SpaceId, SurfaceId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Maximum age difference between the two halves of one handover.
pub(crate) const HANDOVER_PAIRING_WINDOW: Duration = Duration::from_millis(50);
/// How long after a Space switch Space-window notifications cannot pair.
pub(crate) const SPACE_SWITCH_SUPPRESSION_WINDOW: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpaceHandover {
    pub space: SpaceId,
    pub pid: ProcessId,
    pub from: SurfaceId,
    pub to: SurfaceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Polarity {
    Joined,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Half {
    polarity: Polarity,
    surface: SurfaceId,
    at: Instant,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SpaceHandoverTracker {
    pending: BTreeMap<(SpaceId, ProcessId), Vec<Half>>,
    expired_leaves: Vec<(SpaceId, SurfaceId)>,
    suppressed_until: Option<Instant>,
}

impl SpaceHandoverTracker {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A Space switch invalidates every in-flight half and suppresses pairing
    /// until the short protection window passes.
    pub(crate) fn note_space_switch(&mut self, now: Instant) {
        self.pending.clear();
        self.expired_leaves.clear();
        self.suppressed_until = Some(now + SPACE_SWITCH_SUPPRESSION_WINDOW);
    }

    pub(crate) fn record_leave(
        &mut self,
        space: SpaceId,
        pid: ProcessId,
        surface: SurfaceId,
        now: Instant,
    ) -> Option<SpaceHandover> {
        self.record(space, pid, surface, Polarity::Left, now)
    }

    pub(crate) fn record_join(
        &mut self,
        space: SpaceId,
        pid: ProcessId,
        surface: SurfaceId,
        now: Instant,
    ) -> Option<SpaceHandover> {
        self.record(space, pid, surface, Polarity::Joined, now)
    }

    pub(crate) fn purge_expired(&mut self, now: Instant) {
        let expired_leaves = &mut self.expired_leaves;
        self.pending.retain(|&(space, _), halves| {
            halves.retain(|half| {
                let keep = now.saturating_duration_since(half.at) <= HANDOVER_PAIRING_WINDOW;
                if !keep && half.polarity == Polarity::Left {
                    expired_leaves.push((space, half.surface));
                }
                keep
            });
            !halves.is_empty()
        });
    }

    /// Purge expired halves and return any unpaired `SpaceSurfaceLeft` events
    /// that outlived the native-tab pairing window.
    pub(crate) fn drain_expired_leaves(&mut self, now: Instant) -> Vec<(SpaceId, SurfaceId)> {
        self.purge_expired(now);
        std::mem::take(&mut self.expired_leaves)
    }

    /// The earliest pairing-window expiry among in-flight halves. A tick at
    /// this deadline purges them and lets the expired leaves reach reconcile.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.pending
            .values()
            .flatten()
            .map(|half| half.at + HANDOVER_PAIRING_WINDOW)
            .min()
    }

    fn suppressed(&self, now: Instant) -> bool {
        self.suppressed_until.is_some_and(|until| now < until)
    }

    fn record(
        &mut self,
        space: SpaceId,
        pid: ProcessId,
        surface: SurfaceId,
        polarity: Polarity,
        now: Instant,
    ) -> Option<SpaceHandover> {
        self.purge_expired(now);
        if self.suppressed(now) {
            return None;
        }
        let key = (space, pid);
        let incoming = Half {
            polarity,
            surface,
            at: now,
        };
        let halves = self.pending.entry(key).or_default();
        // A repeated delivery of the same half replaces its timestamp instead
        // of manufacturing an ambiguity with itself.
        if let Some(existing) = halves
            .iter_mut()
            .find(|half| half.polarity == polarity && half.surface == surface)
        {
            existing.at = now;
            return None;
        }
        let opposite = polarity.opposite();
        let matching = halves
            .iter()
            .copied()
            .filter(|half| {
                half.polarity == opposite
                    && half.surface != surface
                    && now.saturating_duration_since(half.at) <= HANDOVER_PAIRING_WINDOW
            })
            .collect::<Vec<_>>();
        match matching.as_slice() {
            [] => {
                halves.push(incoming);
                None
            }
            [partner] => {
                let partner = *partner;
                halves.retain(|half| *half != partner);
                if halves.is_empty() {
                    self.pending.remove(&key);
                }
                let (from, to) = match polarity {
                    Polarity::Joined => (partner.surface, surface),
                    Polarity::Left => (surface, partner.surface),
                };
                Some(SpaceHandover {
                    space,
                    pid,
                    from,
                    to,
                })
            }
            _ => {
                // Ambiguous: abandon every candidate for this (space, pid).
                self.pending.remove(&key);
                None
            }
        }
    }
}

impl Polarity {
    fn opposite(self) -> Self {
        match self {
            Self::Joined => Self::Left,
            Self::Left => Self::Joined,
        }
    }
}
