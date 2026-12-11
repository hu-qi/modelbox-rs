# Issue #100 — 方案设计（plan）

## 1. 数据集获取与校验

`scripts/fetch-yolov8n-demo.sh` 当前只支持官方 URL。本 Issue 在**不改变钉死 SHA 校验**的前提下
增加镜像回退：模型先试 `huggingface.co`，失败后回退 `https://hf-mirror.com/webml/yolov8n/resolve/main/onnx/yolov8n.onnx`；
两者都必须通过 SHA256 校验才落地。图像仍走 `raw.githubusercontent.com`，用 git blob 校验。

回退不改变文件内容（同 SHA256），因此数据集仍是钉死的，可复现性不受影响。

## 2. 同机 A/B 取证（先 A/B，再切默认）

```
MODELBOX_LETTERBOX_RESAMPLER=opencv_linear \
  cargo run --release -p modelbox-cli --features onnx -- detect-yolov8 ... --trace-dir rust-trace
```

- 参考侧：`scripts/reference_yolov8n.py --dump-dir ref-dump --out ref.json`（OpenCV `INTER_LINEAR`）。
- 对比：`scripts/compare_yolov8n_reference.py --worst-pixels 5`，全轴检查。
- 不通过 → 用 `--worst-pixels` 输出定位残差（半像素对齐 / 色域 / padding），**不放宽容差**。

## 3. 默认值切换

`crates/modelbox-cli/src/yolo_infer.rs`：

- `selected_resampler()`：默认返回 `Resampler::OpenCvLinear`；
  env `MODELBOX_LETTERBOX_RESAMPLER=triangle`（或 `image` / `tri`）显式回切 `Triangle`，
  其余未知值同样回切 `Triangle` 并保证行为可预测（避免静默拼写错误改变数值基线）。
- trace / warning 文案：`resize_filter` 由 `triangle_approximation_of_cv2_linear` 改为
  `opencv_inter_linear_half_pixel`，`preprocess.resize` 由 `image::FilterType::Triangle`
  改为与所选实现一致的描述。
- 保留 4 条重采样单测，并补一条「默认值 = OpenCvLinear，env=triangle 回切」的契约单测。

## 4. 回归验证

- 五框 golden：`python3 scripts/verify-yolov8n-demo.py <detect-json>`（±8 px / ±0.03 不变）。
- Rust 单测：`cargo test -p modelbox-cli --features onnx`。

## 5. 文档与归档

- `docs/yolov8n-reference-comparison.md` 新增「2026-12-11 Linux aarch64 同机 OpenCV 重采样」段，
  记录主机、版本、命令、逐轴数字与 worst-pixel 分布。
- `benchmarks/references/` 归档本次对照 JSON / Markdown 与 summary。
- `docs/TODO.md` P1-01 状态更新为完成（仅在数值与 golden 都通过时）。