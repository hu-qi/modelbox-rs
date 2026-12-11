# Object detection plan and interface boundary

## What is implemented

The pure Rust CLI `postprocess-yolo` accepts a serialized `TensorF32` (or a `Runtime::run` Graph JSON result with a single `result.out` tensor) from a YOLOv8/YOLO11 *raw, NMS-free, single-output* detector.

The supported contract is deliberately narrow:

- Shape: `[1, 4 + num_classes, num_candidates]`, channel-first.
- Box channels: center-x, center-y, width, height (`xywh`) in **model input pixels**.
- Remaining channels: one *already activated confidence* per class, no independent objectness multiplication and **no softmax**.
- Choose one highest-scoring class per candidate; filter score using a configurable threshold.
- Convert to `xyxy`, clip to the stated model canvas, suppress overlapping boxes **within the same class**, and limit the count.
- Sort descending confidence, then anchor index; cap pre-NMS work at 3,000 high-confidence candidates to limit CPU complexity.
- Report `class_id`, confidence, `xyxy` and candidate index, explicitly in *model_input_pixels*.

Non-goals: raw YOLOv5 `[1,N,85]` with objectness, YOLO end-to-end `[1,300,6]` with embedded NMS, rotated boxes, segmentation, multi-label-per-anchor output, and batch size > 1. Real model output rank and channel order **must** be checked against the pinned export; name similarity is not validation.

Reference contracts: [Ultralytics ONNX export](https://docs.ultralytics.com/modes/export/) and [Ultralytics YOLO ONNX Runtime example](https://github.com/ultralytics/ultralytics/blob/main/examples/YOLOv8-ONNXRuntime/main.py).

## Functional test

```bash
cargo run -p modelbox-cli -- \
  postprocess-yolo examples/yolo-raw-output.json 640 640 0.25 0.5 10
```

This synthetic fixture contains three candidates and two classes. The adapter should retain the strongest class-0 candidate and a co-located class-1 candidate, but suppress an overlapping lower-scoring class-0 candidate. It uses no real ONNX model or images.

## Next independent acceptance gates

1. Pin a genuinely trained, redistributable and checksum-verified ONNX detection model, its graph outputs, class labels and license.
2. Decode source-image pixels, implement RGB/CHW normalization and **model-specific letterbox** preserving geometric scale and pad metadata. Undo letterbox in output boxes and clip to original-image dimensions.
3. Exercise Graph ONNX inference and adapter together against a licensed actual photograph. Compare boxes/classes/scores to an **independent reference implementation** with numeric tolerances, not merely Graph vs direct ONNX using the same CPU backend.
4. Add a labeled detection dataset and report precision/recall/mAP, with clear preprocessing and IoU definitions. Validate Linux x86_64 and native macOS ARM64.
   - Delivered in Issue #54 as a pure evaluation layer: `modelbox eval-detection-map` implements COCO 101-point mAP over a self-contained labeled-detections document, plus an independent Python reference and a `1e-9` comparator. The committed CC0-1.0 fixture is a hand-checkable conformance subset, not a trained-model accuracy claim; see [detection-map.md](detection-map.md). Feeding a licensed real dataset with pinned YOLOv8n predictions uses the same command and re-runnable document.
5. Measure full file/image-to-detection latency and throughput; the synthetic decoder test is not a model inference or production-stream benchmark.

Current `onnx.cpu` is restricted to *exactly one f32 input and one f32 output*. Multi-output detection models require an adapter/runtime design change before they can run.

## First trained model and actual photograph

```bash
bash scripts/fetch-yolov8n-demo.sh
cargo run --release -p modelbox-cli --features onnx -- \
  detect-yolov8 benchmarks/datasets/detection/yolov8n.onnx \
  benchmarks/datasets/detection/bus.jpg 0.25 0.45
```

The downloader fetches [webml/yolov8n ONNX](https://huggingface.co/webml/yolov8n/blob/main/onnx/yolov8n.onnx) (model SHA256 `190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d`) and [Ultralytics bus.jpg](https://github.com/ultralytics/assets/blob/main/im/bus.jpg) (Git blob SHA1 `40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe`). Downloaded files are not tracked in Git. Model weights have AGPL-3.0 obligations; see the upstream license and obtain commercial licensing where applicable. The verified provenance, redistribution boundary and release compliance checklist are in [licensing.md](licensing.md); the machine-readable manifest is `third_party/asset-manifest.json`.

This narrow end-to-end adapter uses the trained 80-class 640×640 YOLOv8n exporter with a `[1,84,8400]` NMS-free output. It accepts JPEG/PNG input, RGB conversion, 114-letterbox preprocessing, CHW /255 normalization, Rust Graph / ONNX Runtime CPU inference, existing class-aware NMS, and inverse letterbox projection. Outputs include COCO class labels, confidence scores and boxes in **original image pixel space**.

The interpolation is a triangle filter, which approximates but may differ from OpenCV's bilinear implementation. The CI smoke on one sample checks for person+bus; **it does not establish independent reference box agreement or mAP**. Multi-output models and Ultralytics end-to-end NMS exports remain unsupported.

## Observed first-party detection-box golden

The user's 2026-10-11 Apple Silicon Mac mini **release** run detected four people and one bus on the fixed `bus.jpg` photograph. The ten-dimensional MNIST-style checksum is insufficient for object detection: the full five detected boxes and confidences are kept in `benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-bus-observed.json`, including the image dimensions, 640×640 input and the model/image hash provenance.

CI uses `scripts/verify-yolov8n-demo.py` to match detections by **class ID and bounding box** without assuming a stable NMS array order or anchor index. It verifies five expected detections, exact output dimensions and geometry, boxes inside the source-image canvas and tolerance of ±8 original-image pixels per coordinate and ±0.03 absolute confidence. Unit tests intentionally perturb order, boxes, scores and labels to exercise both success and failure. This verifies **numerical regression against the existing implementation**, not correctness against Ultralytics/OpenCV ground truth. Exact source-image box equality is still outstanding. Labeled-detection mAP is now computed by `eval-detection-map` from a labeled-detections document (see [detection-map.md](detection-map.md)); a real licensed subset run still needs to be pinned.

## Pre/post-processing robustness contracts (P1-03)

- **Interpolation**: letterbox resize uses `image::FilterType::Triangle`, an approximation of OpenCV `INTER_LINEAR`. Tests assert deterministic geometry (scaled size, padding, RGB channel order) and never claim pixel-level equality with OpenCV. An OpenCV half-pixel-centre bilinear implementation (`Resampler::OpenCvLinear`) is available behind `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear` for same-machine A/B runs; it is not the default yet (see [yolov8n-reference-comparison.md](yolov8n-reference-comparison.md)).
- **Source-coordinate rounding**: `project_xyxy` keeps f32 source-pixel coordinates and clamps to `[0, source_width] x [0, source_height]`; it does not round or truncate to integers. Degenerate boxes are dropped by the `x2 <= x1 || y2 <= y1` check.
- **Letterbox odd padding**: `pad_left`/`pad_top` use integer floor of `(640 - scaled) / 2`, so an odd remainder leaves one extra pixel on the right/bottom, matching the `round(dw - 0.1)` behavior used by Ultralytics.
- **COCO80**: `class_id` is a direct index into the fixed 80-entry label table defined in `yolo_infer.rs` (0=person … 79=toothbrush).
- **Raw YOLOv8 single output**: `[1, 4 + num_classes, num_predictions]`, channels-first `cx,cy,w,h` in model-input pixels plus already-activated per-class confidences. This adapter is pinned to the 80-class `[1,84,8400]` export; it is not YOLOv5 objectness, end-to-end NMS `[1,300,6]`, segmentation, or batch > 1.
- **RGB/BGR**: input is converted with `to_rgb8()` and written as RGB → CHW; no BGR swap.
- **Supported formats (verified scope only)**: the `image` dependency enables only `jpeg` and `png`, so YOLO image decoding supports JPEG/PNG. MNIST accepts only 28x28 8-bit non-animated grayscale PNG; RGB/RGBA/palette/16-bit inputs are rejected. No GIF/BMP/WebP/TIFF support is claimed.
- **Fixtures**: unit tests cover non-square, odd edge, extreme wide/tall, high resolution, empty/no-target output, threshold boundary, odd letterbox padding, RGB order, box clipping, corrupt/truncated image and JSON files, and zero/oversized dimensions. Abnormal inputs return `Err` or empty detections without panicking.

## Independent reference comparison (P1-01)

`scripts/reference_yolov8n.py` is an independent Python/OpenCV/ONNX Runtime
implementation of the letterbox, decode, class-aware NMS and inverse projection.
`detect-yolov8 ... --trace-dir DIR` dumps the Rust preprocessing tensor and raw
model output (little-endian f32) so both sides can be compared element by
element, and `scripts/compare_yolov8n_reference.py` produces a JSON plus
Markdown difference report against explicit tolerances.

```bash
python3 scripts/reference_yolov8n.py \
  --model benchmarks/datasets/detection/yolov8n.onnx \
  --image benchmarks/datasets/detection/bus.jpg \
  --out reference.json --dump-dir reference-dump
cargo run -p modelbox-cli --features onnx -- detect-yolov8 \
  benchmarks/datasets/detection/yolov8n.onnx \
  benchmarks/datasets/detection/bus.jpg 0.25 0.45 --trace-dir trace-dump
python3 scripts/compare_yolov8n_reference.py \
  --reference reference.json --trace trace-dump/trace.json \
  --model benchmarks/datasets/detection/yolov8n.onnx \
  --image benchmarks/datasets/detection/bus.jpg \
  --reference-dump reference-dump --trace-dump trace-dump \
  --json comparison.json --markdown comparison.md
```

Both sides run the same ONNX graph through ONNX Runtime CPU, so this is an
independent **preprocessing/postprocessing** comparison, not an independent ONNX
kernel oracle. Measured numbers, the near-tied-anchor analysis and the tolerance
rationale are in `docs/yolov8n-reference-comparison.md`. The ±8 px / ±0.03
first-party regression gate above is unchanged.
