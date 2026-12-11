//! Release A/B harness for the opt-in pooled worker path (Issue #101).
//!
//! Both arms execute the same compiled 3-node plan on the same
//! 640x640x3 f32 input (4,915,200 bytes, the YOLOv8 transport control size):
//!   A (before): `run_plan`, one scoped worker thread spawned per node per run
//!               plus bounded per-edge channels.
//!   B (after):  `run_plan_pooled`, reusing a fixed-size pool created once with
//!               `Runtime::with_worker_pool`, same plan/ports/type checks/
//!               captures/ownership and bounded per-edge channels.
//!
//! Input clones happen before every timed interval, so no large tensor copy is
//! attributed to either arm. Runs are interleaved pairwise and each arm leads on
//! alternating rounds to reduce drift bias. A 3-thread empty spawn/join and a
//! 2-channel creation control are recorded for attribution only.
//!
//! The default `run` / `run_plan` path is unchanged; this harness only compares
//! the opt-in pooled entry point. It prints JSON and never claims model latency.

use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::bounded;
use modelbox_core::{
    DataType, FlowError, FlowUnit, GraphSpec, PortDef, Result, Runtime, TensorF32, Value,
};
use serde_json::Value as JsonValue;

const GRAPH: &str = r#"{
  "name": "worker_pool_ab",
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
        if !matches!(inputs.as_slice(), [Value::TensorF32(_)]) {
            return Err(FlowError::Execution("expects one owned tensor".to_owned()));
        }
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

fn one_tensor(result: &modelbox_core::RunResult) -> &TensorF32 {
    match result.outputs["result.out"].as_slice() {
        [Value::TensorF32(tensor)] => tensor,
        other => panic!("expected one tensor, got {other:?}"),
    }
}

fn main() {
    let rounds = count(std::env::args().nth(1), 201).max(3);
    let warmup = count(std::env::args().nth(2), 20);
    let pool_capacity = count(std::env::args().nth(3), 4).max(1);

    let tensor =
        TensorF32::new(vec![1, 3, 640, 640], vec![0.25_f32; 3 * 640 * 640]).expect("valid tensor");
    let bytes = std::mem::size_of_val(tensor.data());

    let mut runtime = Runtime::with_worker_pool(pool_capacity);
    runtime
        .registry_mut()
        .register(Arc::new(OwnedIdentity))
        .expect("register harness unit");
    let spec: GraphSpec = serde_json::from_str(GRAPH).expect("valid graph");
    let plan = runtime.compile(&spec).expect("compile");

    let mut threaded_ns = Vec::with_capacity(rounds);
    let mut pooled_ns = Vec::with_capacity(rounds);
    let mut spawn_control_ns = Vec::with_capacity(rounds);
    let mut channel_control_ns = Vec::with_capacity(rounds);
    let mut pair_delta_ms = Vec::with_capacity(rounds);

    for turn in 0..(warmup + rounds) {
        let threaded_input = Value::TensorF32(tensor.clone());
        let pooled_input = Value::TensorF32(tensor.clone());
        let threaded_ptr = match &threaded_input {
            Value::TensorF32(t) => t.data().as_ptr(),
            _ => unreachable!(),
        };

        let run_threaded = || {
            let start = Instant::now();
            let result = runtime
                .run_plan(&plan, vec![threaded_input])
                .expect("threaded run");
            (start.elapsed().as_nanos(), result)
        };
        let run_pooled = || {
            let start = Instant::now();
            let result = runtime
                .run_plan_pooled(&plan, vec![pooled_input])
                .expect("pooled run");
            (start.elapsed().as_nanos(), result)
        };

        let (a_ns, a_result, b_ns, b_result) = if turn % 2 == 0 {
            let (a_ns, a_result) = run_threaded();
            let (b_ns, b_result) = run_pooled();
            (a_ns, a_result, b_ns, b_result)
        } else {
            let (b_ns, b_result) = run_pooled();
            let (a_ns, a_result) = run_threaded();
            (a_ns, a_result, b_ns, b_result)
        };

        assert_eq!(one_tensor(&a_result), one_tensor(&b_result));
        assert_eq!(one_tensor(&a_result).data(), tensor.data());
        assert!(std::ptr::eq(
            one_tensor(&a_result).data().as_ptr(),
            threaded_ptr
        ));

        if turn >= warmup {
            threaded_ns.push(a_ns);
            pooled_ns.push(b_ns);
            pair_delta_ms.push((a_ns as i128 - b_ns as i128) as f64 / 1_000_000.0);
        }
    }

    // Attribution controls run separately so they cannot inflate the measured
    // arms above. They are context, not optimization results.
    for _ in 0..rounds {
        let spawn_ns = {
            let start = Instant::now();
            std::thread::scope(|scope| {
                for _ in 0..3 {
                    scope.spawn(|| std::hint::black_box(0_u64));
                }
            });
            start.elapsed().as_nanos()
        };
        let channel_ns = {
            let start = Instant::now();
            for _ in 0..2 {
                let pair = bounded::<Value>(2);
                std::hint::black_box(pair);
            }
            start.elapsed().as_nanos()
        };
        spawn_control_ns.push(spawn_ns);
        channel_control_ns.push(channel_ns);
    }

    let mean = |ns: &[u128]| ns.iter().map(|&v| v as f64).sum::<f64>() / ns.len() as f64;
    let median = |ns: &[u128]| {
        let mut ordered = ns.to_vec();
        ordered.sort_unstable();
        ordered[ordered.len() / 2] as f64
    };
    let mut ordered_deltas = pair_delta_ms.clone();
    ordered_deltas.sort_by(|a, b| a.partial_cmp(b).expect("finite deltas"));
    let paired_delta_median_ms = ordered_deltas[ordered_deltas.len() / 2];
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "benchmark": "worker_pool_ab",
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "host_arch": std::env::consts::ARCH,
            "host_os": std::env::consts::OS,
            "pool_capacity": pool_capacity,
            "input_tensor_shape": [1, 3, 640, 640],
            "input_tensor_bytes": bytes,
            "graph_nodes": plan.node_count(),
            "graph_edges": plan.edge_count(),
            "warmup_rounds": warmup,
            "measured_rounds": rounds,
            "arm_a_threaded_run_plan_ms": stats(&threaded_ns),
            "arm_b_pooled_run_plan_ms": stats(&pooled_ns),
            "paired_threaded_minus_pooled_ms": pair_delta_ms,
            "paired_delta_all_positive": pair_delta_ms.iter().all(|delta| *delta > 0.0),
            "paired_delta_mean_ms": pair_delta_ms.iter().sum::<f64>() / rounds as f64,
            "paired_delta_median_ms": paired_delta_median_ms,
            "mean_speedup_factor": mean(&threaded_ns) / mean(&pooled_ns),
            "median_speedup_factor": median(&threaded_ns) / median(&pooled_ns),
            "attribution_control_empty_three_thread_spawn_join_ms": stats(&spawn_control_ns),
            "attribution_control_two_bounded_channel_create_ms": stats(&channel_control_ns),
            "outputs_equivalent_across_arms": true,
            "input_allocation_reused": true,
            "onnx_model_loaded": false,
            "default_path_unchanged": true,
            "note": "Empty-operator identity graph on the YOLOv8 input size. Measures per-run worker/channel/capture overhead of the default scoped path versus the opt-in pooled path; it is not a model latency claim."
        }))
        .expect("json")
    );
}
