//! Writer layers for background pre-layout: the background contract wrapper
//! and the async deferring wrapper that queues off-Space placements.

use super::bg_layout::BackgroundPresentationGate;
use super::bg_worker::BgPlannedWrite;
use spool_domain::{
    Reach, Rect, TransitionKind, WindowId, WindowWriteError, WindowWriting, WriteAxes, WriteIntent,
    WriteKind,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Writer layer enforcing the background contract: every placement is instant
/// and reaches the off-Space locator; a park is allowed only after the proxy
/// stand-in was presented on the target Space. Operates on the domain's
/// encoded logical window ids (outside [`RegistryWriter`]).
pub(super) struct BackgroundWindowWriter<W> {
    pub(super) inner: W,
    pub(super) gate: BackgroundPresentationGate,
}

impl<W: WindowWriting> WindowWriting for BackgroundWindowWriter<W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let frame = intent.frame;
        let kind = match intent.kind {
            WriteKind::Place {
                clamping,
                pid,
                axes,
                ..
            } => WriteKind::Place {
                transition: TransitionKind::Instant,
                reach: Reach::OffSpace,
                clamping,
                pid,
                interactive: false,
                axes,
            },
            WriteKind::Unpark { .. } => WriteKind::Place {
                transition: TransitionKind::Instant,
                reach: Reach::OffSpace,
                clamping: false,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
            WriteKind::Park { .. } => match self.gate.borrow().get(&window_id).copied() {
                Some(true) => WriteKind::Park { interactive: false },
                Some(false) | None => {
                    return Err(WindowWriteError::Platform(format!(
                        "background window #{} has no presentable stand-in; real window left untouched",
                        window_id.0
                    )));
                }
            },
        };
        self.inner.write(window_id, WriteIntent { frame, kind })
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "background Space layout must not raise window #{}",
            window_id.0
        )))
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "background Space layout must not activate window #{}",
            window_id.0
        )))
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }
}

/// Wrapper that sits on the platform surface-id side (inside
/// [`RegistryWriter`]), recording surface `place_targets` for compositor
/// readback and, when `defer_places` is set, capturing off-Space placements
/// and parks for the background worker to execute asynchronously.
pub(super) struct DeferredBgWindowWriter<W> {
    inner: W,
    defer_places: bool,
    place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
    planned_writes: Rc<RefCell<Vec<BgPlannedWrite>>>,
}

impl<W> DeferredBgWindowWriter<W> {
    pub(super) fn new(
        inner: W,
        defer_places: bool,
        place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
        planned_writes: Rc<RefCell<Vec<BgPlannedWrite>>>,
    ) -> Self {
        Self {
            inner,
            defer_places,
            place_targets,
            planned_writes,
        }
    }
}

impl<W: WindowWriting> WindowWriting for DeferredBgWindowWriter<W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        if self.defer_places {
            let deferred = match intent.kind {
                WriteKind::Place {
                    clamping,
                    pid,
                    axes,
                    ..
                } => Some(WriteIntent {
                    frame: intent.frame,
                    kind: WriteKind::Place {
                        transition: TransitionKind::Instant,
                        reach: Reach::OffSpace,
                        clamping,
                        pid,
                        interactive: false,
                        axes,
                    },
                }),
                // A park is already gated by `BackgroundWindowWriter`; hand
                // it to the worker too so the engine thread performs no AX
                // write at all.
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
        } else if matches!(intent.kind, WriteKind::Place { .. }) {
            self.place_targets
                .borrow_mut()
                .insert(window_id, intent.frame);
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
