//! Writer layers for background pre-layout: the background contract wrapper
//! and the async deferring wrapper that queues off-Space placements.

use super::bg_worker::BgPlannedWrite;
use slat_platform_api::legacy::{
    Reach, Rect, WindowId, WindowWriteError, WindowWriting, WriteIntent, WriteKind,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Wrapper sitting on the platform surface-id side (inside
/// [`RegistryWriter`]), recording surface `place_targets` for compositor
/// readback and capturing off-Space placements and parks for the
/// [`BackgroundSpaceWorker`].
pub(super) struct DeferredBgWindowWriter<W> {
    inner: W,
    place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
    planned_writes: Rc<RefCell<Vec<BgPlannedWrite>>>,
}

impl<W> DeferredBgWindowWriter<W> {
    pub(super) fn new(
        inner: W,
        place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
        planned_writes: Rc<RefCell<Vec<BgPlannedWrite>>>,
    ) -> Self {
        Self {
            inner,
            place_targets,
            planned_writes,
        }
    }
}

impl<W: WindowWriting> WindowWriting for DeferredBgWindowWriter<W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let deferred = match intent.kind {
            WriteKind::Place {
                clamping,
                pid,
                axes,
                ..
            } => Some(WriteIntent {
                frame: intent.frame,
                kind: WriteKind::Place {
                    reach: Reach::OffSpace,
                    clamping,
                    pid,
                    interactive: false,
                    axes,
                },
            }),
            // A park is already gated by `BackgroundWindowWriter`; hand it to
            // the worker too so the engine thread performs no AX write at all.
            WriteKind::Park { .. } => Some(intent),
            WriteKind::Unpark { .. } => None,
        };
        if let Some(normalized) = deferred {
            if matches!(normalized.kind, WriteKind::Place { .. }) {
                self.place_targets
                    .borrow_mut()
                    .insert(window_id, intent.frame);
            }
            self.planned_writes.borrow_mut().push(BgPlannedWrite {
                window: window_id,
                intent: normalized,
            });
            return Ok(());
        }
        self.inner.write(window_id, intent)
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
}
