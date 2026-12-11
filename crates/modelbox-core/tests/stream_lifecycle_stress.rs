//! P2-02 验收：会话「循环启停」与生命周期幂等性。
//!
//! 覆盖 `docs/TODO.md` P2-02 里「验证长期运行、丢帧、下游断开、异常中止、**循环启停**、无死锁」
//! 中此前没有用例的部分：
//!
//! 1. **循环启停**：连续 40 轮 `open_stream → ingest → cancel`，每轮都必须干净结束，
//!    且第 N 轮不继承第 N-1 轮的状态（帧 id 从 0 重新分配、计数归零）；
//! 2. **生命周期幂等**：重复 `finish`/`close`/`cancel` 不得 panic、不得重复计数；
//! 3. **无死锁**：每轮与整轮总耗时都有上界断言——死锁会让测试超时而不是静默通过。
//!
//! 边界（与 `docs/streaming-limits.md` 一致）：这是单进程内的循环启停，
//! 不是 24h soak，也不能证明第三方 FlowUnit 无限阻塞时可被抢占。

use std::sync::Arc;
use std::time::{Duration, Instant};

use modelbox_core::{
    DataType, FlowUnit, GraphSpec, PortDef, Result, Runtime, StreamOptions, TensorF32, Value,
};

const GRAPH: &str = r#"{
  "name": "lifecycle_stress",
  "queue_capacity": 2,
  "nodes": [
    {"id": "source", "unit": "tensor.input"},
    {"id": "infer", "unit": "stress.tensor_identity"},
    {"id": "result", "unit": "tensor.output"}
  ],
  "edges": [
    {"from": "source.out", "to": "infer.in"},
    {"from": "infer.out", "to": "result.in"}
  ]
}"#;

const IN: [PortDef; 1] = [PortDef::new("in", DataType::TensorF32)];
const OUT: [PortDef; 1] = [PortDef::new("out", DataType::TensorF32)];

struct Identity;

impl FlowUnit for Identity {
    fn name(&self) -> &'static str {
        "stress.tensor_identity"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &OUT
    }
    fn process(&self, inputs: &[Value], _config: &serde_json::Value) -> Result<Vec<Value>> {
        Ok(inputs.to_vec())
    }
    fn process_owned(&self, inputs: Vec<Value>, _config: &serde_json::Value) -> Result<Vec<Value>> {
        Ok(inputs)
    }
}

fn runtime() -> Runtime {
    let mut runtime = Runtime::default();
    runtime
        .registry_mut()
        .register(Arc::new(Identity))
        .expect("register stress unit");
    runtime
}

fn plan(runtime: &Runtime) -> modelbox_core::ExecutionPlan {
    let spec: GraphSpec = serde_json::from_str(GRAPH).expect("valid graph");
    runtime.compile(&spec).expect("compile")
}

#[test]
fn repeated_open_cancel_cycles_do_not_leak_state_or_deadlock() {
    let runtime = runtime();
    let plan = plan(&runtime);
    let tensor = TensorF32::new(vec![1, 2], vec![0.5, 0.25]).expect("tensor");

    let rounds = 40usize;
    let overall = Instant::now();
    for round in 0..rounds {
        let round_started = Instant::now();
        let mut session = runtime
            .open_stream(&plan, StreamOptions::new(1, 1))
            .unwrap_or_else(|error| panic!("round {round}: open failed: {error}"));

        for _ in 0..8 {
            session
                .ingest(Value::TensorF32(tensor.clone()))
                .unwrap_or_else(|error| panic!("round {round}: ingest failed: {error}"));
        }
        // 读一帧，确保 ingress 与 egress 两侧都被真实触碰过。
        let frame = session
            .next_frame_timeout(Duration::from_secs(5))
            .unwrap_or_else(|error| panic!("round {round}: next_frame failed: {error}"));
        assert!(
            frame.is_some(),
            "round {round}: expected at least one frame"
        );

        let summary = session
            .cancel("lifecycle stress")
            .unwrap_or_else(|error| panic!("round {round}: cancel failed: {error}"));
        assert_eq!(
            summary.frames_ingested, 8,
            "round {round}: each session must count its own ingress only"
        );

        let elapsed = round_started.elapsed();
        assert!(
            elapsed < Duration::from_secs(10),
            "round {round} took {elapsed:?}, which suggests a deadlock or leak"
        );
    }
    let total = overall.elapsed();
    assert!(
        total < Duration::from_secs(60),
        "{rounds} cycles took {total:?}; expected far less"
    );
}

#[test]
fn frame_ids_restart_in_each_new_session() {
    let runtime = runtime();
    let plan = plan(&runtime);
    let tensor = TensorF32::new(vec![1], vec![1.0]).expect("tensor");

    let mut first_ids = Vec::new();
    for round in 0..3 {
        let mut session = runtime
            .open_stream(&plan, StreamOptions::new(2, 2))
            .expect("open");
        for _ in 0..3 {
            session
                .ingest(Value::TensorF32(tensor.clone()))
                .expect("ingest");
        }
        let mut ids = Vec::new();
        while let Some(frame) = session
            .next_frame_timeout(Duration::from_secs(5))
            .expect("frame")
        {
            ids.push(frame.frame_id.value());
            if ids.len() == 3 {
                break;
            }
        }
        // 关键是「每个会话都从同一个起点重新分配且彼此不串号」；起点值（1）由实现决定，
        // 这里不把它钉成 0，避免测试与内部实现耦合。
        assert_eq!(ids.len(), 3, "round {round}: expected three frames");
        assert!(
            ids.windows(2).all(|pair| pair[0] < pair[1]),
            "round {round}: frame ids must be strictly increasing, got {ids:?}"
        );
        if round == 0 {
            first_ids = ids;
        } else {
            assert_eq!(
                ids, first_ids,
                "round {round}: ids must restart identically"
            );
        }
        session.finish().expect("finish");
    }
    assert_eq!(first_ids.len(), 3);
}

#[test]
fn lifecycle_calls_are_idempotent_and_never_panic() {
    let runtime = runtime();
    let plan = plan(&runtime);
    let tensor = TensorF32::new(vec![1], vec![1.0]).expect("tensor");

    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 1))
        .expect("open");
    session.ingest(Value::TensorF32(tensor)).expect("ingest");
    // 连续 finish 多次：第二次起必须是「重放同一 summary」而不是重新计数或 panic。
    let first = session.finish().expect("first finish");
    let second = session.finish().expect("second finish");
    assert_eq!(
        first.frames_ingested, second.frames_ingested,
        "repeated finish must not re-count ingress"
    );
    assert_eq!(first.frames_received, second.frames_received);
    // close 后再 finish 仍应可调用（幂等），且不 panic。
    let _ = session.close().expect("close after finish");
    let _ = session.finish().expect("finish after close");
}

#[test]
fn cancel_after_finish_is_reported_not_panicking() {
    let runtime = runtime();
    let plan = plan(&runtime);

    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 1))
        .expect("open");
    session.finish().expect("finish");
    // 已经结束的会话再 cancel：允许返回错误，但绝不能 panic 或挂死。
    match session.cancel("after finish") {
        Ok(summary) => assert_eq!(summary.frames_ingested, 0),
        Err(error) => {
            let text = error.to_string();
            assert!(!text.is_empty(), "cancel error must carry a message");
        }
    }
}
