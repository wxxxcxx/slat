//! JSON-RPC-shaped DTOs shared by the Rust daemon and generated Swift client.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use typeshare::typeshare;

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RPCRequest {
    pub id: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<HashMap<String, String>>,
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RPCResponse {
    pub id: String,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RPCResponse {
    pub fn success(id: impl Into<String>, data: Value) -> Self {
        Self {
            id: id.into(),
            success: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            success: false,
            data: None,
            error: Some(message.into()),
        }
    }
}

#[typeshare(swift = "CaseIterable")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RPCMethod {
    Status,
    Reconcile,
    Focus,
    Toggle,
    Rescue,
    Swap,
    Layout,
    Quit,
    MoveWindow,
    ResizeWindow,
    ToggleFloating,
}
