# OpenTelemetry span 映射（可选，默认关闭）

> Issue #102 / P2-06b。目标：把**已有**测量以 OTel 形状导出，同时不制造新的语义。

## 1. 开关与形态

```bash
cargo run -p modelbox-cli --features otel -- run-trace examples/hello.json "hi" --otel-out spans.json
```

- `otel` feature 关闭时：模块不参与编译、**零依赖零开销**；传 `--otel-out` 会明确报错
  （`--otel-out requires building with --features otel`），不会静默忽略。
- 输出是**OTLP/JSON 形状的普通 JSON 文件**，不直接联网。谁需要发到 collector，谁读这个文件再发——
  这样导出失败不会进入推理主流程，默认构建也不必引入网络栈。
- 不引入 `opentelemetry` crate：结构手写，字段少而具体。

## 2. span 树

| span | 名称 | 来源 | 说明 |
|---|---|---|---|
| 根 | `run` | 本次运行 | `start` = 最早事件开始，`end` = 最晚事件结束；属性含 `modelbox.events` / `modelbox.dropped_events` / `modelbox.semantics` |
| 子 | `node:<node_id>` | 每个 `TraceEvent` | 子节点覆盖 `FlowUnit::process_owned` 区间；属性含 `modelbox.node_id` / `modelbox.sequence` / `modelbox.ok` / `modelbox.process_duration_ns` |

所有 span 共享同一 `traceId`，子 span 的 `parentSpanId` 指向根。

## 3. 不能从这些 span 推出什么（硬性边界）

1. **节点时长不可相加**。不同节点的 `process_ns` 在时间上重叠——单测直接断言
   「两个节点时长之和（250 ns）> 根 span 跨度（220 ns）」，相加会给出错误结论。
2. **根 span 不是"总耗时"**。它只表达包含关系：最早开始到最晚结束。排队、调度、
   IO 等待都不在里面。
3. **不含负载**。属性里没有张量内容、文本或提示词；单测断言不存在
   `payload` / `tensor` / `text` 类键。
4. **不推断调度开销**。要谈调度，用 `run-transport` / `run-edges` 的墙钟测量，
   并遵守 `docs/runtime-telemetry.md` 的可加性规则。

## 4. 验证

`crates/modelbox-core/tests/otel_spans.rs`（7 例）：

- 根 span 覆盖子 span 并正确串父子；
- 属性含测量值、不含负载；根 span 写入「不可相加」的语义标记；
- **重叠断言**：子 span 时长之和 > 根 span 跨度；
- OTLP/JSON 形状（`resourceSpans[0].scopeSpans[0].spans`、32 位 `traceId`、子 span 有 `parentSpanId`）；
- 两个 exporter（内存 / JSON）收到同一批 span；
- 真实 `run_many_traced` 产生的 span id 唯一。

## 5. 未做

- 不做 OTLP/gRPC 或 HTTP 主动推送（需要网络依赖，与「默认零依赖」冲突）；
- 不做采样率控制（一次运行的事件量已有 `MAX_TRACE_EVENTS` 上限）；
- 不做跨进程 trace 关联（`traceId` 目前由运行名 + 事件数派生，不含上游传入）。
