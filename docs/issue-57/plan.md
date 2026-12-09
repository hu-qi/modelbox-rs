# Issue #57 — 方案设计（plan）

## 1. 现状与约束

`Runtime::run_plan_inner` 的生命周期被 `std::thread::scope` 绑定在函数调用内：

```
run_plan_inner(&plan, values)
  └─ thread::scope(|scope| 每节点 spawn Worker → 全部 join)
       ├─ Worker::execute: 源节点遍历 source_values；其余节点 recv → process → dispatch
       └─ dispatch: 终端端口 → captures（无界 Vec）
  └─ 收集 captures → RunResult
```

因此流式接口不能复用 `thread::scope`，必须是持有 `'static` 数据的长期会话：

- `PlannedNode { id, unit: Arc<dyn FlowUnit>, config }`、`FlowUnit: Send + Sync`、
  `EdgeSender/EdgeReceiver`、所有 store（`Captures`/`FirstError`/…）本身都是 `'static`，
  worker 可以直接 `std::thread::spawn`；
- 源节点当前由 `source_values: Vec<Value>` 驱动，流式需要改成由 ingress 通道驱动；
- 终端端口当前写进 `captures`（无界 Vec），流式需要写进有界 egress 通道。

## 2. 关键设计决策

### D1 复用 `Worker`，新增两个可选通道字段

`Worker` 增加：

- `source_stream: Option<Receiver<Frame>>`：流式会话的 ingress；`execute` 中优先于
  `source_values`，逐帧 `recv_timeout`，`Disconnected` 视为输入 EOF（正常结束）。
- `egress: Option<EgressStore>`：终端端口的有界出口（`Arc<BTreeMap<terminal_key, Sender<StreamFrame>>>`）。

有限批次路径保持 `None`，`dispatch` 的原有 `captures` 分支不变，行为与既有 431 行
dataflow 用例完全一致。

### D2 `dispatch` 终端分支：有 egress 走 egress，否则走 captures

`dispatch` 已经计算了终端 key `"{node_id}.{port}"`（与 `RunResult.outputs` key、
`ExecutionPlan::terminal_names()` 同源）。新增 `send_terminal`：

- 20ms `send_timeout` 循环，周期性检查取消位；
- 取消 → 丢弃该终端帧、返回 `Ok`（停止语义，不报错）；
- 下游（会话）意外断开 → `FlowError::Execution`；
- 不取消 → `Ok`。

### D3 `open_stream` 的接线

```
ingress = bounded(options.ingress_capacity)          // Session 持有 Sender
edge    = 每条边 bounded(plan.queue_capacity)        // 与有限批次一致
egress  = bounded(options.egress_capacity)           // Session 持有 Receiver
         每个 terminal port 一个 Sender 克隆放进 EgressStore
```

worker 全部在 `open_stream` 时 spawn（源 worker 阻塞等待 ingress），
会话通过 `Arc<AtomicBool> cancelled` + `FirstError` 与 worker 通信，
`Arc<AtomicUsize> active` 记录未退出的 worker 数，用于 `finish`/`close` 收敛。

### D4 生命周期状态机

```
Open ──ingest/next_frame（并发安全，&self）──>
Open ──finish(&mut)──> Finishing ──drain+join──> Finished
Open ──close/cancel(&mut)──> Cancelled ──drain+join──> Closed
```

- `ingest`/`next_frame*` 使用 `&self`：ingress `Sender` 放在 `Mutex<Option<_>>`
  （关闭时置 `None` 实现「输入 EOF」），计数用原子量，因此同一会话可以被
  生产者线程与消费者线程同时借用（`thread::scope` 用例即验证这一点）。
- `finish`/`close`/`cancel` 使用 `&mut self`：终止态下的重复调用幂等，
  直接返回记录的 `StreamSummary`。
- `finish` 的收敛过程必须边 drain egress 边等 worker（否则 egress 满时 join 死锁）：
  `while active > 0 { recv_timeout(20ms) → 收帧/超时检查 }`，worker 全部退出后
  `try_recv` 排空剩余帧，最后 `join` 并检查 panic。

### D5 错误语义

新增 `FlowError::Stream(String)`，用于生命周期/背压/超时类错误；
worker 内部错误仍走 `FirstError`（`FlowError::NodeExecution`），由
`next_frame*`/`finish`/`close` 在收敛时返回，保留 `node_id()` 可定位性。

### D6 容量校验

`ingress_capacity`/`egress_capacity` 均限制 `1..=65536`，越界在 `open_stream`
阶段返回 `FlowError::InvalidGraph`（与 `queue_capacity` 校验口径一致）。

## 3. 改动清单

| 文件 | 改动 |
|------|------|
| `crates/modelbox-core/src/error.rs` | 新增 `FlowError::Stream(String)` 与 `Display` 分支 |
| `crates/modelbox-core/src/runtime.rs` | `Worker` 增 `source_stream`/`egress`；`dispatch` 终端 egress 分支；`send_terminal`；`wire_channels` 抽取；`Runtime::open_stream/stream`；相关类型 `pub(crate)` |
| `crates/modelbox-core/src/stream.rs` | **新增** `FrameId`/`StreamOptions`/`StreamFrame`/`StreamSummary`/`StreamSession` 及状态机 |
| `crates/modelbox-core/src/lib.rs` | 注册 `mod stream` 与 `pub use` |
| `crates/modelbox-core/tests/streaming.rs` | **新增** 10 个用例（见 spec §5） |
| `docs/TODO.md` / `docs/architecture.md` / `README.md` | P2-01 勾选 + 流式契约与边界说明 |

## 4. 验证计划

- `cargo test -p modelbox-core`（既有 dataflow/cpu_buffer/tensors 用例不回归）；
- `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`（CI 口径）；
- 背压用例使用「阻塞 FlowUnit + Condvar 释放闸门」而不是靠 sleep 竞态，
  时间断言只用范围/超时口径（`SKILL.md` 六·Best Practices）；
- 取消用例断言 worker 线程确实退出（`finish`/`close` 返回即代表 join 完成），
  不给「第三方阻塞单元可被强制终止」的错误承诺（对应 P2-02 边界）。