# Labeled detection subset and mAP evaluation (P1-02)

`modelbox eval-detection-map` scores a fixed set of object-detection
predictions against hand-authored ground truth and reports precision/recall,
mAP@0.5 and mAP@0.5:0.95. A single photograph with five boxes (`bus.jpg`) does
**not** establish mAP; evaluation needs a labeled subset and a reproducible
evaluation definition.

## What the committed subset is, and is not

- **License:** `benchmarks/fixtures/detection-map-handcheck.json` is released
  under **CC0-1.0**. All boxes and canvases are self-authored by the
  modelbox-rs contributors; no third-party image pixels are stored or
  redistributed. The document carries its license and provenance inline and the
  evaluator rejects a document without a non-empty `license`.
- **Purpose:** it is a *hand-checkable conformance fixture* for the evaluator,
  not evidence about a trained model's accuracy. It contains six synthetic
  images (9 ground-truth boxes, 12 predictions) that deliberately exercise
  perfect matches, confidence ordering, wrong-class predictions, two ground
  truths matched by an exact box and a near-duplicate box (IoU 0.98), a
  prediction in an image with no ground-truth box of its class, multiple
  ground-truth boxes and an IoU of exactly 0.50. Duplicate detections on one
  ground truth and cross-image isolation are covered by the Rust and Python
  unit tests rather than this fixture.
- **Real-model use:** replace the fixture with a document that pairs a
  license-clear labeled subset with predictions from the pinned model and the
  same preprocessing settings (for example the `detect-yolov8` output boxes).
  The evaluator does not decode images, so a real run is deterministic once the
  prediction document is fixed.

## Input contract

One self-contained JSON document:

```jsonc
{
  "dataset": "human readable name",
  "license": "SPDX identifier and redistribution note (required)",
  "provenance": { "...": "free-form, echoed into the report" },
  "expected_image_count": 6,          // optional; must equal images.length
  "classes": ["person", "bus"],       // required; index == class_id
  "images": [
    {
      "id": 1,                          // unique nonnegative integer
      "width": 640, "height": 480,      // positive pixels
      "annotations": [{ "class_id": 0, "bbox": [x1, y1, x2, y2] }],
      "predictions": [{ "class_id": 0, "confidence": 0.95, "bbox": [x1, y1, x2, y2] }]
    }
  ]
}
```

Boxes are `[x1, y1, x2, y2]` in **original-image pixels** with `x2>x1`, `y2>y1`
and both coordinates inside the image canvas. `class_id` indexes `classes`.
Validation also rejects duplicate image ids, a mismatched
`expected_image_count`, non-finite coordinates and confidence outside `[0, 1]`.

## Evaluation definition

- Predictions of a class are pooled across images and sorted by descending
  confidence. Ties break deterministically by image id, then document order.
- Greedy matching per image and class: a prediction is a true positive only when
  its IoU with the best **still-unmatched** same-class box *in the same image*
  reaches the current threshold (`>=`); otherwise it is a false positive. A
  prediction can never match a box in another image.
- IoU thresholds: 0.50, 0.55, ..., 0.95 (10 thresholds).
- Precision/recall are cumulative over the confidence-sorted predictions.
- AP is the COCO **101-point interpolated** average precision: for each recall
  level `0.00..=1.00` step `0.01`, take the maximum precision at recall `>= r`,
  then average the 101 values.
- mAP@0.5 is the mean AP at IoU 0.50 over classes that have ground truth;
  mAP@0.5:0.95 is the mean of the ten per-threshold means.
- Classes with no ground truth are reported (`evaluated: false`, `ap50_95: null`)
  but excluded from the mean.
- No maxDets truncation is applied; every supplied prediction is evaluated.

The evaluator also prints the micro-averaged precision/recall curve at IoU 0.50
and a per-class `precision_recall_at_iou_50` curve. In the micro-averaged
`overall_precision_recall_at_iou_50` curve, a prediction whose class has no
ground truth can never match and therefore counts as a false positive, lowering
overall precision; this differs from the per-class mAP, where classes without
ground truth are excluded from the mean.

## Commands

```bash
# Rust evaluator (gate on mAP@0.5 >= 0.5)
cargo run -p modelbox-cli -- \
  eval-detection-map benchmarks/fixtures/detection-map-handcheck.json 0.5

# Independent Python reference implementation
python3 scripts/detection_map_reference.py \
  benchmarks/fixtures/detection-map-handcheck.json --output /tmp/python-map.json

# Assert Rust and Python agree within 1e-9
python3 scripts/compare_detection_map.py \
  benchmarks/baselines/2026-12-10-detection-map-handcheck.json \
  /tmp/python-map.json 1e-9

# Unit tests
cargo test -p modelbox-cli detection_map::tests
python3 -m unittest discover -s scripts/tests -p 'test_detection_map_reference.py'
```

## Baseline

`benchmarks/baselines/2026-12-10-detection-map-handcheck.json` records the Rust
report for the committed fixture: **mAP@0.5 = 0.875**, **mAP@0.5:0.95 =
0.7819925742574256**, precision/recall included per class. The independent
Python implementation reproduces every numeric field within `1e-9`. The values
describe the synthetic conformance fixture only.

## CI smoke

The existing CI already exercises both layers without a workflow change:

- `cargo test --workspace --all-targets` runs the Rust unit tests, including
  the fixture totals and the exact-AP boundary cases.
- `python3 -m unittest discover -s scripts/tests` runs the Python reference and
  comparator tests, including a full Rust-vs-Python baseline agreement check.

## Non-goals

Area-range (small/medium/large) AP buckets, segmentation, keypoints, crowd/ignore
regions, and image decoding inside the evaluator.

## Independent implementation boundary

`scripts/detection_map_reference.py` is a separate, dependency-free Python
implementation of the same documented definition; it does not import Rust code or
share an ONNX session. The comparator proves that the two implementations agree
on identical inputs. It is an independent evaluation-algorithm check, not an
independent ground-truth oracle for a trained model; producing predictions with
a real licensed dataset and pinning that document is the remaining
reproducibility step.