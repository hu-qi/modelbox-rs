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
//!
//! **RSS sampling (Issue #50)**: every `--rss-interval-seconds` (default 60) the process
//! resident set is sampled through `modelbox_core::process_memory()`. The report carries
//! the samples plus a least-squares slope in KiB/min. A slope alone is not a leak proof —
//! it is the number you need in order to *state* a bound (for example "under +X KiB/min
//! over a 24 h run") instead of asserting "no leak" after a fixed duration.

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

/// RSS 随时间的最小二乘斜率（KiB/min）。样本不足或缺失时返回 `None`。
///
/// 只报告斜率，不据此断言「无泄漏」：斜率是给出**上界**所需的最小信息，
/// 「无泄漏」需要阈值与足够长的窗口，两者都由调用方/文档定义。
fn rss_slope(samples: &[serde_json::Value]) -> Option<f64> {
    let points: Vec<(f64, f64)> = samples
        .iter()
        .filter_map(|sample| {
            let seconds = sample.get("elapsed_seconds")?.as_f64()?;
            let rss = sample.get("rss_kb")?.as_f64()?;
            Some((seconds, rss))
        })
        .collect();
    if points.len() < 3 {
        return None;
    }
    let n = points.len() as f64;
    let mean_x = points.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y = points.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let mut numerator = 0.0;
    let mut denominator = 0.0;
    for (x, y) in &points {
        numerator += (x - mean_x) * (y - mean_y);
        denominator += (x - mean_x).powi(2);
    }
    if denominator <= f64::EPSILON {
        return None;
    }
    Some(numerator / denominator * 60.0)
}

fn main() {
    let seconds = arg(1, 10).max(1);
    // 帧预算：低配算子约 30k 帧/秒，给 60k/秒的上限，避免内存无限增长。
    let frame_budget = arg(4, seconds * 60_000);
    let ingress = arg(2, 16) as usize;
    let egress = arg(3, 16) as usize;
    // 第 5 个参数：RSS 采样间隔（秒，0 = 关闭）。默认 60 秒。
    let rss_interval_seconds = arg(5, 60);
    let rss_interval = Duration::from_secs(rss_interval_seconds);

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
    // **有界**延迟样本（蓄水池采样）。早期实现把每一帧的延迟都存进 Vec，
    // 4.4M 帧 × 16 B ≈ 70 MB —— 于是 RSS 采样把「基准自身的增长」误读成运行时泄漏。
    // 现在把样本上限固定为 LATENCY_SAMPLE_CAP，内存不再随帧数增长。
    const LATENCY_SAMPLE_CAP: usize = 200_000;
    let mut latencies: Vec<u128> = Vec::with_capacity(LATENCY_SAMPLE_CAP);
    let mut latency_seen: u64 = 0;
    let mut ingest_errors = 0usize;
    let mut receive_errors = 0usize;
    let mut sent = 0u64;
    let mut rss_samples: Vec<serde_json::Value> = Vec::new();
    let mut next_rss_sample = if rss_interval_seconds == 0 {
        None
    } else {
        Some(started + rss_interval)
    };
    let mut sample_rss = |at: Instant, sent: u64| {
        let memory = modelbox_core::process_memory();
        rss_samples.push(serde_json::json!({
            "elapsed_seconds": at.duration_since(started).as_secs_f64(),
            "frames_ingested": sent,
            "rss_kb": memory.rss_kb,
            "peak_rss_kb": memory.peak_rss_kb,
            "source": memory.source,
        }));
    };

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
            Ok(Some(_)) => {
                let sample = frame_started.elapsed().as_nanos();
                latency_seen += 1;
                if latencies.len() < LATENCY_SAMPLE_CAP {
                    latencies.push(sample);
                } else {
                    // Algorithm R：以 CAP/seen 的概率替换已有样本，保持均匀性
                    let index = (latency_seen as u128 * 6364136223846793005u128
                        + 1442695040888963407u128)
                        % latency_seen as u128;
                    if (index as usize) < LATENCY_SAMPLE_CAP {
                        latencies[index as usize] = sample;
                    }
                }
            }
            Ok(None) => break,
            Err(_) => {
                receive_errors += 1;
                break;
            }
        }
        if let Some(due) = next_rss_sample {
            let now = Instant::now();
            if now >= due {
                sample_rss(now, sent);
                next_rss_sample = Some(now + rss_interval);
            }
        }
    }

    let elapsed = started.elapsed();
    if rss_interval_seconds != 0 {
        sample_rss(Instant::now(), sent);
    }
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
        "end_to_end_latency": percentiles(latencies.clone()),
        "graph": "tensor.input -> identity -> tensor.output (3 nodes, empty operator)",
        "latency_samples_kept": latencies.len(),
        "latency_samples_seen": latency_seen,
        "latency_sampling": "reservoir (Algorithm R), cap 200000; percentiles describe the sample, not every frame",
        "rss_sampling_interval_seconds": rss_interval_seconds,
        "rss_samples": rss_samples,
        "rss_slope_kib_per_minute": rss_slope(&rss_samples),
        "note": "Single session, single process, trivial operator. NOT a 24h soak, NOT model \
                 latency, and cannot prove third-party FlowUnits do not leak or block.",
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("serialize")
    );
}
