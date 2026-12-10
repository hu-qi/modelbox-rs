//! Issue #3 验收：failure injection + 压缩版流式 soak。
//!
//! 覆盖三条验收里「可在本机复现」的部分：
//! 1. 下游断开 / 消费者停止读取时，`finish`/`cancel` 不得死锁，且在有限时间内返回；
//! 2. FlowUnit 阻塞在 `process` 内部时，`cancel` 必须等它返回（协作式取消，**不承诺**强制中断），
//!    这里用「阻塞 300ms 后返回」来固定该语义，并给出耗时上界断言；
//! 3. 压缩版 soak：1000 帧、ingress/egress 容量都很小，验证有界内存下不丢帧、不卡死。
//!
//! 24 小时真实 soak 不在本文件范围（见 docs/streaming-limits.md）。

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value as JsonValue;

use modelbox_core::{
    DataType, FlowError, FlowRegistry, FlowUnit, GraphSpec, PortDef, Result, Runtime,
    StreamOptions, Value,
};

const HELLO: &str = include_str!("../../../examples/hello.json");

fn graph(json: &str) -> GraphSpec {
    serde_json::from_str(json).expect("example JSON must be valid")
}

const TEXT_IN: [PortDef; 1] = [PortDef::new("in", DataType::Text)];
const TEXT_OUT: [PortDef; 1] = [PortDef::new("out", DataType::Text)];

/// 阻塞固定时长的单元：模拟「第三方 FlowUnit 卡在 process 里」。
struct BlockingUnit {
    delay: Duration,
    entered: Arc<(Mutex<usize>, Condvar)>,
}

impl BlockingUnit {
    fn new(delay: Duration) -> Self {
        Self {
            delay,
            entered: Arc::new((Mutex::new(0), Condvar::new())),
        }
    }
}

impl FlowUnit for BlockingUnit {
    fn name(&self) -> &'static str {
        "test.blocking"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        let (lock, signal) = &*self.entered;
        {
            let mut count = lock.lock().expect("counter mutex poisoned");
            *count += 1;
            signal.notify_all();
        }
        std::thread::sleep(self.delay);
        Ok(vec![inputs[0].clone()])
    }
}

/// 首帧放过、之后失败的单元：模拟下游在处理中途断连/报错。
struct FailAfterFirstUnit {
    seen: Mutex<usize>,
}

impl FlowUnit for FailAfterFirstUnit {
    fn name(&self) -> &'static str {
        "test.fail-after-first"
    }
    fn inputs(&self) -> &'static [PortDef] {
        &TEXT_IN
    }
    fn outputs(&self) -> &'static [PortDef] {
        &TEXT_OUT
    }
    fn process(&self, inputs: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        let mut seen = self.seen.lock().expect("seen mutex poisoned");
        *seen += 1;
        if *seen == 1 {
            return Ok(vec![inputs[0].clone()]);
        }
        Err(FlowError::Execution(
            "downstream disconnected mid-stream".to_owned(),
        ))
    }
}

#[test]
fn blocked_unit_delays_cancel_but_returns_within_bound() {
    let delay = Duration::from_millis(300);
    let unit = Arc::new(BlockingUnit::new(delay));
    let entered = Arc::clone(&unit.entered);
    let mut registry = FlowRegistry::default();
    registry.register(unit).unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.blocking".to_owned();
    let plan = runtime.compile(&spec).unwrap();
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(2, 2))
        .unwrap();

    session.ingest(Value::Text("slow".into())).unwrap();
    // 等单元真正进入 process，避免取消发生在它开始之前（那样测不到阻塞语义）
    {
        let (lock, signal) = &*entered;
        let mut count = lock.lock().expect("counter mutex poisoned");
        let started = Instant::now();
        while *count == 0 {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "unit never started"
            );
            let (guard, _) = signal
                .wait_timeout(count, Duration::from_millis(10))
                .expect("counter mutex poisoned");
            count = guard;
        }
    }

    let started = Instant::now();
    let summary = session.cancel("test: blocked unit").unwrap();
    let elapsed = started.elapsed();
    assert!(summary.cancelled);
    assert_eq!(summary.close_reason.as_deref(), Some("test: blocked unit"));
    // 协作式取消：必须等 process 返回，因此至少等满阻塞时长……
    assert!(
        elapsed >= delay,
        "cancel returned before the blocked unit finished: {elapsed:?}"
    );
    // ……但绝不能无限期挂着。
    assert!(
        elapsed < Duration::from_secs(5),
        "cancel took too long: {elapsed:?}"
    );
}

#[test]
fn consumer_stops_reading_then_finish_still_drains_without_deadlock() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    // 极小的 egress 容量：消费者不读时管道会写阻塞，finish 必须能收尾。
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(1, 1))
        .unwrap();

    for index in 0..5 {
        session
            .ingest_timeout(
                Value::Text(format!("frame {index}")),
                Duration::from_secs(5),
            )
            .expect("ingest must be accepted while the pipeline is alive");
    }

    let started = Instant::now();
    let summary = session.finish().unwrap();
    let elapsed = started.elapsed();
    assert_eq!(summary.frames_received, 5, "no frame may be lost");
    assert!(!summary.cancelled);
    assert!(
        elapsed < Duration::from_secs(10),
        "finish must not deadlock when the consumer stops reading: {elapsed:?}"
    );
}

#[test]
fn downstream_failure_after_first_frame_is_reported_with_node_id() {
    let mut registry = FlowRegistry::default();
    registry
        .register(Arc::new(FailAfterFirstUnit {
            seen: Mutex::new(0),
        }))
        .unwrap();
    let runtime = Runtime::new(registry);
    let mut spec = graph(HELLO);
    spec.nodes[1].unit = "test.fail-after-first".to_owned();
    let plan = runtime.compile(&spec).unwrap();
    let session = runtime
        .open_stream(&plan, StreamOptions::new(4, 4))
        .unwrap();

    for index in 0..3 {
        session
            .ingest(Value::Text(format!("frame {index}")))
            .unwrap_or_else(|error| panic!("ingest {index} failed: {error}"));
    }

    // 首帧正常，随后错误必须以 Err 形式暴露（而不是被当成正常 EOF）。
    let mut error = None;
    for _ in 0..3 {
        match session.next_frame_timeout(Duration::from_secs(5)) {
            Ok(Some(_)) => continue,
            Ok(None) => break,
            Err(failure) => {
                error = Some(failure);
                break;
            }
        }
    }
    let error = error.expect("downstream failure must surface as an error");
    assert!(
        error.to_string().contains("downstream disconnected"),
        "unexpected error text: {error}"
    );
    assert_eq!(
        error.node_id(),
        Some("upper"),
        "the failing node must stay identifiable"
    );
    assert!(
        session.ingest(Value::Text("late".into())).is_err(),
        "ingest after a terminal error must be rejected"
    );
}

#[test]
fn soak_1000_frames_with_tiny_queues_loses_nothing() {
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph(HELLO)).unwrap();
    // ingress/egress 都很小 → 全程都在背压下推进，等价于「有界内存」的压缩 soak。
    let mut session = runtime
        .open_stream(&plan, StreamOptions::new(4, 4))
        .unwrap();

    let started = Instant::now();
    let received = std::thread::scope(|scope| {
        let shared = &session;
        let producer = scope.spawn(move || {
            for index in 0..1000 {
                // 背压下 ingest_timeout 可能超时；重试直到被接受（不是丢帧）。
                loop {
                    match shared.ingest_timeout(
                        Value::Text(format!("soak {index}")),
                        Duration::from_secs(5),
                    ) {
                        Ok(_) => break,
                        Err(error) => {
                            let text = error.to_string();
                            assert!(
                                text.contains("ingress is full") || text.contains("closed"),
                                "unexpected ingest error during soak: {error}"
                            );
                            std::thread::yield_now();
                        }
                    }
                }
            }
        });
        let mut received = 0usize;
        while received < 1000 {
            match session.next_frame_timeout(Duration::from_secs(10)) {
                Ok(Some(_)) => received += 1,
                Ok(None) => break,
                Err(error) => panic!("unexpected stream error during soak: {error}"),
            }
        }
        producer.join().expect("producer thread panicked");
        received
    });
    let summary = session.finish().unwrap();
    let elapsed = started.elapsed();

    assert_eq!(received, 1000, "consumer must receive every frame");
    assert_eq!(summary.frames_ingested, 1000);
    assert_eq!(summary.frames_received, 1000);
    assert!(!summary.cancelled);
    assert!(
        elapsed < Duration::from_secs(60),
        "compressed soak took too long: {elapsed:?}"
    );
}
