//! Equivalence and lifecycle tests for the opt-in pooled worker path.
//!
//! The default `run` / `run_plan` path stays the scoped thread pipeline. These
//! tests pin the contract of `Runtime::run_plan_pooled` / `run_many_pooled`:
//! identical outputs, node-scoped errors, panic wrapping, bounded-channel
//! backpressure, finite convergence after a failure, transparent fallback when
//! the pool is smaller than the graph, and thread reclamation on drop.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use modelbox_core::{
    worker_pool_live_threads, CpuBuffer, DataType, FlowError, FlowRegistry, FlowUnit, GraphSpec,
    PortDef, Result, Runtime, Value,
};
use serde_json::Value as JsonValue;

const HELLO: &str = include_str!("../../../examples/hello.json");
const FANOUT: &str = include_str!("../../../examples/fanout.json");
const CPU_BUFFER_FANOUT: &str = include_str!("../../../examples/cpu_buffer_fanout.json");

const TEXT_IN: [PortDef; 1] = [PortDef::new("in", DataType::Text)];
const TEXT_OUT: [PortDef; 1] = [PortDef::new("out", DataType::Text)];

// Pooled tests share one process-wide live-thread counter, so they must not
// create pools concurrently when asserting teardown.
static POOL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn pool_guard() -> std::sync::MutexGuard<'static, ()> {
    POOL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

fn text_frames(count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| Value::Text(format!("frame-{index}")))
        .collect()
}

fn cpu_buffers(count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| {
            CpuBuffer::new(vec![0, index as u8, 255], Default::default())
                .map(Value::CpuBuffer)
                .expect("valid cpu buffer")
        })
        .collect()
}

fn within<T: Send + 'static>(limit: Duration, run: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = tx.send(run());
    });
    match rx.recv_timeout(limit) {
        Ok(value) => {
            let _ = handle.join();
            value
        }
        Err(_) => panic!("operation did not converge within {limit:?}"),
    }
}

struct FailingUnit;

impl FlowUnit for FailingUnit {
    fn name(&self) -> &'static str {
        "test.fail"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, _inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        Err(FlowError::Execution("deliberate failure".to_owned()))
    }
}

struct PanicUnit;

impl FlowUnit for PanicUnit {
    fn name(&self) -> &'static str {
        "test.panic"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, _inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        panic!("deliberate panic");
    }
}

/// Blocks inside `process` (not preemptible) but returns after a bounded sleep,
/// modelling a third-party unit that only converges cooperatively.
struct SlowUnit;

impl FlowUnit for SlowUnit {
    fn name(&self) -> &'static str {
        "test.slow"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        std::thread::sleep(Duration::from_millis(200));
        Ok(inputs.to_vec())
    }
}

fn runtime_with_unit(unit: Arc<dyn FlowUnit>, capacity: usize) -> Runtime {
    let mut runtime = Runtime::with_worker_pool(capacity);
    runtime
        .registry_mut()
        .register(unit)
        .expect("register test unit");
    runtime
}

fn replace_node_unit(spec: &mut GraphSpec, index: usize, unit: &str) {
    spec.nodes[index].unit = unit.to_owned();
    spec.nodes[index].config = JsonValue::Null;
}

#[test]
fn pooled_run_many_matches_default_on_hello_fanout_and_multi_frame_batches() {
    let _guard = pool_guard();
    let runtime = Runtime::with_worker_pool(16);

    for json in [HELLO, FANOUT] {
        let spec = graph(json);
        for inputs in [text_frames(1), text_frames(64)] {
            // `run_many` keeps the default scoped path even on a pooled runtime.
            let threaded = runtime.run_many(&spec, inputs.clone()).unwrap();
            let pooled = runtime.run_many_pooled(&spec, inputs).unwrap();
            assert_eq!(pooled.input_count, threaded.input_count);
            assert_eq!(pooled.outputs, threaded.outputs, "graph {json}");
        }
    }
}

#[test]
fn pooled_matches_default_on_cpu_buffer_fanout_single_reader_ownership() {
    let _guard = pool_guard();
    let runtime = Runtime::with_worker_pool(8);
    let spec = graph(CPU_BUFFER_FANOUT);

    let inputs = cpu_buffers(8);
    let threaded = runtime.run_many(&spec, inputs.clone()).unwrap();
    let pooled = runtime.run_many_pooled(&spec, inputs).unwrap();
    assert_eq!(pooled.input_count, threaded.input_count);
    assert_eq!(pooled.outputs, threaded.outputs);
}

#[test]
fn pooled_capacity_equal_to_node_count_uses_pool_and_matches_default() {
    let _guard = pool_guard();
    let spec = graph(HELLO);
    let capacity = spec.nodes.len();
    let runtime = Runtime::with_worker_pool(capacity);
    assert_eq!(runtime.worker_pool_capacity(), Some(capacity));

    let plan = runtime.compile(&spec).unwrap();
    assert_eq!(plan.node_count(), capacity);
    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("edge ai".into())])
        .unwrap();
    let pooled = runtime
        .run_plan_pooled(&plan, vec![Value::Text("edge ai".into())])
        .unwrap();
    assert_eq!(pooled.input_count, threaded.input_count);
    assert_eq!(pooled.outputs, threaded.outputs);
}

#[test]
fn pooled_capacity_one_transparently_falls_back_without_deadlock() {
    let _guard = pool_guard();
    let spec = graph(FANOUT);
    let runtime = Runtime::with_worker_pool(1);
    assert_eq!(runtime.worker_pool_capacity(), Some(1));

    let plan = runtime.compile(&spec).unwrap();
    assert!(plan.node_count() > 1);
    let inputs = text_frames(16);
    let threaded = runtime.run_plan(&plan, inputs.clone()).unwrap();
    let pooled = within(Duration::from_secs(10), move || {
        runtime.run_plan_pooled(&plan, inputs)
    })
    .unwrap();
    assert_eq!(pooled.input_count, threaded.input_count);
    assert_eq!(pooled.outputs, threaded.outputs);
}

#[test]
fn pooled_matches_default_error_node_id_and_message() {
    let _guard = pool_guard();
    let mut spec = graph(HELLO);
    replace_node_unit(&mut spec, 1, "test.fail");
    let runtime = runtime_with_unit(Arc::new(FailingUnit), 8);
    let plan = runtime.compile(&spec).unwrap();

    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    let pooled = runtime
        .run_plan_pooled(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    assert_eq!(pooled.node_id(), threaded.node_id());
    assert_eq!(pooled.to_string(), threaded.to_string());
    assert!(pooled.to_string().contains("deliberate failure"));
}

#[test]
fn pooled_wraps_node_panic_as_flow_error_like_default_path() {
    let _guard = pool_guard();
    let mut spec = graph(HELLO);
    replace_node_unit(&mut spec, 1, "test.panic");
    let runtime = runtime_with_unit(Arc::new(PanicUnit), 8);
    let plan = runtime.compile(&spec).unwrap();

    let threaded = runtime
        .run_plan(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    let pooled = runtime
        .run_plan_pooled(&plan, vec![Value::Text("x".into())])
        .unwrap_err();
    assert_eq!(pooled.node_id(), None);
    assert_eq!(pooled.node_id(), threaded.node_id());
    assert_eq!(pooled.to_string(), threaded.to_string());
}

const FAIL_WITH_BLOCKING_SIBLING: &str = r#"{
  "name": "failure_with_blocking_sibling",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "core.input"},
    {"id": "fail", "unit": "test.fail"},
    {"id": "slow", "unit": "test.slow"},
    {"id": "failed_out", "unit": "core.output"},
    {"id": "slow_out", "unit": "core.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "fail.in"},
    {"from": "source.out", "to": "slow.in"},
    {"from": "fail.out", "to": "failed_out.in"},
    {"from": "slow.out", "to": "slow_out.in"}
  ]
}"#;

#[test]
fn pooled_failure_converges_in_finite_time_with_a_blocking_sibling() {
    let _guard = pool_guard();
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(FailingUnit)).unwrap();
    registry.register(Arc::new(SlowUnit)).unwrap();
    let mut runtime = Runtime::with_worker_pool(8);
    *runtime.registry_mut() = registry;

    let spec = graph(FAIL_WITH_BLOCKING_SIBLING);
    let plan = runtime.compile(&spec).unwrap();
    let inputs = text_frames(3);
    let (error, elapsed) = within(Duration::from_secs(5), move || {
        let started = std::time::Instant::now();
        let error = runtime.run_plan_pooled(&plan, inputs).unwrap_err();
        (error, started.elapsed())
    });
    assert_eq!(error.node_id(), Some("fail"));
    assert!(error.to_string().contains("deliberate failure"));
    // The sibling blocks for 200 ms inside process(); cooperative convergence
    // must still finish well inside the 5 s bound.
    assert!(
        elapsed < Duration::from_secs(5),
        "convergence took {elapsed:?}"
    );
}

#[test]
fn pooled_matches_default_under_bounded_backpressure_queue_capacity_one() {
    let _guard = pool_guard();
    let spec = graph(FANOUT);
    assert_eq!(spec.queue_capacity, 1);
    let runtime = Runtime::with_worker_pool(8);
    let plan = runtime.compile(&spec).unwrap();
    let inputs = text_frames(200);

    let threaded = runtime.run_plan(&plan, inputs.clone()).unwrap();
    let pooled = within(Duration::from_secs(10), move || {
        runtime.run_plan_pooled(&plan, inputs)
    })
    .unwrap();
    assert_eq!(pooled.input_count, threaded.input_count);
    assert_eq!(pooled.outputs, threaded.outputs);
}

#[test]
fn default_runtime_has_no_pool_and_spawns_no_pool_threads() {
    let _guard = pool_guard();
    let runtime = Runtime::default();
    assert_eq!(runtime.worker_pool_capacity(), None);
    let before = worker_pool_live_threads();
    let result = runtime
        .run_many(&graph(FANOUT), vec![Value::Text("default".into())])
        .unwrap();
    assert_eq!(result.input_count, 1);
    assert_eq!(worker_pool_live_threads(), before);
}

#[test]
fn pool_drop_reclaims_threads_across_repeated_start_stop_cycles() {
    let _guard = pool_guard();
    let before = worker_pool_live_threads();
    let spec = graph(FANOUT);

    for cycle in 0..32 {
        let runtime = Runtime::with_worker_pool(4);
        assert_eq!(
            worker_pool_live_threads(),
            before + 4,
            "cycle {cycle}: pool threads not fully started"
        );
        let result = runtime
            .run_many_pooled(&spec, vec![Value::Text(format!("cycle-{cycle}"))])
            .expect("pooled run");
        assert_eq!(result.input_count, 1);
        drop(runtime);
        assert_eq!(
            worker_pool_live_threads(),
            before,
            "cycle {cycle}: pool threads survived Runtime drop"
        );
    }
}
