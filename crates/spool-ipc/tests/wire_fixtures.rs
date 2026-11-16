use serde_json::{Value, json};
use spool_ipc::{RPCMethod, RPCRequest, RPCResponse};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ipc")
        .join(name)
}

#[test]
fn requests_decode_without_and_with_params() {
    let without: RPCRequest =
        serde_json::from_slice(&std::fs::read(fixture("request-no-params.json")).unwrap()).unwrap();
    assert_eq!(without.method, "status");
    assert!(without.params.is_none());

    let with: RPCRequest =
        serde_json::from_slice(&std::fs::read(fixture("request-params.json")).unwrap()).unwrap();
    assert_eq!(
        with.params.unwrap().get("direction").map(String::as_str),
        Some("left")
    );
}

#[test]
fn response_data_preserves_nested_json_types() {
    let response: RPCResponse =
        serde_json::from_slice(&std::fs::read(fixture("response-success-nested.json")).unwrap())
            .unwrap();
    assert!(response.success);
    assert_eq!(
        response.data,
        Some(json!({"nested":[1,true,"value",null],"object":{"ok":true}}))
    );
}

#[test]
fn unknown_methods_round_trip_as_strings() {
    let request: RPCRequest =
        serde_json::from_slice(&std::fs::read(fixture("request-unknown-method.json")).unwrap())
            .unwrap();
    assert_eq!(request.method, "retile");
    let encoded = serde_json::to_vec(&request).unwrap();
    let decoded: RPCRequest = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.method, "retile");
    assert_eq!(decoded.params.unwrap()["direction"], "left");
}

#[test]
fn request_unknown_fields_are_ignored() {
    let request: RPCRequest =
        serde_json::from_slice(&std::fs::read(fixture("request-with-unknown-field.json")).unwrap())
            .unwrap();
    assert_eq!(request.method, "focus");
    assert_eq!(request.params.unwrap()["direction"], "left");
}

#[test]
fn success_response_round_trips() {
    let response: RPCResponse =
        serde_json::from_slice(&std::fs::read(fixture("response-success-nested.json")).unwrap())
            .unwrap();
    let encoded = serde_json::to_vec(&response).unwrap();
    let decoded: RPCResponse = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.id, response.id);
    assert_eq!(decoded.success, response.success);
    assert_eq!(decoded.data, response.data);
    assert_eq!(decoded.error, response.error);
    let encoded_value: Value = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(encoded_value.get("error"), None);
}

#[test]
fn failure_response_omits_data_when_reserialized() {
    let response: RPCResponse =
        serde_json::from_slice(&std::fs::read(fixture("response-failure.json")).unwrap()).unwrap();
    let encoded: Value = serde_json::from_slice(&serde_json::to_vec(&response).unwrap()).unwrap();
    assert_eq!(encoded.get("data"), None);
    assert_eq!(encoded["error"], "Unknown RPC method 'retile'");
}

#[test]
fn unknown_response_fields_are_ignored() {
    let response: RPCResponse = serde_json::from_slice(
        &std::fs::read(fixture("response-with-unknown-field.json")).unwrap(),
    )
    .unwrap();
    assert!(response.success);
}

#[test]
fn all_known_rpc_methods_round_trip() {
    for method in [
        RPCMethod::Status,
        RPCMethod::Reconcile,
        RPCMethod::Focus,
        RPCMethod::Toggle,
        RPCMethod::Rescue,
        RPCMethod::Swap,
        RPCMethod::Layout,
        RPCMethod::Quit,
        RPCMethod::MoveWindow,
        RPCMethod::ResizeWindow,
        RPCMethod::ToggleFloating,
    ] {
        let encoded = serde_json::to_string(&method).unwrap();
        let decoded: RPCMethod = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, method);
    }
}
