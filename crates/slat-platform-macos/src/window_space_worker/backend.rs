use crate::window_space_worker::macho::{
    BRIDGED_MOVE_DISPATCHER, MachoSymbolError, SKYLIGHT_FRAMEWORK_PATH, macho_symbol,
};
use libloading::Library;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CFArray, CFNumber, CFRetained};
use objc2_foundation::{NSArray, NSNumber};
use slat_window_space_worker_protocol::WorkerRequest;
use std::ffi::{CStr, c_void};
use std::thread;
use std::time::Duration;

const SKYLIGHT_LIBRARY_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
const DISPATCH_LINGER: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum BridgeProbe<T> {
    Available(T),
    Unavailable(String),
    Malformed(String),
    AbiMismatch(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LegacyProbe<T> {
    Available(T),
    Unavailable(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum BackendChoice<B, L> {
    Bridged(B),
    Legacy(L),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PrepareFailure {
    Unsupported(String),
    Failed(String),
}

pub(super) fn prepare_backend<B, L, PB, PL, ProbeLegacy, BridgePrepare, LegacyPrepare>(
    bridge: BridgeProbe<B>,
    probe_legacy: ProbeLegacy,
    prepare_bridge: BridgePrepare,
    prepare_legacy: LegacyPrepare,
) -> Result<BackendChoice<PB, PL>, PrepareFailure>
where
    ProbeLegacy: FnOnce() -> LegacyProbe<L>,
    BridgePrepare: FnOnce(B) -> Result<PB, String>,
    LegacyPrepare: FnOnce(L) -> Result<PL, String>,
{
    match bridge {
        BridgeProbe::Available(dispatcher) => prepare_bridge(dispatcher)
            .map(BackendChoice::Bridged)
            .map_err(PrepareFailure::Failed),
        BridgeProbe::Malformed(reason) => Err(PrepareFailure::Failed(reason)),
        BridgeProbe::AbiMismatch(reason) => Err(PrepareFailure::Unsupported(reason)),
        BridgeProbe::Unavailable(bridge_reason) => match probe_legacy() {
            LegacyProbe::Available(legacy) => prepare_legacy(legacy)
                .map(BackendChoice::Legacy)
                .map_err(PrepareFailure::Failed),
            LegacyProbe::Unavailable(legacy_reason) => Err(PrepareFailure::Unsupported(format!(
                "{bridge_reason}; {legacy_reason}"
            ))),
        },
    }
}

#[derive(Clone, Copy)]
pub(super) struct BridgedDispatcher(unsafe extern "C" fn(*mut AnyObject) -> i64);

struct BridgedPayload {
    dispatcher: BridgedDispatcher,
    operation: Retained<AnyObject>,
}

#[derive(Clone, Copy)]
struct LegacySymbols {
    connection: unsafe extern "C" fn() -> i32,
    move_windows: unsafe extern "C" fn(i32, *const CFArray, u64),
}

struct LegacyPayload {
    connection: i32,
    move_windows: unsafe extern "C" fn(i32, *const CFArray, u64),
    windows: CFRetained<CFArray<CFNumber>>,
    space: u64,
}

pub(super) enum PreparedDispatch {
    Bridged {
        _library: Library,
        dispatcher: BridgedDispatcher,
        operation: Retained<AnyObject>,
    },
    Legacy {
        _library: Library,
        connection: i32,
        move_windows: unsafe extern "C" fn(i32, *const CFArray, u64),
        windows: CFRetained<CFArray<CFNumber>>,
        space: u64,
    },
}

pub(super) struct DispatchLinger {
    _library: Library,
    _operation: Option<Retained<AnyObject>>,
}

impl DispatchLinger {
    pub(super) fn linger(self) {
        // The private dispatcher is asynchronous. Keep the operation, loaded
        // framework and WindowServer connection alive while it is enqueued.
        thread::sleep(DISPATCH_LINGER);
    }
}

impl PreparedDispatch {
    pub(super) fn dispatch(self) -> DispatchLinger {
        match self {
            Self::Bridged {
                _library,
                dispatcher,
                operation,
            } => {
                let _ =
                    unsafe { (dispatcher.0)(&*operation as *const AnyObject as *mut AnyObject) };
                DispatchLinger {
                    _library,
                    _operation: Some(operation),
                }
            }
            Self::Legacy {
                _library,
                connection,
                move_windows,
                windows,
                space,
            } => {
                unsafe {
                    move_windows(connection, windows.as_opaque(), space);
                }
                DispatchLinger {
                    _library,
                    _operation: None,
                }
            }
        }
    }
}

pub(super) fn prepare_dispatch(
    request: &WorkerRequest,
) -> Result<PreparedDispatch, PrepareFailure> {
    let library = unsafe { Library::new(SKYLIGHT_LIBRARY_PATH) }
        .map_err(|error| PrepareFailure::Unsupported(format!("dlopen SkyLight: {error}")))?;
    let bridge = probe_bridged_dispatch();

    let choice = prepare_backend(
        bridge,
        || probe_legacy_dispatch(&library),
        |dispatcher| {
            create_bridged_operation(request).map(|operation| BridgedPayload {
                dispatcher,
                operation,
            })
        },
        |symbols| {
            let numbers = request
                .windows
                .iter()
                .map(|window_id| CFNumber::new_i32(*window_id as i32))
                .collect::<Vec<_>>();
            let windows = CFArray::from_retained_objects(&numbers);
            Ok(LegacyPayload {
                connection: unsafe { (symbols.connection)() },
                move_windows: symbols.move_windows,
                windows,
                space: request.space,
            })
        },
    )?;

    Ok(match choice {
        BackendChoice::Bridged(payload) => PreparedDispatch::Bridged {
            _library: library,
            dispatcher: payload.dispatcher,
            operation: payload.operation,
        },
        BackendChoice::Legacy(payload) => PreparedDispatch::Legacy {
            _library: library,
            connection: payload.connection,
            move_windows: payload.move_windows,
            windows: payload.windows,
            space: payload.space,
        },
    })
}

fn bridge_symbol_probe<T>(
    lookup: Result<Option<T>, MachoSymbolError>,
    missing_reason: &'static str,
) -> BridgeProbe<T> {
    match lookup {
        Ok(Some(dispatcher)) => BridgeProbe::Available(dispatcher),
        Ok(None) => BridgeProbe::Unavailable(missing_reason.into()),
        Err(error) => {
            BridgeProbe::Malformed(format!("Mach-O dispatcher malformed: {}", error.reason()))
        }
    }
}

fn probe_bridged_dispatch() -> BridgeProbe<BridgedDispatcher> {
    let dispatcher = match bridge_symbol_probe(
        macho_symbol(SKYLIGHT_FRAMEWORK_PATH, BRIDGED_MOVE_DISPATCHER),
        "Mach-O dispatcher unavailable",
    ) {
        BridgeProbe::Available(dispatcher) => dispatcher,
        BridgeProbe::Unavailable(reason) => return BridgeProbe::Unavailable(reason),
        BridgeProbe::Malformed(reason) => return BridgeProbe::Malformed(reason),
        BridgeProbe::AbiMismatch(reason) => return BridgeProbe::AbiMismatch(reason),
    };
    let Some(class) = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation") else {
        return BridgeProbe::Unavailable("move operation class unavailable".into());
    };
    let Some(initializer) = class.instance_method(objc2::sel!(initWithWindows:spaceID:)) else {
        return BridgeProbe::Unavailable("move operation initializer unavailable".into());
    };
    let encoding =
        unsafe { objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method) };
    if encoding.is_null() || unsafe { CStr::from_ptr(encoding) }.to_bytes() != b"@32@0:8@16Q24" {
        return BridgeProbe::AbiMismatch("move operation initializer ABI changed".into());
    }
    BridgeProbe::Available(BridgedDispatcher(unsafe {
        std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut AnyObject) -> i64>(dispatcher)
    }))
}

fn probe_legacy_dispatch(library: &Library) -> LegacyProbe<LegacySymbols> {
    let connection = unsafe {
        library
            .get::<unsafe extern "C" fn() -> i32>(b"SLSMainConnectionID\0")
            .ok()
            .map(|symbol| *symbol)
    };
    let move_windows = unsafe {
        library
            .get::<unsafe extern "C" fn(i32, *const CFArray, u64)>(
                b"SLSMoveWindowsToManagedSpace\0",
            )
            .ok()
            .map(|symbol| *symbol)
    };
    match (connection, move_windows) {
        (Some(connection), Some(move_windows)) => LegacyProbe::Available(LegacySymbols {
            connection,
            move_windows,
        }),
        (None, _) => LegacyProbe::Unavailable("SLSMainConnectionID unavailable".into()),
        (_, None) => {
            LegacyProbe::Unavailable("legacy SLSMoveWindowsToManagedSpace unavailable".into())
        }
    }
}

fn create_bridged_operation(request: &WorkerRequest) -> Result<Retained<AnyObject>, String> {
    let class = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation")
        .ok_or_else(|| "move operation class disappeared after preflight".to_string())?;
    let numbers = request
        .windows
        .iter()
        .map(|window_id| NSNumber::new_u32(*window_id))
        .collect::<Vec<_>>();
    let windows = NSArray::from_retained_slice(&numbers);
    let allocated = unsafe { objc2::ffi::class_createInstance(class, 0) };
    if allocated.is_null() {
        return Err("move operation allocation failed".into());
    }
    let operation: *mut AnyObject = unsafe {
        msg_send![
            allocated,
            initWithWindows: &*windows,
            spaceID: request.space
        ]
    };
    let Some(operation) = (unsafe { Retained::from_raw(operation) }) else {
        return Err("move operation initialization failed".into());
    };
    Ok(operation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_macho_fails_without_legacy_fallback() {
        let mut legacy_probed = false;
        let mut legacy_prepared = false;
        let bridge = bridge_symbol_probe::<&str>(
            Err(MachoSymbolError::Malformed("bad load commands")),
            "dispatcher missing",
        );

        let failure = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            bridge,
            || {
                legacy_probed = true;
                LegacyProbe::Available("legacy")
            },
            |_| Ok("bridge"),
            |legacy| {
                legacy_prepared = true;
                Ok(legacy)
            },
        )
        .unwrap_err();

        assert!(matches!(failure, PrepareFailure::Failed(_)));
        assert!(!legacy_probed);
        assert!(!legacy_prepared);
    }

    #[test]
    fn missing_macho_symbol_is_unavailable_and_selects_legacy() {
        let bridge = bridge_symbol_probe::<&str>(Ok(None), "dispatcher missing");
        let mut legacy_prepared = false;

        let selected = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            bridge,
            || LegacyProbe::Available("legacy"),
            |_| Ok("bridge"),
            |legacy| {
                legacy_prepared = true;
                Ok(legacy)
            },
        )
        .unwrap();

        assert_eq!(selected, BackendChoice::Legacy("legacy"));
        assert!(legacy_prepared);
    }

    #[test]
    fn bridge_unavailable_selects_legacy() {
        let mut bridge_prepared = false;
        let mut legacy_prepared = false;

        let selected = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            BridgeProbe::Unavailable("bridge absent".into()),
            || LegacyProbe::Available("legacy"),
            |_| {
                bridge_prepared = true;
                Ok("bridge")
            },
            |legacy| {
                legacy_prepared = true;
                Ok(legacy)
            },
        )
        .unwrap();

        assert_eq!(selected, BackendChoice::Legacy("legacy"));
        assert!(!bridge_prepared);
        assert!(legacy_prepared);
    }

    #[test]
    fn bridge_and_legacy_unavailable_is_unsupported_without_preparation() {
        let mut bridge_prepared = false;
        let mut legacy_prepared = false;

        let failure = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            BridgeProbe::Unavailable("bridge absent".into()),
            || LegacyProbe::Unavailable("legacy absent".into()),
            |_| {
                bridge_prepared = true;
                Ok("bridge")
            },
            |_| {
                legacy_prepared = true;
                Ok("legacy")
            },
        )
        .unwrap_err();

        assert!(matches!(failure, PrepareFailure::Unsupported(_)));
        assert!(!bridge_prepared);
        assert!(!legacy_prepared);
    }

    #[test]
    fn bridge_abi_mismatch_is_unsupported_without_legacy_fallback() {
        let mut legacy_probed = false;
        let mut legacy_prepared = false;

        let failure = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            BridgeProbe::AbiMismatch("ABI changed".into()),
            || {
                legacy_probed = true;
                LegacyProbe::Available("legacy")
            },
            |_| Ok("bridge"),
            |legacy| {
                legacy_prepared = true;
                Ok(legacy)
            },
        )
        .unwrap_err();

        assert!(matches!(failure, PrepareFailure::Unsupported(_)));
        assert!(!legacy_probed);
        assert!(!legacy_prepared);
    }

    #[test]
    fn bridged_preparation_failure_is_failed_without_legacy_fallback() {
        let mut legacy_probed = false;
        let mut legacy_prepared = false;

        let failure = prepare_backend::<&str, &str, &str, &str, _, _, _>(
            BridgeProbe::Available("bridge"),
            || {
                legacy_probed = true;
                LegacyProbe::Available("legacy")
            },
            |_| Err("operation creation failed".to_string()),
            |legacy| {
                legacy_prepared = true;
                Ok(legacy)
            },
        )
        .unwrap_err();

        assert!(matches!(failure, PrepareFailure::Failed(_)));
        assert!(!legacy_probed);
        assert!(!legacy_prepared);
    }
}
