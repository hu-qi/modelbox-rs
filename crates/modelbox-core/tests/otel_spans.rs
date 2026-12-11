#![cfg(feature = "otel")]
//! Issue #102：可选 OTel span 导出的语义与形状。
//!
//! 重点不是「能导出」，而是导出**不说假话**：节点 span 父子关系正确、属性里没有负载、
//! 且明确标注「节点时长不可相加」。

use std::collections::BTreeMap;

use modelbox_core::otel::{
    otlp_json, spans_from_trace, Exporter, MemoryExporter, OtlpJsonExporter, Span,
};
use modelbox_core::{GraphSpec, RunResult, Runtime, TraceEvent, TracedRun, Value};

fn trace() -> TracedRun {
    TracedRun {
        result: RunResult {
            outputs: BTreeMap::new(),
            input_count: 0,
        },
        events: vec![
            TraceEvent {
                node_id: "source".to_owned(),
                sequence: 0,
                process_started_ns: 100,
                process_duration_ns: 50,
                ok: true,
            },
            TraceEvent {
                node_id: "infer".to_owned(),
                sequence: 0,
                process_started_ns: 120,
                process_duration_ns: 200,
                ok: true,
            },
        ],
        dropped_events: 0,
    }
}

#[test]
fn root_span_covers_children_and_links_them() {
    let spans = spans_from_trace(&trace(), "unit");
    assert_eq!(spans.len(), 3, "one root + one span per event");

    let root = &spans[0];
    assert_eq!(root.name, "run");
    assert_eq!(root.parent_span_id, None);
    assert_eq!(root.start_offset_ns, 100, "root starts at earliest event");
    assert_eq!(root.end_offset_ns, 320, "root ends at latest event end");

    for child in &spans[1..] {
        assert_eq!(child.parent_span_id.as_deref(), Some(root.span_id.as_str()));
        assert_eq!(child.trace_id, root.trace_id);
        assert!(child.name.starts_with("node:"));
    }
}

#[test]
fn attributes_carry_measurements_but_no_payload() {
    let spans = spans_from_trace(&trace(), "unit");
    let infer = spans
        .iter()
        .find(|span| span.name == "node:infer")
        .expect("infer span");
    assert_eq!(infer.attributes.get("modelbox.node_id").unwrap(), "infer");
    assert_eq!(infer.attributes.get("modelbox.ok").unwrap(), "true");
    assert_eq!(
        infer
            .attributes
            .get("modelbox.process_duration_ns")
            .unwrap(),
        "200"
    );
    // 不得出现内容负载类键
    for key in infer.attributes.keys() {
        assert!(
            !key.contains("payload") && !key.contains("tensor") && !key.contains("text"),
            "span attributes must not carry payloads, found {key}"
        );
    }
    // 根 span 必须显式标注「节点时长不可相加」
    let root = &spans[0];
    assert!(root
        .attributes
        .get("modelbox.semantics")
        .unwrap()
        .contains("do not sum"));
}

#[test]
fn node_durations_overlap_so_they_exceed_the_root() {
    // 取一个真实的语义断言：两个节点时长之和（250ns）大于根 span 的跨度（220ns），
    // 证明「相加」会给出错误结论。
    let spans = spans_from_trace(&trace(), "unit");
    let sum: u64 = spans[1..].iter().map(|span| span.duration_ns()).sum();
    let root = spans[0].duration_ns();
    assert_eq!(sum, 250);
    assert_eq!(root, 220);
    assert!(
        sum > root,
        "summing overlapping node spans overstates the run"
    );
}

#[test]
fn otlp_json_shape_is_collector_friendly() {
    let spans = spans_from_trace(&trace(), "unit");
    let json = otlp_json(&spans, "modelbox-test");
    let resource_spans = &json["resourceSpans"][0];
    assert_eq!(
        resource_spans["resource"]["attributes"][0]["value"]["stringValue"],
        "modelbox-test"
    );
    let spans_json = &resource_spans["scopeSpans"][0]["spans"];
    assert_eq!(spans_json.as_array().unwrap().len(), 3);
    let trace_id = spans_json[0]["traceId"].as_str().unwrap();
    assert_eq!(trace_id.len(), 32, "traceId must be 32 hex chars");
    assert!(spans_json[1]["parentSpanId"].is_string());
    assert!(
        spans_json[0].get("parentSpanId").is_none(),
        "root has no parent"
    );
}

#[test]
fn exporters_receive_the_same_spans() {
    let spans = spans_from_trace(&trace(), "unit");

    let mut memory = MemoryExporter::default();
    memory.export(&spans).unwrap();
    assert_eq!(memory.spans(), spans.as_slice());

    let mut buffer: Vec<u8> = Vec::new();
    {
        let mut exporter = OtlpJsonExporter::new(&mut buffer, "modelbox-test");
        exporter.export(&spans).unwrap();
    }
    let parsed: serde_json::Value = serde_json::from_slice(&buffer).expect("valid JSON");
    assert_eq!(
        parsed["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn spans_from_a_real_trace_have_stable_ids_per_run() {
    let graph: GraphSpec = serde_json::from_str(
        r#"{
          "name": "otel_unit",
          "nodes": [{"id": "n0", "unit": "tensor.input"}, {"id": "out", "unit": "tensor.output"}],
          "edges": [{"from": "n0.out", "to": "out.in"}]
        }"#,
    )
    .unwrap();
    let runtime = Runtime::default();
    let tensor = modelbox_core::TensorF32::new(vec![1], vec![1.0]).expect("tensor");
    let traced = runtime
        .run_many_traced(&graph, vec![Value::TensorF32(tensor)])
        .expect("run");
    let spans = spans_from_trace(&traced, "otel_unit");
    assert!(spans.len() >= 2);
    let root = &spans[0];
    assert_eq!(root.name, "run");
    // 同一 trace 内所有 span 共享 trace_id，且每个 span_id 唯一
    let mut ids: Vec<&str> = spans.iter().map(|span| span.span_id.as_str()).collect();
    ids.sort_unstable();
    let before = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), before, "span ids must be unique");
}

#[test]
fn span_is_serialisable_without_payload_fields() {
    let span = Span {
        name: "x".to_owned(),
        trace_id: "a".repeat(32),
        span_id: "b".repeat(16),
        parent_span_id: None,
        start_offset_ns: 1,
        end_offset_ns: 2,
        attributes: BTreeMap::new(),
    };
    let json = serde_json::to_value(&span).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    // serde_json::Value 的对象键按字典序输出，这里断言的是「集合」而不是声明顺序
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        vec![
            "attributes",
            "end_offset_ns",
            "name",
            "parent_span_id",
            "span_id",
            "start_offset_ns",
            "trace_id"
        ]
    );
}
