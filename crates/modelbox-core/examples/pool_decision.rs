//! Per-run cost vs graph width, for the worker-pooling decision (Issue #101).
//!
//! Measures `run_plan` (one thread per node per run) against `run_single_frame`
//! (no worker threads) on the **same** compiled plan, for graphs of 3, 7 and 15
//! nodes. The difference bounds what a worker pool could possibly save: a pool
//! removes the per-run spawn/join, it cannot remove the work itself.
//!
//! Interleaved, alternating which arm leads. Input clones happen outside the
//! timed windows. Prints JSON; archive under `benchmarks/baselines/` with the
//! real date and host. This is an empty-operator control: it measures transport
//! and thread lifecycle cost, never model latency.

use std::sync::Arc;
use std::time::Instant;

use modelbox_core::{DataType, FlowUnit, GraphSpec, PortDef, Result, Runtime, TensorF32, Value};
use serde_json::Value as JsonValue;

const IDENTITY_GRAPH: &str = r#"{
  "name": "pool_decision",
  "queue_capacity": 2,
  "nodes": [
    {"id": "n0", "unit": "tensor.input"},
    {NODES},
    {"id": "out", "unit": "tensor.output"}
  ],
  "edges": [
    {EDGES}
  ]
}"#;

const IN: [PortDef; 1] = [PortDef::new("in", DataType::TensorF32)];
const OUT: [PortDef; 1] = [PortDef::new("out", DataType::TensorF32)];

struct Identity;

impl FlowUnit for Identity {
    fn name(&self) -> &'static str {
        "pool.tensor_identity"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &OUT
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs.to_vec())
    }
    fn process_owned(&self, inputs: Vec<Value>, _config: &JsonValue) -> Result<Vec<Value>> {
        Ok(inputs)
    }
}

/// 构造 `chain` 个 identity 节点串成的线性图（节点总数 = chain + 2）。
fn graph(chain: usize) -> GraphSpec {
    let nodes: Vec<String> = (1..=chain)
        .map(|i| format!(r#"{{"id": "i{i}", "unit": "pool.tensor_identity"}}"#))
        .collect();
    let mut edges: Vec<String> = Vec::new();
    let first_in = if chain == 0 {
        "out.in".to_owned()
    } else {
        "i1.in".to_owned()
    };
    edges.push(format!(r#"{{"from": "n0.out", "to": "{first_in}"}}"#));
    for i in 1..chain {
        edges.push(format!(r#"{{"from": "i{i}.out", "to": "i{}.in"}}"#, i + 1));
    }
    let last_out = if chain == 0 {
        "n0.out".to_owned()
    } else {
        format!("i{chain}.out")
    };
    edges.push(format!(r#"{{"from": "{last_out}", "to": "out.in"}}"#));
    let text = IDENTITY_GRAPH
        .replace("{NODES}", &nodes.join(",\n    "))
        .replace("{EDGES}", &edges.join(",\n      "));
    serde_json::from_str(&text).expect("generated graph must be valid")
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
    })
}

fn main() {
    let rounds: usize = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(101);
    let warmup: usize = std::env::args()
        .nth(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let tensor = TensorF32::new(vec![1, 3, 64, 64], vec![0.25_f32; 3 * 64 * 64]).expect("tensor");

    let mut runtime = Runtime::default();
    runtime
        .registry_mut()
        .register(Arc::new(Identity))
        .expect("register unit");

    let mut arms = serde_json::Map::new();
    for chain in [1usize, 5, 13] {
        let spec = graph(chain);
        let plan = runtime.compile(&spec).expect("compile");
        let mut threaded = Vec::with_capacity(rounds);
        let mut single = Vec::with_capacity(rounds);
        for turn in 0..(warmup + rounds) {
            let run_threaded = || {
                let start = Instant::now();
                runtime
                    .run_plan(&plan, vec![Value::TensorF32(tensor.clone())])
                    .expect("threaded run");
                start.elapsed().as_nanos()
            };
            let run_single = || {
                let start = Instant::now();
                runtime
                    .run_single_frame(&plan, Value::TensorF32(tensor.clone()))
                    .expect("single run");
                start.elapsed().as_nanos()
            };
            let (a, b) = if turn % 2 == 0 {
                (run_threaded(), run_single())
            } else {
                let b = run_single();
                (run_threaded(), b)
            };
            if turn >= warmup {
                threaded.push(a);
                single.push(b);
            }
        }
        let threaded_stats = stats(&threaded);
        let single_stats = stats(&single);
        let delta =
            threaded_stats["p50_ms"].as_f64().unwrap() - single_stats["p50_ms"].as_f64().unwrap();
        arms.insert(
            format!("nodes_{}", chain + 2),
            serde_json::json!({
                "identity_nodes": chain,
                "run_plan": threaded_stats,
                "run_single_frame": single_stats,
                "p50_delta_ms": delta,
                "p50_delta_us_per_node": delta * 1000.0 / (chain as f64 + 2.0),
            }),
        );
    }

    let report = serde_json::json!({
        "benchmark": "pool_decision",
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "measured_rounds": rounds,
        "warmup_rounds": warmup,
        "input_tensor_bytes": std::mem::size_of_val(tensor.data()),
        "arms": arms,
        "interpretation": "p50_delta is the most a worker pool could save per run on this graph width: \
                           it is the per-run thread spawn/join and channel creation that pooling removes. \
                           If that delta is small relative to the frame work, pooling is not justified.",
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("serialize")
    );
}
