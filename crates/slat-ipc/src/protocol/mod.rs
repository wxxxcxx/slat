//! JSON-RPC-shaped DTOs shared by the Rust daemon and generated Swift client.

mod dump;
mod rpc;
mod rules;
#[cfg(test)]
mod tests;

pub use dump::{
    DumpDisplay, DumpFactAge, DumpLayer, DumpOwnerRule, DumpRect, DumpRule, DumpSnapshot,
    DumpSpace, DumpSpaceKind, DumpWindow,
};
pub use rpc::{EngineLoopStatus, FloatingMove, RPC_SCHEMA, RPCMethod, RPCRequest, RPCResponse};
pub use rules::{
    RuleDecisionReport, RuleExplainReport, RuleFactReport, RuleFactsReport, RuleUndoReport,
};
