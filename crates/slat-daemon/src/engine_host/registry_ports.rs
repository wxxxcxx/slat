//! Domain-facing port adapters that translate the encoded logical identifier
//! used inside `slat-domain` through the daemon's single
//! [`WindowIdentityRegistry`](crate::identity::WindowIdentityRegistry).

use super::*;
use crate::identity::WindowIdentityRegistry;
use slat_platform_api::legacy::{
    DisplayAndSpaceReading, DisplayId, LiveWindow, Point, ReadError, RecentWindowSnapshot, Rect,
    SpaceId, StandInControlCapabilities, Window, WindowControlState, WindowFilterOptions, WindowId,
    WindowLimits, WindowReading,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Decode the encoded window id `slat-domain` hands its ports back to the
/// logical id the registry assigned.
fn decode(window_id: WindowId) -> LogicalWindowId {
    LogicalWindowId(u64::from(window_id.0))
}

/// Encode a logical id into the `WindowId` carrier used by domain ports.
fn encode(logical: LogicalWindowId) -> Option<WindowId> {
    u32::try_from(logical.0).ok().map(WindowId)
}

fn encode_window(mut window: Window, identity: &WindowIdentityRegistry) -> Option<Window> {
    if let Some(logical) = identity.logical_id_for_surface(window.id) {
        window.id = encode(logical)?;
        return Some(window);
    }
    #[cfg(test)]
    {
        Some(window)
    }
    #[cfg(not(test))]
    {
        None
    }
}

fn encode_live(mut live: LiveWindow, identity: &WindowIdentityRegistry) -> Option<LiveWindow> {
    live.window = encode_window(live.window, identity)?;
    Some(live)
}

/// Adapter over a platform writer for domain layout/restore calls.
pub(in crate::engine_host) struct RegistryWriter<'a, W> {
    inner: &'a W,
    identity: &'a WindowIdentityRegistry,
}

impl<'a, W: WindowWriting> RegistryWriter<'a, W> {
    pub(in crate::engine_host) fn new(inner: &'a W, identity: &'a WindowIdentityRegistry) -> Self {
        Self { inner, identity }
    }

    fn surface(&self, window_id: WindowId) -> Option<WindowId> {
        let logical = decode(window_id);
        if let Some(surface) = self.identity.active_surface(logical) {
            return Some(surface);
        }
        #[cfg(test)]
        {
            u32::try_from(logical.0).ok().map(WindowId)
        }
        #[cfg(not(test))]
        {
            None
        }
    }
}

impl<W: WindowWriting> WindowWriting for RegistryWriter<'_, W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.write(surface, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.raise(surface)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.activate(surface)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.minimize(surface)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.press_minimize_button(surface)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.close(surface)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.enter_fullscreen(surface)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.exit_fullscreen(surface)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = self.surface(window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.press_fullscreen_button(surface)
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        self.inner.terminate_application(pid)
    }

    fn create_space_on_display(
        &self,
        display_id: &DisplayId,
    ) -> slat_platform_api::legacy::CreateSpaceOutcome {
        self.inner.create_space_on_display(display_id)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> slat_platform_api::legacy::DestroySpaceOutcome {
        self.inner
            .destroy_space_on_display(display_id, space_id, space_index)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> slat_platform_api::legacy::MoveSpaceOutcome {
        self.inner
            .move_space_on_display(display_id, space_id, target_index)
    }
}

/// Adapter over a platform desktop reader for domain layout/restore calls.
pub(in crate::engine_host) struct RegistryReader<'a, D> {
    inner: &'a D,
    identity: &'a WindowIdentityRegistry,
    constraints: Option<&'a BTreeMap<WindowId, slat_platform_api::legacy::WindowLimits>>,
    recorder: Option<Arc<Mutex<super::platform::WorldReadAccumulator>>>,
}

impl<'a, D> RegistryReader<'a, D> {
    pub(in crate::engine_host) fn new(inner: &'a D, identity: &'a WindowIdentityRegistry) -> Self {
        Self {
            inner,
            identity,
            constraints: None,
            recorder: None,
        }
    }

    pub(in crate::engine_host) fn with_world_reads(
        inner: &'a D,
        identity: &'a WindowIdentityRegistry,
        constraints: &'a BTreeMap<WindowId, slat_platform_api::legacy::WindowLimits>,
        recorder: Arc<Mutex<super::platform::WorldReadAccumulator>>,
    ) -> Self {
        Self {
            inner,
            identity,
            constraints: Some(constraints),
            recorder: Some(recorder),
        }
    }

    fn surface(&self, window_id: WindowId) -> Option<WindowId> {
        let logical = decode(window_id);
        if let Some(surface) = self.identity.active_surface(logical) {
            return Some(surface);
        }
        #[cfg(test)]
        {
            u32::try_from(logical.0).ok().map(WindowId)
        }
        #[cfg(not(test))]
        {
            None
        }
    }
}

impl<D: WindowReading> WindowReading for RegistryReader<'_, D> {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        self.inner.windows(filter, display).map(|windows| {
            windows
                .into_iter()
                .filter_map(|window| encode_window(window, self.identity))
                .collect()
        })
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let Some(surface) = self.surface(window_id) else {
            return Ok(None);
        };
        let raw = self.inner.live_window(surface)?;
        if let (Some(live), Some(recorder)) = (&raw, &self.recorder)
            && let Ok(mut guard) = recorder.lock()
        {
            guard.live.insert(surface, live.clone());
        }
        Ok(raw.and_then(|live| encode_live(live, self.identity)))
    }

    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::LiveWindowRead>, ReadError> {
        let Some(surface) = self.surface(window_id) else {
            return Ok(None);
        };
        self.inner.live_window_read_now(surface).map(|read| {
            read.and_then(|read| {
                encode_live(read.live, self.identity).map(|live| {
                    slat_platform_api::legacy::LiveWindowRead {
                        live,
                        limits: read.limits,
                    }
                })
            })
        })
    }

    fn recent_window_snapshot(&self, window_id: WindowId) -> Option<RecentWindowSnapshot> {
        let surface = self.surface(window_id)?;
        self.inner.recent_window_snapshot(surface)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        let surface = self.surface(window_id)?;
        self.inner.window_server_frame(surface)
    }

    fn ensure_window_snapshot(&self) {
        self.inner.ensure_window_snapshot();
    }

    fn commit_window_snapshot(&self) {
        self.inner.commit_window_snapshot();
    }

    fn control_capabilities(
        &self,
        window_id: WindowId,
    ) -> Result<Option<StandInControlCapabilities>, ReadError> {
        let Some(surface) = self.surface(window_id) else {
            return Ok(None);
        };
        self.inner.control_capabilities(surface)
    }

    fn control_state(&self, window_id: WindowId) -> Result<Option<WindowControlState>, ReadError> {
        let Some(surface) = self.surface(window_id) else {
            return Ok(None);
        };
        self.inner.control_state(surface)
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let surface = self.surface(window_id).ok_or_else(|| {
            ReadError::Unavailable(format!("window #{} is not bound", window_id.0))
        })?;
        if let Some(limits) = self.constraints.and_then(|map| map.get(&surface).copied()) {
            if let Some(recorder) = &self.recorder
                && let Ok(mut guard) = recorder.lock()
            {
                guard.limits.insert(surface, limits);
            }
            return Ok(limits);
        }
        let limits = self.inner.size_limits(surface)?;
        if let Some(recorder) = &self.recorder
            && let Ok(mut guard) = recorder.lock()
        {
            guard.limits.insert(surface, limits);
        }
        Ok(limits)
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        self.inner
            .focused_window()
            .map(|live| live.and_then(|live| encode_live(live, self.identity)))
    }

    fn frontmost_application(
        &self,
    ) -> Result<Option<slat_platform_api::legacy::FrontmostApplication>, ReadError> {
        self.inner.frontmost_application()
    }

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError> {
        let surfaces = self.inner.window_ids_at(point)?;
        Ok(surfaces
            .into_iter()
            .filter_map(|surface| {
                self.identity
                    .logical_id_for_surface(surface)
                    .and_then(encode)
            })
            .collect())
    }
}

impl<D: DisplayAndSpaceReading> DisplayAndSpaceReading for RegistryReader<'_, D> {
    fn displays(&self) -> Result<Vec<slat_platform_api::legacy::DisplayInfo>, ReadError> {
        self.inner.displays()
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        self.inner.spaces(display)
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        self.inner.current_space(display)
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        self.inner.menu_bar_height(display)
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        self.inner.active_space()
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let Some(surface) = self.surface(window_id) else {
            return Ok(None);
        };
        self.inner.spaces_of_window(surface)
    }
}
