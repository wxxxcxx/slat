//! Platform world-facts converger enforcing ADR-0048's guarantees below the
//! semantic core boundary:
//! 1. Stable identity (`SurfaceId -> LogicalWindowId` with tab-group rebinding)
//! 2. Self-consistent facts (drops unreadable AX / unreadable Space inventory
//!    and filters slat's own surfaces via registry + own-PID fallback)
//! 3. Eventual consistency without regression (monotonic generation guard +
//!    deduplication)
//! 4. Echo suppression (absorbs self-induced geometry and focus echoes)
//! 5. Temporal convergence (suppresses pre-transition snapshots while a Space
//!    switch is in flight)

use crate::identity::WindowIdentityRegistry;
use slat_core::{
    DisplayId, DisplaySpaces, LogicalWindowId, ProcessId, Rect, SpaceId, WindowFacts, WindowOrigin,
    WorldFacts,
};
use slat_domain::{
    DisplayInfo, LiveWindow, SurfaceId, is_non_standard_window, rectangles_within_tolerance,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

const ECHO_SUPPRESSION_WINDOW: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EchoCheck {
    NotAnEcho,
    Absorbed,
}

#[derive(Debug, Clone, Copy)]
struct ArmedEcho {
    expected_frame: Rect,
    suppress_until: Instant,
}

#[derive(Debug, Clone, Copy)]
struct ArmedFocusEcho {
    window_id: LogicalWindowId,
    suppress_until: Instant,
}

#[derive(Debug, Clone)]
struct ConvergedWindowRecord {
    generation: u64,
    facts: WindowFacts,
}

/// Converges raw macOS / `DesktopReading` observations into a maintained
/// [`WorldFacts`] snapshot for [`slat_core::CoreMachine::apply_facts`].
#[derive(Debug)]
pub(crate) struct PlatformEventConverger {
    identity: WindowIdentityRegistry,
    own_pid: ProcessId,
    own_surfaces: BTreeSet<SurfaceId>,
    topology_generation: u64,
    displays: Vec<DisplaySpaces>,
    windows: BTreeMap<LogicalWindowId, ConvergedWindowRecord>,
    focus: Option<LogicalWindowId>,
    echoes: BTreeMap<LogicalWindowId, ArmedEcho>,
    focus_echo: Option<ArmedFocusEcho>,
    in_flight_space_target: Option<SpaceId>,
}

impl Default for PlatformEventConverger {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformEventConverger {
    pub(crate) fn new() -> Self {
        Self {
            identity: WindowIdentityRegistry::default(),
            own_pid: ProcessId(std::process::id() as i32),
            own_surfaces: BTreeSet::new(),
            topology_generation: 0,
            displays: Vec::new(),
            windows: BTreeMap::new(),
            focus: None,
            echoes: BTreeMap::new(),
            focus_echo: None,
            in_flight_space_target: None,
        }
    }

    pub(crate) fn set_own_pid(&mut self, pid: ProcessId) {
        self.own_pid = pid;
    }

    /// Register a slat-owned surface (stand-in, toast, overlay, handle) so it
    /// is never admitted into [`WorldFacts`].
    pub(crate) fn register_own_surface(&mut self, surface: SurfaceId) {
        self.own_surfaces.insert(surface);
    }

    /// Unregister a previously registered slat-owned surface after dismissal.
    pub(crate) fn unregister_own_surface(&mut self, surface: SurfaceId) {
        self.own_surfaces.remove(&surface);
    }

    /// Whether a surface belongs to slat itself (explicit own-surface registry
    /// or own-PID fallback).
    pub(crate) fn is_own_surface(&self, surface: SurfaceId, pid: ProcessId) -> bool {
        self.own_surfaces.contains(&surface) || pid == self.own_pid
    }

    pub(crate) fn identity(&self) -> &WindowIdentityRegistry {
        &self.identity
    }

    pub(crate) fn logical_id_for_surface(&self, surface: SurfaceId) -> Option<LogicalWindowId> {
        self.identity.logical_id_for_surface(surface)
    }

    pub(crate) fn resolve_or_register_surface(
        &mut self,
        surface: SurfaceId,
        pid: ProcessId,
    ) -> LogicalWindowId {
        self.identity.resolve_or_register(surface, pid)
    }

    /// Return a read-only view of the current converged [`WorldFacts`].
    #[allow(dead_code)]
    pub(crate) fn current_world_facts(&self) -> WorldFacts {
        WorldFacts {
            windows: self
                .windows
                .values()
                .map(|record| record.facts.clone())
                .collect(),
            focus: self.focus,
            displays: self.displays.clone(),
        }
    }

    /// Arm echo suppression for a window whose frame was just written by the
    /// platform effect executor.
    pub(crate) fn arm_geometry_echo(&mut self, id: LogicalWindowId, target: Rect, now: Instant) {
        self.echoes.insert(
            id,
            ArmedEcho {
                expected_frame: target,
                suppress_until: now + ECHO_SUPPRESSION_WINDOW,
            },
        );
    }

    /// Arm focus-echo suppression for a window just activated by an
    /// `Effect::Focus` execution (ADR-0048 Guarantee #4).
    pub(crate) fn arm_focus_echo(&mut self, id: LogicalWindowId, now: Instant) {
        self.focus_echo = Some(ArmedFocusEcho {
            window_id: id,
            suppress_until: now + ECHO_SUPPRESSION_WINDOW,
        });
    }

    /// Converge a system focus notification into an updated [`WorldFacts`]
    /// snapshot, absorbing self-induced activation echoes within the
    /// suppression window and excluding slat's own surfaces.
    pub(crate) fn converge_focus_changed(
        &mut self,
        surface: Option<SurfaceId>,
        now: Instant,
    ) -> Option<WorldFacts> {
        let focused = surface
            .filter(|s| !self.own_surfaces.contains(s))
            .and_then(|s| self.identity.logical_id_for_surface(s));
        if let Some(armed) = self.focus_echo {
            if now > armed.suppress_until {
                self.focus_echo = None;
            } else if focused == Some(armed.window_id) {
                self.focus_echo = None;
                return None;
            }
        }
        self.focus = focused;
        Some(self.take_world_facts())
    }

    /// Check whether an incoming geometry change notification is a self-induced
    /// echo of a recent layout write (ADR-0048 Guarantee #4).
    pub(crate) fn check_geometry_echo(
        &mut self,
        surface: SurfaceId,
        observed_frame: Rect,
        now: Instant,
    ) -> EchoCheck {
        let Some(logical_id) = self.identity.logical_id_for_surface(surface) else {
            return EchoCheck::NotAnEcho;
        };
        let Some(armed) = self.echoes.get(&logical_id).copied() else {
            return EchoCheck::NotAnEcho;
        };
        if now > armed.suppress_until {
            self.echoes.remove(&logical_id);
            return EchoCheck::NotAnEcho;
        }
        if rectangles_within_tolerance(armed.expected_frame, observed_frame) {
            EchoCheck::Absorbed
        } else {
            EchoCheck::NotAnEcho
        }
    }

    /// Record an unconfirmed in-flight Space transition target (ADR-0039 /
    /// ADR-0048 Guarantee #5). Intermediate topology snapshots still showing
    /// the pre-transition Space are suppressed until `target` lands.
    pub(crate) fn begin_space_transition(&mut self, target: SpaceId) {
        self.in_flight_space_target = Some(target);
    }

    pub(crate) fn in_flight_space_target(&self) -> Option<SpaceId> {
        self.in_flight_space_target
    }

    pub(crate) fn clear_space_transition(&mut self) {
        self.in_flight_space_target = None;
    }

    /// Converge a display topology read into an updated [`WorldFacts`].
    ///
    /// Guarantees #2, #3, and #5: drops snapshots with unreadable Space
    /// inventories (`spaces: None`), rejects stale generations, suppresses
    /// pre-transition snapshots while a Space switch is in flight, and
    /// suppresses identical repeats.
    pub(crate) fn converge_topology(
        &mut self,
        generation: u64,
        displays: &[DisplayInfo],
        active_display: Option<DisplayId>,
    ) -> Option<WorldFacts> {
        if generation < self.topology_generation {
            return None;
        }
        if let Some(target) = self.in_flight_space_target {
            let landed = displays
                .iter()
                .any(|display| display.current_space == Some(target));
            if !landed {
                return None;
            }
            self.in_flight_space_target = None;
        }
        let mut converged = Vec::with_capacity(displays.len());
        for display in displays {
            let spaces = display.spaces.as_ref()?.clone();
            let is_active = match active_display.as_ref() {
                Some(active_id) => display.id == *active_id,
                None => display.is_active,
            };
            converged.push(DisplaySpaces {
                id: display.id.clone(),
                frame: display.frame,
                visible_frame: display.visible_frame,
                menu_bar_height: display.menu_bar_height,
                spaces,
                current_space: display.current_space,
                name: display.name.clone(),
                is_active,
            });
        }
        if self.displays == converged {
            self.topology_generation = generation;
            return None;
        }
        self.topology_generation = generation;
        self.displays = converged;
        Some(self.take_world_facts())
    }

    /// Converge one live window observation into an updated [`WorldFacts`].
    ///
    /// Returns `(logical_id, is_new, world_facts)` when the snapshot changed.
    ///
    /// Guarantees #1, #2, and #3:
    /// - Filters out slat's own surfaces (registry + own-PID fallback).
    /// - Rebinds native tab surfaces sharing `(pid, tab_group_hash)` onto the
    ///   existing `LogicalWindowId` instead of creating a new window.
    /// - Drops unreadable snapshots (`!live.has_accessibility_facts()`).
    /// - Rejects stale generations (`generation < record.generation`).
    /// - Suppresses duplicate facts.
    pub(crate) fn converge_window(
        &mut self,
        generation: u64,
        live: &LiveWindow,
        space: SpaceId,
        bundle_id: Option<String>,
        now: Instant,
    ) -> Option<(LogicalWindowId, bool, WorldFacts)> {
        let surface = live.id();
        let pid = live.window.pid;
        if self.is_own_surface(surface, pid) {
            return None;
        }
        if !live.has_accessibility_facts() {
            return None;
        }

        let logical_id = self.resolve_stable_id(surface, pid, live.tab_group_hash, now);

        let mut facts = WindowFacts {
            id: logical_id,
            pid,
            space,
            bundle_id,
            app_name: live.window.app_name.clone(),
            title: live.title.clone(),
            subrole: live.subrole.clone(),
            layer: live.window.layer,
            is_standard: !is_non_standard_window(live),
            is_resizable: live.is_resizable,
            has_titlebar: live.has_titlebar,
            is_minimized: live.is_minimized,
            is_full_screen: live.is_full_screen,
            is_hidden: live.is_hidden,
            origin: WindowOrigin::Appeared,
        };

        if let Some(existing) = self.windows.get(&logical_id) {
            if generation < existing.generation {
                return None;
            }
            if existing.facts.same_attributes(&facts) {
                let mut updated = existing.facts.clone();
                updated.origin = WindowOrigin::Existing;
                self.windows.insert(
                    logical_id,
                    ConvergedWindowRecord {
                        generation,
                        facts: updated,
                    },
                );
                return None;
            }
            facts.origin = if existing.facts.space != space {
                WindowOrigin::Migrated
            } else if !existing.facts.is_manageable() && facts.is_manageable() {
                WindowOrigin::Restored
            } else {
                WindowOrigin::Existing
            };
            self.windows
                .insert(logical_id, ConvergedWindowRecord { generation, facts });
            return Some((logical_id, false, self.take_world_facts()));
        }

        self.windows
            .insert(logical_id, ConvergedWindowRecord { generation, facts });
        Some((logical_id, true, self.take_world_facts()))
    }

    /// Converge a surface closure into an updated [`WorldFacts`].
    ///
    /// Own surfaces and retired surfaces (replaced by a native tab rebind) are
    /// absorbed without closing the logical window (Guarantee #1).
    pub(crate) fn converge_window_closed(
        &mut self,
        surface: SurfaceId,
    ) -> Option<(LogicalWindowId, WorldFacts)> {
        if self.own_surfaces.contains(&surface) || self.identity.is_retired_surface(surface) {
            return None;
        }
        let logical_id = self.identity.logical_id_for_surface(surface)?;
        self.identity.remove_logical(logical_id);
        self.windows.remove(&logical_id);
        self.echoes.remove(&logical_id);
        if self.focus == Some(logical_id) {
            self.focus = None;
        }
        if self
            .focus_echo
            .is_some_and(|armed| armed.window_id == logical_id)
        {
            self.focus_echo = None;
        }
        Some((logical_id, self.take_world_facts()))
    }

    /// Snapshot the current [`WorldFacts`] and reset stored window origins to
    /// [`WindowOrigin::Existing`] for subsequent snapshots.
    fn take_world_facts(&mut self) -> WorldFacts {
        let windows = self
            .windows
            .values()
            .map(|record| record.facts.clone())
            .collect();
        for record in self.windows.values_mut() {
            record.facts.origin = WindowOrigin::Existing;
        }
        WorldFacts {
            windows,
            focus: self.focus,
            displays: self.displays.clone(),
        }
    }

    fn resolve_stable_id(
        &mut self,
        surface: SurfaceId,
        pid: ProcessId,
        tab_group_hash: Option<u64>,
        now: Instant,
    ) -> LogicalWindowId {
        if let Some(existing) = self.identity.logical_id_for_surface(surface) {
            if tab_group_hash.is_some() {
                self.identity
                    .update_tab_group_hash(existing, tab_group_hash);
            }
            return existing;
        }
        if let Some(hash) = tab_group_hash
            && let Some(matched) = self.identity.find_unique_by_tab_group(pid, hash, surface)
        {
            self.identity.rebind_surface(matched, surface, now);
            self.identity.update_tab_group_hash(matched, Some(hash));
            return matched;
        }
        let logical_id = self.identity.resolve_or_register(surface, pid);
        if tab_group_hash.is_some() {
            self.identity
                .update_tab_group_hash(logical_id, tab_group_hash);
        }
        logical_id
    }
}
