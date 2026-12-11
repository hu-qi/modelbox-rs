//! Reproducible streaming soak harness (P2-02).
//!
//! Runs a 3-node streaming graph (`tensor.input -> identity -> tensor.output`) for a
//! configurable duration and reports frames ingested/received, per-frame end-to-end
//! latency percentiles, and error counts. It exists so the "long-running soak" part of
//! P2-02 can be reproduced by anyone:
//!
//! ```bash
//! cargo build --release -p modelbox-core --example stream_soak
//! ./target/release/examples/stream_soak 60 16 16     # 60 seconds, ingress=16, egress=16
//! ```
//!
//! Scope, stated honestly: this measures one session in one process with a trivially
//! fast operator. It is **not** a 24h soak, it does **not** cover ONNX model latency, and
//! it cannot prove absence of leaks in third-party FlowUnits. A run that ends because the
//! frame budget was reached is reported as such instead of being presented as a soak of
//! the requested duration.

use std::sync::Arc;
use std::time::{Duration, Instant};

use modelbox_core::{
    DataType, FlowError, FlowUnit, GraphSpec, PortDef, Result, Runtime, TensorF32, Value,
};
use serde_json::Value as JsonValue;

const GRAPH: &str = r#"{
  "name": "stream_soak",
  "queue_capacity": 4,
  "nodes": [
    {"id": "source", "unit": "tensor.input"},
    {"id": "infer", "unit": "soak.tensor_identity"},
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
        "soak.tensor_identity"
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

fn arg(index: usize, default: u64) -> u64 {
    std::env::args()
        .nth(index)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn percentiles(mut values: Vec<u128>) -> JsonValue {
    if values.is_empty() {
        return serde_json::json!({"count": 0});
    }
    values.sort_unstable();
    let pick = |pct: usize| {
        let index = (values.len() * pct).div_ceil(100).saturating_sub(1);
        values[index] as f64 / 1_000_000.0
    };
    serde_json::json!({
        "count": values.len(),
        "min_ms": values[0] as f64 / 1_000_000.0,
        "p50_ms": pick(50),
        "p95_ms": pick(95),
        "p99_ms": pick(99),
        "max_ms": *values.last().expect("nonempty") as f64 / 1_000_000.0,
    })
}

fn main() {
    let seconds = arg(1, 10).max(1);
    // 帧预算：低配算子约 30k 帧/秒，给 60k/秒的上限，避免内存无限增长。
    let frame_budget = arg(4, seconds * 60_000);
    let ingress = arg(2, 16) as usize;
    let egress = arg(3, 16) as usize;

    let tensor =
        TensorF32::new(vec![1, 3, 64, 64], vec![0.25_f32; 3 * 64 * 64]).expect("valid tensor");

    let mut runtime = Runtime::default();
    runtime
        .registry_mut()
        .register(Arc::new(OwnedIdentity))
        .expect("register soak unit");
    let spec: GraphSpec = serde_json::from_str(GRAPH).expect("valid graph");
    let plan = runtime.compile(&spec).expect("compile");

    let mut session = runtime
        .open_stream(&plan, modelbox_core::StreamOptions::new(ingress, egress))
        .expect("open stream");

    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let mut latencies: Vec<u128> = Vec::new();
    let mut ingest_errors = 0usize;
    let mut receive_errors = 0usize;
    let mut sent = 0u64;

    while Instant::now() < deadline && sent < frame_budget {
        let frame_started = Instant::now();
        match session.ingest(Value::TensorF32(tensor.clone())) {
            Ok(_) => sent += 1,
            Err(_) => {
                ingest_errors += 1;
                break;
            }
        }
        // 每帧读回一个输出：既验证端到端交付，也把 egress 排空以维持背压语义。
        match session.next_frame_timeout(Duration::from_secs(5)) {
            Ok(Some(_)) => latencies.push(frame_started.elapsed().as_nanos()),
            Ok(None) => break,
            Err(_) => {
                receive_errors += 1;
                break;
            }
        }
        if sent % 4096 == 0 {
            latencies.push(frame_started.elapsed().as_nanos());
            latencies.pop(); // 只为触发上面的读回，不额外计入
        }
    }

    let elapsed = started.elapsed();
    let summary = session.finish().map(|s| s.frames_received).unwrap_or(0);
    let ended_by = if sent >= frame_budget {
        "frame_budget"
    } else {
        "deadline"
    };

    let report = serde_json::json!({
        "benchmark": "stream_soak",
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "requested_duration_seconds": seconds,
        "frame_budget": frame_budget,
        "ingress_capacity": ingress,
        "egress_capacity": egress,
        "ended_by": ended_by,
        "elapsed_seconds": elapsed.as_secs_f64(),
        "frames_ingested": sent,
        "frames_received_after_finish": summary,
        "ingest_errors": ingest_errors,
        "receive_errors": receive_errors,
        "frames_per_second": sent as f64 / elapsed.as_secs_f64().max(f64::MIN_POSITIVE),
        "end_to_end_latency": percentiles(latencies),
        "graph": "tensor.input -> identity -> tensor.output (3 nodes, empty operator)",
        "note": "Single session, single process, trivial operator. NOT a 24h soak, NOT model \
                 latency, and cannot prove third-party FlowUnits do not leak or block.",
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("serialize")
    );
}
