use std::ffi::{CStr, CString};

use modelbox_ffi::{modelbox_free_string, modelbox_last_error, modelbox_run, modelbox_version};

const HELLO_GRAPH: &str = r#"{
  "name": "hello",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "core.input"},
    {"id": "upper", "unit": "text.uppercase"},
    {"id": "result", "unit": "core.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "upper.in"},
    {"from": "upper.out", "to": "result.in"}
  ]
}"#;

#[test]
fn version_reports_semantic_value() {
    let version = unsafe { CStr::from_ptr(modelbox_version()) };
    assert_eq!(version.to_str().unwrap(), "0.1.0");
}

#[test]
fn runs_graph_and_returns_result_json() {
    let graph = CString::new(HELLO_GRAPH).unwrap();
    let input = CString::new(r#"[{"type":"text","value":"modelbox"}]"#).unwrap();

    let payload = modelbox_run(graph.as_ptr(), input.as_ptr());
    assert!(!payload.is_null(), "run returned null");

    let text = unsafe { CStr::from_ptr(payload) }
        .to_str()
        .unwrap()
        .to_owned();
    modelbox_free_string(payload);

    assert!(text.contains("MODELBOX"), "unexpected result: {text}");
    assert!(text.contains("result.out"), "unexpected result: {text}");
}

#[test]
fn reports_error_for_invalid_graph() {
    let graph = CString::new("not json").unwrap();
    let input = CString::new("[]").unwrap();

    let payload = modelbox_run(graph.as_ptr(), input.as_ptr());
    assert!(payload.is_null(), "expected null for invalid graph");

    let error = unsafe { CStr::from_ptr(modelbox_last_error()) };
    assert!(error.to_str().unwrap().contains("invalid graph json"));
}

#[test]
fn reports_error_for_null_input() {
    let graph = CString::new(HELLO_GRAPH).unwrap();
    let payload = modelbox_run(graph.as_ptr(), std::ptr::null());
    assert!(payload.is_null());
    let error = unsafe { CStr::from_ptr(modelbox_last_error()) };
    assert!(error.to_str().unwrap().contains("input_json is null"));
}

#[test]
fn rejects_invalid_utf8_input() {
    let graph = CString::new(HELLO_GRAPH).unwrap();
    let input = CString::new(vec![0xff, 0xfe]).unwrap();

    let payload = modelbox_run(graph.as_ptr(), input.as_ptr());
    assert!(payload.is_null(), "invalid UTF-8 must fail closed");

    let error = unsafe { CStr::from_ptr(modelbox_last_error()) };
    assert!(error
        .to_str()
        .unwrap()
        .contains("input_json is not valid UTF-8"));
}

const HEADER: &str = include_str!("../../../include/modelbox_ffi.h");

#[test]
fn c_header_matches_exported_surface() {
    let version = unsafe { CStr::from_ptr(modelbox_version()) }
        .to_str()
        .unwrap();
    assert!(
        HEADER.contains(&format!("#define MODELBOX_FFI_VERSION \"{version}\"")),
        "header version macro must match modelbox_version()"
    );
    assert!(HEADER.contains("#define MODELBOX_FFI_ABI_VERSION \"0.1\""));
    for symbol in [
        "modelbox_version",
        "modelbox_run",
        "modelbox_free_string",
        "modelbox_last_error",
    ] {
        assert!(HEADER.contains(symbol), "header must declare {symbol}");
    }
}
