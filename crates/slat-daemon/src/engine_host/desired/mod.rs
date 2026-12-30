//! `EngineHost` integration for the engine-owned desired-state ledger,
//! write settlement confirmer, and geometry-write capture. The ledger and
//! confirmer values live in `slat-engine`; this module translates surfaces
//! through the daemon's identity registry.

mod host;
mod writer;

pub(in crate::engine_host) use writer::DesiredWindowWrite;
pub(crate) use writer::{DesiredWriteBuffer, EngineWindowWriter};
