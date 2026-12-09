use std::sync::Arc;
use std::time::{Duration, Instant};

use modelbox_core::{
    DataType, FlowError, FlowRegistry, FlowUnit, GraphSpec, PortDef, Runtime, Value,
};

const HELLO: &str = include_str!("../../../examples/hello.json");
const FANOUT: &str = include_str!("../../../examples/fanout.json");

const TEXT_INPUTS: [PortDef; 1] = [PortDef::new("in", DataType::Text)];
const TEXT_OUTPUTS: [PortDef; 1] = [PortDef::new("out", DataType::Text)];

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

struct FailingUnit;

impl FlowUnit for FailingUnit {
    fn name(&self) -> &'static str {
        "test.lifecycle_fail"
    }

    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_INPUTS
    }

    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUTPUTS
    }

    fn process(
        &self,
        _inputs: &[Value],
        _config: &serde_json::Value,
    ) -> modelbox_core::Result<Vec<Value>> {
        Err(FlowError::Execution(
            "deliberate downstream failure".to_owned(),
        ))
    }

    fn process_owned(
        &self,
        _inputs: Vec<Value>,
        _config: &serde_json::Value,
    ) -> modelbox_core::Result<Vec<Value>> {
        Err(FlowError::Execution(
            "deliberate downstream failure".to_owned(),
        ))
    }
}

struct PanickingUnit;

impl FlowUnit for PanickingUnit {
    fn name(&self) -> &'static str {
        "test.lifecycle_panic"
    }

    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_INPUTS
    }

    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUTPUTS
    }

    fn process(
        &self,
        _inputs: &[Value],
        _config: &serde_json::Value,
    ) -> modelbox_core::Result<Vec<Value>> {
        panic!("third-party FlowUnit panicked")
    }
}

fn registry_with(unit: Arc<dyn FlowUnit>) -> FlowRegistry {
    let mut registry = FlowRegistry::default();
    registry.register(unit).unwrap();
    registry
}

#[test]
fn pooled_runtime_reuses_workers_and_matches_default_outputs() {
    let spec = graph(HELLO);
    let runtime = Runtime::default().with_worker_pool(4);
    let plan = runtime.compile(&spec).unwrap();
    for round in 0..25 {
        let input = format!("round {round}");
        let result = runtime
            .run_plan(&plan, vec![Value::Text(input.clone())])
            .unwrap();
        assert_eq!(result.input_count, 1);
        assert_eq!(
            result.outputs["result.out"],
            vec![Value::Text(format!(
                "ModelBox Rust says: {}",
                input.to_uppercase()
            ))]
        );
    }
}

#[test]
fn undersized_pool_falls_back_to_scoped_workers_without_deadlock() {
    // Four nodes, one pool thread: the pool must transparently fall back to the
    // default scoped-thread path instead of starving on bounded channels.
    let runtime = Runtime::default().with_worker_pool(1);
    let inputs: Vec<_> = (0..200)
        .map(|index| Value::Text(index.to_string()))
        .collect();
    let result = runtime.run_many(&graph(HELLO), inputs).unwrap();
    assert_eq!(result.input_count, 200);
    assert_eq!(result.outputs["result.out"].len(), 200);
    assert_eq!(
        result.outputs["result.out"][0],
        Value::Text("ModelBox Rust says: 0".into())
    );
}

#[test]
fn bounded_backpressure_keeps_every_frame_in_order() {
    let runtime = Runtime::default().with_worker_pool(5);
    let frames = 500;
    let inputs: Vec<_> = (0..frames)
        .map(|index| Value::Text(index.to_string()))
        .collect();
    let result = runtime.run_many(&graph(FANOUT), inputs).unwrap();
    assert_eq!(result.input_count, frames);
    let expected: Vec<_> = (0..frames)
        .map(|index| Value::Text(format!("LEFT: {index}RIGHT: {index}")))
        .collect();
    assert_eq!(result.outputs["result.out"], expected);
}

#[test]
fn failing_downstream_does_not_deadlock_upstream() {
    let registry = registry_with(Arc::new(FailingUnit));
    let mut spec = graph(HELLO);
    spec.queue_capacity = 1;
    spec.nodes[1].unit = "test.lifecycle_fail".to_owned();
    let runtime = Runtime::new(registry).with_worker_pool(4);
    let inputs: Vec<_> = (0..500).map(|_| Value::Text("x".into())).collect();
    let started = Instant::now();
    let error = runtime.run_many(&spec, inputs).unwrap_err();
    assert!(
        error.to_string().contains("deliberate downstream failure"),
        "unexpected error: {error}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "downstream failure took too long"
    );
}

fn panic_case(runtime: Runtime) -> Runtime {
    let mut spec = graph(HELLO);
    spec.queue_capacity = 1;
    spec.nodes[1].unit = "test.lifecycle_panic".to_owned();
    let inputs: Vec<_> = (0..500).map(|_| Value::Text("x".into())).collect();
    let started = Instant::now();
    let error = runtime.run_many(&spec, inputs).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("worker thread panicked") || text.contains("disconnected unexpectedly"),
        "unexpected error: {text}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "panicking worker took too long"
    );
    runtime
}

#[test]
fn panicking_worker_is_reported_on_scoped_path() {
    let _ = panic_case(Runtime::new(registry_with(Arc::new(PanickingUnit))));
}

#[test]
fn panicking_worker_is_reported_on_pooled_path() {
    let runtime =
        panic_case(Runtime::new(registry_with(Arc::new(PanickingUnit))).with_worker_pool(4));
    // The pool thread that saw the panic must remain usable for the next run.
    let result = runtime
        .run(&graph(HELLO), Value::Text("still alive".into()))
        .unwrap();
    assert_eq!(
        result.outputs["result.out"],
        vec![Value::Text("ModelBox Rust says: STILL ALIVE".into())]
    );
}

#[test]
fn repeated_start_stop_does_not_deadlock() {
    let spec = graph(HELLO);
    let runtime = Runtime::default().with_worker_pool(4);
    for _ in 0..50 {
        let result = runtime.run(&spec, Value::Text("again".into())).unwrap();
        assert_eq!(
            result.outputs["result.out"],
            vec![Value::Text("ModelBox Rust says: AGAIN".into())]
        );
    }
}

#[test]
fn shortened_soak_keeps_exact_outputs_under_repeated_load() {
    let spec = graph(FANOUT);
    let runtime = Runtime::default().with_worker_pool(5);
    let plan = runtime.compile(&spec).unwrap();
    let rounds = 20;
    let frames = 200;
    let started = Instant::now();
    for _ in 0..rounds {
        let inputs: Vec<_> = (0..frames)
            .map(|index| Value::Text(index.to_string()))
            .collect();
        let result = runtime.run_plan(&plan, inputs).unwrap();
        assert_eq!(result.input_count, frames);
        let outputs = &result.outputs["result.out"];
        assert_eq!(outputs.len(), frames);
        for (index, value) in outputs.iter().enumerate() {
            assert_eq!(*value, Value::Text(format!("LEFT: {index}RIGHT: {index}")));
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "shortened soak took too long"
    );
}

/// Full soak for release/manual runs, not part of the normal CI test budget.
///
/// Run with:
/// `MODELBOX_SOAK_ROUNDS=200 MODELBOX_SOAK_FRAMES=1000 \
///  cargo test -p modelbox-core --release --test worker_lifecycle -- --ignored`
#[test]
#[ignore = "full soak; run explicitly with --ignored"]
fn full_soak_repeats_until_configured_rounds() {
    let rounds: usize = std::env::var("MODELBOX_SOAK_ROUNDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(200);
    let frames: usize = std::env::var("MODELBOX_SOAK_FRAMES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1000);
    let spec = graph(FANOUT);
    let runtime = Runtime::default().with_worker_pool(5);
    let plan = runtime.compile(&spec).unwrap();
    for _ in 0..rounds {
        let inputs: Vec<_> = (0..frames)
            .map(|index| Value::Text(index.to_string()))
            .collect();
        let result = runtime.run_plan(&plan, inputs).unwrap();
        assert_eq!(result.input_count, frames);
        assert_eq!(result.outputs["result.out"].len(), frames);
        assert_eq!(
            result.outputs["result.out"][frames - 1],
            Value::Text(format!("LEFT: {last}RIGHT: {last}", last = frames - 1))
        );
    }
}
