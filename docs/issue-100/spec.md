# Issue #100 — 用 OpenCV 重采样重跑同机对照并切换默认值（spec）

## 目标

在**钉死数据集**上用 `Resampler::OpenCvLinear`（OpenCV `INTER_LINEAR` 半像素中心约定）
重跑同机参考对照；一旦 `input_tensor.max_abs <= 0.02` 且 `raw_output` 两轴在**不改容差**
的前提下通过，就把 `detect-yolov8` 的默认重采样从 `Triangle` 切换为 `OpenCvLinear`，
并保持 CI 的五框 golden 通过。本 Issue 闭环 P1-01「与独立 ONNX Runtime 参考的可复现一致性」。

## 范围

### In scope

- 获取钉死数据集并按 SHA 校验：
  - `yolov8n.onnx` SHA256 `190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d`；
  - `bus.jpg` git blob `40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe`
    （SHA256 `c02019c4979c191eb739ddd944445ef408dad5679acab6fd520ef9d434bfbc63`）。
  - 官方 URL 优先；不可达时用 `hf-mirror.com` 同 SHA 文件回退。
- 以 `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear` 跑
  `reference_yolov8n.py` → `detect-yolov8 --trace-dir` → `compare_yolov8n_reference.py` 三段链路，
  含 `--worst-pixels` 逐像素定位。
- 通过后切换 `selected_resampler()` 默认值到 `OpenCvLinear`，**保留**
  `MODELBOX_LETTERBOX_RESAMPLER` 可回切 `triangle`，并同步 trace / warning 中的重采样描述。
- 跑 `scripts/verify-yolov8n-demo.py` 确认五框 golden 仍通过；
  跑 `cargo test -p modelbox-cli --features onnx`。
- 在 `docs/yolov8n-reference-comparison.md` 记录新的同机数字与主机信息。

### Out of scope

- 不放宽 `DEFAULT_TOLERANCES`（`input_pixel_max_abs` 保持 `0.02`）。
- 不改模型 / 图像的固定 SHA，不引入新的容忍阈值。
- 不做 mAP / 带标注精度评估。
- 不合并 PR（由人工审批）。

## 验收标准

- [ ] 数据集 SHA 校验通过（模型 SHA256、图像 git blob）。
- [ ] `compare_yolov8n_reference.py` 全轴通过：`input_tensor.max_abs <= 0.02`、`raw_output` 轴通过，容差不变。
- [ ] 默认值切换后 `python3 scripts/verify-yolov8n-demo.py` 五框 golden 仍通过。
- [ ] `cargo test -p modelbox-cli --features onnx` 通过（含 4 条重采样单测）。
- [ ] `docs/yolov8n-reference-comparison.md` 记录新同机数字与主机信息。
- [ ] 若未通过：`--worst-pixels` 定位结论 + 未放宽容差。

## 非目标表述

两侧共用同一 ONNX 图与 ONNX Runtime CPU，因此这是**独立前后处理**对照，
不是独立 ONNX 内核算子 oracle，也不是 mAP / 标注精度证明。