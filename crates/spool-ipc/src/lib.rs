//! Local IPC protocol types and transport for Spool.

#![forbid(unsafe_code)]

mod protocol;

pub use protocol::{RPCMethod, RPCRequest, RPCResponse};
