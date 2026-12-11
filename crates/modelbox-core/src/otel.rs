//! Optional OpenTelemetry span export for the existing runtime telemetry
//! (feature `otel`, see `docs/otel-mapping.md`).
//!
//! This module never adds measurement points: every timestamp and attribute is
//! derived from structures the runtime already records (`NodeProfile`,
//! `NodeTransportProfile`, `EdgeChannelProfile`, `EdgeDeliveryEvent`,
//! `TraceEvent`). The runtime keeps only relative monotonic offsets, so the
//! export aligns the last measured offset of the run to "now" and shifts the
//! rest accordingly: relative order and durations are preserved, absolute wall
//! clock semantics are not.
//!
//! Export failures are counted and logged, never propagated: a missing
//! collector must not change inference results or the process exit code.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opentelemetry::trace::{
    SpanContext, SpanId, SpanKind, Status, TraceFlags, TraceId, TraceState,
};
use opentelemetry::{InstrumentationScope, KeyValue};
use opentelemetry_otlp::{SpanExporter as OtlpExporter, WithExportConfig};
use opentelemetry_sdk::trace::{SpanData, SpanExporter as _};

use crate::runtime::{EdgeTracedRun, ProfiledRun, TraceEvent, TracedRun, TransportProfiledRun};

/// Root span of one exported run.
pub const SPAN_RUN: &str = "modelbox.run";
/// Per-frame envelope of the node process intervals recorded for that sequence.
pub const SPAN_FRAME_PROCESS: &str = "modelbox.frame.process";
/// One node: aggregated `process_owned` time (profile) or one trace event.
pub const SPAN_NODE_PROCESS: &str = "modelbox.node.process";
/// One node: bounded-channel API wall times.
pub const SPAN_NODE_TRANSPORT: &str = "modelbox.node.transport";
/// One graph edge: aggregated channel counters.
pub const SPAN_EDGE_CHANNEL: &str = "modelbox.edge.channel";
/// One frame crossing one edge, from send attempt start to receive completion.
pub const SPAN_EDGE_DELIVERY: &str = "modelbox.edge.delivery";

const DEFAULT_TRACE_ID: u128 = 1;

/// Attribute value of a converted span. Values are limited to what OTel
/// attributes support: `u64` counters are exported as signed integers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrValue {
    Str(String),
    U64(u64),
    Bool(bool),
}

/// A converted span, kept free of OTel types so it can be asserted directly.
#[derive(Clone, Debug, PartialEq)]
pub struct SpanRecord {
    pub name: &'static str,
    pub trace_id: u128,
    pub span_id: u64,
    pub parent_span_id: Option<u64>,
    pub start_unix_nanos: u64,
    pub end_unix_nanos: u64,
    pub attributes: Vec<(String, AttrValue)>,
}

impl SpanRecord {
    pub fn duration_ns(&self) -> u64 {
        self.end_unix_nanos.saturating_sub(self.start_unix_nanos)
    }

    pub fn attribute(&self, name: &str) -> Option<&AttrValue> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

/// Destination of converted spans. Implementations report failure instead of
/// panicking; `SpanExporter` turns that into counters.
pub trait SpanSink: Send + Sync {
    fn export(&self, spans: &[SpanRecord]) -> std::result::Result<(), String>;
}

/// Export counters for one run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OtelExportStats {
    pub exported_spans: usize,
    pub failed_exports: usize,
}

/// Wraps a sink and isolates the caller from export failures.
#[derive(Debug)]
pub struct SpanExporter<S: SpanSink> {
    sink: S,
    exported_spans: usize,
    failed_exports: usize,
}

impl<S: SpanSink> SpanExporter<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            exported_spans: 0,
            failed_exports: 0,
        }
    }

    /// Exports one batch. A failing sink increments `failed_exports`, logs a
    /// single warning and returns normally: the caller's main flow continues.
    pub fn export(&mut self, spans: &[SpanRecord]) -> OtelExportStats {
        if !spans.is_empty() {
            match self.sink.export(spans) {
                Ok(()) => self.exported_spans = self.exported_spans.saturating_add(spans.len()),
                Err(reason) => {
                    self.failed_exports = self.failed_exports.saturating_add(1);
                    eprintln!("modelbox: otel export failed ({reason})");
                }
            }
        }
        self.stats()
    }

    pub fn stats(&self) -> OtelExportStats {
        OtelExportStats {
            exported_spans: self.exported_spans,
            failed_exports: self.failed_exports,
        }
    }

    pub fn sink(&self) -> &S {
        &self.sink
    }
}

/// In-memory collector used by tests and by callers that want spans as data.
#[derive(Debug, Default)]
pub struct MemorySpanSink {
    spans: Mutex<Vec<SpanRecord>>,
}

impl MemorySpanSink {
    pub fn spans(&self) -> Vec<SpanRecord> {
        self.spans.lock().expect("span mutex poisoned").clone()
    }

    pub fn span_count(&self) -> usize {
        self.spans.lock().expect("span mutex poisoned").len()
    }
}

impl SpanSink for MemorySpanSink {
    fn export(&self, spans: &[SpanRecord]) -> std::result::Result<(), String> {
        let mut guard = self
            .spans
            .lock()
            .map_err(|_| "span mutex poisoned".to_owned())?;
        guard.extend(spans.iter().cloned());
        Ok(())
    }
}

/// OTLP/HTTP protobuf exporter driven from synchronous code (no async runtime).
#[derive(Debug)]
pub struct OtlpSpanSink {
    exporter: OtlpExporter,
}

impl OtlpSpanSink {
    /// Builds the exporter for `endpoint` (a base URL has `/v1/traces`
    /// appended; a full signal URL is used as is).
    pub fn new(endpoint: &str, timeout: Duration) -> std::result::Result<Self, String> {
        let exporter = OtlpExporter::builder()
            .with_http()
            .with_endpoint(endpoint)
            .with_timeout(timeout)
            .build()
            .map_err(|error| {
                format!(
                    "cannot build OTLP/HTTP exporter for {}: {error}",
                    redacted_endpoint(endpoint)
                )
            })?;
        Ok(Self { exporter })
    }
}

/// Keeps collector diagnostics useful without echoing URL credentials.
pub fn redacted_endpoint(endpoint: &str) -> String {
    match endpoint.split_once("://") {
        Some((scheme, rest)) => match rest.split_once('@') {
            Some((_, host)) => format!("{scheme}://<redacted>@{host}"),
            None => endpoint.to_owned(),
        },
        None => endpoint.to_owned(),
    }
}

impl SpanSink for OtlpSpanSink {
    fn export(&self, spans: &[SpanRecord]) -> std::result::Result<(), String> {
        let batch: Vec<SpanData> = spans.iter().map(span_data).collect();
        futures_executor::block_on(self.exporter.export(batch))
            .map_err(|error| format!("OTLP export failed: {error}"))
    }
}

/// Converts a profiled run: `modelbox.run` plus one aggregated node span.
pub fn spans_for_profiled(run: &ProfiledRun, graph_name: &str, trace_id: u128) -> Vec<SpanRecord> {
    let mut encoder = Encoder::new(trace_id);
    let anchor = anchor_for(0);
    let longest = run
        .node_process
        .values()
        .map(|profile| profile.process_ns)
        .max()
        .unwrap_or(0);
    let root = encoder.span(
        SPAN_RUN,
        None,
        anchor,
        anchor.saturating_add(longest),
        run_attributes(
            graph_name,
            "profile",
            run.result.input_count,
            vec![(
                "modelbox.run.node_count",
                AttrValue::U64(run.node_process.len() as u64),
            )],
        ),
    );
    for (node_id, profile) in &run.node_process {
        encoder.span(
            SPAN_NODE_PROCESS,
            Some(root),
            anchor,
            anchor.saturating_add(profile.process_ns),
            vec![
                ("modelbox.node.id", AttrValue::Str(node_id.clone())),
                ("modelbox.node.calls", AttrValue::U64(profile.calls as u64)),
                (
                    "modelbox.node.process_ns",
                    AttrValue::U64(profile.process_ns),
                ),
            ],
        );
    }
    encoder.spans
}

/// Converts a traced run: `modelbox.run` > `modelbox.frame.process` >
/// `modelbox.node.process`, nested by frame sequence.
pub fn spans_for_traced(run: &TracedRun, graph_name: &str, trace_id: u128) -> Vec<SpanRecord> {
    let mut encoder = Encoder::new(trace_id);
    let mut frames: BTreeMap<usize, Vec<&TraceEvent>> = BTreeMap::new();
    for event in &run.events {
        frames.entry(event.sequence).or_default().push(event);
    }

    let ends = |events: &[&TraceEvent]| -> (u64, u64) {
        let start = events
            .iter()
            .map(|event| event.process_started_ns)
            .min()
            .unwrap_or(0);
        let end = events
            .iter()
            .map(|event| {
                event
                    .process_started_ns
                    .saturating_add(event.process_duration_ns)
            })
            .max()
            .unwrap_or(0);
        (start, end)
    };

    let window_end = run
        .events
        .iter()
        .map(|event| {
            event
                .process_started_ns
                .saturating_add(event.process_duration_ns)
        })
        .max()
        .unwrap_or(0);
    let anchor = anchor_for(window_end);
    let window_start = run
        .events
        .iter()
        .map(|event| event.process_started_ns)
        .min()
        .unwrap_or(0);
    let root = encoder.span(
        SPAN_RUN,
        None,
        anchor.saturating_add(window_start),
        anchor.saturating_add(window_end),
        run_attributes(
            graph_name,
            "trace",
            run.result.input_count,
            vec![
                (
                    "modelbox.run.dropped_events",
                    AttrValue::U64(run.dropped_events as u64),
                ),
                (
                    "modelbox.run.node_count",
                    AttrValue::U64(run.events.len() as u64),
                ),
            ],
        ),
    );

    for (sequence, mut events) in frames {
        events.sort_by(|left, right| {
            left.node_id
                .cmp(&right.node_id)
                .then_with(|| left.process_started_ns.cmp(&right.process_started_ns))
        });
        let (frame_start, frame_end) = ends(&events);
        let frame = encoder.span(
            SPAN_FRAME_PROCESS,
            Some(root),
            anchor.saturating_add(frame_start),
            anchor.saturating_add(frame_end),
            vec![
                ("modelbox.frame.sequence", AttrValue::U64(sequence as u64)),
                (
                    "modelbox.frame.event_count",
                    AttrValue::U64(events.len() as u64),
                ),
            ],
        );
        for event in events {
            let started = anchor.saturating_add(event.process_started_ns);
            encoder.span(
                SPAN_NODE_PROCESS,
                Some(frame),
                started,
                started.saturating_add(event.process_duration_ns),
                vec![
                    ("modelbox.node.id", AttrValue::Str(event.node_id.clone())),
                    (
                        "modelbox.frame.sequence",
                        AttrValue::U64(event.sequence as u64),
                    ),
                    (
                        "modelbox.node.process_ns",
                        AttrValue::U64(event.process_duration_ns),
                    ),
                    ("modelbox.process.ok", AttrValue::Bool(event.ok)),
                ],
            );
        }
    }
    encoder.spans
}

/// Converts a transport-profiled run: `modelbox.run` plus one node span per
/// worker carrying the bounded-channel API wall times.
pub fn spans_for_transport(
    run: &TransportProfiledRun,
    graph_name: &str,
    trace_id: u128,
) -> Vec<SpanRecord> {
    let mut encoder = Encoder::new(trace_id);
    let anchor = anchor_for(0);
    let wall = |receive_ns: u64, send_ns: u64| receive_ns.saturating_add(send_ns);
    let longest = run
        .node_transport
        .values()
        .map(|profile| wall(profile.receive_wall_ns, profile.send_wall_ns))
        .max()
        .unwrap_or(0);
    let root = encoder.span(
        SPAN_RUN,
        None,
        anchor,
        anchor.saturating_add(longest),
        run_attributes(
            graph_name,
            "transport",
            run.result.input_count,
            vec![(
                "modelbox.run.node_count",
                AttrValue::U64(run.node_transport.len() as u64),
            )],
        ),
    );
    for (node_id, profile) in &run.node_transport {
        encoder.span(
            SPAN_NODE_TRANSPORT,
            Some(root),
            anchor,
            anchor.saturating_add(wall(profile.receive_wall_ns, profile.send_wall_ns)),
            vec![
                ("modelbox.node.id", AttrValue::Str(node_id.clone())),
                (
                    "modelbox.transport.receive_operations",
                    AttrValue::U64(profile.receive_operations as u64),
                ),
                (
                    "modelbox.transport.receive_wall_ns",
                    AttrValue::U64(profile.receive_wall_ns),
                ),
                (
                    "modelbox.transport.send_operations",
                    AttrValue::U64(profile.send_operations as u64),
                ),
                (
                    "modelbox.transport.send_wall_ns",
                    AttrValue::U64(profile.send_wall_ns),
                ),
                (
                    "modelbox.transport.send_timeouts",
                    AttrValue::U64(profile.send_timeouts as u64),
                ),
            ],
        );
    }
    encoder.spans
}

/// Converts an edge-traced run: `modelbox.run` > `modelbox.edge.channel` >
/// `modelbox.edge.delivery`.
pub fn spans_for_edges(run: &EdgeTracedRun, graph_name: &str, trace_id: u128) -> Vec<SpanRecord> {
    let mut encoder = Encoder::new(trace_id);
    let mut deliveries: BTreeMap<(String, String), Vec<&crate::runtime::EdgeDeliveryEvent>> =
        BTreeMap::new();
    for delivery in &run.deliveries {
        deliveries
            .entry((delivery.from.clone(), delivery.to.clone()))
            .or_default()
            .push(delivery);
    }

    let window_end = run
        .deliveries
        .iter()
        .map(|delivery| delivery.receive_completed_ns)
        .max()
        .unwrap_or(0);
    let window_start = run
        .deliveries
        .iter()
        .map(|delivery| delivery.send_attempt_started_ns)
        .min()
        .unwrap_or(0);
    let anchor = anchor_for(window_end);
    let root = encoder.span(
        SPAN_RUN,
        None,
        anchor.saturating_add(window_start),
        anchor.saturating_add(window_end),
        run_attributes(
            graph_name,
            "edges",
            run.result.input_count,
            vec![
                (
                    "modelbox.run.edge_count",
                    AttrValue::U64(run.edges.len() as u64),
                ),
                (
                    "modelbox.run.delivery_count",
                    AttrValue::U64(run.deliveries.len() as u64),
                ),
                (
                    "modelbox.run.dropped_deliveries",
                    AttrValue::U64(run.dropped_deliveries as u64),
                ),
            ],
        ),
    );

    for edge in &run.edges {
        let key = (edge.from.clone(), edge.to.clone());
        let edge_deliveries = deliveries.get(&key).cloned().unwrap_or_default();
        let channel_start = edge_deliveries
            .iter()
            .map(|delivery| delivery.send_attempt_started_ns)
            .min()
            .unwrap_or(window_end);
        let channel_end = edge_deliveries
            .iter()
            .map(|delivery| delivery.receive_completed_ns)
            .max()
            .unwrap_or(window_end);
        let channel = encoder.span(
            SPAN_EDGE_CHANNEL,
            Some(root),
            anchor.saturating_add(channel_start),
            anchor.saturating_add(channel_end),
            vec![
                ("modelbox.edge.from", AttrValue::Str(edge.from.clone())),
                ("modelbox.edge.to", AttrValue::Str(edge.to.clone())),
                (
                    "modelbox.edge.send_operations",
                    AttrValue::U64(edge.send_operations as u64),
                ),
                (
                    "modelbox.edge.send_wall_ns",
                    AttrValue::U64(edge.send_wall_ns),
                ),
                (
                    "modelbox.edge.send_timeouts",
                    AttrValue::U64(edge.send_timeouts as u64),
                ),
                (
                    "modelbox.edge.receive_operations",
                    AttrValue::U64(edge.receive_operations as u64),
                ),
                (
                    "modelbox.edge.receive_wall_ns",
                    AttrValue::U64(edge.receive_wall_ns),
                ),
                (
                    "modelbox.edge.delivered_frames",
                    AttrValue::U64(edge.delivered_frames as u64),
                ),
            ],
        );
        let mut edge_deliveries = edge_deliveries;
        edge_deliveries.sort_by(|left, right| {
            left.sequence.cmp(&right.sequence).then_with(|| {
                left.send_attempt_started_ns
                    .cmp(&right.send_attempt_started_ns)
            })
        });
        for delivery in edge_deliveries {
            encoder.span(
                SPAN_EDGE_DELIVERY,
                Some(channel),
                anchor.saturating_add(delivery.send_attempt_started_ns),
                anchor.saturating_add(delivery.receive_completed_ns),
                vec![
                    ("modelbox.edge.from", AttrValue::Str(delivery.from.clone())),
                    ("modelbox.edge.to", AttrValue::Str(delivery.to.clone())),
                    (
                        "modelbox.frame.sequence",
                        AttrValue::U64(delivery.sequence as u64),
                    ),
                    (
                        "modelbox.edge.send_attempt_started_ns",
                        AttrValue::U64(delivery.send_attempt_started_ns),
                    ),
                    (
                        "modelbox.edge.receive_completed_ns",
                        AttrValue::U64(delivery.receive_completed_ns),
                    ),
                    (
                        "modelbox.edge.attempt_to_receive_ns",
                        AttrValue::U64(delivery.attempt_to_receive_ns),
                    ),
                ],
            );
        }
    }
    encoder.spans
}

struct Encoder {
    trace_id: u128,
    next_span_id: u64,
    spans: Vec<SpanRecord>,
}

impl Encoder {
    fn new(trace_id: u128) -> Self {
        Self {
            trace_id: if trace_id == 0 {
                DEFAULT_TRACE_ID
            } else {
                trace_id
            },
            next_span_id: 1,
            spans: Vec::new(),
        }
    }

    fn span(
        &mut self,
        name: &'static str,
        parent_span_id: Option<u64>,
        start_unix_nanos: u64,
        end_unix_nanos: u64,
        attributes: Vec<(&str, AttrValue)>,
    ) -> u64 {
        let span_id = self.next_span_id;
        self.next_span_id += 1;
        self.spans.push(SpanRecord {
            name,
            trace_id: self.trace_id,
            span_id,
            parent_span_id,
            start_unix_nanos,
            end_unix_nanos: end_unix_nanos.max(start_unix_nanos),
            attributes: attributes
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        });
        span_id
    }
}

fn run_attributes(
    graph_name: &str,
    mode: &str,
    input_count: usize,
    extra: Vec<(&'static str, AttrValue)>,
) -> Vec<(&'static str, AttrValue)> {
    let mut attributes = vec![
        ("modelbox.graph.name", AttrValue::Str(graph_name.to_owned())),
        ("modelbox.run.mode", AttrValue::Str(mode.to_owned())),
        (
            "modelbox.run.input_count",
            AttrValue::U64(input_count as u64),
        ),
    ];
    attributes.extend(extra);
    attributes
}

fn now_unix_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// Maps the last measured offset of a run onto the export instant, so the
/// earlier offsets become earlier absolute timestamps.
fn anchor_for(window_end_offset_ns: u64) -> u64 {
    now_unix_nanos().saturating_sub(window_end_offset_ns)
}

fn unix_time(nanos: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(nanos)
}

fn otel_value(value: &AttrValue) -> opentelemetry::Value {
    match value {
        AttrValue::Str(text) => opentelemetry::Value::String(text.clone().into()),
        AttrValue::U64(number) => {
            opentelemetry::Value::I64(i64::try_from(*number).unwrap_or(i64::MAX))
        }
        AttrValue::Bool(flag) => opentelemetry::Value::Bool(*flag),
    }
}

fn span_data(record: &SpanRecord) -> SpanData {
    SpanData {
        span_context: SpanContext::new(
            TraceId::from_bytes(record.trace_id.to_be_bytes()),
            SpanId::from_bytes(record.span_id.to_be_bytes()),
            TraceFlags::SAMPLED,
            false,
            TraceState::default(),
        ),
        parent_span_id: record
            .parent_span_id
            .map(|id| SpanId::from_bytes(id.to_be_bytes()))
            .unwrap_or(SpanId::INVALID),
        parent_span_is_remote: false,
        span_kind: SpanKind::Internal,
        name: record.name.into(),
        start_time: unix_time(record.start_unix_nanos),
        end_time: unix_time(record.end_unix_nanos),
        attributes: record
            .attributes
            .iter()
            .map(|(key, value)| KeyValue::new(key.clone(), otel_value(value)))
            .collect(),
        dropped_attributes_count: 0,
        events: Default::default(),
        links: Default::default(),
        status: Status::default(),
        instrumentation_scope: InstrumentationScope::default(),
    }
}
