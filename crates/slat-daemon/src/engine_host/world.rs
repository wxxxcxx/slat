//! Live `WorldFacts` bridge: measures binding `SizeConstraints` at the
//! snapshot gate, feeds the pure core through `apply_facts`, and derives the
//! `DesiredState` the engine consumes. The daemon's identity registry is the
//! only translator between core logical ids and opaque platform handles.

use super::*;
use slat_core::{DisplaySpaces, Effect, WindowFacts, WindowOrigin, WorldFacts};
use slat_domain::WindowLimits;
use slat_engine::{
    DesiredState, DesiredVisibility, DesiredWindow, DesiredWindowKind, WindowIntent,
};
use slat_platform_api::PlatformWindow;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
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

    /// Derive the per-tick `DesiredState` from the core's latest placements and
    /// intents. Every window is an opaque `PlatformWindow`; only the core's
    /// attained `frame` enters the desired window (never the slot).
    pub(in crate::engine_host) fn derive_desired_state(&mut self) -> DesiredState {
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
}
