//! 可选 OpenTelemetry span 导出（Issue #102 / P2-06b）。
//!
//! 设计约束（见 `docs/otel-mapping.md`）：
//!
//! - **默认零依赖零开销**：整个模块由 `otel` feature 关闭时的 `#[cfg]` 排除，不进入默认构建；
//!   不引入 `opentelemetry` crate，只输出 OTLP/JSON 兼容的普通 JSON，交给采集侧转换。
//! - **不制造新的测量语义**：span 只复述已有的 `TraceEvent`（节点 `process_owned` 区间），
//!   不推断队列驻留、调度开销或模型延迟。
//! - **不含负载**：span 属性里没有张量内容、文本或文件路径以外的东西。
//!
//! 时钟：`TraceEvent` 使用相对进程起点的纳秒偏移；本模块需要把它换算成 span 的起止时刻，
//! 因此接收一个"运行开始时刻"作为锚点。

use std::collections::BTreeMap;
use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::{FlowError, Result, TraceEvent};

/// 一个可导出的 span。字段刻意少而具体，避免变成"什么都能塞"的容器。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// span 名称，例如 `run` / `node:tensor.input`。
    pub name: String,
    /// 同一 trace 内一致；当前每次运行生成一个。
    pub trace_id: String,
    pub span_id: String,
    /// 父 span；根 span 为 `None`。
    pub parent_span_id: Option<String>,
    /// 相对运行起点的偏移（纳秒）。导出时由调用方决定是否换算为绝对时间。
    pub start_offset_ns: u64,
    pub end_offset_ns: u64,
    pub attributes: BTreeMap<String, String>,
}

impl Span {
    pub fn duration_ns(&self) -> u64 {
        self.end_offset_ns.saturating_sub(self.start_offset_ns)
    }
}

/// 导出目标。实现方不得改变 span 内容（只允许排序/分页）。
pub trait Exporter {
    fn export(&mut self, spans: &[Span]) -> Result<()>;
}

/// 测试用：只把 span 收进内存。
#[derive(Default)]
pub struct MemoryExporter {
    spans: Vec<Span>,
}

impl MemoryExporter {
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }
}

impl Exporter for MemoryExporter {
    fn export(&mut self, spans: &[Span]) -> Result<()> {
        self.spans.extend_from_slice(spans);
        Ok(())
    }
}

/// 把 span 写成 OTLP/JSON 风格的 `resourceSpans` 数组（单个文件/流）。
///
/// 不做网络导出：谁需要发到 collector，谁读这个文件再发。这样默认构建零依赖，
/// 也避免把「导出失败」引入推理主流程。
pub struct OtlpJsonExporter<W: Write> {
    sink: W,
    service_name: String,
}

impl<W: Write> OtlpJsonExporter<W> {
    pub fn new(sink: W, service_name: impl Into<String>) -> Self {
        Self {
            sink,
            service_name: service_name.into(),
        }
    }

    /// 消费掉 exporter，返回底层 sink（便于 `Vec<u8>` 场景断言）。
    pub fn into_inner(self) -> W {
        self.sink
    }
}

impl<W: Write> Exporter for OtlpJsonExporter<W> {
    fn export(&mut self, spans: &[Span]) -> Result<()> {
        let payload = otlp_json(spans, &self.service_name);
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|error| FlowError::Execution(format!("otel json: {error}")))?;
        writeln!(self.sink, "{text}")
            .map_err(|error| FlowError::Execution(format!("otel write: {error}")))
    }
}

/// OTLP/JSON 结构（只填我们真正有的字段）。
pub fn otlp_json(spans: &[Span], service_name: &str) -> serde_json::Value {
    let otel_spans: Vec<serde_json::Value> = spans
        .iter()
        .map(|span| {
            let attributes: Vec<serde_json::Value> = span
                .attributes
                .iter()
                .map(|(key, value)| {
                    serde_json::json!({
                        "key": key,
                        "value": { "stringValue": value },
                    })
                })
                .collect();
            let mut entry = serde_json::json!({
                "traceId": span.trace_id,
                "spanId": span.span_id,
                "name": span.name,
                "kind": 1,
                "startTimeUnixNano": span.start_offset_ns.to_string(),
                "endTimeUnixNano": span.end_offset_ns.to_string(),
                "attributes": attributes,
            });
            if let Some(parent) = &span.parent_span_id {
                entry["parentSpanId"] = serde_json::Value::String(parent.clone());
            }
            entry
        })
        .collect();
    serde_json::json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [{
                    "key": "service.name",
                    "value": { "stringValue": service_name },
                }],
            },
            "scopeSpans": [{
                "scope": { "name": "modelbox-core", "version": env!("CARGO_PKG_VERSION") },
                "spans": otel_spans,
            }],
        }],
    })
}

/// 把一次 `TracedRun` 的节点事件映射为 span 树：一个 `run` 根 span + 每事件一个子 span。
///
/// 语义边界：节点 span 之间**在时间上重叠**，因此它们的时长不可相加成运行时长；
/// 根 span 的时长取自最早开始与最晚结束，仅用于表达包含关系，不作为"总耗时"声称。
pub fn spans_from_trace(trace: &crate::TracedRun, run_name: &str) -> Vec<Span> {
    let trace_id = format!("{:032x}", hash64(run_name) ^ trace.events.len() as u64);
    let root_span_id = "0000000000000001".to_owned();
    let mut spans = Vec::with_capacity(trace.events.len() + 1);

    let first_start = trace
        .events
        .iter()
        .map(|event| event.process_started_ns)
        .min()
        .unwrap_or(0);
    let last_end = trace
        .events
        .iter()
        .map(|event| event.process_started_ns + event.process_duration_ns)
        .max()
        .unwrap_or(0);

    let mut root_attributes = BTreeMap::new();
    root_attributes.insert("modelbox.events".to_owned(), trace.events.len().to_string());
    root_attributes.insert(
        "modelbox.dropped_events".to_owned(),
        trace.dropped_events.to_string(),
    );
    root_attributes.insert(
        "modelbox.semantics".to_owned(),
        "node spans overlap; do not sum their durations".to_owned(),
    );
    spans.push(Span {
        name: "run".to_owned(),
        trace_id: trace_id.clone(),
        span_id: root_span_id.clone(),
        parent_span_id: None,
        start_offset_ns: first_start,
        end_offset_ns: last_end,
        attributes: root_attributes,
    });

    for (index, event) in trace.events.iter().enumerate() {
        spans.push(node_span(&trace_id, &root_span_id, index, event));
    }
    spans
}

fn node_span(trace_id: &str, parent: &str, index: usize, event: &TraceEvent) -> Span {
    let mut attributes = BTreeMap::new();
    attributes.insert("modelbox.node_id".to_owned(), event.node_id.clone());
    attributes.insert("modelbox.sequence".to_owned(), event.sequence.to_string());
    attributes.insert("modelbox.ok".to_owned(), event.ok.to_string());
    attributes.insert(
        "modelbox.process_duration_ns".to_owned(),
        event.process_duration_ns.to_string(),
    );
    Span {
        name: format!("node:{}", event.node_id),
        trace_id: trace_id.to_owned(),
        span_id: format!("{:016x}", index as u64 + 2),
        parent_span_id: Some(parent.to_owned()),
        start_offset_ns: event.process_started_ns,
        end_offset_ns: event.process_started_ns + event.process_duration_ns,
        attributes,
    }
}

fn hash64(text: &str) -> u64 {
    // FNV-1a：不需要密码学强度，只要稳定、无额外依赖。
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
