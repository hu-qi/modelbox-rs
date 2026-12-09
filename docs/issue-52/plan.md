# Plan: Issue #52（P0-05）

## 组件与依赖顺序

1. **core 能力**（先行）：`OnnxCpuFlowUnit::load_from_memory(&[u8])` — 让磁盘读取与 ORT Session 建立可分别计时；
   `load()` 重构为共用同一 Session 校验，行为不变。
2. **CLI 测量**：`bench_yolo::run` 在任何 warmup/计时循环之前按序测量
   ①`fs::read(model_path)` ②`load_from_memory` ③`runtime.compile(&graph)`，
   输出 `cold_start_ms` 块 + `cold_start_reported_separately: true`；稳态四阶段与既有字段完全不变。
3. **对照脚本**：`scripts/compare-yolov8-baseline.py`（读基线+复测 JSON → 逐阶段对照表 → verdict）。
4. **文档**：`benchmarks/README.md`（cold start 章节 + 复测流程 + FPS 边界）、`docs/TODO.md`（P0-05 注记工具就绪）。

## 关键设计决策

- **拆分方式**：`commit_from_memory`（ort 2.0.0-rc.13 已确认存在）替代 `commit_from_file`，
  使"磁盘加载"= `std::fs::read` 计时、"Session 建立"= builder 提交计时。两者在旧 `load()` 中本为一体，
  现按 P0-05 要求拆开报告，不影响稳态测量。
- **cold start 单次性**：每进程只有一次真实冷启动；测量放在 warmup 之前，
  输出标注 `measured_once: true`、`before_warmup: true`，防止与预热后单张延迟混淆。
- **可比性门槛**：对照脚本强制校验 `model_shape`/`output_shape`/`thresholds`/阶段集合一致，
  不一致即报错退出（不同 workload/硬件不可比，宁可拒绝对照也不产出误导结论）。
- **verdict 阈值**：默认噪声容差 ±5%（可 `--noise-tolerance-pct` 调整），
  总均值 mean 的 delta% 超出容差下降为 improved、上升为 regressed，以内为 within_noise；
  同时列出 p50/p95 供人工判断（不自动下结论）。
- **FPS 边界**：结论 JSON 固定携带 `is_measured_video_fps: false` 与说明字段，
  对应验收标准第三条。

## 风险与缓解

- 容器无 Mac/模型 → Linux 冒烟 + 单测覆盖；Rust onnx 集成测试用仓库内置 `examples/mnist.onnx`。
- `commit_from_memory` 与 `commit_from_file` 语义差异（ORT 内部拷贝字节）→ 集成测试比对
  `load()` 与 `load_from_memory()` 的推理输出一致性。
- 阶段字段向后兼容 → 只新增字段不改名不删除；既有基线 JSON 可直接被对照脚本消费。

## 验证检查点

- 每个 commit 后：`cargo test -p modelbox-cli`（默认 feature，快速回归）。
- core/cli 改动完成后：`cargo test -p modelbox-cli --features onnx`。
- 脚本完成后：`python3 -m unittest discover -s scripts/tests -p 'test_*.py'`。
- 文档完成后：人工核对命令可复制执行、与既有 README 章节衔接。
