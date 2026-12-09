# Issue #57 (P2-01) — 持续流式 API 需求规格

Status: implemented in `crates/modelbox-core/src/stream.rs`; see `plan.md` and `task.md`.

## 1. 背景

当前 `Runtime` 只提供有限批次执行：`run_plan(Vec<Value>)` 在内部用
`std::thread::scope` 一次拉起全部 worker，源节点遍历预先给定的 `Vec<Value>`，
所有输出在 worker 结束后从内存捕获表里一次性取出（`docs/TODO.md` P2-01）。
这种形态无法表达「持续 ingest、边进边出」的流式管线：

- 输入必须一次性全部物化，内存随批次线性增长；
- 调用方拿不到任何中间结果，无法在运行过程中消费输出；
- 没有显式的「输入结束 / 主动关闭」生命周期；
- 帧没有对外可见的标识，端到端口径无法关联（源序列号只存在于内部）；
- ingress/egress 均无边界，无法表达背压。

本 Issue 要求在不破坏现有有限批次语义的前提下，新增一个持续流式接口。

## 2. 目标

新增 `StreamSession`：

1. **持续 ingest**：运行期间可不断投递输入帧，逐帧推进管线。
2. **bounded ingress / egress**：入口队列与出口队列都有界，队列满时阻塞生产者，
   形成真实的背压链路（ingress → edge → egress）。
3. **显式完成 / 关闭**：`finish()` 优雅收敛（输入 EOF → worker 收尾 → 返回汇总）；
   `close()` / `cancel(reason)` 立即停止并记录原因。
4. **frame ID**：每个 ingest 的帧获得单调递增的对外 `FrameId`（从 1 开始），
   同一帧在任意终端端口上的输出都携带同一个 `FrameId`，可端到端关联。
5. **取消与停止生命周期**：取消通过共享原子信号传播，受阻塞的收发周期性检查，
   停止后 worker 线程必须退出，会话状态可查询。

## 3. 非目标（明确不承诺）

- 不实现多源、窗口 join、事件时间/水位线等流处理语义；仍要求「恰好一个源」。
- 不做 worker 复用/池化、长期运行资源回收、第三方 FlowUnit 强制取消
  （对应 P2-02）；阻塞在 `process` 内部的第三方单元仍然不可被强制终止，
  `close()` 只能让已从 `process` 返回的 worker 尽快退出。
- 不改变有限批次 `run_plan` 的行为、输出内容与内存模型。
- 不引入无界队列、不做零拷贝、不承诺跨进程流式传输。

## 4. 接口契约

```rust
pub struct FrameId(pub u64);            // 1 起，单调递增，为一帧的对外标识
pub struct StreamOptions {
    pub ingress_capacity: usize,         // 1..=65536，默认 16
    pub egress_capacity: usize,          // 1..=65536，默认 16
}
pub struct StreamFrame {
    pub frame_id: FrameId,
    pub port: String,                    // "node.port"，与 RunResult.outputs 的 key 一致
    pub value: Value,
}
pub struct StreamSummary {
    pub frames_ingested: usize,          // 成功入队的帧数
    pub frames_received: usize,          // 会话从管线收到的终端帧数
    pub frames: Vec<StreamFrame>,        // 尚未经 next_frame 交给调用方、随汇总返回的帧
    pub cancelled: bool,
    pub close_reason: Option<String>,
}

impl Runtime {
    pub fn open_stream(&self, plan: &ExecutionPlan, options: StreamOptions)
        -> Result<StreamSession>;
    pub fn stream(&self, spec: &GraphSpec, options: StreamOptions)
        -> Result<StreamSession>;
}

impl StreamSession {
    pub fn ingest(&self, value: Value) -> Result<FrameId>;                       // 阻塞直到入队/关闭
    pub fn ingest_timeout(&self, value: Value, timeout: Duration) -> Result<FrameId>;
    pub fn next_frame_timeout(&self, timeout: Duration) -> Result<Option<StreamFrame>>;
    pub fn next_frame(&self) -> Result<Option<StreamFrame>>;
    pub fn finish(&mut self) -> Result<StreamSummary>;   // 优雅完成
    pub fn close(&mut self) -> Result<StreamSummary>;    // 立即停止
    pub fn cancel(&mut self, reason: &str) -> Result<StreamSummary>;
    pub fn frames_ingested(&self) -> usize;
    pub fn frames_received(&self) -> usize;
    pub fn terminal_ports(&self) -> Vec<String>;
}
```

语义：

| 场景 | 行为 |
|------|------|
| ingress 队列满 | `ingest` 阻塞；`ingest_timeout` 超时返回 `FlowError::Stream("ingress ... timed out")` |
| egress 队列满（调用方不消费） | 终端 worker 阻塞在 egress 发送 → 逐级向边队列与 ingress 回压 → `ingest` 阻塞/超时 |
| 源帧类型不匹配 | 该次 `ingest` 立即返回 `FlowError::Stream(...)`，不消耗 frame ID |
| `finish()` 之后继续 `ingest` | `FlowError::Stream("... closed")`，在分配 frame ID 之前拒绝，不消耗 frame ID |
| 已进入 send loop 后被拒（`ingest_timeout` 超时 / 会话取消 / ingress 断开） | `FlowError::Stream(...)`；ID 已预留，消耗一个 frame ID，序列留缺口 |
| `finish()` 之后 `next_frame` | 排空后返回 `Ok(None)`（表示流正常结束） |
| `next_frame_timeout` 无可用帧 | `FlowError::Stream("... timed out")` |
| worker 出错（含 FlowUnit 失败/panic） | `next_frame*`/`finish`/`close` 返回该错误；首错保留并触发取消 |
| `close()`/`cancel(reason)` | 置取消信号 → 丢弃在途终端帧 → join worker → `StreamSummary{cancelled:true, close_reason}` |
| 关闭/完成后再次 `finish`/`close` | 幂等：返回同一终态的汇总，不重复 join |

## 5. 验收标准映射

| Issue 验收项 | 用例 |
|------|------|
| 持续 ingest 的端到端用例 | `streaming.rs::continuous_ingest_delivers_frames_end_to_end`、`producer_and_consumer_run_concurrently` |
| 取消与停止生命周期用例 | `close_cancels_running_stream_and_stops_workers`、`ingest_after_finish_or_close_is_rejected`、`unit_error_surfaces_and_stops_stream`、`unit_panic_surfaces_as_node_error_and_cancels` |
| bounded ingress/egress 背压行为验证 | `ingress_backpressure_blocks_ingest_when_source_stalls`、`egress_backpressure_stalls_producer_when_consumer_stops`、`invalid_stream_capacity_is_rejected` |
| frame ID | `frame_ids_correlate_across_terminal_ports`、`continuous_ingest_delivers_frames_end_to_end` |

## 6. 依据

- `docs/TODO.md` P2-01；`docs/roadmap.md` v0.2；#3。
- 现有实现：`crates/modelbox-core/src/runtime.rs`（`run_plan_inner`、`Worker`、
  `dispatch`、`send_frame`、`receive`）。