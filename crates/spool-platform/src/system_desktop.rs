use spool_domain::{
    DisplayAndSpaceReading, DisplayId, DisplayInfo, LiveWindow, PermissionReading,
    PermissionStatus, PointerReading, PointerWriting, ProcessId, ReadError, SpaceId, SpaceInfo,
    SpaceSwitchOutcome, SpaceSwitching, Window, WindowFilterOptions, WindowId, WindowLimits,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving,
};
use std::collections::HashMap;

/// Production adapter implementing every read-only desktop capability port.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDesktop;

impl SystemDesktop {
    /// Test-probe hook for proving real NSRunningApplication activation.
    pub fn activate_application(&self, process_id: ProcessId) -> bool {
        super::appkit::activate_application_for_probe(process_id.0)
    }

    pub fn application_is_active(&self, process_id: ProcessId) -> bool {
        super::appkit::app_is_active(process_id.0)
    }

    /// Test-probe hook for the real Accessibility application-hidden attribute.
    pub fn set_application_hidden(
        &self,
        process_id: ProcessId,
        hidden: bool,
    ) -> Result<(), String> {
        super::accessibility::set_application_hidden(process_id, hidden)?;
        if super::appkit::app_is_hidden(process_id.0) == hidden {
            return Ok(());
        }
        if super::appkit::set_application_hidden(process_id.0, hidden)? {
            Ok(())
        } else {
            Err(format!(
                "AppKit did not change hidden state for pid {} to {hidden}",
                process_id.0
            ))
        }
    }
}

impl SystemDesktop {
    pub const fn new() -> Self {
        Self
    }
}

impl PermissionReading for SystemDesktop {
    fn permissions(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: super::accessibility::accessibility_granted(),
            screen_capture_granted: super::cg::screen_capture_granted(),
        }
    }
}

impl WindowReading for SystemDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        if !super::accessibility::accessibility_granted() {
            return Err(ReadError::AccessibilityDenied);
        }
        let display_bounds = match display {
            Some(display_id) => self
                .displays()?
                .into_iter()
                .find(|display| &display.id == display_id)
                .map(|display| display.frame),
            None => None,
        };
        let own_process = ProcessId(std::process::id() as i32);
        let candidates = super::cg::enumerate_all()?
            .into_iter()
            .filter(|window| {
                display_bounds.is_none_or(|bounds| rects_intersect(bounds, window.cg_bounds))
                    && filter.allows_metadata(window, own_process)
            })
            .collect::<Vec<_>>();

        // Restore's broad inventory must stay a cheap WindowServer scan.
        if !filter.standard_windows_only {
            return Ok(candidates);
        }

        // Read AXWindows once per application, then resolve every candidate
        // from that batch. Calling locate_window per window repeats the same
        // application read and makes large window sets quadratic.
        let mut pids = candidates
            .iter()
            .map(|window| window.pid)
            .collect::<Vec<_>>();
        pids.sort_unstable();
        pids.dedup();
        let mut facts_by_window = HashMap::new();
        for pid in pids {
            let elements = match super::accessibility::window_elements(pid) {
                Ok(elements) => elements,
                Err(ReadError::AccessibilityDenied) => {
                    return Err(ReadError::AccessibilityDenied);
                }
                Err(_) => continue,
            };
            for element in elements {
                let Ok(Some(window_id)) = super::accessibility::window_id_of(&element) else {
                    continue;
                };
                if let Ok(facts) = super::accessibility::read_facts(&element) {
                    facts_by_window.insert(
                        window_id,
                        (
                            super::accessibility::is_standard_window(&facts),
                            facts.frame,
                        ),
                    );
                }
            }
        }

        Ok(candidates
            .into_iter()
            .filter(|window| {
                let (standard, accessibility_frame) = facts_by_window
                    .get(&window.id)
                    .copied()
                    .unwrap_or((None, None));
                filter.allows(window, own_process, standard, accessibility_frame)
            })
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let Some(window) = super::cg::window_by_id(window_id)? else {
            return Ok(None);
        };
        let facts = match super::accessibility::locate_window(window.pid, window.id)? {
            Some(element) => Some(super::accessibility::read_facts(&element)?),
            None => None,
        };
        Ok(Some(super::accessibility::live_window(
            window,
            facts.as_ref(),
        )))
    }

    fn live_windows(
        &self,
        window_ids: &[WindowId],
    ) -> Vec<(WindowId, Result<Option<LiveWindow>, ReadError>)> {
        if !super::accessibility::accessibility_granted() {
            return window_ids
                .iter()
                .map(|window_id| (*window_id, Err(ReadError::AccessibilityDenied)))
                .collect();
        }
        let mut windows = match super::cg::enumerate_all() {
            Ok(windows) => windows
                .into_iter()
                .map(|window| (window.id, window))
                .collect::<HashMap<_, _>>(),
            Err(error) => {
                return window_ids
                    .iter()
                    .map(|window_id| (*window_id, Err(error.clone())))
                    .collect();
            }
        };
        let mut pids = window_ids
            .iter()
            .filter_map(|window_id| windows.get(window_id).map(|window| window.pid))
            .collect::<Vec<_>>();
        pids.sort_unstable();
        pids.dedup();
        let mut facts_by_pid = HashMap::new();
        for pid in pids {
            let result = match super::accessibility::window_elements(pid) {
                Ok(elements) => {
                    let mut facts = HashMap::new();
                    for element in elements {
                        let Ok(Some(window_id)) = super::accessibility::window_id_of(&element)
                        else {
                            continue;
                        };
                        if let Ok(window_facts) = super::accessibility::read_facts(&element) {
                            facts.insert(window_id, window_facts);
                        }
                    }
                    Ok(facts)
                }
                Err(error) => Err(error),
            };
            facts_by_pid.insert(pid, result);
        }
        window_ids
            .iter()
            .map(|window_id| {
                let Some(window) = windows.remove(window_id) else {
                    return (*window_id, Ok(None));
                };
                let result = match facts_by_pid.get(&window.pid) {
                    Some(Ok(facts)) => Ok(Some(super::accessibility::live_window(
                        window,
                        facts.get(window_id),
                    ))),
                    Some(Err(error)) => Err(error.clone()),
                    None => Ok(None),
                };
                (*window_id, result)
            })
            .collect()
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let Some(window) = super::cg::window_by_id(window_id)? else {
            return Err(ReadError::Platform(format!(
                "window #{} no longer exists",
                window_id.0
            )));
        };
        let facts = match super::accessibility::locate_window(window.pid, window.id)? {
            Some(element) => super::accessibility::read_facts(&element)?,
            None => Default::default(),
        };
        match super::skylight::constraints(window_id) {
            Ok(mut limits) => {
                super::accessibility::apply_attribute_limits(&mut limits, &facts);
                Ok(limits)
            }
            Err(error) => {
                let mut limits = WindowLimits::unknown();
                super::accessibility::apply_attribute_limits(&mut limits, &facts);
                if !limits.any_known() {
                    Err(error)
                } else {
                    Ok(limits)
                }
            }
        }
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let Some((window_id, pid, element)) = super::accessibility::focused_window()? else {
            return Ok(None);
        };
        let mut window = super::cg::window_by_id(window_id)?.unwrap_or(Window {
            id: window_id,
            pid,
            app_name: None,
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        });
        window.pid = pid;
        let facts = super::accessibility::read_facts(&element)?;
        Ok(Some(super::accessibility::live_window(
            window,
            Some(&facts),
        )))
    }

    fn window_ids_at(&self, point: spool_domain::Point) -> Result<Vec<WindowId>, ReadError> {
        super::cg::window_ids_at(point)
    }
}

impl DisplayAndSpaceReading for SystemDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let screens = super::appkit::displays().map_err(ReadError::Unavailable)?;
        let managed = super::skylight::managed_display_spaces().ok();
        let managed_by_id: HashMap<_, _> = managed
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| (entry.display_id.0.clone(), entry))
                    .collect()
            })
            .unwrap_or_default();
        Ok(screens
            .into_iter()
            .map(|screen| {
                let screen_id = screen.display_id.clone();
                let matched = screen_id
                    .as_ref()
                    .and_then(|id| managed_by_id.get(&id.0).copied())
                    .or_else(|| {
                        screen
                            .is_main
                            .then(|| managed_by_id.get("Main").copied())
                            .flatten()
                    });
                let spaces = matched.map(|entry| {
                    entry
                        .spaces
                        .iter()
                        .map(|(space_id, kind)| SpaceInfo {
                            id: *space_id,
                            kind: *kind,
                        })
                        .collect::<Vec<_>>()
                });
                DisplayInfo {
                    id: matched
                        .map(|entry| entry.display_id.clone())
                        .or(screen_id)
                        .unwrap_or_else(|| DisplayId(screen.name.clone())),
                    frame: screen.frame,
                    visible_frame: screen.visible_frame,
                    menu_bar_height: screen.menu_bar_height,
                    spaces,
                    current_space: matched.and_then(|entry| entry.current_space),
                    name: screen.name,
                    is_active: screen.is_main,
                }
            })
            .collect())
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| {
                candidate
                    .spaces
                    .map(|spaces| spaces.into_iter().map(|space| space.id).collect())
            }))
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| candidate.current_space))
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .map(|candidate| candidate.menu_bar_height))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        super::skylight::active_space().map(Some)
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        super::skylight::spaces_for_window(window_id).map(Some)
    }
}

impl PointerReading for SystemDesktop {
    fn pointer_location(&self) -> Result<spool_domain::Point, ReadError> {
        super::appkit::pointer_location().map_err(ReadError::Unavailable)
    }
}

impl PointerWriting for SystemDesktop {
    fn warp_pointer(&self, point: spool_domain::Point) -> Result<(), ReadError> {
        let result = objc2_core_graphics::CGWarpMouseCursorPosition(
            objc2_core_foundation::CGPoint::new(point.x, point.y),
        );
        if result == objc2_core_graphics::CGError::Success {
            Ok(())
        } else {
            Err(ReadError::Platform(format!(
                "CGWarpMouseCursorPosition returned {result:?}"
            )))
        }
    }
}

impl WindowSpaceMoving for SystemDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        super::window_space_worker::move_windows_to_space(window_ids, space)
    }
}

impl SpaceSwitching for SystemDesktop {
    fn switch_space(&self, space: SpaceId, display: &DisplayId) -> SpaceSwitchOutcome {
        super::skylight::switch_space(space, display)
    }
}

fn rects_intersect(display: spool_domain::Rect, window: Option<spool_domain::Rect>) -> bool {
    let Some(window) = window else {
        return false;
    };
    window.origin.x < display.origin.x + display.size.width
        && window.origin.x + window.size.width > display.origin.x
        && window.origin.y < display.origin.y + display.size.height
        && window.origin.y + window.size.height > display.origin.y
}
