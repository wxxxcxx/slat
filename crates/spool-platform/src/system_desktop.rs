use spool_domain::{
    DisplayAndSpaceReading, DisplayId, DisplayInfo, LiveWindow, PermissionReading,
    PermissionStatus, PointerReading, ProcessId, ReadError, SpaceId, SpaceSwitchOutcome,
    SpaceSwitching, Window, WindowFilterOptions, WindowId, WindowLimits, WindowReading,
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
        let mut output = Vec::new();
        for window in super::cg::enumerate_all()? {
            if let Some(bounds) = display_bounds
                && !rects_intersect(bounds, window.cg_bounds)
            {
                continue;
            }
            if !filter.allows_metadata(&window, own_process) {
                continue;
            }
            // Restore's broad inventory must stay a cheap WindowServer scan:
            // it asks Accessibility only for the few managed candidates it
            // later reads and writes.
            if !filter.standard_windows_only {
                output.push(window);
                continue;
            }
            let (standard, accessibility_frame) =
                match super::accessibility::locate_window(window.pid, window.id) {
                    Ok(Some(element)) => match super::accessibility::read_facts(&element) {
                        Ok(facts) => (
                            super::accessibility::is_standard_window(&facts),
                            facts.frame,
                        ),
                        Err(error) if error == ReadError::AccessibilityDenied => {
                            return Err(error);
                        }
                        Err(_) => (None, None),
                    },
                    Ok(None) => (None, None),
                    Err(ReadError::AccessibilityDenied) => {
                        return Err(ReadError::AccessibilityDenied);
                    }
                    Err(_) => (None, None),
                };
            if filter.allows(&window, own_process, standard, accessibility_frame) {
                output.push(window);
            }
        }
        Ok(output)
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
                let mut limits = WindowLimits::unconstrained();
                super::accessibility::apply_attribute_limits(&mut limits, &facts);
                if limits == WindowLimits::unconstrained() {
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
                        .map(|(space_id, _)| *space_id)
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
            .and_then(|candidate| candidate.spaces))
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
