# Changelog

本项目遵循 [Semantic Versioning](https://semver.org/lang/zh-CN/)；发布产物与兼容性承诺见
[docs/release-checklist.md](docs/release-checklist.md)。

## [0.1.0] — 2026-12-11

首个可跟踪版本。定位：**CPU 推理运行时 + 图执行引擎 + Flow Studio 编辑器**，
不含 GPU/NPU 加速，也不承诺长时间高负载稳定性（见「已知边界」）。

### 新增

- **图执行引擎**：类型化端口、拓扑排序、fan-out/fan-in、终端捕获、节点级错误包装；
  `run_plan`（线程管线）与 opt-in `run_single_frame`（调用线程执行，无 per-run 线程/通道开销）。
- **流式 API**：`Runtime::open_stream` 提供 bounded ingress/egress、会话内 frame id、显式
  `finish`/`close`/`cancel` 与协作式取消。
- **ONNX Runtime CPU 后端**：多输入/输出、动态 shape、`f32` + `int64` 张量；
  `OnnxExecutionProvider` 扩展点（当前仅 `CpuExecutionProvider`）。
- **张量 JSON 版本化封皮**：`v` / `dtype` / `device` 字段；缺省向后兼容，显式非法值 fail-closed。
- **CLI**：`validate` / `run` / `run-value` / `run-profile` / `run-trace` / `run-transport` /
  `run-edges` / `run-batch` / `run-memory`，以及 YOLOv8n 检测、MNIST 评估、mAP 评估等子命令。
- **Flow Studio**：基于 React Flow 的可视化 DAG 编辑器，节点/端口来自 Rust registry
  （`modelbox catalog --json`），支持校验、执行、Trace 展示、原 ModelBox DOT/TOML 只读导入。
- **C ABI（`modelbox-ffi`）** + **Python SDK（`packages/modelbox-py`）**。
- **Benchmark/基线工具链**：`bench-*` 子命令、`scripts/capture-*.py`、`scripts/compare-*.py`，
  以及 `benchmarks/baselines/` 下带主机信息与可复现命令的归档。

### 变更

- CI：`clippy -D warnings` 在 rustc 1.99 上原本红的两条既有 lint 已修；concurrency group
  加入 `event_name`，修复 push/PR 互相取消导致 macOS job 永远 `CANCELLED`。

### 已知边界（发布时明确不做承诺）

- **无 GPU/NPU**：设备放置与零拷贝明确不在范围内；`device` 字段当前只接受 `cpu`。
- **无 24h soak**：提供了可重跑的 `stream_soak`（当前归档 60 秒实测），长时间泄漏未被证明。
- **不可抢占**：第三方 FlowUnit 在 `process()` 内阻塞时，只有协作式取消，不能强制终止。
- **预处理差异**：YOLO 默认重采样仍是 `image` crate 的 `Triangle`；OpenCV 半像素实现的
  `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear` 已可用，但同机数值对照尚未通过
  （`input_tensor.max_abs` 目标 ≤ 0.02）。
- **模型/素材许可**：仓库代码 Apache-2.0；YOLOv8n 权重与 `bus.jpg` 为 AGPL-3.0，**不随发布产物分发**。
  细节见 [docs/licensing.md](docs/licensing.md)。

[0.1.0]: https://github.com/hu-qi/modelbox-rs/releases/tag/v0.1.0
