# Issue #100 — 任务拆解（task）与实际结果

## T1 数据集（钉死 SHA）✅

- [x] `yolov8n.onnx` 取自 `hf-mirror.com`（官方不可达），SHA256 = `190ba5f1…54b4d`
- [x] `bus.jpg` 取自 `raw.githubusercontent.com`，git blob = `40eaaf5c…797fe`（SHA256 `c02019c4…bfbc63`）
- [x] `scripts/fetch-yolov8n-demo.sh` 增加镜像回退（每个来源都必须通过同一 SHA 校验，已实测回退成功）

## T2 同机 A/B 取证（容差不变）

- [x] `reference_yolov8n.py` 产出 `ref.json` + `ref-dump`
- [x] `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear detect-yolov8 --trace-dir trace-cv`
- [x] `input_tensor.max_abs = 0.011765 ≤ 0.02`（**通过**；Triangle 为 0.325490，17.049% 像素超差）
- [x] `detections.max_box_delta_px = 0.4896 ≤ 12`、`max_confidence_delta = 0.002480 ≤ 0.02`（**通过**）
- [ ] `raw_output.tensor_max_abs = 9.9899 > 2.0`（**未通过**，容差未放宽）
- [x] `--worst-pixels` 定位：残余仅 3 个 u8 级（1 级 cv2 定点 vs 浮点、2 级 JPEG 解码差异）；
      控制实验显示更接近的预处理（输入最大差 1 级）仍得 raw 11.08 px → 该轴需位级一致预处理才可达标

## T3 默认值切换 ❌（门槛未满足，未切换）

- [ ] `selected_resampler()` 默认改为 `OpenCvLinear` —— **未实施**：raw 轴与五框 golden 两项门槛未满足
- [ ] trace / warning 文案 —— 未实施（随默认值切换一并处理）
- [ ] 契约单测 —— 未实施

## T4 回归

- [x] `cargo test -p modelbox-cli --features onnx` 通过（默认 Triangle 路径未改动）
- [x] 五框 golden（Triangle，默认值）：通过（0.0001 px / 1.1e-6）
- [ ] 五框 golden（OpenCvLinear）：**失败**，bus 底边 10.544 px > 8 px —— 现有 golden 是 Triangle 时代基线，
      该漂移即文档记录的 near-tied anchor（8169 vs 8189）翻转

## T5 文档与归档 ✅

- [x] `docs/yolov8n-reference-comparison.md` 新增同机 A/B 段（主机、工具、命令、逐轴数字、残差分解）
- [x] `benchmarks/references/` 归档 triangle / opencv-linear 对照与 summary
- [x] `docs/TODO.md` P1-01 记录实际结果（本项保持未勾选）
- [x] `docs/object-detection.md` 注明 `OpenCvLinear` 可经 env A/B、默认仍 Triangle