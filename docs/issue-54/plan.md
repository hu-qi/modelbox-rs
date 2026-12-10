# Issue 54 — plan and task breakdown

## Plan

1. Define the labeled-detections JSON contract and the COCO-style evaluation
   rules (greedy per-image/class IoU matching, confidence sorting, 101-point AP).
2. Implement the pure Rust `eval-detection-map` CLI module with strict dataset
   validation (license, class mapping, image count, box geometry, confidence).
3. Author a CC0-1.0 self-authored conformance fixture that deliberately exercises
   perfect matches, wrong-class predictions, multiple ground-truth boxes, a
   near-duplicate match on the second of two ground truths, a prediction in an
   image with no ground-truth box of its class, and the exact-IoU-0.5 boundary.
   Duplicate detections on one ground truth and cross-image isolation are
   covered by the Rust and Python unit tests.
4. Implement an independent, dependency-free Python reference evaluator and a
   comparator asserting Rust vs Python agreement within an explicit tolerance.
5. Add Rust unit tests (hand-checkable expected AP values) and Python unit tests.
6. Record the synthetic baseline JSON and document scope, contracts and the
   re-runnable real-model path; wire deterministic coverage through the existing
   `cargo test` / `python3 -m unittest` CI steps.
7. Run `cargo fmt`, `cargo clippy`, `cargo test` and the Python suite; open the PR.

## Tasks

- [x] `crates/modelbox-cli/src/detection_map.rs` + `main.rs` command wiring
- [x] `benchmarks/fixtures/detection-map-handcheck.json` (CC0-1.0)
- [x] `scripts/detection_map_reference.py` (independent implementation)
- [x] `scripts/compare_detection_map.py` (Rust vs Python comparator)
- [x] `scripts/tests/test_detection_map_reference.py`
- [x] `benchmarks/baselines/2026-12-10-detection-map-handcheck.json`
- [x] `docs/detection-map.md` + `docs/TODO.md` progress note
- [x] Rust + Python unit tests, clippy/fmt clean

## Verification

- `cargo test -p modelbox-cli detection_map::tests`
- `cargo run -p modelbox-cli -- eval-detection-map benchmarks/fixtures/detection-map-handcheck.json 0.5`
- `python3 scripts/detection_map_reference.py benchmarks/fixtures/detection-map-handcheck.json`
- `python3 scripts/compare_detection_map.py rust-report.json python-report.json 1e-9`
- `python3 -m unittest discover -s scripts/tests -p 'test_detection_map_reference.py'`

The existing CI already runs `cargo test --workspace --all-targets` and
`python3 -m unittest discover -s scripts/tests`, so both test sets are a
deterministic smoke gate without editing the workflow file.