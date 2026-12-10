use std::collections::BTreeSet;

use modelbox_core::{
    compatibility_manifest, CompatibilityStatus, GraphSpec, FLOWUNIT_RUST_API_VERSION,
    GRAPH_JSON_SCHEMA_VERSION, LEGACY_DOT_TOML_READ_API_VERSION,
};

const HELLO: &str = include_str!("../../../examples/hello.json");

const GRAPH_SCHEMA_KEYS: [&str; 4] = ["name", "queue_capacity", "nodes", "edges"];

#[test]
fn manifest_reports_current_versions() {
    let manifest = compatibility_manifest();
    assert_eq!(manifest.core_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        manifest.graph_json_schema_version,
        GRAPH_JSON_SCHEMA_VERSION
    );
    assert_eq!(manifest.graph_json_schema_version, "0.1");
    assert_eq!(
        manifest.flowunit_rust_api_version,
        FLOWUNIT_RUST_API_VERSION
    );
    assert_eq!(manifest.flowunit_rust_api_version, "0.1");
    assert_eq!(
        manifest.legacy_dot_toml_read_api_version,
        LEGACY_DOT_TOML_READ_API_VERSION
    );
    assert_eq!(manifest.legacy_dot_toml_read_api_version, "0.1");
}

#[test]
fn manifest_denies_cpp_abi_binary_compat() {
    let manifest = compatibility_manifest();
    assert!(!manifest.cpp_abi_binary_compatible);
    let cpp = manifest
        .boundaries
        .iter()
        .find(|b| b.surface == "cpp_plugin_abi")
        .expect("cpp plugin boundary must exist");
    assert_eq!(cpp.status, CompatibilityStatus::NotProvided);
    assert!(cpp.binary_abi);
    assert!(cpp.version.is_none());
}

#[test]
fn manifest_reports_experimental_c_abi() {
    let manifest = compatibility_manifest();
    assert_eq!(manifest.c_abi_version, Some("0.1"));
    let c_abi = manifest
        .boundaries
        .iter()
        .find(|b| b.surface == "c_abi")
        .expect("c abi boundary must exist");
    assert_eq!(c_abi.status, CompatibilityStatus::Experimental);
    assert!(c_abi.binary_abi);
    assert_eq!(c_abi.version, Some("0.1"));
}

#[test]
fn manifest_surfaces_are_unique_and_documented() {
    let manifest = compatibility_manifest();
    let mut surfaces: Vec<_> = manifest.boundaries.iter().map(|b| b.surface).collect();
    surfaces.sort_unstable();
    surfaces.dedup();
    assert_eq!(surfaces.len(), manifest.boundaries.len());
    assert!(manifest
        .boundaries
        .iter()
        .all(|b| !b.notes.trim().is_empty()));
    assert!(manifest
        .boundaries
        .iter()
        .filter(|b| b.status == CompatibilityStatus::Stable)
        .all(|b| b.version.is_some()));
}

#[test]
fn native_graph_schema_shape_matches_manifest() {
    let manifest = compatibility_manifest();
    assert_eq!(
        manifest.graph_json_schema_version,
        GRAPH_JSON_SCHEMA_VERSION
    );

    let graph = GraphSpec {
        name: "shape".to_owned(),
        queue_capacity: 16,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    let value = serde_json::to_value(&graph).expect("GraphSpec must serialize");
    let object = value
        .as_object()
        .expect("GraphSpec must serialize to a JSON object");

    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = GRAPH_SCHEMA_KEYS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "GraphSpec field set drifted from graph schema v{}; add a schema version bump and update docs/examples",
        manifest.graph_json_schema_version
    );
}

#[test]
fn native_graph_schema_round_trips_through_graph_spec() {
    let value: serde_json::Value = serde_json::from_str(HELLO).expect("hello.json must parse");
    let graph: GraphSpec =
        serde_json::from_value(value).expect("hello.json must conform to GraphSpec");
    assert_eq!(graph.name, "hello");
    assert_eq!(graph.queue_capacity, 2);

    let round_tripped = serde_json::to_value(&graph).expect("GraphSpec must serialize");
    let object = round_tripped
        .as_object()
        .expect("GraphSpec must serialize to a JSON object");
    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = GRAPH_SCHEMA_KEYS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "hello.json round-trip drifted from the GraphSpec field set"
    );
}

#[test]
fn manifest_serializes_to_stable_structure() {
    let manifest = compatibility_manifest();
    let json = serde_json::to_value(&manifest).expect("manifest must serialize");
    assert_eq!(json["graph_json_schema_version"], "0.1");
    assert_eq!(json["flowunit_rust_api_version"], "0.1");
    assert_eq!(json["legacy_dot_toml_read_api_version"], "0.1");
    assert_eq!(json["c_abi_version"], "0.1");
    assert_eq!(json["cpp_abi_binary_compatible"], false);
    let boundaries = json["boundaries"].as_array().expect("boundaries array");
    assert!(boundaries.iter().all(|b| b["surface"].is_string()));
    assert!(boundaries.iter().all(|b| b["status"].as_str().is_some()));
}
