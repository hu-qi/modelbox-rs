# Issue #63 — v0.4 视频 Workflow 闭环 规格（spec）

## 目标

把上游 ModelBox `car_detection` 视频工作流图纳入 ModelBox-RS 的迁移闭环：
导入 → 归一化中间表示 → 显式 unsupported 报告 → 导出 → 再导入无损校验，
并提供一条**真实可运行**的视频帧流水线演示（Rust Runtime 执行，无模型推理）。

## 范围

- 只读导入上游 `car_detection` Graphviz/DOT-in-TOML 图，产出归一化中间表示。
- 对未映射的 video/detection FlowUnit（`video_input`、`videodemuxer`、
  `videodecoder`、`resize`、`transpose`、`normalize`、`model_detect`、
  `yolobox_post`、`videoencoder`）给出显式、逐节点的 unsupported 报告，
  不静默改写语义。
- 对已支持的 CPU-text 子集（`core.input`/`core.output`/`text.uppercase`/
  `text.prefix`/`text.concat`）实现 legacy 导出 → 再导入无损校验。
- 新增 surrogate 视频帧流水线图 `examples/car_detection_video_pipeline.json`：
  `buffer.input → buffer.identity → buffer.output`，用真实 Rust Runtime
  跑 3 帧 CPU Buffer，证明帧数据端到端无损通过。

## 非目标

- 不实现真实视频解码/编码、ONNX 检测推理、YOLO 后处理于 Graph 内。
- 不声称与旧 ModelBox C++/Python FlowUnit ABI 等价。
- 不把 surrogate 帧流水线当成真实车检精度或 FPS 证明。

## 验收

- [ ] `car_detection` 迁移返回明确 `migration_status` 与逐节点 blockers。
- [ ] 支持子集 legacy 导出 → 再导入后，name/queue_capacity/nodes/edges/
      config 深度相等（lossless）。
- [ ] `examples/car_detection_video_pipeline.json` 通过 Rust `validate` 与
      `run-value`，3 帧 CPU Buffer 输出与输入逐帧一致。
- [ ] Python 单元测试、Rust 测试、Studio bridge 契约测试通过。
