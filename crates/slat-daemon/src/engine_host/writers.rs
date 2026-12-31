use super::*;
use crate::identity::WindowIdentityRegistry;
use crate::standin_host::BackgroundPresentationGate;
use slat_platform_api::legacy::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, LogicalWindowId, MoveSpaceOutcome, Reach,
    Rect, SpaceId, WindowId, WindowWriteError, WindowWriting, WriteAxes, WriteIntent, WriteKind,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
mod direct;
pub(super) use direct::direct_registry_writer;

pub(crate) trait EngineDesktop:
    WindowReading
    + DisplayAndSpaceReading
    + PointerReading
    + PointerWriting
    + SpaceSwitching
    + WindowSpaceMoving
{
}

/// The shutdown restore pass, injected by the composition root.
///
/// Production supplies a runner that groups candidates by application and
/// restores different applications concurrently; unit tests keep the
/// single-threaded `RestoreService` because their ports are `Rc` fakes. The
/// host itself only knows this seam, so the shutdown lifecycle is identical in
/// both cases.
pub(crate) trait GracefulRestoreRunner {
    /// Give the runner the identity snapshot the shutdown pass translates
    /// through. Runners that read no ports keep the default no-op.
    fn bind_identity(&mut self, _identity: WindowIdentityRegistry) {}
    fn restore(&self, managed: &[LogicalWindowId], parked: &[LogicalWindowId]) -> usize;
}

/// Deferred background pre-layout capture (surface-id side).
struct DeferredCapture {
    place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
    planned_writes: Rc<RefCell<Vec<super::space::bg_worker::BgPlannedWrite>>>,
}

pub(in crate::engine_host) trait WriterPolicy<W: WindowWriting> {
    fn write(
        &self,
        inner: &W,
        identity: Option<&WindowIdentityRegistry>,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError>;
    fn reject_raise(&self) -> bool {
        false
    }
    fn reject_activate(&self) -> bool {
        false
    }
}

impl<W: WindowWriting> WriterPolicy<W> for () {
    fn write(
        &self,
        inner: &W,
        identity: Option<&WindowIdentityRegistry>,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        inner.write(surface, intent)
    }
}

pub(super) struct GracePolicy {
    grace: ControlGrace,
    interactive: bool,
    background_gate: Option<BackgroundPresentationGate>,
    deferred: Option<DeferredCapture>,
}

impl GracePolicy {
    fn background_intent(
        &self,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<WriteIntent, WindowWriteError> {
        let Some(gate) = &self.background_gate else {
            return Ok(intent);
        };
        let frame = intent.frame;
        let kind = match intent.kind {
            WriteKind::Place {
                clamping,
                pid,
                axes,
                ..
            } => WriteKind::Place {
                reach: Reach::OffSpace,
                clamping,
                pid,
                interactive: false,
                axes,
            },
            WriteKind::Unpark { .. } => WriteKind::Place {
                reach: Reach::OffSpace,
                clamping: false,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
            WriteKind::Park { .. } => match gate.borrow().get(&window_id).copied() {
                Some(true) => WriteKind::Park { interactive: false },
                Some(false) | None => {
                    return Err(WindowWriteError::Platform(format!(
                        "background window #{} has no presentable stand-in; real window left untouched",
                        window_id.0
                    )));
                }
            },
        };
        Ok(WriteIntent { frame, kind })
    }

    fn force_interactive(&self, intent: WriteIntent) -> WriteIntent {
        if !self.interactive {
            return intent;
        }
        let kind = match intent.kind {
            WriteKind::Place {
                reach,
                clamping,
                pid,
                axes,
                ..
            } => WriteKind::Place {
                reach,
                clamping,
                pid,
                interactive: true,
                axes,
            },
            WriteKind::Park { .. } => WriteKind::Park { interactive: true },
            WriteKind::Unpark { .. } => WriteKind::Unpark { interactive: true },
        };
        WriteIntent {
            frame: intent.frame,
            kind,
        }
    }
}

impl<W: WindowWriting> WriterPolicy<W> for GracePolicy {
    fn write(
        &self,
        inner: &W,
        identity: Option<&WindowIdentityRegistry>,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        let intent = self.background_intent(window_id, intent)?;
        if matches!(
            intent.kind,
            WriteKind::Park { .. } | WriteKind::Unpark { .. } | WriteKind::Place { .. }
        ) && self.grace.contains(LogicalWindowId(u64::from(window_id.0)))
        {
            return Ok(());
        }
        let intent = self.force_interactive(intent);
        let Some(surface) = surface_for(identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        if let Some(deferred) = &self.deferred {
            let normalized = match intent.kind {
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
                WriteKind::Park { .. } => Some(intent),
                WriteKind::Unpark { .. } => None,
            };
            if let Some(normalized) = normalized {
                if matches!(normalized.kind, WriteKind::Place { .. }) {
                    deferred
                        .place_targets
                        .borrow_mut()
                        .insert(surface, intent.frame);
                }
                deferred.planned_writes.borrow_mut().push(
                    super::space::bg_worker::BgPlannedWrite {
                        window: surface,
                        intent: normalized,
                    },
                );
                return Ok(());
            }
        }
        inner.write(surface, intent)
    }

    fn reject_raise(&self) -> bool {
        self.background_gate.is_some()
    }

    fn reject_activate(&self) -> bool {
        self.background_gate.is_some()
    }
}

fn surface_for(identity: Option<&WindowIdentityRegistry>, window_id: WindowId) -> Option<WindowId> {
    let Some(identity) = identity else {
        return Some(window_id);
    };
    let logical = LogicalWindowId(u64::from(window_id.0));
    if let Some(surface) = identity.active_surface(logical) {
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

/// One writer adapter for the legacy layout/restore calls: identity
/// translation plus an optional policy (control grace, interactive/background
/// contract, deferred background capture), instead of a stack of wrappers.
pub(in crate::engine_host) struct WriterChain<'a, W, P = ()> {
    inner: &'a W,
    identity: Option<&'a WindowIdentityRegistry>,
    policy: P,
}

impl<'a, W: WindowWriting> WriterChain<'a, W, ()> {
    pub(in crate::engine_host) fn new(inner: &'a W, identity: &'a WindowIdentityRegistry) -> Self {
        Self {
            inner,
            identity: Some(identity),
            policy: (),
        }
    }
}

impl<'a, W: WindowWriting> WriterChain<'a, W, GracePolicy> {
    fn grace(
        inner: &'a W,
        identity: Option<&'a WindowIdentityRegistry>,
        grace: ControlGrace,
        interactive: bool,
        background_gate: Option<BackgroundPresentationGate>,
        deferred: Option<DeferredCapture>,
    ) -> Self {
        Self {
            inner,
            identity,
            policy: GracePolicy {
                grace,
                interactive,
                background_gate,
                deferred,
            },
        }
    }

    pub(in crate::engine_host) fn with_grace(
        inner: &'a W,
        identity: &'a WindowIdentityRegistry,
        grace: ControlGrace,
    ) -> Self {
        Self::grace(inner, Some(identity), grace, false, None, None)
    }

    pub(in crate::engine_host) fn with_interactive_grace(
        inner: &'a W,
        identity: &'a WindowIdentityRegistry,
        grace: ControlGrace,
    ) -> Self {
        Self::grace(inner, Some(identity), grace, true, None, None)
    }

    pub(in crate::engine_host) fn with_background(
        inner: &'a W,
        identity: &'a WindowIdentityRegistry,
        grace: ControlGrace,
        gate: BackgroundPresentationGate,
    ) -> Self {
        Self::grace(inner, Some(identity), grace, false, Some(gate), None)
    }

    pub(in crate::engine_host) fn with_deferred(
        mut self,
        place_targets: Rc<RefCell<BTreeMap<WindowId, Rect>>>,
        planned_writes: Rc<RefCell<Vec<super::space::bg_worker::BgPlannedWrite>>>,
    ) -> Self {
        self.policy.deferred = Some(DeferredCapture {
            place_targets,
            planned_writes,
        });
        self
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn for_grace_test(inner: &'a W, grace: ControlGrace) -> Self {
        Self::grace(inner, None, grace, false, None, None)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn for_interactive_test(inner: &'a W, grace: ControlGrace) -> Self {
        Self::grace(inner, None, grace, true, None, None)
    }
}

impl<W: WindowWriting, P: WriterPolicy<W>> WindowWriting for WriterChain<'_, W, P> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.policy
            .write(self.inner, self.identity, window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        if self.policy.reject_raise() {
            return Err(WindowWriteError::Platform(format!(
                "background Space layout must not raise window #{}",
                window_id.0
            )));
        }
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.raise(surface)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        if self.policy.reject_activate() {
            return Err(WindowWriteError::Platform(format!(
                "background Space layout must not activate window #{}",
                window_id.0
            )));
        }
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.activate(surface)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.minimize(surface)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.press_minimize_button(surface)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.close(surface)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.enter_fullscreen(surface)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.exit_fullscreen(surface)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(self.identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        self.inner.press_fullscreen_button(surface)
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

impl<T> EngineDesktop for T where
    T: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
{
}

/// The plain registry writer: logical domain ids translated to platform
/// surfaces by the identity registry.
pub(super) fn registry_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
) -> WriterChain<'a, W> {
    WriterChain::new(writer, identity)
}

/// The settled/interactive writer chain: registry translation plus control
/// grace seam.
pub(super) fn control_grace_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
    grace: ControlGrace,
) -> WriterChain<'a, W, GracePolicy> {
    WriterChain::with_grace(writer, identity, grace)
}

/// The interactive pass: registry translation, interactive-path flag rewrite,
/// then the control grace seam.
pub(super) fn interactive_control_grace_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
    grace: ControlGrace,
) -> WriterChain<'a, W, GracePolicy> {
    WriterChain::with_interactive_grace(writer, identity, grace)
}

#[cfg(test)]
mod tests;
