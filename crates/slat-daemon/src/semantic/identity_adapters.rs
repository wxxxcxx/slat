//! Adapters translating transitional `LogicalWindowId` calls inside
//! `slat-domain` to active `SurfaceId`s via [`WindowIdentityRegistry`].

use crate::identity::WindowIdentityRegistry;
use slat_core::{DisplayId, LogicalWindowId, Point, Rect, WindowId};
use slat_platform_api::legacy::{
    LiveWindow, ReadError, WindowFilterOptions, WindowLimits, WindowReading, WindowWriteError,
    WindowWriting, WriteIntent,
};

fn resolve_surface(identity: &WindowIdentityRegistry, logical_as_surface: WindowId) -> WindowId {
    let logical = LogicalWindowId(u64::from(logical_as_surface.0));
    identity
        .active_surface(logical)
        .unwrap_or(logical_as_surface)
}

pub(super) struct IdentityWindowReader<'a> {
    pub(super) desktop: &'a dyn WindowReading,
    pub(super) identity: &'a WindowIdentityRegistry,
}

impl WindowReading for IdentityWindowReader<'_> {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<slat_platform_api::legacy::Window>, ReadError> {
        self.desktop.windows(filter, display)
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop
            .live_window(resolve_surface(self.identity, window_id))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        self.desktop
            .size_limits(resolve_surface(self.identity, window_id))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop.focused_window()
    }

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError> {
        self.desktop.window_ids_at(point)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.desktop
            .window_server_frame(resolve_surface(self.identity, window_id))
    }
}

pub(super) struct IdentityWindowWriter<'a> {
    pub(super) writer: &'a dyn WindowWriting,
    pub(super) identity: &'a WindowIdentityRegistry,
}

impl WindowWriting for IdentityWindowWriter<'_> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.writer
            .write(resolve_surface(self.identity, window_id), intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer.raise(resolve_surface(self.identity, window_id))
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer
            .activate(resolve_surface(self.identity, window_id))
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.writer
            .minimize(resolve_surface(self.identity, window_id))
    }
}
