//! Geometry-write capture adapter for the live `write_desired` path.
//!
//! The legacy layout/presentation code still computes every target frame
//! (tiling, Maximize, Slot Profile, rules, Space rebuild, park/cover and
//! floating geometry). While the Engine owns live writes, those geometry
//! writes are recorded as the next desired state instead of being issued
//! twice; the non-geometry portal actions still reach the implementation.

use slat_domain::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Rect, SpaceId, WindowId,
    WindowWriteError, WindowWriting, WriteIntent, WriteKind,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// One geometry target captured from a legacy write.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DesiredWindowWrite {
    pub(in crate::engine_host) frame: Rect,
    pub(in crate::engine_host) clamping: bool,
    /// A park/unpark lifecycle write wins over the layout memory projection
    /// until the next layout placement lands (transient drag parks, restore
    /// arms and transition landings).
    pub(in crate::engine_host) override_memory: bool,
}

/// Shared per-surface desired targets captured during one or more ticks.
pub(crate) type DesiredWriteBuffer = Arc<Mutex<BTreeMap<WindowId, DesiredWindowWrite>>>;

/// Temporary `WindowWriting` adapter over the implementation package's writer.
///
/// Ticket 07a1 routes live geometry writes through `Engine::converge`: this
/// adapter records each target in the shared buffer so the daemon's desired
/// derivation sees every legacy write sequence, and forwards every non-geometry
/// portal action immediately.
pub(crate) struct EngineWindowWriter<W> {
    inner: W,
    writes: DesiredWriteBuffer,
}

impl<W> EngineWindowWriter<W> {
    pub(crate) fn new(inner: W, writes: DesiredWriteBuffer) -> Self {
        Self { inner, writes }
    }
}

impl<W: Clone> Clone for EngineWindowWriter<W> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            writes: Arc::clone(&self.writes),
        }
    }
}

impl<W: WindowWriting> WindowWriting for EngineWindowWriter<W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let (clamping, override_memory) = match intent.kind {
            WriteKind::Place { clamping, .. } => (clamping, false),
            WriteKind::Park { .. } | WriteKind::Unpark { .. } => (false, true),
        };
        self.writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                window_id,
                DesiredWindowWrite {
                    frame: intent.frame,
                    clamping,
                    override_memory,
                },
            );
        Ok(())
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_minimize_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.enter_fullscreen(window_id)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.exit_fullscreen(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        self.inner.terminate_application(pid)
    }

    fn create_space_on_display(&self, display_id: &DisplayId) -> CreateSpaceOutcome {
        self.inner.create_space_on_display(display_id)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> DestroySpaceOutcome {
        self.inner
            .destroy_space_on_display(display_id, space_id, space_index)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome {
        self.inner
            .move_space_on_display(display_id, space_id, target_index)
    }
}
