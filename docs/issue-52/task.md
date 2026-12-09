# Task: Issue #52（P0-05）

- [ ] Task 1: core 增加 `OnnxCpuFlowUnit::load_from_memory`
  - Acceptance: feature `onnx` 下可从内存字节构建 FlowUnit；`load()` 行为与既有完全一致。
  - Verify: `cargo test -p modelbox-cli --features onnx`（新增集成测试用 examples/mnist.onnx 校验 load 与 load_from_memory 推理一致）。
  - Files: crates/modelbox-core/src/onnx_cpu.rs、crates/modelbox-core/tests/（如需集成测试）。

- [ ] Task 2: `bench-detect-yolov8` cold start 三项计时
  - Acceptance: 输出 `cold_start_ms`（model_disk_read_ms / onnx_session_create_ms / graph_compile_ms / total_cold_start_ms）与 `cold_start_reported_separately: true`；稳态四阶段与既有字段不变；单测覆盖 cold start JSON 组装。
  - Verify: `cargo test -p modelbox-cli`；有模型时命令冒烟（Linux 数据不作基线）。
  - Files: crates/modelbox-cli/src/bench_yolo.rs。

- [ ] Task 3: 基线对照脚本
  - Acceptance: 逐阶段 mean/p50/p95 对照 + delta% + 总均值 verdict（improved/regressed/within_noise）；形状/阈值不一致拒绝对照；`--json-out` 归档；固定输出"非实测视频 FPS"声明。
  - Verify: `pytest scripts/tests/test_compare_yolov8_baseline.py -q`。
  - Files: scripts/compare-yolov8-baseline.py、scripts/tests/test_compare_yolov8_baseline.py。

- [ ] Task 4: 文档与门槛
  - Acceptance: README 增补 cold start 拆分说明、复测对照流程、维护者补录门槛；TODO P0-05 注记工具就绪且不勾选。
  - Verify: 人工核对命令可复制执行。
  - Files: benchmarks/README.md、docs/TODO.md。

- [ ] Task 5: 自审查 + 提交 + PR
  - Acceptance: 五轴自审查通过；原子提交；建 PR（base main）；Issue 评论；A2A QA。
  - Verify: `grape git-repo pulls create` 成功；A2A handoff 返回 2xx。
