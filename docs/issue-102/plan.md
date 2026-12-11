# Issue #102 — 方案设计

## 分层

```
crates/modelbox-core/src/otel.rs      # feature gated：SpanRecord + 映射 + SpanSink + 两个 sink
crates/modelbox-cli/src/otel_bridge.rs # 参数解析 + 导出编排（无 feature 时仅告警）
crates/modelbox-cli/src/main.rs        # run-* 接入
docs/otel-mapping.md                   # span 契约 + 可加性边界
```

- **core**：只做「结构 → SpanRecord」的纯映射，外加 `SpanSink` trait、`MemorySpanSink`（stub/内存收集）、
  `OtlpSpanSink`（OTLP/HTTP）。核心 crate 拥有 OTel 依赖（`dep:` 可选），因为映射与导出实现都在这里。
- **cli**：`otel = ["modelbox-core/otel"]` 只做 feature 透传，不重复声明同一组 OTel 依赖（与 `onnx`
  把 `dep:ort` 放在真正使用的 core 中同构）；负责 `--otel` 参数解析、endpoint 解析、导出时机（run 之后）。

## 依赖（全部 optional，`default = []` 不动）

`opentelemetry = "=0.33.1"`、`opentelemetry_sdk = "=0.33.1"`、`opentelemetry-otlp = "=0.33.1"`
（`http-proto` + `reqwest-blocking-client` + `trace`）、`futures-executor = "0.3"`（`block_on` 驱动 exporter 的 future）。

- 选 `reqwest-blocking-client`：导出发生在 run 结束之后、由同步代码驱动，不需要 tokio/异步运行时；
- `opentelemetry_sdk` 是 `opentelemetry-otlp` 的 `SpanData`/`SpanExporter` 契约来源，必须作为直接依赖；
- 版本全部 `=` 锁死（同 `ort`/`image` 先例），避免 API 漂移。

## 数据流

1. `run_many_profiled/traced/transport_profiled/edge_traced` 返回既有结构（**运行路径零改动**）；
2. CLI 在打印结果 JSON **之后**调用 `otel_bridge::export_*`；
3. 映射产出 `Vec<SpanRecord>`（父子关系在映射时确定）；
4. `SpanExporter` 把整批交给 `SpanSink`；`Err` → 计数 + `eprintln!`，不向上传播；
5. 退出前打印一行 `exported=N failed=M` 到 stderr。

## span 模型

| span | 父 | 时间来源 |
| --- | --- | --- |
| `modelbox.run` | — | 本轮已测区间的包络（trace/edges 用真实偏移，profile/transport 用聚合值上界） |
| `modelbox.frame.process`（trace） | run | 同一 `sequence` 的节点区间包络 |
| `modelbox.node.process`（trace） | frame | `process_started_ns` + `process_duration_ns` |
| `modelbox.node.process`（profile） | run | 聚合 `process_ns`（**非**墙钟区间） |
| `modelbox.node.transport` | run | `send_wall_ns + receive_wall_ns`（API 墙钟累加） |
| `modelbox.edge.channel` | run | 该边的 delivery 区间包络（无 delivery 时零长） |
| `modelbox.edge.delivery` | edge.channel | `send_attempt_started_ns` → `receive_completed_ns` |

运行时只有相对单调时钟偏移，没有绝对起始时间：导出时把「本轮最后一个已测偏移」对齐到导出时刻，
其余偏移等比平移。因此 span 的**相对顺序与时长**可信，**绝对墙钟语义不可信**（写入文档与「不能推出什么」）。

## 测试 seam

- core：`pub fn spans_for_*(run, graph_name, trace_id) -> Vec<SpanRecord>` 是主 seam（公开、可断言名称/属性/父子/时序）；
  `SpanSink` trait 是可替换 seam（`MemorySpanSink` + 测试内 stub；`OtlpSpanSink` 打真实不可达端口验证错误隔离）。
- cli：`OtelArgs::parse_flags` 是纯函数 seam；端到端用 `env!("CARGO_BIN_EXE_modelbox")` 跑 `run-trace` 对照 stdout。

## 风险

| 风险 | 缓解 |
| --- | --- |
| feature 泄漏进默认构建 | CI 用 `cargo tree` 断言默认无 `opentelemetry`；`default=[]` 不动 |
| 导出阻塞/影响主流程 | 导出在结果打印之后；`with_timeout` 3s；错误只计数 |
| 映射语义被误用（相加/反推） | `docs/otel-mapping.md` 逐 span 写「不能推出什么」，与 `runtime-telemetry.md` 可加性规则对齐 |
| 版本漂移 | 三个 OTel crate 全部 `=` 锁 0.33.1 |