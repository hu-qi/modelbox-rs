# Issue 53 — task

Implement an independent YOLOv8n ONNX reference comparison for the pinned
`bus.jpg` fixture and ship a traceable numeric difference report.

Deliverables:

- `scripts/reference_yolov8n.py` — independent Python/OpenCV/ONNX Runtime pipeline.
- `scripts/compare_yolov8n_reference.py` — dependency-free comparator with
  explicit tolerances and JSON/Markdown reports.
- `crates/modelbox-cli/src/yolo_trace.rs` + `detect-yolov8 --trace-dir` — Rust
  trace dump of preprocessing and raw output tensors.
- `scripts/tests/test_reference_yolov8n.py`, `scripts/tests/test_compare_yolov8n_reference.py`.
- `benchmarks/references/` reference record and comparison report.
- `docs/yolov8n-reference-comparison.md` analysis.
- CI job for the same-host comparison.

Scope guard: the comparison isolates preprocessing/postprocessing. It does not
claim an independent ONNX kernel oracle, model accuracy or mAP.