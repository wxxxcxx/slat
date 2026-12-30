//! Platform event converger enforcing ADR-0048's event guarantees below the
//! semantic core boundary:
//! 1. Stable identity (`SurfaceId -> LogicalWindowId` with tab-group rebinding)
//! 2. Self-consistent facts (drops unreadable AX / unreadable Space inventory)
//! 3. Eventual consistency without regression (monotonic generation guard +
//!    deduplication)
//! 4. Echo suppression (absorbs self-induced geometry echoes)

use crate::identity::WindowIdentityRegistry;
use slat_core::{
    CoreEvent, DisplayId, DisplayTopology, LogicalWindowId, Rect, SpaceId, WindowFacts,
};
use slat_domain::{
    DisplayInfo, LiveWindow, SurfaceId, is_non_standard_window, rectangles_within_tolerance,
};
use std::collections::BTreeMap;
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

/// Converges raw macOS / `DesktopReading` observations into platform-guaranteed
/// [`CoreEvent`]s for [`slat_core::CoreMachine`].
#[derive(Debug, Default)]
pub(crate) struct PlatformEventConverger {
    identity: WindowIdentityRegistry,
    topology_generation: u64,
    last_topology: Option<(Vec<DisplayTopology>, Option<DisplayId>)>,
    windows: BTreeMap<LogicalWindowId, ConvergedWindowRecord>,
    echoes: BTreeMap<LogicalWindowId, ArmedEcho>,
    focus_echo: Option<ArmedFocusEcho>,
    in_flight_space_target: Option<SpaceId>,
}

impl PlatformEventConverger {
    pub(crate) fn new() -> Self {
        Self::default()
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
        pid: slat_core::ProcessId,
    ) -> LogicalWindowId {
        self.identity.resolve_or_register(surface, pid)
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

    /// Converge a system focus notification into `CoreEvent::FocusChanged`,
    /// absorbing self-induced activation echoes within the suppression window.
    pub(crate) fn converge_focus_changed(
        &mut self,
        surface: Option<SurfaceId>,
        now: Instant,
    ) -> Option<CoreEvent> {
        let focused = surface.and_then(|s| self.identity.logical_id_for_surface(s));
        if let Some(armed) = self.focus_echo {
            if now > armed.suppress_until {
                self.focus_echo = None;
            } else if focused == Some(armed.window_id) {
                self.focus_echo = None;
                return None;
            }
        }
        Some(CoreEvent::FocusChanged { focused })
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

    /// Converge a display topology read into `CoreEvent::TopologyChanged`.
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
    ) -> Option<CoreEvent> {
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
            converged.push(DisplayTopology {
                id: display.id.clone(),
                frame: display.frame,
                visible_frame: display.visible_frame,
                menu_bar_height: display.menu_bar_height,
                spaces,
                current_space: display.current_space,
                name: display.name.clone(),
                is_active: display.is_active,
            });
        }
        if self.last_topology.as_ref() == Some(&(converged.clone(), active_display.clone())) {
            self.topology_generation = generation;
            return None;
        }
        self.topology_generation = generation;
        self.last_topology = Some((converged.clone(), active_display.clone()));
        Some(CoreEvent::TopologyChanged {
            displays: converged,
            active_display,
        })
    }

    /// Converge one live window observation into `WindowAppeared` or
    /// `WindowFactsChanged`.
    ///
    /// Guarantees #1, #2, and #3:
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
    ) -> Option<CoreEvent> {
        if !live.has_accessibility_facts() {
            return None;
        }

        let surface = live.id();
        let pid = live.window.pid;
        let logical_id = self.resolve_stable_id(surface, pid, live.tab_group_hash, now);

        let facts = WindowFacts {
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
        };

        if let Some(existing) = self.windows.get(&logical_id) {
            if generation < existing.generation {
                return None;
            }
            if existing.facts == facts {
                self.windows
                    .insert(logical_id, ConvergedWindowRecord { generation, facts });
                return None;
            }
            self.windows.insert(
                logical_id,
                ConvergedWindowRecord {
                    generation,
                    facts: facts.clone(),
                },
            );
            return Some(CoreEvent::WindowFactsChanged { facts });
        }

        self.windows.insert(
            logical_id,
            ConvergedWindowRecord {
                generation,
                facts: facts.clone(),
            },
        );
        Some(CoreEvent::WindowAppeared { facts })
    }

    /// Converge a surface closure into `CoreEvent::WindowClosed`.
    ///
    /// Retired surfaces (replaced by a native tab rebind) are absorbed without
    /// closing the logical window (Guarantee #1).
    pub(crate) fn converge_window_closed(&mut self, surface: SurfaceId) -> Option<CoreEvent> {
        if self.identity.is_retired_surface(surface) {
            return None;
        }
        let logical_id = self.identity.logical_id_for_surface(surface)?;
        self.identity.remove_logical(logical_id);
        self.windows.remove(&logical_id);
        self.echoes.remove(&logical_id);
        if self
            .focus_echo
            .is_some_and(|armed| armed.window_id == logical_id)
        {
            self.focus_echo = None;
        }
        Some(CoreEvent::WindowClosed { id: logical_id })
    }

    fn resolve_stable_id(
        &mut self,
        surface: SurfaceId,
        pid: slat_core::ProcessId,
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
