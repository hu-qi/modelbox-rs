//! Equivalence tests for the opt-in single-frame execution path.
//!
//! The threaded worker/channel pipeline stays the default. These tests pin the
//! contract of `Runtime::run_single_frame`: identical outputs, errors (including
//! the failing node id) and ownership behaviour for a one-frame input.

use std::collections::BTreeMap;
use std::sync::Arc;

use modelbox_core::{
    BufferMetaValue, CpuBuffer, DataType, FlowError, FlowRegistry, FlowUnit, GraphSpec, PortDef,
    Result, Runtime, TensorF32, Value,
};
use serde_json::Value as JsonValue;

const HELLO: &str = include_str!("../../../examples/hello.json");
const FANOUT: &str = include_str!("../../../examples/fanout.json");

const BUFFER_GRAPH: &str = r#"{
  "name": "buffer_single_frame",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "buffer.input"},
    {"id": "copy", "unit": "buffer.deep_copy"},
    {"id": "result", "unit": "buffer.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "copy.in"},
    {"from": "copy.out", "to": "result.in"}
  ]
}"#;

const TENSOR_IDENTITY_GRAPH: &str = r#"{
  "name": "tensor_identity_single_frame",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "tensor.input"},
    {"id": "infer", "unit": "test.owned_identity"},
    {"id": "result", "unit": "tensor.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "infer.in"},
    {"from": "infer.out", "to": "result.in"}
  ]
}"#;

const TEXT_IN: [PortDef; 1] = [PortDef::new("in", DataType::Text)];
const TEXT_OUT: [PortDef; 1] = [PortDef::new("out", DataType::Text)];
const TENSOR_IN: [PortDef; 1] = [PortDef::new("in", DataType::TensorF32)];
const TENSOR_OUT: [PortDef; 1] = [PortDef::new("out", DataType::TensorF32)];

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

fn outputs(result: &modelbox_core::RunResult, key: &str) -> Vec<Value> {
    result
        .outputs
        .get(key)
        .expect("terminal must exist")
        .clone()
}

fn replace_unit(graph: &mut GraphSpec, unit: &str) {
    graph.nodes[1].unit = unit.to_owned();
    graph.nodes[1].config = JsonValue::Null;
}

struct FailingUnit;

impl FlowUnit for FailingUnit {
    fn name(&self) -> &'static str {
        "test.fail"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, _inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Err(FlowError::Execution("deliberate failure".to_owned()))
    }
}

struct WrongOutputUnit;

impl FlowUnit for WrongOutputUnit {
    fn name(&self) -> &'static str {
        "test.wrong_output"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, _inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(vec![Value::Integer(3)])
    }
}

struct OwnedIdentity;

impl FlowUnit for OwnedIdentity {
    fn name(&self) -> &'static str {
        "test.owned_identity"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TENSOR_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TENSOR_OUT
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs.to_vec())
    }
    fn process_owned(&self, inputs: Vec<Value>, _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs)
    }
}

#[test]
fn run_single_matches_run_for_single_input() {
    let runtime = Runtime::default();
    for json in [HELLO, FANOUT] {
        let spec = graph(json);
        let threaded = runtime.run(&spec, Value::Text("switch".into())).unwrap();
        let single = runtime
            .run_single(&spec, Value::Text("switch".into()))
            .unwrap();
        assert_eq!(single.input_count, threaded.input_count);
        assert_eq!(single.outputs, threaded.outputs);
    }
}

#[test]
fn single_frame_matches_threaded_path_on_hello() {
    let spec = graph(HELLO);
    let runtime = Runtime::default();
    let plan = runtime.compile(&spec).unwrap();
    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("edge ai".into())])
        .unwrap();
    let single = runtime
        .run_single_frame(&plan, Value::Text("edge ai".into()))
        .unwrap();
    assert_eq!(single.input_count, threaded.input_count);
    assert_eq!(single.outputs, threaded.outputs);
    assert_eq!(
        outputs(&single, "result.out"),
        vec![Value::Text("ModelBox Rust says: EDGE AI".into())]
    );
}

#[test]
fn single_frame_matches_threaded_path_on_fanout_fanin() {
    let spec = graph(FANOUT);
    let runtime = Runtime::default();
    let plan = runtime.compile(&spec).unwrap();
    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("reusable".into())])
        .unwrap();
    let single = runtime
        .run_single_frame(&plan, Value::Text("reusable".into()))
        .unwrap();
    assert_eq!(single.outputs, threaded.outputs);
    assert_eq!(
        outputs(&single, "result.out"),
        vec![Value::Text("LEFT: reusableRIGHT: reusable".into())]
    );
}

#[test]
fn single_frame_matches_threaded_path_on_typed_cpu_buffer() {
    let spec = graph(BUFFER_GRAPH);
    let runtime = Runtime::default();
    let plan = runtime.compile(&spec).unwrap();
    let buffer = CpuBuffer::new(
        vec![1, 2, 3, 4],
        BTreeMap::from([("width".to_owned(), BufferMetaValue::Integer(2))]),
    )
    .unwrap();
    let threaded = runtime
        .run_plan(&plan, vec![Value::CpuBuffer(buffer.clone())])
        .unwrap();
    let single = runtime
        .run_single_frame(&plan, Value::CpuBuffer(buffer))
        .unwrap();
    assert_eq!(single.outputs, threaded.outputs);
    match outputs(&single, "result.out").as_slice() {
        [Value::CpuBuffer(received)] => {
            assert_eq!(received.data(), &[1, 2, 3, 4]);
            assert_eq!(
                received.metadata().get("width"),
                Some(&BufferMetaValue::Integer(2))
            );
        }
        other => panic!("expected one CPU buffer, got {other:?}"),
    }
}

#[test]
fn single_frame_preserves_single_reader_tensor_ownership() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(OwnedIdentity)).unwrap();
    let runtime = Runtime::new(registry);
    let spec = graph(TENSOR_IDENTITY_GRAPH);
    let plan = runtime.compile(&spec).unwrap();
    let tensor = TensorF32::new(vec![1, 2], vec![1.0, 2.0]).unwrap();
    let original_ptr = tensor.data().as_ptr();
    let mut result = runtime
        .run_single_frame(&plan, Value::TensorF32(tensor))
        .unwrap();
    match result
        .outputs
        .get_mut("result.out")
        .expect("terminal must exist")
        .as_mut_slice()
    {
        [Value::TensorF32(received)] => {
            assert_eq!(received.data(), &[1.0, 2.0]);
            assert!(std::ptr::eq(received.data().as_ptr(), original_ptr));
        }
        other => panic!("expected one tensor, got {other:?}"),
    }
    let threaded = runtime
        .run_plan(
            &plan,
            vec![Value::TensorF32(
                TensorF32::new(vec![1, 2], vec![1.0, 2.0]).unwrap(),
            )],
        )
        .unwrap();
    assert_eq!(result.outputs, threaded.outputs);
}

#[test]
fn single_frame_rejects_wrong_source_type_before_any_node_runs() {
    let spec = graph(HELLO);
    let runtime = Runtime::default();
    let plan = runtime.compile(&spec).unwrap();
    let error = runtime
        .run_single_frame(&plan, Value::Integer(42))
        .unwrap_err();
    assert!(error.to_string().contains("source frame 0"));
}

#[test]
fn single_frame_wraps_unit_failure_with_node_id_and_message() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(FailingUnit)).unwrap();
    let mut spec = graph(HELLO);
    replace_unit(&mut spec, "test.fail");
    let runtime = Runtime::new(registry);
    let plan = runtime.compile(&spec).unwrap();

    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    let single = runtime
        .run_single_frame(&plan, Value::Text("x".into()))
        .unwrap_err();
    assert!(single.to_string().contains("deliberate failure"));
    assert_eq!(single.node_id(), Some("upper"));
    assert_eq!(single.node_id(), threaded.node_id());
    assert_eq!(single.to_string(), threaded.to_string());
}

#[test]
fn single_frame_rejects_incorrect_output_type_like_the_threaded_path() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(WrongOutputUnit)).unwrap();
    let mut spec = graph(HELLO);
    replace_unit(&mut spec, "test.wrong_output");
    let runtime = Runtime::new(registry);
    let plan = runtime.compile(&spec).unwrap();

    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    let single = runtime
        .run_single_frame(&plan, Value::Text("x".into()))
        .unwrap_err();
    assert!(single.to_string().contains("emitted"));
    assert_eq!(single.node_id(), Some("upper"));
    assert_eq!(single.to_string(), threaded.to_string());
}

#[test]
fn single_frame_stops_downstream_after_a_failure() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(FailingUnit)).unwrap();
    let mut spec = graph(FANOUT);
    spec.nodes[1].unit = "test.fail".to_owned();
    spec.nodes[1].config = JsonValue::Null;
    let runtime = Runtime::new(registry);
    let plan = runtime.compile(&spec).unwrap();
    let error = runtime
        .run_single_frame(&plan, Value::Text("x".into()))
        .unwrap_err();
    assert_eq!(error.node_id(), Some("left"));
    assert!(error.to_string().contains("deliberate failure"));
}
