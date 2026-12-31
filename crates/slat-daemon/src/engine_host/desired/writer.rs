//! Geometry-write capture adapter for the live `write_desired` path.
//!
//! The legacy layout/presentation code still computes every target frame
//! (tiling, Maximize, Slot Profile, rules, Space rebuild, park/cover and
//! floating geometry). While the Engine owns live writes, those geometry
//! writes are recorded as the next desired state instead of being issued
//! twice; the non-geometry portal actions still reach the implementation.

use slat_engine::{DesiredWrite, DesiredWriteLeg};
use slat_platform_api::legacy::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Rect, SpaceId, WindowId,
    WindowWriteError, WindowWriting, WriteIntent, WriteKind,
};
use slat_platform_api::{PlaceKind, Reach, WriteAxes};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// One geometry target captured from a legacy write.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesiredWindowWrite {
    pub(in crate::engine_host) frame: Rect,
    pub(in crate::engine_host) clamping: bool,
    /// A park/unpark lifecycle write wins over the layout memory projection
    /// until the next layout placement lands (transient drag parks, restore
    /// arms and transition landings).
    pub(in crate::engine_host) override_memory: bool,
    /// A background Space pre-layout write that leaves the convergence set
    /// once its compositor readback finalizes.
    pub(in crate::engine_host) background: bool,
    /// The write contract captured from the legacy intent.
    pub(in crate::engine_host) write: DesiredWrite,
    /// Every ordered leg captured since the last engine convergence. The
    /// current write is the last leg; the earlier legs preserve sequences
    /// such as a park arm before an unpark landing.
    pub(in crate::engine_host) write_legs: Vec<DesiredWriteLeg>,
}

impl DesiredWindowWrite {
    pub(in crate::engine_host) fn leg(&self) -> DesiredWriteLeg {
        DesiredWriteLeg {
            frame: self.frame,
            constrain: self.clamping,
            write: self.write,
        }
    }
}

/// Translate a legacy write intent into the engine's write contract.
pub(in crate::engine_host) fn desired_write_for(intent: &WriteIntent) -> DesiredWrite {
    match intent.kind {
        WriteKind::Place {
            reach,
            pid,
            interactive,
            axes,
            ..
        } => DesiredWrite {
            kind: PlaceKind::Place,
            axes,
            reach,
            interactive,
            pid,
        },
        WriteKind::Park { interactive } => DesiredWrite {
            kind: PlaceKind::Park,
            axes: WriteAxes::Full,
            reach: Reach::Visible,
            interactive,
            pid: None,
        },
        WriteKind::Unpark { interactive } => DesiredWrite {
            kind: PlaceKind::Unpark,
            axes: WriteAxes::Full,
            reach: Reach::Visible,
            interactive,
            pid: None,
        },
    }
}

/// Build the captured target for one legacy write; `background` marks a
/// background Space pre-layout leg that also overrides the layout memory
/// projection while its Space stays off the visible set.
pub(in crate::engine_host) fn captured_window_write(
    intent: &WriteIntent,
    background: bool,
) -> DesiredWindowWrite {
    let (clamping, override_memory) = match intent.kind {
        WriteKind::Place { clamping, .. } => (clamping, background),
        WriteKind::Park { .. } | WriteKind::Unpark { .. } => (false, true),
    };
    let write = desired_write_for(intent);
    let mut captured = DesiredWindowWrite {
        frame: intent.frame,
        clamping,
        override_memory,
        background,
        write,
        write_legs: Vec::new(),
    };
    captured.write_legs.push(captured.leg());
    captured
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
        let captured = captured_window_write(&intent, false);
        let mut writes = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match writes.get_mut(&window_id) {
            Some(entry) => {
                entry.frame = captured.frame;
                entry.clamping = captured.clamping;
                entry.override_memory = captured.override_memory;
                entry.background = false;
                entry.write = captured.write;
                entry.write_legs.push(captured.leg());
            }
            None => {
                writes.insert(window_id, captured);
            }
        }
        Ok(())
    }

    fn write_direct(
        &self,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        self.inner.write_direct(window_id, intent)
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
