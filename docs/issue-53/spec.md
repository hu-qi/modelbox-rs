# Issue 53 (P1-01) — independent ONNX reference comparison

## Requirement

Compare the pinned YOLOv8n ONNX pipeline against an independent reference
toolchain on a fixed photograph, pinning both the raw ONNX logits/boxes and the
post-NMS class/score/source-xyxy, and produce a traceable numeric difference
report. If both sides share ONNX Runtime, say so explicitly: the claim is
independent pre/postprocessing, not an independent ONNX kernel oracle.
Acceptance: source/version/license/model+image SHA/environment/thresholds
traceable; automated score/box/class difference report; the Rust `Triangle` vs
OpenCV `INTER_LINEAR` pixel-level input error analysed with explicit tolerances;
no implicit threshold relaxation.

## Design

- `scripts/reference_yolov8n.py`: independent Python/OpenCV/ONNX Runtime
  pipeline (Ultralytics letterbox arithmetic, TOP-1 class per anchor,
  confidence filter, xywh->xyxy clipping, class-aware greedy NMS, inverse
  letterbox). Emits a JSON record with provenance, environment, geometry,
  tensor SHA256 + statistics, top-20 raw candidates and post-NMS detections;
  `--dump-dir` writes raw f32 binaries for element-wise comparison.
- `detect-yolov8 ... --trace-dir DIR` (Rust): writes the same
  `preprocess-chw-f32.bin` / `raw-output-f32.bin` / `trace.json` triple so the
  comparison is symmetric and no inference behaviour changes.
- `scripts/compare_yolov8n_reference.py`: stdlib-only comparator over
  provenance, geometry, raw statistics, raw binaries and post-NMS detections;
  JSON + Markdown report; explicit tolerance table with rationale.
- CI job on `onnx-cpu` runs both sides on the same host and asserts structural
  and post-NMS axes.

## Non-goals

- Not an independent ONNX operator kernel oracle (same ORT graph both sides).
- Not an mAP/labelled accuracy evaluation.
- No Rust ONNX runtime version change, no model or image change.

## Acceptance mapping

| criterion | evidence |
| --- | --- |
| provenance traceable | record `provenance` + `tools` in the committed reference record |
| automated numeric report | comparator + committed JSON/Markdown report + CI job |
| Triangle vs INTER_LINEAR analysis | `docs/yolov8n-reference-comparison.md` filter attribution section |
| no implicit relaxation | explicit tolerance table with rationale; 8 px first-party gate untouched |