
use super::parse_yaml;
use crate::value::ValueKind;

#[test]
fn parses_block_and_flow_collections_with_core_schema_scalars() {
    let value = parse_yaml(
        r#"
containerPadding: 12.5
spacePadding: { top: 4, bottom: 6 }
standinControls:
  enabled: true
  blur: FALSE
keys:
  - { chord: alt+r, action: reconcile }
"#,
        "config.yaml",
    )
    .unwrap();

    let ValueKind::Object(entries) = value.kind else {
        panic!("expected a root object");
    };
    assert_eq!(entries[0].key, "containerPadding");
    assert_eq!(entries[0].value.kind, ValueKind::Number(12.5));
    let ValueKind::Object(controls) = &entries[2].value.kind else {
        panic!("expected a mapping");
    };
    assert_eq!(controls[0].value.kind, ValueKind::Bool(true));
    assert_eq!(controls[1].value.kind, ValueKind::Bool(false));
    let ValueKind::Array(keys) = &entries[3].value.kind else {
        panic!("expected a sequence");
    };
    assert_eq!(keys.len(), 1);
}

#[test]
fn quoted_scalars_stay_strings_and_plain_yes_no_stay_strings() {
    let value = parse_yaml(
        "ratioStep: \"0.05\"\nfocusWrapping: 'off'\nloopHz: 0x1E\n",
        "config.yaml",
    )
    .unwrap();
    let ValueKind::Object(entries) = value.kind else {
        panic!("expected an object");
    };
    assert_eq!(entries[0].value.kind, ValueKind::String("0.05".into()));
    assert_eq!(entries[1].value.kind, ValueKind::String("off".into()));
    assert_eq!(entries[2].value.kind, ValueKind::Number(30.0));

    let no = parse_yaml("focusWrapping: no\n", "config.yaml").unwrap();
    let ValueKind::Object(entries) = no.kind else {
        panic!("expected an object");
    };
    assert_eq!(entries[0].value.kind, ValueKind::String("no".into()));
}

#[test]
fn anchors_and_aliases_expand_to_plain_data() {
    let value = parse_yaml(
        "spacePadding: &padding { top: 4 }\nminContainerSize: *padding\n",
        "config.yaml",
    )
    .unwrap();
    let ValueKind::Object(entries) = value.kind else {
        panic!("expected an object");
    };
    assert_eq!(entries[0].value, entries[1].value);
}

#[test]
fn syntax_errors_report_one_based_line_and_column() {
    let error = parse_yaml("containerPadding: 1\nkeys: [\n", "config.yaml")
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("config.yaml:"), "{error}");
    assert!(error.contains(":3:") || error.contains(":2:"), "{error}");
}

#[test]
fn duplicate_non_string_and_merge_keys_are_rejected() {
    for (source, message) in [
        (
            "containerPadding: 1\ncontainerPadding: 2\n",
            "duplicate object field",
        ),
        ("2: value\n", "mapping keys must be strings"),
        ("true: value\n", "mapping keys must be strings"),
        ("\"<<\": 1\n", "merge keys"),
    ] {
        let error = parse_yaml(source, "config.yaml").unwrap_err().to_string();
        assert!(error.contains(message), "{source}: {error}");
    }
}

#[test]
fn unknown_or_mismatched_tags_are_rejected() {
    for (source, message) in [
        ("containerPadding: !custom 1\n", "unknown YAML tag"),
        ("containerPadding: !!map 1\n", "not valid for a scalar"),
        ("containerPadding: !!binary x\n", "not valid for a scalar"),
    ] {
        let error = parse_yaml(source, "config.yaml").unwrap_err().to_string();
        assert!(error.contains(message), "{source}: {error}");
    }

    let empty_string = parse_yaml("containerPadding: !!str\n", "config.yaml").unwrap();
    let ValueKind::Object(entries) = empty_string.kind else {
        panic!("expected an object");
    };
    assert_eq!(entries[0].value.kind, ValueKind::String(String::new()));
}

#[test]
fn non_finite_numbers_are_rejected_with_a_position() {
    for source in [".inf", "-.inf", ".nan"] {
        let source = format!("floatingMoveStep: {source}\n");
        let error = parse_yaml(&source, "config.yaml").unwrap_err().to_string();
        assert!(error.contains("finite"), "{source}: {error}");
    }
}

#[test]
fn only_one_document_is_supported() {
    let error = parse_yaml(
        "containerPadding: 1\n---\ncontainerPadding: 2\n",
        "config.yaml",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("only one YAML document"), "{error}");
}

#[test]
fn comment_only_and_null_documents_are_empty_documents() {
    for source in ["# nothing here\n", "null\n", "~\n"] {
        let value = parse_yaml(source, "config.yaml").unwrap();
        let ValueKind::Object(entries) = value.kind else {
            panic!("{source}: expected an empty object");
        };
        assert!(entries.is_empty(), "{source}");
    }
}
