use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value as JsonValue;

use modelbox_core::{
    DataType, EdgeSpec, FlowError, FlowRegistry, FlowUnit, FrameId, GraphSpec, NodeSpec, PortDef,
    Result, Runtime, StreamFrame, StreamOptions, Value,
};

const HELLO: &str = include_str!("../../../examples/hello.json");
const FANOUT: &str = include_str!("../../../examples/fanout.json");

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

fn text_values(frames: &[StreamFrame]) -> Vec<Value> {
    frames.iter().map(|frame| frame.value.clone()).collect()
}

#[derive(Default)]
struct GateState {
    entered: usize,
    released: bool,
}

/// Test gate that keeps a FlowUnit inside `process` until the test releases it.
/// Using a condition variable instead of sleeping keeps the backpressure tests
/// deterministic.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    signal: Condvar,
}

impl Gate {
    fn enter(&self) {
        let mut state = self.state.lock().expect("gate mutex poisoned");
        state.entered += 1;
        self.signal.notify_all();
    }

    fn wait_entered(&self, timeout: Duration) {
        let mut state = self.state.lock().expect("gate mutex poisoned");
        let started = Instant::now();
        while state.entered == 0 {
            assert!(
                started.elapsed() < timeout,
                "gate unit did not start within {timeout:?}"
            );
            let (guard, _) = self
                .signal
                .wait_timeout(state, Duration::from_millis(10))
                .expect("gate mutex poisoned");
            state = guard;
        }
    }

    fn wait(&self) {
        let mut state = self.state.lock().expect("gate mutex poisoned");
        while !state.released {
            state = self.signal.wait(state).expect("gate mutex poisoned");
        }
    }

    fn release(&self) {
        let mut state = self.state.lock().expect("gate mutex poisoned");
        state.released = true;
        self.signal.notify_all();
    }
}

const TEXT_INPUTS: [PortDef; 1] = [PortDef::new("in", DataType::Text)];
const TEXT_OUTPUTS: [PortDef; 1] = [PortDef::new("out", DataType::Text)];

struct GateUnit {
    gate: Arc<Gate>,
}

impl FlowUnit for GateUnit {
    fn name(&self) -> &'static str {
        "test.gate"
    }

    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_INPUTS
    }

    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUTPUTS
    }

    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        self.gate.enter();
        self.gate.wait();
        Ok(vec![inputs[0].clone()])
    }
}

struct FailingUnit;

impl FlowUnit for FailingUnit {
    fn name(&self) -> &'static str {
        "test.fail"
    }

    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_INPUTS
    }

    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUTPUTS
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
        &TEXT_INPUTS
    }

    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUTPUTS
    }

    fn process(&self, _inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        panic!("deliberate panic in process")
    }
}

fn expect_frame(result: Result<Option<StreamFrame>>) -> StreamFrame {
    match result {
        Ok(Some(frame)) => frame,
        Ok(None) => panic!("stream ended before the expected frame arrived"),
        Err(error) => panic!("stream frame failed: {error}"),
    }
}

#[test]
fn continuous_ingest_delivers_frames_end_to_end() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 64))
        .unwrap();
    assert_eq!(session.terminal_ports(), vec!["result.out".to_owned()]);

    let ids: Vec<FrameId> = (0..25)
        .map(|index| {
            session
                .ingest(Value::Text(format!("item {index}")))
                .unwrap()
        })
        .collect();
    assert_eq!(ids.first().map(|id| id.value()), Some(1));
    assert!(ids
        .windows(2)
        .all(|pair| pair[1].value() == pair[0].value() + 1));
    assert_eq!(session.frames_ingested(), 25);

    let summary = session.finish().unwrap();
    assert_eq!(summary.frames_ingested, 25);
    assert_eq!(summary.frames_received, 25);
    assert!(!summary.cancelled);
    assert_eq!(summary.close_reason, None);
    assert_eq!(
        summary
            .frames
            .iter()
            .map(|frame| frame.frame_id)
            .collect::<Vec<_>>(),
        ids
    );
    assert!(summary
        .frames
        .iter()
        .all(|frame| frame.port == "result.out"));
    let expected: Vec<Value> = (0..25)
        .map(|index| Value::Text(format!("ModelBox Rust says: ITEM {index}")))
        .collect();
    assert_eq!(text_values(&summary.frames), expected);
}

#[test]
fn producer_and_consumer_run_concurrently() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(FANOUT)).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 1))
        .unwrap();

    let received = std::thread::scope(|scope| {
        let shared = &session;
        scope.spawn(move || {
            for index in 0..200 {
                shared
                    .ingest_timeout(Value::Text(index.to_string()), Duration::from_secs(5))
                    .unwrap();
            }
        });
        let mut received = Vec::with_capacity(200);
        for _ in 0..200 {
            received.push(expect_frame(
                session.next_frame_timeout(Duration::from_secs(5)),
            ));
        }
        received
    });

    assert_eq!(
        received
            .iter()
            .map(|frame| frame.frame_id)
            .collect::<Vec<_>>(),
        (1..=200).map(FrameId).collect::<Vec<_>>()
    );
    let expected: Vec<Value> = (0..200)
        .map(|index| Value::Text(format!("LEFT: {index}RIGHT: {index}")))
        .collect();
    assert_eq!(text_values(&received), expected);

    let summary = session.finish().unwrap();
    assert_eq!(summary.frames_ingested, 200);
    assert_eq!(summary.frames_received, 200);
    assert!(summary.frames.is_empty());
    assert!(!summary.cancelled);
}

#[test]
fn ingress_backpressure_blocks_ingest_when_source_stalls() {
    let gate = Arc::new(Gate::default());
    let mut registry = FlowRegistry::default();
    registry
        .register(Arc::new(GateUnit {
            gate: Arc::clone(&gate),
        }))
        .unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.gate".to_owned();
    spec.queue_capacity = 1;
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 4))
        .unwrap();

    // The first frame fills the only slot of the gated unit and stays there.
    session.ingest(Value::Text("blocked".into())).unwrap();
    gate.wait_entered(Duration::from_secs(5));

    let mut rejected = 0;
    for index in 0..12 {
        if session
            .ingest_timeout(
                Value::Text(format!("queued {index}")),
                Duration::from_millis(100),
            )
            .is_err()
        {
            rejected += 1;
            break;
        }
    }
    assert!(
        rejected > 0,
        "bounded ingress must backpressure a stalled pipeline"
    );
    assert!(session.frames_ingested() < 13);

    gate.release();
    let accepted = session.frames_ingested();
    let mut drained = Vec::with_capacity(accepted);
    for _ in 0..accepted {
        drained.push(expect_frame(
            session.next_frame_timeout(Duration::from_secs(5)),
        ));
    }
    let summary = session.finish().unwrap();
    assert!(summary.frames.is_empty());
    assert_eq!(summary.frames_ingested, accepted);
    assert_eq!(summary.frames_received, accepted);
    assert!(drained
        .windows(2)
        .all(|pair| pair[1].frame_id > pair[0].frame_id));
}

#[test]
fn egress_backpressure_stalls_producer_when_consumer_stops() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 1))
        .unwrap();

    let mut accepted = 0;
    let mut rejected = 0;
    for index in 0..40 {
        match session.ingest_timeout(
            Value::Text(format!("item {index}")),
            Duration::from_millis(100),
        ) {
            Ok(_) => accepted += 1,
            Err(_) => {
                rejected += 1;
                break;
            }
        }
    }
    assert!(
        rejected > 0,
        "a bounded egress queue must stall a non-consuming caller"
    );
    assert!(accepted < 40, "the pipeline absorbed the whole batch");

    let mut drained = Vec::with_capacity(accepted);
    for _ in 0..accepted {
        drained.push(expect_frame(
            session.next_frame_timeout(Duration::from_secs(5)),
        ));
    }
    let summary = session.finish().unwrap();
    assert!(summary.frames.is_empty());
    assert_eq!(summary.frames_ingested, accepted);
    assert_eq!(summary.frames_received, accepted);
}

#[test]
fn ingest_after_finish_or_close_is_rejected() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 2))
        .unwrap();
    session.ingest(Value::Text("one".into())).unwrap();

    let summary = session.finish().unwrap();
    assert_eq!(summary.frames_ingested, 1);
    assert_eq!(summary.frames.len(), 1);
    assert_eq!(
        summary.frames[0].value,
        Value::Text("ModelBox Rust says: ONE".into())
    );

    assert!(session.ingest(Value::Text("late".into())).is_err());
    assert!(session
        .ingest_timeout(Value::Text("late".into()), Duration::from_millis(50))
        .is_err());
    assert!(session.next_frame().unwrap().is_none());

    let repeated = session.finish().unwrap();
    assert_eq!(repeated, summary);
}

#[test]
fn close_cancels_running_stream_and_stops_workers() {
    let gate = Arc::new(Gate::default());
    let mut registry = FlowRegistry::default();
    registry
        .register(Arc::new(GateUnit {
            gate: Arc::clone(&gate),
        }))
        .unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.gate".to_owned();
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 1))
        .unwrap();

    session.ingest(Value::Text("in flight".into())).unwrap();
    gate.wait_entered(Duration::from_secs(5));

    let release = Arc::clone(&gate);
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        release.release();
    });
    let started = Instant::now();
    let summary = session.close().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "close must stop the pipeline promptly"
    );
    releaser.join().unwrap();

    assert!(summary.cancelled);
    assert_eq!(summary.close_reason.as_deref(), Some("closed by caller"));
    assert_eq!(summary.frames_ingested, 1);
    assert!(
        summary.frames.is_empty(),
        "the in-flight terminal frame must be abandoned on cancel"
    );
    assert!(session.is_cancelled());
    assert!(session.ingest(Value::Text("late".into())).is_err());
    assert!(session.next_frame().unwrap().is_none());
}

#[test]
fn unit_error_surfaces_and_stops_stream() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(FailingUnit)).unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.fail".to_owned();
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 2))
        .unwrap();

    session.ingest(Value::Text("boom".into())).unwrap();
    let error = session
        .next_frame_timeout(Duration::from_secs(5))
        .unwrap_err();
    assert!(
        error.to_string().contains("deliberate failure"),
        "unexpected stream error: {error}"
    );
    assert!(
        error.to_string().contains("upper"),
        "the failing node must be identifiable: {error}"
    );

    let terminal = session.finish().unwrap_err();
    assert_eq!(terminal.node_id(), Some("upper"));
    assert!(session.ingest(Value::Text("late".into())).is_err());
}

#[test]
fn unit_panic_surfaces_as_node_error_and_cancels() {
    let mut registry = FlowRegistry::default();
    registry.register(Arc::new(PanicUnit)).unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.panic".to_owned();
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 2))
        .unwrap();

    session.ingest(Value::Text("boom".into())).unwrap();

    let error = session
        .next_frame_timeout(Duration::from_secs(5))
        .unwrap_err();
    assert_eq!(
        error.node_id(),
        Some("upper"),
        "a panicking worker must be localizable: {error}"
    );
    assert!(
        error.to_string().contains("deliberate panic in process"),
        "the panic payload must be preserved: {error}"
    );
    assert!(session.is_cancelled());

    assert!(
        session.ingest(Value::Text("late".into())).is_err(),
        "ingest must be rejected once a worker panicked"
    );

    let first = session.finish().unwrap_err();
    assert_eq!(first.node_id(), Some("upper"));
    let repeated = session.finish().unwrap_err();
    assert_eq!(
        repeated.node_id(),
        Some("upper"),
        "repeated finish must stay idempotent and keep the node id"
    );
    assert!(session.next_frame().unwrap().is_none());
}

#[test]
fn frame_ids_correlate_across_terminal_ports() {
    let runtime = Runtime::default();
    let spec = GraphSpec {
        name: "two_terminals".to_owned(),
        queue_capacity: 2,
        nodes: vec![
            NodeSpec {
                id: "source".to_owned(),
                unit: "core.input".to_owned(),
                config: JsonValue::Null,
            },
            NodeSpec {
                id: "left".to_owned(),
                unit: "text.prefix".to_owned(),
                config: serde_json::json!({"prefix": "LEFT: "}),
            },
            NodeSpec {
                id: "right".to_owned(),
                unit: "text.prefix".to_owned(),
                config: serde_json::json!({"prefix": "RIGHT: "}),
            },
        ],
        edges: vec![
            EdgeSpec {
                from: "source.out".to_owned(),
                to: "left.in".to_owned(),
            },
            EdgeSpec {
                from: "source.out".to_owned(),
                to: "right.in".to_owned(),
            },
        ],
    };
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(4, 64))
        .unwrap();
    assert_eq!(
        session.terminal_ports(),
        vec!["left.out".to_owned(), "right.out".to_owned()]
    );

    let ids: Vec<FrameId> = (0..10)
        .map(|index| session.ingest(Value::Text(format!("f{index}"))).unwrap())
        .collect();
    let summary = session.finish().unwrap();
    assert_eq!(summary.frames_received, 20);
    assert_eq!(summary.frames.len(), 20);
    assert!(summary
        .frames
        .windows(2)
        .all(|pair| { (&pair[0].frame_id, &pair[0].port) <= (&pair[1].frame_id, &pair[1].port) }));

    for (index, id) in ids.iter().enumerate() {
        let left = summary
            .frames
            .iter()
            .find(|frame| frame.frame_id == *id && frame.port == "left.out")
            .expect("every frame must reach the left terminal");
        let right = summary
            .frames
            .iter()
            .find(|frame| frame.frame_id == *id && frame.port == "right.out")
            .expect("every frame must reach the right terminal");
        assert_eq!(left.value, Value::Text(format!("LEFT: f{index}")));
        assert_eq!(right.value, Value::Text(format!("RIGHT: f{index}")));
    }
}

#[test]
fn invalid_stream_capacity_is_rejected() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    for options in [
        StreamOptions::new(0, 1),
        StreamOptions::new(1, 0),
        StreamOptions::new(65_537, 1),
        StreamOptions::new(1, 65_537),
    ] {
        let error = runtime.open_stream(&plan, options).err().unwrap();
        assert!(
            error.to_string().contains("must be 1..=65536"),
            "unexpected capacity error: {error}"
        );
    }
    assert!(runtime.open_stream(&plan, StreamOptions::default()).is_ok());
}
