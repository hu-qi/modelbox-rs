#![cfg(feature = "otel")]

//! Contract tests for the feature-gated OTel mapping and export isolation.
//!
//! The mapping functions are the public seam: they convert the existing runtime
//! telemetry structures into span records. These tests assert span names,
//! attributes, parent/child links and timestamp ordering, and that a failing
//! exporter is counted instead of being propagated.

use modelbox_core::otel::{
    redacted_endpoint, spans_for_edges, spans_for_profiled, spans_for_traced, spans_for_transport,
    AttrValue, MemorySpanSink, OtlpSpanSink, SpanExporter, SpanRecord, SpanSink, SPAN_EDGE_CHANNEL,
    SPAN_EDGE_DELIVERY, SPAN_FRAME_PROCESS, SPAN_NODE_PROCESS, SPAN_NODE_TRANSPORT, SPAN_RUN,
};
use modelbox_core::{GraphSpec, Runtime, Value};

const HELLO: &str = include_str!("../../../examples/hello.json");
const FANOUT: &str = include_str!("../../../examples/fanout.json");
const TRACE_ID: u128 = 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10;

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

fn span<'a>(spans: &'a [SpanRecord], name: &str) -> Vec<&'a SpanRecord> {
    spans.iter().filter(|span| span.name == name).collect()
}

fn attr(span: &SpanRecord, name: &str) -> AttrValue {
    span.attribute(name)
        .unwrap_or_else(|| panic!("span {} must carry attribute {name}", span.name))
        .clone()
}

fn u64_attr(span: &SpanRecord, name: &str) -> u64 {
    match attr(span, name) {
        AttrValue::U64(value) => value,
        other => panic!("attribute {name} must be u64, got {other:?}"),
    }
}

#[test]
fn profiled_run_maps_to_run_and_node_spans() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_profiled(&graph(HELLO), vec![Value::Text("edge ai".into())])
        .unwrap();
    let spans = spans_for_profiled(&run, "hello", TRACE_ID);

    let roots = span(&spans, SPAN_RUN);
    assert_eq!(roots.len(), 1, "exactly one run span per export");
    let root = roots[0];
    assert_eq!(root.parent_span_id, None);
    assert_eq!(root.trace_id, TRACE_ID);
    assert_eq!(
        attr(root, "modelbox.graph.name"),
        AttrValue::Str("hello".into())
    );
    assert_eq!(
        attr(root, "modelbox.run.mode"),
        AttrValue::Str("profile".into())
    );
    assert_eq!(u64_attr(root, "modelbox.run.input_count"), 1);
    assert_eq!(
        u64_attr(root, "modelbox.run.node_count"),
        run.node_process.len() as u64
    );

    let nodes = span(&spans, SPAN_NODE_PROCESS);
    assert_eq!(nodes.len(), run.node_process.len());
    for (node_id, profile) in &run.node_process {
        let node_span = nodes
            .iter()
            .find(|span| attr(span, "modelbox.node.id") == AttrValue::Str(node_id.clone()))
            .unwrap_or_else(|| panic!("missing node span for {node_id}"));
        assert_eq!(node_span.parent_span_id, Some(root.span_id));
        assert_eq!(
            u64_attr(node_span, "modelbox.node.calls"),
            profile.calls as u64
        );
        assert_eq!(
            u64_attr(node_span, "modelbox.node.process_ns"),
            profile.process_ns
        );
        assert_eq!(
            node_span.duration_ns(),
            profile.process_ns,
            "profile span duration is the recorded aggregate, not a wall-clock interval"
        );
    }

    for span in &spans {
        assert_eq!(span.trace_id, TRACE_ID);
        assert_ne!(span.span_id, 0, "span ids must be valid");
        assert!(span.end_unix_nanos >= span.start_unix_nanos);
    }
}

#[test]
fn traced_run_nests_node_spans_under_frame_spans() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_traced(
            &graph(HELLO),
            vec![Value::Text("a".into()), Value::Text("b".into())],
        )
        .unwrap();
    let spans = spans_for_traced(&run, "hello", TRACE_ID);
    let root = span(&spans, SPAN_RUN)[0];

    let frames = span(&spans, SPAN_FRAME_PROCESS);
    assert_eq!(frames.len(), 2, "one frame span per input sequence");
    let sequence_of = |frame: &SpanRecord| match attr(frame, "modelbox.frame.sequence") {
        AttrValue::U64(value) => value,
        other => panic!("frame sequence must be u64, got {other:?}"),
    };
    let mut sequences: Vec<u64> = frames.iter().map(|frame| sequence_of(frame)).collect();
    sequences.sort_unstable();
    assert_eq!(sequences, vec![0, 1]);
    for frame in &frames {
        assert_eq!(frame.parent_span_id, Some(root.span_id));
    }

    let nodes = span(&spans, SPAN_NODE_PROCESS);
    assert_eq!(nodes.len(), run.events.len());
    for event in &run.events {
        let node_span = nodes
            .iter()
            .find(|span| {
                attr(span, "modelbox.node.id") == AttrValue::Str(event.node_id.clone())
                    && u64_attr(span, "modelbox.frame.sequence") == event.sequence as u64
            })
            .unwrap_or_else(|| panic!("missing span for {}.{}", event.node_id, event.sequence));
        let frame = frames
            .iter()
            .find(|frame| sequence_of(frame) == event.sequence as u64)
            .unwrap();
        assert_eq!(node_span.parent_span_id, Some(frame.span_id));
        assert_eq!(node_span.duration_ns(), event.process_duration_ns);
        assert_eq!(
            attr(node_span, "modelbox.process.ok"),
            AttrValue::Bool(event.ok)
        );
        assert!(
            node_span.start_unix_nanos >= frame.start_unix_nanos
                && node_span.end_unix_nanos <= frame.end_unix_nanos,
            "node span must sit inside its frame envelope"
        );
    }

    assert_eq!(
        u64_attr(root, "modelbox.run.dropped_events"),
        run.dropped_events as u64
    );
}

#[test]
fn transport_run_maps_channel_api_wall_times() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_transport_profiled(&graph(HELLO), vec![Value::Text("x".into())])
        .unwrap();
    let spans = spans_for_transport(&run, "hello", TRACE_ID);
    let root = span(&spans, SPAN_RUN)[0];
    assert_eq!(
        attr(root, "modelbox.run.mode"),
        AttrValue::Str("transport".into())
    );

    let nodes = span(&spans, SPAN_NODE_TRANSPORT);
    assert_eq!(nodes.len(), run.node_transport.len());
    for (node_id, profile) in &run.node_transport {
        let node_span = nodes
            .iter()
            .find(|span| attr(span, "modelbox.node.id") == AttrValue::Str(node_id.clone()))
            .unwrap();
        assert_eq!(node_span.parent_span_id, Some(root.span_id));
        assert_eq!(
            u64_attr(node_span, "modelbox.transport.receive_operations"),
            profile.receive_operations as u64
        );
        assert_eq!(
            u64_attr(node_span, "modelbox.transport.receive_wall_ns"),
            profile.receive_wall_ns
        );
        assert_eq!(
            u64_attr(node_span, "modelbox.transport.send_operations"),
            profile.send_operations as u64
        );
        assert_eq!(
            u64_attr(node_span, "modelbox.transport.send_wall_ns"),
            profile.send_wall_ns
        );
        assert_eq!(
            u64_attr(node_span, "modelbox.transport.send_timeouts"),
            profile.send_timeouts as u64
        );
        assert_eq!(
            node_span.duration_ns(),
            profile.send_wall_ns.saturating_add(profile.receive_wall_ns)
        );
    }
}

#[test]
fn edge_run_nests_deliveries_under_edge_channels() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_edge_traced(&graph(FANOUT), vec![Value::Text("y".into())])
        .unwrap();
    let spans = spans_for_edges(&run, "fanout_and_fanin", TRACE_ID);
    let root = span(&spans, SPAN_RUN)[0];
    assert_eq!(
        attr(root, "modelbox.run.mode"),
        AttrValue::Str("edges".into())
    );
    assert_eq!(
        u64_attr(root, "modelbox.run.edge_count"),
        run.edges.len() as u64
    );
    assert_eq!(
        u64_attr(root, "modelbox.run.delivery_count"),
        run.deliveries.len() as u64
    );
    assert_eq!(
        u64_attr(root, "modelbox.run.dropped_deliveries"),
        run.dropped_deliveries as u64
    );

    let channels = span(&spans, SPAN_EDGE_CHANNEL);
    assert_eq!(channels.len(), run.edges.len());
    for edge in &run.edges {
        let channel = channels
            .iter()
            .find(|span| {
                attr(span, "modelbox.edge.from") == AttrValue::Str(edge.from.clone())
                    && attr(span, "modelbox.edge.to") == AttrValue::Str(edge.to.clone())
            })
            .unwrap_or_else(|| panic!("missing channel span for {} -> {}", edge.from, edge.to));
        assert_eq!(channel.parent_span_id, Some(root.span_id));
        assert_eq!(
            u64_attr(channel, "modelbox.edge.send_operations"),
            edge.send_operations as u64
        );
        assert_eq!(
            u64_attr(channel, "modelbox.edge.delivered_frames"),
            edge.delivered_frames as u64
        );
    }

    let deliveries = span(&spans, SPAN_EDGE_DELIVERY);
    assert_eq!(deliveries.len(), run.deliveries.len());
    for delivery in &run.deliveries {
        let channel = channels
            .iter()
            .find(|span| {
                attr(span, "modelbox.edge.from") == AttrValue::Str(delivery.from.clone())
                    && attr(span, "modelbox.edge.to") == AttrValue::Str(delivery.to.clone())
            })
            .unwrap();
        let delivery_span = deliveries
            .iter()
            .find(|span| {
                attr(span, "modelbox.edge.from") == AttrValue::Str(delivery.from.clone())
                    && attr(span, "modelbox.edge.to") == AttrValue::Str(delivery.to.clone())
                    && u64_attr(span, "modelbox.frame.sequence") == delivery.sequence as u64
            })
            .unwrap();
        assert_eq!(delivery_span.parent_span_id, Some(channel.span_id));
        assert_eq!(delivery_span.duration_ns(), delivery.attempt_to_receive_ns);
        assert_eq!(
            u64_attr(delivery_span, "modelbox.edge.attempt_to_receive_ns"),
            delivery.attempt_to_receive_ns
        );
    }
}

#[test]
fn mapping_is_deterministic_for_the_same_run() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_traced(&graph(HELLO), vec![Value::Text("z".into())])
        .unwrap();
    let first = spans_for_traced(&run, "hello", TRACE_ID);
    let second = spans_for_traced(&run, "hello", TRACE_ID);
    assert_eq!(first.len(), second.len());
    for (left, right) in first.iter().zip(second.iter()) {
        assert_eq!(left.span_id, right.span_id);
        assert_eq!(left.parent_span_id, right.parent_span_id);
        assert_eq!(left.name, right.name);
        assert_eq!(left.attributes, right.attributes);
    }
}

#[test]
fn memory_sink_collects_spans_and_exporter_counts_success() {
    let runtime = Runtime::default();
    let run = runtime
        .run_many_profiled(&graph(HELLO), vec![Value::Text("m".into())])
        .unwrap();
    let spans = spans_for_profiled(&run, "hello", TRACE_ID);

    let mut exporter = SpanExporter::new(MemorySpanSink::default());
    let stats = exporter.export(&spans);
    assert_eq!(stats.exported_spans, spans.len());
    assert_eq!(stats.failed_exports, 0);
    assert_eq!(exporter.sink().span_count(), spans.len());
}

#[test]
fn failing_sink_is_counted_but_never_fatal() {
    #[derive(Debug)]
    struct FailingSink;
    impl SpanSink for FailingSink {
        fn export(&self, _spans: &[SpanRecord]) -> Result<(), String> {
            Err("collector unavailable".to_owned())
        }
    }

    let runtime = Runtime::default();
    let run = runtime
        .run_many_profiled(&graph(HELLO), vec![Value::Text("f".into())])
        .unwrap();
    let spans = spans_for_profiled(&run, "hello", TRACE_ID);

    let mut exporter = SpanExporter::new(FailingSink);
    let stats = exporter.export(&spans);
    assert_eq!(stats.exported_spans, 0);
    assert_eq!(stats.failed_exports, 1);
    assert_eq!(exporter.stats().failed_exports, 1);
}

#[test]
fn unreachable_otlp_endpoint_reports_an_error_instead_of_panicking() {
    let sink = OtlpSpanSink::new("http://127.0.0.1:1", std::time::Duration::from_millis(200))
        .expect("building an exporter for an unreachable endpoint must not fail");
    let run = Runtime::default()
        .run_many_profiled(&graph(HELLO), vec![Value::Text("u".into())])
        .unwrap();
    let spans = spans_for_profiled(&run, "hello", TRACE_ID);

    let mut exporter = SpanExporter::new(sink);
    let stats = exporter.export(&spans);
    assert_eq!(stats.exported_spans, 0);
    assert_eq!(stats.failed_exports, 1);
}

#[test]
fn malformed_endpoint_is_rejected_at_construction() {
    assert!(OtlpSpanSink::new("::not-a-url::", std::time::Duration::from_millis(100)).is_err());
}

#[test]
fn endpoint_credentials_are_redacted_in_diagnostics() {
    assert_eq!(
        redacted_endpoint("http://user:secret@localhost:4318"),
        "http://<redacted>@localhost:4318"
    );
    assert_eq!(
        redacted_endpoint("http://localhost:4318"),
        "http://localhost:4318"
    );
    assert_eq!(redacted_endpoint("not-a-url"), "not-a-url");
}
