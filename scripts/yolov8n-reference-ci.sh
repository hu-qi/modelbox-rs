#!/usr/bin/env bash
# Run the YOLOv8n independent reference comparison end to end on one host.
#
# Requires: cargo (onnx feature deps), python3 with numpy, opencv-python-headless
# and onnxruntime, plus the pinned model/image from scripts/fetch-yolov8n-demo.sh.
#
# Usage: scripts/yolov8n-reference-ci.sh [model.onnx] [image.jpg]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODEL="${1:-${ROOT}/benchmarks/datasets/detection/yolov8n.onnx}"
IMAGE="${2:-${ROOT}/benchmarks/datasets/detection/bus.jpg}"
WORK="${TMPDIR:-/tmp}/yolov8n-reference-$$"
mkdir -p "${WORK}/reference-dump" "${WORK}/trace-dump"
trap 'rm -rf "${WORK}"' EXIT

for path in "${MODEL}" "${IMAGE}"; do
  [[ -f "${path}" ]] || { echo "missing pinned input: ${path}" >&2; exit 1; }
done

python3 "${ROOT}/scripts/reference_yolov8n.py" \
  --model "${MODEL}" --image "${IMAGE}" \
  --out "${WORK}/reference.json" --dump-dir "${WORK}/reference-dump"

(cd "${ROOT}" && cargo run -q -p modelbox-cli --features onnx -- detect-yolov8 \
  "${MODEL}" "${IMAGE}" 0.25 0.45 --trace-dir "${WORK}/trace-dump" \
  > "${WORK}/rust-detections.json")

python3 "${ROOT}/scripts/compare_yolov8n_reference.py" \
  --reference "${WORK}/reference.json" --trace "${WORK}/trace-dump/trace.json" \
  --model "${MODEL}" --image "${IMAGE}" \
  --reference-dump "${WORK}/reference-dump" --trace-dump "${WORK}/trace-dump" \
  --json "${WORK}/comparison.json" --markdown "${WORK}/comparison.md"

python3 - "${WORK}" <<'PY'
import json
import pathlib
import sys

work = pathlib.Path(sys.argv[1])
report = json.loads((work / "comparison.json").read_text(encoding="utf-8"))
axes = {item["axis"]: item for item in report["checks"]}
structural = [
    "provenance.model_sha256",
    "provenance.image_sha256",
    "provenance.image_git_blob",
    "letterbox.sample_width",
    "letterbox.sample_height",
    "detection_count",
    "detections.unmatched_reference",
    "detections.unmatched_other",
]
failed = [axis for axis in structural if not axes[axis]["passed"]]
assert not failed, failed
for axis in ("detections.max_box_delta_px", "detections.max_confidence_delta"):
    assert axes[axis]["passed"], axes[axis]
print("reference structural axes: pass")
print("reference numeric axes:", {
    axis: axes[axis]["observed"]
    for axis in ("input_tensor.max_abs", "raw_output.tensor_max_abs",
                 "detections.max_box_delta_px", "detections.max_confidence_delta")
})
print((work / "comparison.md").read_text(encoding="utf-8"))
PY