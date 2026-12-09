# Issue 53 — plan and task breakdown

## Plan

1. Read the pinned YOLOv8n Rust pipeline (letterbox, decode, NMS, projection) and
   the existing first-party golden record.
2. Write the independent Python reference; verify pinned model/image SHA256 and
   Git blob before running.
3. Write the stdlib-only comparator with explicit tolerances and both output
   formats.
4. Add the Rust trace dump (`--trace-dir`) so the Rust side can be compared
   element by element.
5. Add unit tests for the reference helpers and the comparator (dependency-free).
6. Run the reference against the archived golden, analyse the result, write the
   report document.
7. Add the same-host CI job; run the existing suite; open the PR.

## Tasks

- [x] Reference pipeline `scripts/reference_yolov8n.py`
- [x] Comparator `scripts/compare_yolov8n_reference.py`
- [x] Rust trace dump `crates/modelbox-cli/src/yolo_trace.rs` + `--trace-dir`
- [x] Unit tests `scripts/tests/test_reference_yolov8n.py`, `test_compare_yolov8n_reference.py`
- [x] Reference record + comparison report committed under `benchmarks/references/`
- [x] Report document `docs/yolov8n-reference-comparison.md`
- [x] Same-host comparison script `scripts/yolov8n-reference-ci.sh`
- [ ] CI workflow wiring (blocked: automation token lacks GitHub `workflow` scope)
- [ ] First same-host Rust trace numeric run (CI, after merge)

## Verification

- `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`
- `python3 scripts/reference_yolov8n.py --model ... --image ... --out ... --dump-dir ...`
- `python3 scripts/compare_yolov8n_reference.py --reference ... --golden ...`
- `bash scripts/yolov8n-reference-ci.sh` (needs cargo + numpy/cv2/onnxruntime)
- CI: `cargo test -p modelbox-cli --features onnx yolo_trace::tests`, clippy, fmt