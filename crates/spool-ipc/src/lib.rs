#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Local IPC protocol types and transport for Spool.

#![forbid(unsafe_code)]

mod client;
mod protocol;
mod server;

pub use client::RpcCallError;
pub use client::RpcClient;
pub use protocol::FloatingMove;
pub use protocol::{
    DumpDisplay, DumpFactAge, DumpLayer, DumpOwnerRule, DumpRect, DumpRule, DumpSnapshot,
    DumpSpace, DumpSpaceKind, DumpWindow,
};
pub use protocol::{EngineLoopStatus, RPC_SCHEMA, RPCMethod, RPCRequest, RPCResponse};
pub use protocol::{
    RuleDecisionReport, RuleExplainReport, RuleFactReport, RuleFactsReport, RuleUndoReport,
};
pub use server::{AfterResponse, ReceiveOutcome, RpcConnection, RpcServer};
