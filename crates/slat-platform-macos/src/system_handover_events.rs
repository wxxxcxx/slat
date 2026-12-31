//! Thread boundary between SkyLight's `1325`/`1326` callback and the main loop.
//!
//! The C callback enqueues on an unbounded channel; a relay thread drains it
//! into a thread-safe event sink that forwards to the daemon input channel.

use crate::skylight::{HandoverNotify, subscribe_handover_notifications};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, SystemEvent,
};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

type HandoverCallback = Arc<Mutex<Option<Box<dyn FnMut(SystemEvent) + Send>>>>;

pub(crate) struct NoopDiagnostics;

impl DiagnosticsReporting for NoopDiagnostics {
    fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
        false
    }
    fn report(&self, _event: DiagnosticEvent) {}
}

pub(crate) struct HandoverEventRelay {
    callback: HandoverCallback,
    diagnostics: Box<dyn DiagnosticsReporting>,
    subscription: Option<HandoverNotify>,
    relay: Option<JoinHandle<()>>,
}

impl HandoverEventRelay {
    pub(crate) fn new(diagnostics: Box<dyn DiagnosticsReporting>) -> Self {
        Self {
            callback: Arc::new(Mutex::new(None)),
            diagnostics,
            subscription: None,
            relay: None,
        }
    }

    pub(crate) fn set_on_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent) + Send>>) {
        *self.callback.lock().unwrap_or_else(PoisonError::into_inner) = on_event;
    }

    pub(crate) fn start(&mut self) {
        let (sender, receiver): (Sender<SystemEvent>, Receiver<SystemEvent>) = mpsc::channel();
        let diagnostics = &*self.diagnostics as &dyn DiagnosticsReporting;
        let Some(subscription) = subscribe_handover_notifications(sender, Some(diagnostics)) else {
            return;
        };
        self.subscription = Some(subscription);
        let callback = Arc::clone(&self.callback);
        self.relay = Some(std::thread::spawn(move || {
            for event in receiver {
                let mut callback = callback.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(callback) = callback.as_mut() {
                    callback(event);
                }
            }
        }));
    }

    pub(crate) fn stop(&mut self) {
        self.subscription = None;
        if let Some(relay) = self.relay.take() {
            let _ = relay.join();
        }
    }
}
