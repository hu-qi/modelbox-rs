# Issue #102 — 可选 OpenTelemetry span 导出（默认零依赖零开销）

## 需求

把默认构建里已经不存在的 OpenTelemetry 变成 **可选** 能力：新增 `otel` feature，把运行时已有的测量结构
（`NodeProfile` / `NodeTransportProfile` / `EdgeChannelProfile` / `EdgeDeliveryEvent` / `TraceEvent`）
转换成 OTel span 并经 OTLP/HTTP 导出。

- 默认（无 feature）：依赖树不含 `opentelemetry*`，二进制不含任何 OTel 符号，运行时行为与现状逐字节一致。
- `--features otel` + `--otel`：`run-profile` / `run-trace` / `run-transport` / `run-edges` 把本次运行的测量导出为 span。
- 不新增测量点：所有 span 的时间、属性都只来源于上述既有结构（无新计时、无新事件）。
- 导出失败隔离：endpoint 不可达 / 构建 exporter 失败只告警 + 计数，推理结果与 stdout 不变，进程正常退出。

## 边界（不做）

- 不把 OTel 变成默认依赖；
- 不用 span 时长反推「调度开销」；
- 不做采样策略调优、不做后端可视化、不上报 metrics/logs；
- 不实现 gRPC 传输（仅 OTLP/HTTP protobuf），避免为默认构建引入异步运行时。

## 验收标准

| 项 | 判定方式 |
| --- | --- |
| 现有测试不动 | `cargo test --workspace` |
| 新增覆盖 | `cargo test --workspace --features otel`（span 名称/属性/父子 + 对照） |
| endpoint 不可达 | CLI 退出码 0、stdout 与不带 `--otel` 时一致、stderr 仅告警/计数 |
| 默认零依赖 | `scripts/verify_otel_isolation.py`（`cargo tree` 默认无 `opentelemetry`，带 feature 有） |
| 文档 | `docs/otel-mapping.md`：每类 span 名称/属性 + 「不能从这个数推出什么」 |