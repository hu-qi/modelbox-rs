use std::env;
use std::fs;
use std::path::Path;

use modelbox_core::{FlowError, GraphSpec, Runtime, Value};

#[cfg(feature = "onnx")]
mod bench;
#[cfg(feature = "onnx")]
mod bench_compare;
#[cfg(feature = "onnx")]
mod bench_yolo;
#[cfg(feature = "onnx")]
mod bench_yolo_compare;
#[cfg(feature = "onnx")]
mod bench_yolo_transport;
mod detection_map;
mod edge_sim;
#[cfg(feature = "mem-profile")]
mod memory_profile;
#[cfg(feature = "onnx")]
mod mnist_eval;
#[cfg(feature = "onnx")]
mod mnist_idx;
#[cfg(feature = "onnx")]
mod mnist_png;
mod otel_bridge;
#[cfg(feature = "onnx")]
mod yolo_infer;
mod yolo_post;
#[cfg(feature = "onnx")]
mod yolo_trace;

const DEMO: &str = include_str!("../../../examples/hello.json");
#[cfg(feature = "onnx")]
const ONNX_GRAPH: &str = include_str!("../../../examples/relu.json");

fn usage() -> &'static str {
    "Usage:
  modelbox demo [TEXT ...]
  modelbox catalog --json
  modelbox validate <graph.json>
  modelbox edge-sim
  modelbox compatibility --json
  modelbox run <graph.json> <TEXT>
  modelbox run-value <graph.json> <typed-value.json>
  modelbox run-profile <graph.json> <TEXT> [--otel [--otel-endpoint <URL>]]
  modelbox run-trace <graph.json> <TEXT> [--otel [--otel-endpoint <URL>]]
  modelbox run-transport <graph.json> <TEXT> [--otel [--otel-endpoint <URL>]]
  modelbox run-edges <graph.json> <TEXT> [--otel [--otel-endpoint <URL>]]
  modelbox run-memory <graph.json> <TEXT ...>   (requires --features mem-profile)
  modelbox run-batch <graph.json> <TEXT ...>
  modelbox infer <model.onnx> <tensor.json>   (requires --features onnx)
  modelbox infer-mnist-png <model.onnx> <28x28-grayscale.png>   (requires --features onnx)
  modelbox eval-mnist-csv <model.onnx> <labeled-test.csv> [min_correct]   (requires --features onnx)
  modelbox eval-mnist-idx <model.onnx> <images.idx3-ubyte> <labels.idx1-ubyte> [min_correct]   (requires --features onnx)
  modelbox postprocess-yolo <tensor.json|infer-output.json> <model_width> <model_height> [confidence] [iou] [max_detections]
  modelbox eval-detection-map <labeled-detections.json> [min_map50]
  modelbox detect-yolov8 <yolov8n.onnx> <image.jpg|png> [confidence] [iou] [--trace-dir DIR]   (requires --features onnx)
  modelbox bench <model.onnx> <tensor.json> [iterations] [warmup]   (requires --features onnx)
  modelbox bench-batch <model.onnx> <tensor.json> [items] [warmup]   (requires --features onnx)
  modelbox bench-overhead <tensor.json> [items] [warmup]   (requires --features onnx)
  modelbox bench-compare <model.onnx> <tensor.json> [items] [rounds] [warmup]   (requires --features onnx)
  modelbox bench-detect-yolov8 <yolov8n.onnx> <image.jpg|png> [iterations] [warmup]   (requires --features onnx)
  modelbox bench-compare-yolov8 <yolov8n.onnx> <image.jpg|png> [rounds] [warmup]   (requires --features onnx)
  modelbox bench-transport-yolov8 <image.jpg|png> [rounds] [warmup]   (requires --features onnx)

OpenTelemetry span export is opt-in: --otel needs a binary built with --features otel
(OTLP/HTTP endpoint defaults to $OTEL_EXPORTER_OTLP_ENDPOINT or http://localhost:4318).

Text examples use core.input; ONNX inference is an opt-in feature.
Graph JSON is the native v0.1 CLI format; Studio supports a strict legacy DOT/TOML CPU-text import subset via the local bridge."
}

fn main() {
    if let Err(error) = execute() {
        eprintln!("modelbox: {error}");
        eprintln!(
            "MODELBOX_ERROR_JSON:{}",
            serde_json::json!({"message": error.to_string(), "node_id": error.node_id()})
        );
        std::process::exit(1);
    }
}

fn parse_graph(contents: &str) -> Result<GraphSpec, FlowError> {
    Ok(serde_json::from_str(contents)?)
}

fn read_graph(path: &str) -> Result<GraphSpec, FlowError> {
    parse_graph(&fs::read_to_string(Path::new(path))?)
}

fn execute() -> Result<(), FlowError> {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_default();
    if command == "--help" || command == "-h" || command == "help" {
        println!("{}", usage());
        return Ok(());
    }
    let runtime = Runtime::default();
    match command.as_str() {
        "edge-sim" => edge_sim::run()?,
        "postprocess-yolo" => yolo_post::run(args.collect())?,
        "eval-detection-map" => detection_map::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "detect-yolov8" => yolo_infer::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-detect-yolov8" => bench_yolo::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-compare-yolov8" => bench_yolo_compare::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-transport-yolov8" => bench_yolo_transport::run(args.collect())?,
        "demo" => {
            let graph = parse_graph(DEMO)?;
            let inputs: Vec<_> = args.map(Value::Text).collect();
            let inputs = if inputs.is_empty() {
                vec![Value::Text("hello modelbox".to_owned())]
            } else {
                inputs
            };
            let result = runtime.run_many(&graph, inputs)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        #[cfg(feature = "onnx")]
        "bench" => bench::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-batch" => bench::run_batch(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-overhead" => bench::run_overhead(args.collect())?,
        #[cfg(feature = "onnx")]
        "bench-compare" => bench_compare::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "infer-mnist-png" => mnist_png::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "eval-mnist-csv" => mnist_eval::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "eval-mnist-idx" => mnist_idx::run(args.collect())?,
        #[cfg(feature = "onnx")]
        "infer" => {
            use std::sync::Arc;

            use modelbox_core::{OnnxCpuFlowUnit, TensorF32};

            let model_path = args
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            let tensor_path = args
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            if args.next().is_some() {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let tensor: TensorF32 = serde_json::from_str(&fs::read_to_string(tensor_path)?)?;
            let graph = parse_graph(ONNX_GRAPH)?;
            let mut inference_runtime = Runtime::default();
            inference_runtime
                .registry_mut()
                .register(Arc::new(OnnxCpuFlowUnit::load(model_path)?))?;
            let result = inference_runtime.run(&graph, Value::TensorF32(tensor))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        "catalog" => {
            if args.next().as_deref() != Some("--json") || args.next().is_some() {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let catalog = modelbox_core::FlowRegistry::default().descriptors();
            println!("{}", serde_json::to_string_pretty(&catalog)?);
        }
        "compatibility" => {
            if args.next().as_deref() != Some("--json") || args.next().is_some() {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let manifest = modelbox_core::compatibility_manifest();
            println!("{}", serde_json::to_string_pretty(&manifest)?);
        }
        "validate" => {
            let path = args
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            if args.next().is_some() {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let graph = read_graph(&path)?;
            let plan = runtime.compile(&graph)?;
            println!(
                "valid graph: {} ({} nodes, {} edges, terminal outputs: {:?})",
                graph.name,
                plan.node_count(),
                plan.edge_count(),
                plan.terminal_names()
            );
        }
        "run-value" => {
            let graph_path = args
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            let value_path = args
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            if args.next().is_some() {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let graph = read_graph(&graph_path)?;
            // Value::CpuBuffer validates its size and typed metadata on decode.
            // Cap serialized JSON too, before attempting to allocate a huge file.
            if fs::metadata(&value_path)?.len() > 64 * 1024 * 1024 {
                return Err(FlowError::Execution(
                    "typed value JSON exceeds 64 MiB".to_owned(),
                ));
            }
            let value: Value = serde_json::from_str(&fs::read_to_string(&value_path)?)?;
            let result = runtime.run(&graph, value)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        "run" | "run-batch" | "run-profile" | "run-trace" | "run-transport" | "run-edges" => {
            let (otel, positional) = otel_bridge::OtelArgs::parse(args.collect())?;
            if otel.enabled && !otel_bridge::is_telemetry_command(&command) {
                return Err(FlowError::Execution(format!(
                    "--otel is only supported by {} (see docs/otel-mapping.md)",
                    otel_bridge::TELEMETRY_COMMANDS
                )));
            }
            let mut positional = positional.into_iter();
            let path = positional
                .next()
                .ok_or_else(|| FlowError::Execution(usage().to_owned()))?;
            let inputs: Vec<_> = positional.map(Value::Text).collect();
            if otel_bridge::is_telemetry_command(&command) && inputs.len() != 1 {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            if command == "run" && inputs.len() != 1 {
                return Err(FlowError::Execution(usage().to_owned()));
            }
            let graph = read_graph(&path)?;
            // Span export happens after the result is printed, so the JSON on
            // stdout never depends on a reachable collector.
            if command == "run-profile" {
                let result = runtime.run_many_profiled(&graph, inputs)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
                otel_bridge::export_profiled(&otel, &graph.name, &result);
            } else if command == "run-trace" {
                let result = runtime.run_many_traced(&graph, inputs)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
                otel_bridge::export_traced(&otel, &graph.name, &result);
            } else if command == "run-transport" {
                let result = runtime.run_many_transport_profiled(&graph, inputs)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
                otel_bridge::export_transport(&otel, &graph.name, &result);
            } else if command == "run-edges" {
                let result = runtime.run_many_edge_traced(&graph, inputs)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
                otel_bridge::export_edges(&otel, &graph.name, &result);
            } else {
                let result = runtime.run_many(&graph, inputs)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
            }
        }
        #[cfg(feature = "mem-profile")]
        "run-memory" => memory_profile::run(args.collect())?,
        _ => return Err(FlowError::Execution(usage().to_owned())),
    }
    Ok(())
}
