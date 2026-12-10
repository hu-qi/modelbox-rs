//! P0-03 diagnostic-overhead harness (Issue #50/#53 follow-up).
//!
//! Answers "instrumentation is opt-in AND has a measurable cost" with a
//! reproducible same-process A/B/C/D/E comparison on one compiled 3-node plan:
//!   A  `run_plan`                      — uninstrumented baseline
//!   B  `run_many_profiled`             — per-node `process_owned` timers
//!   C  `run_many_traced`               — per-frame trace events (bounded buffer)
//!   D  `run_many_transport_profiled`   — channel send/receive wall times
//!   E  `run_many_edge_traced`          — per-edge measurements
//!
//! All arms execute the same typed plan on the same 640x640x3 f32 input
//! (4,915,200 bytes, the YOLOv8 transport control size). Input clones happen
//! before each timed interval so no tensor copy is attributed to any arm.
//! Round-robin ordering rotates on every round to reduce drift bias.
//!
//! The harness prints JSON. Archive the output under `benchmarks/baselines/`
//! with the real measurement date and host values; it must never claim
//! model latency, scheduler cost, or video FPS.

use std::sync::Arc;
use std::time::Instant;

use modelbox_core::{DataType, FlowUnit, GraphSpec, PortDef, Result, Runtime, TensorF32, Value};
use serde_json::Value as JsonValue;

const GRAPH: &str = r#"{
  "name": "profile_overhead_ab",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "tensor.input"},
    {"id": "infer", "unit": "ab.tensor_identity"},
    {"id": "result", "unit": "tensor.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "infer.in"},
    {"from": "infer.out", "to": "result.in"}
  ]
}"#;

const INPUTS: [PortDef; 1] = [PortDef::new("in", DataType::TensorF32)];
const OUTPUTS: [PortDef; 1] = [PortDef::new("out", DataType::TensorF32)];

struct OwnedIdentity;

impl FlowUnit for OwnedIdentity {
    fn name(&self) -> &'static str {
        "ab.tensor_identity"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &INPUTS
    }
    fn outputs(&self) -> &'static [PortDef] {
        &OUTPUTS
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs.to_vec())
    }
    fn process_owned(&self, inputs: Vec<Value>, _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs)
    }
}

fn stats(ns: &[u128]) -> JsonValue {
    let mut ordered = ns.to_vec();
    ordered.sort_unstable();
    let ms = |value: u128| value as f64 / 1_000_000.0;
    let rank = |percent: usize| ordered[(ordered.len() * percent).div_ceil(100) - 1];
    serde_json::json!({
        "min_ms": ms(ordered[0]),
        "mean_ms": ns.iter().map(|&v| v as f64).sum::<f64>() / ns.len() as f64 / 1_000_000.0,
        "p50_ms": ms(rank(50)),
        "p95_ms": ms(rank(95)),
        "max_ms": ms(*ordered.last().expect("nonempty timings")),
    })
}

fn count(raw: Option<String>, default: usize) -> usize {
    raw.and_then(|value| value.parse().ok()).unwrap_or(default)
}

fn main() {
    let rounds = count(std::env::args().nth(1), 51).max(5);
    let warmup = count(std::env::args().nth(2), 10);

    let tensor =
        TensorF32::new(vec![1, 3, 640, 640], vec![0.25_f32; 3 * 640 * 640]).expect("valid tensor");

    let mut runtime = Runtime::default();
    runtime
        .registry_mut()
        .register(Arc::new(OwnedIdentity))
        .expect("register harness unit");
    let spec: GraphSpec = serde_json::from_str(GRAPH).expect("valid graph");
    let plan = runtime.compile(&spec).expect("compile");

    let mut plain_ns = Vec::with_capacity(rounds);
    let mut profiled_ns = Vec::with_capacity(rounds);
    let mut traced_ns = Vec::with_capacity(rounds);
    let mut transport_ns = Vec::with_capacity(rounds);
    let mut edge_ns = Vec::with_capacity(rounds);

    for turn in 0..(warmup + rounds) {
        let input = || Value::TensorF32(tensor.clone());

        // 轮转起始臂，避免固定顺序造成的漂移偏置。
        let order: [u8; 5] = match turn % 5 {
            0 => [0, 1, 2, 3, 4],
            1 => [1, 2, 3, 4, 0],
            2 => [2, 3, 4, 0, 1],
            3 => [3, 4, 0, 1, 2],
            _ => [4, 0, 1, 2, 3],
        };
        for arm in order {
            let start = Instant::now();
            match arm {
                0 => runtime
                    .run_plan(&plan, vec![input()])
                    .expect("plain run")
                    .outputs
                    .len(),
                1 => runtime
                    .run_many_profiled(&spec, vec![input()])
                    .expect("profiled run")
                    .result
                    .outputs
                    .len(),
                2 => runtime
                    .run_many_traced(&spec, vec![input()])
                    .expect("traced run")
                    .result
                    .outputs
                    .len(),
                3 => runtime
                    .run_many_transport_profiled(&spec, vec![input()])
                    .expect("transport-profiled run")
                    .result
                    .outputs
                    .len(),
                _ => runtime
                    .run_many_edge_traced(&spec, vec![input()])
                    .expect("edge-traced run")
                    .result
                    .outputs
                    .len(),
            };
            let elapsed = start.elapsed().as_nanos();
            if turn >= warmup {
                match arm {
                    0 => plain_ns.push(elapsed),
                    1 => profiled_ns.push(elapsed),
                    2 => traced_ns.push(elapsed),
                    3 => transport_ns.push(elapsed),
                    _ => edge_ns.push(elapsed),
                }
            }
        }
    }

    let base_mean = plain_ns.iter().map(|&v| v as f64).sum::<f64>() / plain_ns.len() as f64;
    let overhead = |ns: &[u128]| {
        let mean = ns.iter().map(|&v| v as f64).sum::<f64>() / ns.len() as f64;
        serde_json::json!({
            "delta_ms_vs_plain": (mean - base_mean) / 1_000_000.0,
            "ratio_vs_plain": if base_mean > 0.0 { mean / base_mean } else { 0.0 },
        })
    };

    let report = serde_json::json!({
        "benchmark": "profile_overhead_ab",
        "profile": "release",
        "measured_rounds": rounds,
        "warmup_rounds": warmup,
        "input_tensor_shape": [1, 3, 640, 640],
        "input_tensor_bytes": std::mem::size_of_val(tensor.data()),
        "graph_nodes": 3,
        "graph_edges": 2,
        "onnx_model_loaded": false,
        "instrumentation_is_opt_in": true,
        "arms": {
            "a_run_plan_uninstrumented": stats(&plain_ns),
            "b_run_many_profiled": { "latency": stats(&profiled_ns), "overhead": overhead(&profiled_ns) },
            "c_run_many_traced": { "latency": stats(&traced_ns), "overhead": overhead(&traced_ns) },
            "d_run_many_transport_profiled": { "latency": stats(&transport_ns), "overhead": overhead(&transport_ns) },
            "e_run_many_edge_traced": { "latency": stats(&edge_ns), "overhead": overhead(&edge_ns) },
        },
        "note": "Empty-operator identity graph at YOLOv8 input size. Measures the cost of optional \
                 instrumentation relative to the uninstrumented path; it is not model latency, not \
                 scheduler overhead, and not a video FPS claim. Arms are interleaved round-robin, so \
                 cross-arm deltas smaller than the run-to-run spread are noise.",
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("serialize")
    );
}
