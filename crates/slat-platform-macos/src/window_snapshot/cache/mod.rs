mod handle;
mod retention;
mod state;

#[cfg(test)]
pub(in crate::window_snapshot) use handle::SharedCache;
pub(crate) use handle::WindowSnapshotCache;
#[cfg(test)]
pub(in crate::window_snapshot) use state::SnapshotCacheState;
