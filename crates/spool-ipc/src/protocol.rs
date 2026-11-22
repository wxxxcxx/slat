//! JSON-RPC-shaped DTOs shared by the Rust daemon and generated Swift client.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use typeshare::typeshare;

/// Stable wire schema exposed by `status` and shared contract tests.
pub const RPC_SCHEMA: &str = "spool-rpc-v1";

/// In-memory daemon scheduling metrics exposed by `status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineLoopStatus {
    pub target_hz: u32,
    pub actual_hz: f64,
    pub completed_loops: u64,
    pub overrun_loops: u64,
    pub last_frame_milliseconds: f64,
    pub max_frame_milliseconds: f64,
    #[serde(default = "daemon_lifetime_scope")]
    pub max_frame_milliseconds_scope: String,
    #[serde(default)]
    pub dirty_reason_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub completed_reconciles: u64,
}

fn daemon_lifetime_scope() -> String {
    "daemonLifetime".into()
}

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

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingMove {
    pub dx: f64,
    pub dy: f64,
}

impl FloatingMove {
    pub fn new(dx: f64, dy: f64) -> Option<Self> {
        (dx.is_finite() && dy.is_finite()).then_some(Self { dx, dy })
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
    FloatingMove,
    ResizeWindow,
    ToggleFloating,
    Tree,
    SwitchSpace,
    MoveContainerToSpace,
    FocusDisplay,
    MoveContainerToDisplay,
    Maximize,
}

impl RPCMethod {
    pub const ALL: [Self; 18] = [
        Self::Status,
        Self::Reconcile,
        Self::Focus,
        Self::Toggle,
        Self::Rescue,
        Self::Swap,
        Self::Layout,
        Self::Quit,
        Self::MoveWindow,
        Self::FloatingMove,
        Self::ResizeWindow,
        Self::ToggleFloating,
        Self::Tree,
        Self::SwitchSpace,
        Self::MoveContainerToSpace,
        Self::FocusDisplay,
        Self::MoveContainerToDisplay,
        Self::Maximize,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Reconcile => "reconcile",
            Self::Focus => "focus",
            Self::Toggle => "toggle",
            Self::Rescue => "rescue",
            Self::Swap => "swap",
            Self::Layout => "layout",
            Self::Quit => "quit",
            Self::MoveWindow => "moveWindow",
            Self::FloatingMove => "floatingMove",
            Self::ResizeWindow => "resizeWindow",
            Self::ToggleFloating => "toggleFloating",
            Self::Tree => "tree",
            Self::SwitchSpace => "switchSpace",
            Self::MoveContainerToSpace => "moveContainerToSpace",
            Self::FocusDisplay => "focusDisplay",
            Self::MoveContainerToDisplay => "moveContainerToDisplay",
            Self::Maximize => "maximize",
        }
    }

    pub fn parse(method: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == method)
    }
}

impl RPCRequest {
    pub fn with_method(id: impl Into<String>, method: RPCMethod) -> Self {
        Self {
            id: id.into(),
            method: method.as_str().into(),
            params: None,
        }
    }

    pub fn typed_method(&self) -> Option<RPCMethod> {
        RPCMethod::parse(&self.method)
    }
}

impl std::fmt::Display for RPCMethod {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{FloatingMove, RPCMethod, RPCRequest};

    #[test]
    fn typed_methods_are_the_single_wire_vocabulary() {
        for method in RPCMethod::ALL {
            assert_eq!(RPCMethod::parse(method.as_str()), Some(method));
            assert_eq!(
                RPCRequest::with_method("id", method).typed_method(),
                Some(method)
            );
        }
        assert_eq!(RPCMethod::parse("custom"), None);
    }

    #[test]
    fn floating_move_is_a_finite_pixel_command_with_the_stable_wire_name() {
        assert_eq!(
            RPCMethod::parse("floatingMove"),
            Some(RPCMethod::FloatingMove)
        );
        assert_eq!(
            FloatingMove::new(1.5, -24.0),
            Some(FloatingMove { dx: 1.5, dy: -24.0 })
        );
        assert_eq!(
            FloatingMove::new(0.0, 0.0),
            Some(FloatingMove { dx: 0.0, dy: 0.0 })
        );
        assert_eq!(FloatingMove::new(f64::NAN, 0.0), None);
        assert_eq!(FloatingMove::new(0.0, f64::INFINITY), None);
    }
}
