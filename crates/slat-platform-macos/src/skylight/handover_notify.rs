//! SkyLight `1325`/`1326` Space-window notifications for paired handovers.
//!
//! The callback only validates the payload and enqueues a value-only event on
//! an unbounded channel. It never touches Accessibility, takes no engine lock,
//! and never panics. Missing symbols or a refused registration degrade to no
//! handover events with an explicit diagnostic; `AXTabGroup` continuity keeps
//! working unchanged.

use libloading::Library;
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, SpaceId, SurfaceId, SystemEvent,
    WindowId,
};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
const EVENT_SPACE_WINDOW_JOINED: u32 = 1325;
const EVENT_SPACE_WINDOW_LEFT: u32 = 1326;
const PAYLOAD_LENGTH: usize = 12;

type NotifyCallback = extern "C-unwind" fn(u32, *mut c_void, usize, *mut c_void, i32);
type MainConnectionFn = unsafe extern "C" fn() -> i32;
type RegisterProc = unsafe extern "C" fn(i32, NotifyCallback, u32, *mut c_void) -> i32;
type RemoveProc = unsafe extern "C" fn(i32, NotifyCallback, u32, *mut c_void) -> i32;

#[derive(Clone, Copy)]
struct NotifyApi {
    main_connection_id: MainConnectionFn,
    register: RegisterProc,
    remove: RemoveProc,
}

impl NotifyApi {
    fn load(library: &Library) -> Result<Self, String> {
        let main_connection_id = unsafe {
            *library
                .get::<MainConnectionFn>(b"SLSMainConnectionID\0")
                .map_err(|error| format!("missing SLSMainConnectionID: {error}"))?
        };
        let register = unsafe {
            *library
                .get::<RegisterProc>(b"SLSRegisterConnectionNotifyProc\0")
                .map_err(|error| format!("missing SLSRegisterConnectionNotifyProc: {error}"))?
        };
        let remove = unsafe {
            *library
                .get::<RemoveProc>(b"SLSRemoveConnectionNotifyProc\0")
                .map_err(|error| format!("missing SLSRemoveConnectionNotifyProc: {error}"))?
        };
        Ok(Self {
            main_connection_id,
            register,
            remove,
        })
    }
}

fn contexts() -> &'static Mutex<BTreeMap<usize, Arc<Sender<SystemEvent>>>> {
    static CONTEXTS: OnceLock<Mutex<BTreeMap<usize, Arc<Sender<SystemEvent>>>>> = OnceLock::new();
    CONTEXTS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

/// One live registration of `1325`/`1326` on the main WindowServer
/// connection. Dropping it removes both notifications.
pub(crate) struct HandoverNotify {
    api: NotifyApi,
    conn: i32,
    token: usize,
    events: [u32; 2],
    _library: Option<Library>,
}

impl Drop for HandoverNotify {
    fn drop(&mut self) {
        if let Ok(mut map) = contexts().lock() {
            map.remove(&self.token);
        }
        for event in self.events {
            let status = unsafe {
                (self.api.remove)(
                    self.conn,
                    connection_notify,
                    event,
                    self.token as *mut c_void,
                )
            };
            if status != 0 {
                log_failure(
                    None,
                    format!(
                        "SLSRemoveConnectionNotifyProc failed for event {event}: status {status}"
                    ),
                );
            }
        }
    }
}

pub(crate) fn subscribe(
    sender: Sender<SystemEvent>,
    diagnostics: Option<&dyn DiagnosticsReporting>,
) -> Option<HandoverNotify> {
    let library = match unsafe { Library::new(SKYLIGHT_PATH) } {
        Ok(library) => library,
        Err(error) => {
            report_unavailable(diagnostics, format!("dlopen SkyLight: {error}"));
            return None;
        }
    };
    let api = match NotifyApi::load(&library) {
        Ok(api) => api,
        Err(reason) => {
            report_unavailable(diagnostics, reason);
            return None;
        }
    };
    subscribe_with_api(api, Some(library), sender, diagnostics)
}

fn subscribe_with_api(
    api: NotifyApi,
    library: Option<Library>,
    sender: Sender<SystemEvent>,
    diagnostics: Option<&dyn DiagnosticsReporting>,
) -> Option<HandoverNotify> {
    let conn = unsafe { (api.main_connection_id)() };
    let token = NEXT_TOKEN
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .unwrap_or(1);
    {
        let mut map = contexts().lock().unwrap_or_else(PoisonError::into_inner);
        map.insert(token, Arc::new(sender));
    }
    let events = [EVENT_SPACE_WINDOW_JOINED, EVENT_SPACE_WINDOW_LEFT];
    let mut registered = Vec::with_capacity(events.len());
    for event in events {
        let status =
            unsafe { (api.register)(conn, connection_notify, event, token as *mut c_void) };
        if status != 0 {
            for prior in registered.drain(..) {
                let _ =
                    unsafe { (api.remove)(conn, connection_notify, prior, token as *mut c_void) };
            }
            if let Ok(mut map) = contexts().lock() {
                map.remove(&token);
            }
            report_unavailable(
                diagnostics,
                format!(
                    "SLSRegisterConnectionNotifyProc failed for event {event}: status {status}"
                ),
            );
            return None;
        }
        registered.push(event);
    }
    Some(HandoverNotify {
        api,
        conn,
        token,
        events,
        _library: library,
    })
}

extern "C-unwind" fn connection_notify(
    event: u32,
    data: *mut c_void,
    data_length: usize,
    context: *mut c_void,
    _connection: i32,
) {
    let token = context as usize;
    if token == 0 || data.is_null() || data_length < PAYLOAD_LENGTH {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), data_length) };
    let Some((space, surface)) = decode_payload(bytes) else {
        return;
    };
    let event = match event {
        EVENT_SPACE_WINDOW_JOINED => SystemEvent::SpaceSurfaceJoined { space, surface },
        EVENT_SPACE_WINDOW_LEFT => SystemEvent::SpaceSurfaceLeft { space, surface },
        _ => return,
    };
    let sender = contexts()
        .lock()
        .ok()
        .and_then(|map| map.get(&token).cloned());
    if let Some(sender) = sender {
        let _ = sender.send(event);
    }
}

/// Decodes the measured payload `len=12 = [u64 space_id][i32 window_id]`.
pub(super) fn decode_payload(bytes: &[u8]) -> Option<(SpaceId, SurfaceId)> {
    if bytes.len() < PAYLOAD_LENGTH {
        return None;
    }
    let space = u64::from_ne_bytes(bytes.get(0..8)?.try_into().ok()?);
    let raw_window = i32::from_ne_bytes(bytes.get(8..12)?.try_into().ok()?);
    let window = u32::try_from(raw_window).ok().filter(|id| *id != 0)?;
    Some((SpaceId(space), WindowId(window)))
}

fn report_unavailable(diagnostics: Option<&dyn DiagnosticsReporting>, reason: String) {
    if let Some(diagnostics) = diagnostics {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "SkyLight handover notifications unavailable",
            fields,
            BTreeMap::new(),
        ));
        return;
    }
    log_failure(None, reason);
}

fn log_failure(_diagnostics: Option<&dyn DiagnosticsReporting>, reason: String) {
    let _ = writeln!(
        std::io::stderr(),
        "slat: SkyLight handover notifications unavailable: {reason}"
    );
    let _ = Write::flush(&mut std::io::stderr());
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: SpaceId = SpaceId(0x1122_3344_5566_7788);

    fn payload(space: u64, window: i32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(PAYLOAD_LENGTH);
        bytes.extend_from_slice(&space.to_ne_bytes());
        bytes.extend_from_slice(&window.to_ne_bytes());
        bytes
    }

    #[test]
    fn payload_layout_names_space_and_window() {
        assert_eq!(
            decode_payload(&payload(SPACE.0, 71807)),
            Some((SPACE, WindowId(71807)))
        );
        assert_eq!(decode_payload(&[0u8; 8]), None);
        assert_eq!(decode_payload(&payload(SPACE.0, 0)), None);
        assert_eq!(decode_payload(&payload(SPACE.0, -1)), None);
    }

    struct RecordingDiagnostics(Mutex<Vec<String>>);

    impl DiagnosticsReporting for RecordingDiagnostics {
        fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
            true
        }
        fn report(&self, event: DiagnosticEvent) {
            let reason = event.fields.get("reason").cloned().unwrap_or_default();
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!("{}: {reason}", event.message));
        }
    }

    extern "C" fn fake_main() -> i32 {
        1
    }

    extern "C" fn always_ok(_: i32, _: NotifyCallback, _: u32, _: *mut c_void) -> i32 {
        0
    }

    extern "C" fn always_fail(_: i32, _: NotifyCallback, _: u32, _: *mut c_void) -> i32 {
        1
    }

    #[test]
    fn registration_failure_logs_and_degrades_without_panicking() {
        let api = NotifyApi {
            main_connection_id: fake_main,
            register: always_fail,
            remove: always_ok,
        };
        let diagnostics = RecordingDiagnostics(Mutex::new(Vec::new()));
        let (tx, _rx) = std::sync::mpsc::channel();
        let subscription = subscribe_with_api(api, None, tx, Some(&diagnostics));
        assert!(subscription.is_none());
        let messages = diagnostics.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("SLSRegisterConnectionNotifyProc"));
    }

    #[test]
    fn dropping_a_subscription_unregisters_both_events() {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        extern "C" fn remove(_: i32, _: NotifyCallback, _: u32, _: *mut c_void) -> i32 {
            COUNT.fetch_add(1, Ordering::Relaxed);
            0
        }
        let api = NotifyApi {
            main_connection_id: fake_main,
            register: always_ok,
            remove,
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let subscription = subscribe_with_api(api, None, tx, None);
        assert!(subscription.is_some());
        drop(subscription);
        assert_eq!(COUNT.load(Ordering::Relaxed), 2);
    }
}
