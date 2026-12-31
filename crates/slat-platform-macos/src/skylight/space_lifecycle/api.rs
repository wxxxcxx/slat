use libloading::Library;
use objc2_core_foundation::CFString;
use slat_platform_api::legacy::{DisplayId, SpaceId};
use std::ffi::c_void;
use std::sync::OnceLock;

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
const APPLICATION_SERVICES_PATH: &str =
    "/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";

type MoveSpaceFn = unsafe extern "C" fn(i32, u64, *const c_void, u32);
type CoreDockNotifyFn = unsafe extern "C" fn(*const c_void, *mut c_void);

#[derive(Debug)]
pub(super) enum ApiError {
    Unsupported,
    Failed,
}

fn load_symbol<T: Copy>(path: &str, symbol: &[u8]) -> Option<T> {
    let library = unsafe { Library::new(path).ok()? };
    let value = *unsafe { library.get::<T>(symbol).ok()? };
    // The symbol stays valid for the process lifetime; leaking one handle per
    // private framework avoids unloading it while function pointers survive.
    std::mem::forget(library);
    Some(value)
}

fn move_space_symbol() -> Option<MoveSpaceFn> {
    static SYMBOL: OnceLock<Option<MoveSpaceFn>> = OnceLock::new();
    *SYMBOL.get_or_init(|| load_symbol(SKYLIGHT_PATH, b"SLSMoveManagedSpaceToDisplayIndex\0"))
}

fn notify_symbol() -> Option<CoreDockNotifyFn> {
    static SYMBOL: OnceLock<Option<CoreDockNotifyFn>> = OnceLock::new();
    *SYMBOL.get_or_init(|| load_symbol(APPLICATION_SERVICES_PATH, b"CoreDockSendNotification\0"))
}

pub(super) fn move_space(
    display_id: &DisplayId,
    space_id: SpaceId,
    target_index: usize,
) -> Result<(), ApiError> {
    let symbol = move_space_symbol().ok_or(ApiError::Unsupported)?;
    let index = u32::try_from(target_index).map_err(|_| ApiError::Failed)?;
    let connection = super::super::api::main_connection_id().map_err(|_| ApiError::Failed)?;
    let display = CFString::from_str(&display_id.0);
    let cf_display = (&*display as *const CFString).cast::<c_void>();
    unsafe { symbol(connection, space_id.0, cf_display, index) };
    Ok(())
}

pub(super) fn send_awake() -> Result<(), ApiError> {
    let symbol = notify_symbol().ok_or(ApiError::Unsupported)?;
    let notification = CFString::from_static_str("com.apple.expose.awake");
    let cf_notification = (&*notification as *const CFString).cast::<c_void>();
    unsafe { symbol(cf_notification, std::ptr::null_mut()) };
    Ok(())
}
