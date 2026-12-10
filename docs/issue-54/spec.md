# Issue 54 (P1-02) — labeled detection subset and mAP baseline

## Requirement

Build a license-clear labeled object-detection subset and a correct COCO-style
evaluation pipeline that reports precision/recall, mAP@0.5 and mAP@0.5:0.95.
A single photograph with five boxes (`bus.jpg`) is not an mAP proof.

Acceptance (from the Issue body):

- Small, hand-checkable unit cases.
- Output precision/recall, mAP@0.5 and mAP@0.5:0.95, cross-checked against an
  independent tool fed the same predictions.
- A deterministic CI smoke plus a re-runnable full evaluation.

## Scope and licensing decision

- The committed labeled subset is **self-authored synthetic imagery metadata**
  (boxes only, no third-party pixels) released under **CC0-1.0**. It is a
  deterministic, hand-checkable conformance fixture, not a claim about a real
  model's accuracy.
- The evaluator consumes one self-contained JSON document that carries the
  dataset metadata (name, license, provenance), the class mapping, every image
  with its hand-authored ground truth, and the predictions produced by **one
  fixed model/preprocessing setting**. The Rust side never decodes images, so
  evaluation is deterministic and independent of an ONNX session.
- A separate, independent Python implementation of the same COCO definition
  recomputes the report and a comparator asserts numeric agreement. This proves
  the *evaluation algorithm*; running it over a real licensed dataset and the
  pinned YOLOv8n predictions is a documented, re-runnable step (same contract as
  P1-01's same-host reference run) and is not fabricated here.

## Dataset document contract

```jsonc
{
  "dataset": "human readable name",
  "license": "SPDX identifier and redistribution note (required)",
  "provenance": { "...": "free-form, echoed into the report" },
  "expected_image_count": 6,          // optional; must equal images.length
  "classes": ["person", "bus"],       // required, index == class_id
  "images": [
    {
      "id": 1,                         // unique positive integer
      "width": 640, "height": 480,     // positive pixels
      "annotations": [{ "class_id": 0, "bbox": [x1, y1, x2, y2] }],
      "predictions": [{ "class_id": 0, "confidence": 0.95, "bbox": [x1, y1, x2, y2] }]
    }
  ]
}
```

Validation: non-empty `classes` and `license`; unique image ids; positive image
dimensions; `class_id` inside the class mapping; finite confidence in `[0,1]`;
finite `x2>x1`, `y2>y1` boxes inside the image canvas; optional
`expected_image_count` matched against the actual image count.

## Evaluation definitions

- Predictions of a class are pooled across images and sorted by descending
  confidence (ties broken by image id, then document order, for determinism).
- Greedy matching per image and class: a prediction is a true positive only when
  its IoU with the *best still-unmatched* same-class ground-truth box in the same
  image is `>=` the current threshold; otherwise it is a false positive. A
  prediction can never match a box in another image.
- IoU thresholds: `0.50, 0.55, ..., 0.95` (10 thresholds).
- Precision/recall are cumulative over the confidence-sorted predictions.
- Average precision uses the COCO 101-point interpolation: for every recall level
  `r in {0.00, 0.01, ..., 1.00}`, take the maximum precision at recall `>= r`,
  then average the 101 values.
- Classes with no ground truth are reported but excluded from the mean, matching
  the COCO convention. mAP@0.5 is the mean AP at 0.5; mAP@0.5:0.95 is the mean of
  the ten per-threshold means.
- No maxDets truncation is applied: every supplied prediction is evaluated, and
  the report states this explicitly.

## Non-goals

- No third-party image redistribution inside the repository.
- No claim that the synthetic conformance fixture measures a trained model.
- No area-range (small/medium/large) AP buckets, segmentation, keypoints, or
  crowd/ignore regions.