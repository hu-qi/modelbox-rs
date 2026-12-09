# Spec: Issue #52（P0-05）端到端阶段复测与 cold start 拆分统计

## Objective

为 `bench-detect-yolov8` 增加 cold start（磁盘加载 / ORT Session 建立 / Graph 编译）三项独立计时，并提供可复现的复测对照工具，使维护者能在 Mac Release 上：

1. 复跑 30 次测量、5 次预热的阶段基准，与既有基线
   `benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-release-stages.json`（总均值 28.9208 ms）
   逐阶段对照（含总均值、P50、P95），得出优化是否改善文件到框时间的结论；
2. 单独报告 cold start 三项耗时，不与已预热单张延迟混淆；
3. 明确 `1000/mean_ms` 只是顺序请求倒推估计，不是实测视频 FPS。

本环境为 Linux 容器、无 Mac 与外部模型二进制，故只交付测量能力、对照脚本与文档门槛，
Mac Release 实测数据由维护者按 README 命令补录（Issue 硬件依赖条款）。

## Tech Stack

- Rust workspace（`crates/modelbox-core`、`crates/modelbox-cli`），feature `onnx`（ort 2.0.0-rc.13）。
- Python 3 对照脚本 + pytest（`scripts/`、`scripts/tests/` 惯例）。
- 不新增任何第三方依赖。

## Commands

```bash
# Mac Release 复测（维护者执行）
bash scripts/fetch-yolov8n-demo.sh
cargo run --release -p modelbox-cli --features onnx -- \
  bench-detect-yolov8 benchmarks/datasets/detection/yolov8n.onnx \
  benchmarks/datasets/detection/bus.jpg 30 5 > yolo-rerun-release.json

# 复测 vs 基线逐阶段对照
python3 scripts/compare-yolov8-baseline.py \
  --baseline benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-release-stages.json \
  --rerun yolo-rerun-release.json

# 测试
cargo test -p modelbox-cli
cargo test -p modelbox-cli --features onnx
python3 -m unittest discover -s scripts/tests -p 'test_*.py'
```

## Project Structure

- `crates/modelbox-core/src/onnx_cpu.rs` — 新增 `load_from_memory`（磁盘读与 Session 建立可拆分计时）。
- `crates/modelbox-cli/src/bench_yolo.rs` — cold start 三项计时 + 输出 JSON 新增 `cold_start_ms` 块。
- `scripts/compare-yolov8-baseline.py` — 基线对照脚本（新文件）。
- `scripts/tests/test_compare_yolov8_baseline.py` — 对照脚本单测（新文件）。
- `benchmarks/README.md`、`docs/TODO.md` — 复测流程、cold start 边界与 FPS 声明文档。
- `docs/issue-52/` — 本 spec/plan/task。

## Code Style

沿用仓库既有风格：Rust 单测置于同文件 `#[cfg(test)] mod tests`；
JSON 输出字段 snake_case 并带语义化命名（如 `estimated_sequential_images_per_second_from_mean`）；
Python 脚本与 `scripts/verify-yolov8n-demo.py` 同风格（argparse + 类型注解 + main()）。

## Testing Strategy

- Rust：`bench_yolo` 纯函数单测（cold start JSON 组装、字段语义）；
  `onnx_cpu::load_from_memory` 用 `examples/mnist.onnx`（仓库内置、MIT）做 onnx-feature 集成验证。
- Python：unittest 覆盖对照计算（delta%/verdict）、可比性校验（形状/阈值不一致即拒绝）、
  基线无 cold start 字段时的 N/A 展示、时间字段只做范围断言（防偶发）。
- Linux 容器内跑 `bench-detect-yolov8` 需外部 YOLO 模型（AGPL，不入库），
  仅在可下载时做冒烟验证，其数据不作为 Mac 基线。

## Boundaries

- Always: 保持既有 JSON 字段向后兼容；cold start 只测一次且在 warmup 之前；单测全绿才提交。
- Ask first: 更改既有字段语义、修改其他 benchmark 命令（本 spec 范围外）。
- Never: 伪造 Mac 实测数据；把 `1000/mean_ms` 写成实测视频 FPS；改动与 Issue #52 无关的代码。

## Success Criteria

- [ ] `bench-detect-yolov8` 输出新增 `cold_start_ms`（model_disk_read/onnx_session_create/graph_compile 三项独立毫秒值与总计时），并明确 `cold_start_reported_separately`，稳态阶段字段不变。
- [ ] `scripts/compare-yolov8-baseline.py` 输出逐阶段 mean/p50/p95 对照（delta、delta%）、总均值结论（improved/regressed/within_noise）与"非实测视频 FPS"声明；提供 `--json-out`。
- [ ] 文档给出可复现命令与维护者补录门槛；`docs/TODO.md` P0-05 保持未勾选（无 Mac 实测证据，不伪造）。
- [ ] `cargo test -p modelbox-cli`（含 `--features onnx`）与 `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` 全绿。

## Open Questions

无（Issue Spec 明确：无硬件时交付脚本/门槛，数据由维护者补录）。
