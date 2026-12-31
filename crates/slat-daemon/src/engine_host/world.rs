//! Live `WorldFacts` bridge: measures binding `SizeConstraints` at the
//! snapshot gate, feeds the pure core through `apply_facts`, and derives the
//! `DesiredState` the engine consumes. The daemon's identity registry is the
//! only translator between core logical ids and opaque platform handles.

use super::*;
use slat_core::{DisplaySpaces, Effect, WindowFacts, WindowOrigin, WorldFacts};
use slat_engine::{
    DesiredState, DesiredVisibility, DesiredWindow, DesiredWindowKind, WindowIntent,
};
use slat_platform_api::PlatformWindow;
use slat_platform_api::legacy::WindowLimits;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Snapshot gate step: measure binding constraints for the cached live
    /// windows before the pass, apply the resulting `WorldFacts` through the
    /// core, and let the pass consume the constraints core accepted.
    pub(in crate::engine_host) fn apply_world_facts_at_snapshot_gate(&mut self) {
        if self.world_live.is_empty() {
            return;
        }
        self.world_displays = self.read_world_displays();
        let mut measured = BTreeMap::new();
        for surface in self.world_live.keys().copied() {
            if let Ok(limits) = self.desktop.size_limits(surface) {
                measured.insert(surface, limits);
            }
        }
        self.apply_world_facts_measured(&measured);
    }

    /// Merge the live facts and limits recorded during a layout pass and apply
    /// the updated `WorldFacts` snapshot to the core.
    pub(in crate::engine_host) fn merge_world_reads(
        &mut self,
        reads: &platform::WorldReadAccumulator,
    ) {
        self.world_live.extend(reads.live.clone());
        if self.world_displays.is_empty() {
            self.world_displays = self.read_world_displays();
        }
        self.apply_world_facts_measured(&reads.limits);
    }

    fn read_world_displays(&self) -> Vec<DisplaySpaces> {
        let Ok(displays) = self.desktop.displays() else {
            return self.world_displays.clone();
        };
        displays
            .into_iter()
            .map(|display| DisplaySpaces {
                id: display.id,
                frame: display.frame,
                visible_frame: display.visible_frame,
                menu_bar_height: display.menu_bar_height,
                spaces: display.spaces.unwrap_or_default(),
                current_space: display.current_space,
                name: display.name,
                is_active: display.is_active,
            })
            .collect()
    }

    fn apply_world_facts_measured(&mut self, measured: &BTreeMap<SurfaceId, WindowLimits>) {
        let mut effective = self.world_constraints.clone();
        effective.extend(measured.iter().map(|(surface, limits)| (*surface, *limits)));
        let mut windows = Vec::new();
        for (surface, live) in &self.world_live {
            let Some(logical) = self.identity.logical_id_for_surface(*surface) else {
                continue;
            };
            let Some(space) = self.spaces.window_space(logical) else {
                continue;
            };
            let limits = effective
                .get(surface)
                .copied()
                .unwrap_or_else(WindowLimits::unknown);
            windows.push(WindowFacts {
                id: logical,
                pid: live.window.pid,
                space,
                bundle_id: None,
                app_name: live.app_name().map(str::to_string),
                title: live.title.clone(),
                subrole: live.subrole.clone(),
                layer: live.layer(),
                is_standard: live.is_standard_window(),
                is_resizable: live.is_resizable,
                has_titlebar: live.has_titlebar,
                is_minimized: live.is_minimized,
                is_full_screen: live.is_full_screen,
                is_hidden: live.is_hidden,
                origin: WindowOrigin::Existing,
                constraints: limits.to_core_constraints(),
            });
        }
        let world = WorldFacts {
            windows,
            focus: self.focus_event(),
            displays: self.world_displays.clone(),
        };
        let effects = self.core.apply_facts(&world);
        self.world_constraints = effective;
        self.record_core_effects(effects);
    }

    fn record_core_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Place { id, frame, .. } => {
                    self.core_placements.insert(id, frame);
                }
                Effect::Raise { id } | Effect::Focus { id } => {
                    if let Some(handle) = self.platform_handle_for_logical(id) {
                        self.core_intents.push(WindowIntent::Raise(handle));
                    }
                }
                Effect::Minimize { id } => {
                    if let Some(handle) = self.platform_handle_for_logical(id) {
                        self.core_intents.push(WindowIntent::Minimize(handle));
                    }
                }
                Effect::Fullscreen { id, enter } => {
                    if let Some(handle) = self.platform_handle_for_logical(id) {
                        self.core_intents
                            .push(WindowIntent::Fullscreen { id: handle, enter });
                    }
                }
                Effect::Close { id } => {
                    if let Some(handle) = self.platform_handle_for_logical(id) {
                        self.core_intents.push(WindowIntent::Close(handle));
                    }
                }
                Effect::QuitApp { pid } => {
                    self.core_intents.push(WindowIntent::QuitApp(pid));
                }
                Effect::MoveToSpace { id, space } => {
                    if let Some(handle) = self.platform_handle_for_logical(id) {
                        self.core_intents
                            .push(WindowIntent::MoveToSpace { id: handle, space });
                    }
                }
                Effect::SwitchSpace { display, target } => {
                    self.core_intents
                        .push(WindowIntent::SwitchSpace { display, target });
                }
                Effect::CreateSpace { display } => {
                    self.core_intents
                        .push(WindowIntent::CreateSpace { display });
                }
                Effect::DestroySpace { space } => {
                    if let Some(spaces) = self.world_displays.first() {
                        self.core_intents.push(WindowIntent::DestroySpace {
                            display: spaces.id.clone(),
                            space,
                            index: 0,
                        });
                    }
                }
                Effect::MoveSpace {
                    space,
                    target_index,
                } => {
                    if let Some(spaces) = self.world_displays.first() {
                        self.core_intents.push(WindowIntent::MoveSpace {
                            display: spaces.id.clone(),
                            space,
                            target_index,
                        });
                    }
                }
                Effect::WarpPointer { point } => {
                    self.core_intents.push(WindowIntent::WarpPointer(point));
                }
                Effect::Hide { .. } | Effect::Notify(_) => {}
            }
        }
    }

    fn platform_handle_for_logical(&self, logical: LogicalWindowId) -> Option<PlatformWindow> {
        let surface = self.active_surface(logical)?;
        Some(self.identity.platform_window(surface))
    }

    /// Derive the per-tick `DesiredState`. The legacy test seam keeps the
    /// core-placement projection; the live `write_desired` path projects every
    /// managed window from the layout memory, captured geometry targets and
    /// live floating frames (ticket 07a1).
    pub(in crate::engine_host) fn derive_desired_state(&mut self) -> DesiredState {
        if self.engine_writes_geometry {
            return self.derive_engine_desired_state();
        }
        self.derive_core_desired_state()
    }

    /// The legacy projection: core's latest `Effect::Place` frames and intents.
    fn derive_core_desired_state(&mut self) -> DesiredState {
        let mut windows = Vec::with_capacity(self.core_placements.len());
        for (&logical, &frame) in &self.core_placements {
            let Some(handle) = self.platform_handle_for_logical(logical) else {
                continue;
            };
            let kind = self
                .world_live
                .iter()
                .find_map(|(surface, _)| {
                    (self.identity.logical_id_for_surface(*surface) == Some(logical))
                        .then_some(*surface)
                })
                .and_then(|surface| {
                    let live = self.world_live.get(&surface)?;
                    Some(if live.is_standard_window() {
                        DesiredWindowKind::Tiled
                    } else {
                        DesiredWindowKind::Floating
                    })
                })
                .unwrap_or(DesiredWindowKind::Tiled);
            windows.push(DesiredWindow {
                id: handle,
                frame,
                visibility: DesiredVisibility::Shown,
                kind,
                constrain: false,
                fullscreen: None,
                desktop: None,
                write: slat_engine::DesiredWrite::default(),
                write_legs: Vec::new(),
            });
        }
        let focus = self
            .focus_event()
            .and_then(|logical| self.platform_handle_for_logical(logical));
        let intents = std::mem::take(&mut self.core_intents);
        DesiredState {
            windows,
            focus,
            intents,
        }
    }

    /// Project the desired state for every managed window the live daemon can
    /// converge this tick: tiled and maximized targets from the layout memory
    /// projection (which carries Slot Profiles, rules, Space rebuilds,
    /// Maximize/Monocle and park/cover effects), transient park/unpark and
    /// restore writes captured from the legacy layout runners, and the live
    /// frame of floating windows.
    fn derive_engine_desired_state(&mut self) -> DesiredState {
        let managed: BTreeSet<LogicalWindowId> =
            self.spaces.managed_window_ids().into_iter().collect();
        let visible_spaces = self.visible_desired_spaces();
        let captured = self
            .desired_writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut windows = BTreeMap::new();
        let mut floating_seeds = Vec::new();
        for &logical in &managed {
            let Some(space) = self.spaces.window_space(logical) else {
                continue;
            };
            let Some(surface) = self.active_surface(logical) else {
                continue;
            };
            let captured_write = captured.get(&surface).cloned();
            let lifecycle_write = captured_write
                .as_ref()
                .filter(|write| write.override_memory);
            // Foreign Spaces are excluded from the convergence set: their
            // windows stay with the background Space pipeline until a visible
            // Space pass owns them again. An explicit park/unpark lifecycle
            // write (restore, rescue, transition landing) still belongs to the
            // engine even when the Space is no longer visible.
            if !visible_spaces.contains(&space) && lifecycle_write.is_none() {
                continue;
            }
            let Some(handle) = self.platform_handle_for_logical(logical) else {
                continue;
            };
            let live = self.world_live.get(&surface);
            if live.is_some_and(|live| live.is_minimized || live.is_full_screen) {
                continue;
            }
            let hidden = live.is_some_and(|live| live.is_hidden);
            let floating = self
                .spaces
                .floating_layer_for_space(space)
                .is_some_and(|layer| layer.contains(logical))
                && !self.spaces.parks_real_window(logical);
            let memory_frame = self
                .spaces
                .layout_memory_for_space(space)
                .and_then(|memory| memory.applied_effect(logical))
                .map(slat_platform_api::legacy::LayoutEffect::frame);
            let (frame, constrain, write_source) = if floating {
                match captured_write.as_ref() {
                    Some(found) => (found.frame, found.clamping, Some(found)),
                    None => {
                        let Some(frame) = live
                            .and_then(|live| live.frame)
                            .or_else(|| self.core_placements.get(&logical).copied())
                        else {
                            continue;
                        };
                        // Seed a stable floating target so an external user
                        // move stays accepted rather than chased every tick.
                        floating_seeds.push((
                            surface,
                            DesiredWindowWrite {
                                frame,
                                clamping: false,
                                override_memory: false,
                                background: false,
                                write: slat_engine::DesiredWrite::default(),
                                write_legs: Vec::new(),
                            },
                        ));
                        (frame, false, None)
                    }
                }
            } else if let Some(write) = lifecycle_write {
                (write.frame, write.clamping, Some(write))
            } else if let Some(frame) = memory_frame {
                let source = captured_write.as_ref().filter(|write| write.frame == frame);
                (frame, false, source)
            } else if let Some(write) = captured_write.as_ref() {
                (write.frame, write.clamping, Some(write))
            } else {
                continue;
            };
            let write = write_source.map(|source| source.write).unwrap_or_default();
            let write_legs = write_source
                .map(|source| source.write_legs.clone())
                .unwrap_or_default();
            let kind = if floating {
                DesiredWindowKind::Floating
            } else {
                DesiredWindowKind::Tiled
            };
            windows.insert(
                handle,
                DesiredWindow {
                    id: handle,
                    frame,
                    visibility: if hidden {
                        DesiredVisibility::Hidden
                    } else {
                        DesiredVisibility::Shown
                    },
                    kind,
                    constrain,
                    fullscreen: None,
                    desktop: None,
                    write,
                    write_legs,
                },
            );
        }
        {
            let mut buffer = self
                .desired_writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            buffer.retain(|surface, _| {
                self.identity
                    .logical_id_for_surface(*surface)
                    .is_some_and(|logical| {
                        managed.contains(&logical)
                            && self.identity.active_surface(logical) == Some(*surface)
                    })
            });
            for (surface, write) in floating_seeds {
                buffer.entry(surface).or_insert(write);
            }
        }
        let focus = self
            .focus_event()
            .and_then(|logical| self.platform_handle_for_logical(logical));
        let intents = std::mem::take(&mut self.core_intents);
        DesiredState {
            windows: windows.into_values().collect(),
            focus,
            intents,
        }
    }

    /// Spaces a display currently shows; falls back to the remembered current
    /// Space when no topology fact has been published yet.
    fn visible_desired_spaces(&self) -> BTreeSet<slat_core::SpaceId> {
        let mut spaces: BTreeSet<slat_core::SpaceId> = self
            .world_displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect();
        if spaces.is_empty()
            && let Some(space) = self.spaces.current_space()
        {
            spaces.insert(space);
        }
        spaces
    }
}
