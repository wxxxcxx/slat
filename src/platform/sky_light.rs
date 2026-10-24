//! Serialized access to `SkyLight` calls that lazily initialize process-global
//! Objective-C bridge state.
//!
//! `SLSSpaceGetType` can initialize `SLSWindowManagementFallbackBridge` on its
//! first call. That initialization registers an Objective-C weak reference and
//! is not safe against two first callers racing: macOS aborts in
//! `weak_register_no_lock` rather than returning an error. Notifications and
//! manager queries otherwise reach this API from different threads, so every
//! call goes through one process-wide gate.

use std::sync::Mutex;

use crate::platform::{ConnID, WorkspaceId};

static SPACE_TYPE_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    /// Returns `0` for a user/desktop Space, `2` for a system Space, `4` for
    /// fullscreen, and `3` when no Space has that id. The `3` sentinel was
    /// observed locally and is not in the header used to write the binding.
    fn SLSSpaceGetType(cid: ConnID, sid: WorkspaceId) -> libc::c_int;
}

pub(crate) fn space_type(cid: ConnID, space_id: WorkspaceId) -> i32 {
    let _guard = SPACE_TYPE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe { SLSSpaceGetType(cid, space_id) }
}
