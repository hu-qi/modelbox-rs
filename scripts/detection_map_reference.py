#!/usr/bin/env python3
"""Independent, dependency-free COCO-style detection mAP evaluator.

This is a deliberately separate implementation of the same evaluation contract
documented in ``docs/detection-map.md`` so the Rust ``eval-detection-map`` report
can be cross-checked without sharing code, dependencies or an ONNX session.

Input: one self-contained JSON document with ``classes`` and ``images`` (each
image carries hand-authored ``annotations`` and one fixed prediction set).
Output: JSON with precision/recall, per-class AP, mAP@0.5 and mAP@0.5:0.95.

The implementation intentionally matches the Rust report field by field:
greedy per-image/class IoU matching, confidence sorting with a deterministic
tie-break, and the COCO 101-point interpolated average precision. Classes with
no ground truth are reported but excluded from the mean. No maxDets truncation
is applied.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from typing import Any

IOU_THRESHOLDS = [0.50, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80, 0.85, 0.90, 0.95]
RECALL_STEPS = 100
BOX_EPSILON = 1e-6


def box_area(box: list[float]) -> float:
    return max(0.0, box[2] - box[0]) * max(0.0, box[3] - box[1])


def iou(a: list[float], b: list[float]) -> float:
    left = max(a[0], b[0])
    top = max(a[1], b[1])
    right = min(a[2], b[2])
    bottom = min(a[3], b[3])
    intersection = max(0.0, right - left) * max(0.0, bottom - top)
    union = box_area(a) + box_area(b) - intersection
    if union <= 0.0:
        return 0.0
    return intersection / union


def average_precision(precision: list[float], recall: list[float]) -> float:
    if not precision:
        return 0.0
    # Suffix maximum of precision, independent of the Rust implementation.
    suffix_max = [0.0] * len(precision)
    running = 0.0
    for index in range(len(precision) - 1, -1, -1):
        running = max(running, precision[index])
        suffix_max[index] = running
    total = 0.0
    cursor = 0
    for step in range(RECALL_STEPS + 1):
        level = step / RECALL_STEPS
        while cursor < len(recall) and recall[cursor] < level:
            cursor += 1
        if cursor < len(recall):
            total += suffix_max[cursor]
    return total / (RECALL_STEPS + 1)


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(f"detection mAP: {message}")


def _as_usize(value: Any, context: str) -> int:
    _require(isinstance(value, int) and not isinstance(value, bool) and value >= 0,
             f"{context} must be a nonnegative integer")
    return value


def _as_finite(value: Any, context: str) -> float:
    _require(isinstance(value, (int, float)) and not isinstance(value, bool),
             f"{context} must be a number")
    number = float(value)
    _require(math.isfinite(number), f"{context} must be finite")
    return number


def parse_box(value: Any, width: int, height: int, context: str) -> list[float]:
    _require(isinstance(value, list) and len(value) == 4,
             f"{context}.bbox must hold exactly four coordinates")
    box = [_as_finite(raw, f"{context}.bbox[{index}]") for index, raw in enumerate(value)]
    x1, y1, x2, y2 = box
    _require(x2 > x1 and y2 > y1, f"{context}.bbox must satisfy x2>x1 and y2>y1")
    _require(x1 >= -BOX_EPSILON and y1 >= -BOX_EPSILON
             and x2 <= width + BOX_EPSILON and y2 <= height + BOX_EPSILON,
             f"{context}.bbox must lie within the {width}x{height} image canvas")
    return [max(0.0, x1), max(0.0, y1), min(float(width), x2), min(float(height), y2)]


def parse_class_id(value: Any, class_count: int, context: str) -> int:
    class_id = _as_usize(value, f"{context}.class_id")
    _require(class_id < class_count,
             f"{context}.class_id {class_id} is outside the {class_count}-entry class mapping")
    return class_id


def parse_dataset(document: dict[str, Any]) -> dict[str, Any]:
    _require(isinstance(document, dict), "root must be a JSON object")
    license_text = document.get("license")
    _require(isinstance(license_text, str) and license_text.strip() != "",
             "root.license is required and must state the dataset license/redistribution scope")

    classes = document.get("classes")
    _require(isinstance(classes, list) and len(classes) > 0,
             "root.classes is required and must contain at least one class")
    for index, name in enumerate(classes):
        _require(isinstance(name, str), f"classes[{index}] must be a string")

    images = document.get("images")
    _require(isinstance(images, list) and len(images) > 0,
             "dataset must contain at least one image")
    expected = document.get("expected_image_count")
    if expected is not None:
        _require(_as_usize(expected, "root.expected_image_count") == len(images),
                 f"expected_image_count {expected} does not match the {len(images)} images in the document")

    class_count = len(classes)
    seen_ids: set[int] = set()
    parsed_images: list[dict[str, Any]] = []
    for image_index, raw_image in enumerate(images):
        context = f"images[{image_index}]"
        _require(isinstance(raw_image, dict), f"{context} must be a JSON object")
        image_id = _as_usize(raw_image.get("id"), f"{context}.id")
        _require(image_id not in seen_ids, f"{context}.id {image_id} is duplicated")
        seen_ids.add(image_id)
        width = _as_usize(raw_image.get("width"), f"{context}.width")
        height = _as_usize(raw_image.get("height"), f"{context}.height")
        _require(width > 0 and height > 0, f"{context} dimensions must be positive")

        annotations = raw_image.get("annotations")
        _require(isinstance(annotations, list), f"{context}.annotations is required")
        predictions = raw_image.get("predictions")
        _require(isinstance(predictions, list), f"{context}.predictions is required")

        parsed_annotations = []
        for annotation_index, raw in enumerate(annotations):
            annotation_context = f"{context}.annotations[{annotation_index}]"
            _require(isinstance(raw, dict), f"{annotation_context} must be a JSON object")
            parsed_annotations.append({
                "class_id": parse_class_id(raw.get("class_id"), class_count, annotation_context),
                "bbox": parse_box(raw.get("bbox"), width, height, annotation_context),
            })

        parsed_predictions = []
        for prediction_index, raw in enumerate(predictions):
            prediction_context = f"{context}.predictions[{prediction_index}]"
            _require(isinstance(raw, dict), f"{prediction_context} must be a JSON object")
            confidence = _as_finite(raw.get("confidence"),
                                    f"{prediction_context}.confidence")
            _require(0.0 <= confidence <= 1.0,
                     f"{prediction_context}.confidence must be in [0, 1]")
            parsed_predictions.append({
                "class_id": parse_class_id(raw.get("class_id"), class_count, prediction_context),
                "confidence": confidence,
                "bbox": parse_box(raw.get("bbox"), width, height, prediction_context),
                "order": prediction_index,
            })

        parsed_images.append({
            "id": image_id,
            "width": width,
            "height": height,
            "annotations": parsed_annotations,
            "predictions": parsed_predictions,
        })

    return {
        "name": document.get("dataset", "unnamed detection dataset"),
        "license": license_text,
        "provenance": document.get("provenance", {}),
        "classes": classes,
        "expected_image_count": expected,
        "images": parsed_images,
    }


def sorted_nodes(dataset: dict[str, Any], class_id: int | None) -> list[tuple[float, int, int]]:
    nodes = []
    for image_index, image in enumerate(dataset["images"]):
        for prediction in image["predictions"]:
            if class_id is not None and prediction["class_id"] != class_id:
                continue
            nodes.append((prediction["confidence"], image_index, prediction["order"]))
    nodes.sort(key=lambda node: (
        -node[0],
        dataset["images"][node[1]]["id"],
        node[2],
    ))
    return nodes


def evaluate_class(dataset: dict[str, Any], class_id: int, gt_count: int,
                   nodes: list[tuple[float, int, int]]) -> dict[str, Any]:
    if gt_count == 0:
        return {
            "gt_count": gt_count,
            "tp_at_50": 0,
            "fp_at_50": 0,
            "recall50": 0.0,
            "ap_by_threshold": [0.0 for _ in IOU_THRESHOLDS],
            "precision_curve_50": [],
            "recall_curve_50": [],
        }

    ap_by_threshold = []
    precision_curve_50: list[float] = []
    recall_curve_50: list[float] = []
    tp_at_50 = 0
    fp_at_50 = 0

    for threshold_index, threshold in enumerate(IOU_THRESHOLDS):
        matched = [[False] * len(image["annotations"]) for image in dataset["images"]]
        precision: list[float] = []
        recall: list[float] = []
        tp = 0
        fp = 0
        for _, image_index, order in nodes:
            image = dataset["images"][image_index]
            prediction = image["predictions"][order]
            best_iou = float("-inf")
            best_annotation = None
            for annotation_index, annotation in enumerate(image["annotations"]):
                if annotation["class_id"] != class_id or matched[image_index][annotation_index]:
                    continue
                candidate = iou(prediction["bbox"], annotation["bbox"])
                if candidate > best_iou:
                    best_iou = candidate
                    best_annotation = annotation_index
            if best_annotation is not None and best_iou >= threshold:
                matched[image_index][best_annotation] = True
                tp += 1
            else:
                fp += 1
            precision.append(tp / (tp + fp))
            recall.append(tp / gt_count)
        if threshold_index == 0:
            precision_curve_50 = list(precision)
            recall_curve_50 = list(recall)
            tp_at_50 = tp
            fp_at_50 = fp
        ap_by_threshold.append(average_precision(precision, recall))

    recall50 = tp_at_50 / gt_count if gt_count else 0.0
    return {
        "gt_count": gt_count,
        "tp_at_50": tp_at_50,
        "fp_at_50": fp_at_50,
        "recall50": recall50,
        "ap_by_threshold": ap_by_threshold,
        "precision_curve_50": precision_curve_50,
        "recall_curve_50": recall_curve_50,
    }


def evaluate_overall_at_50(dataset: dict[str, Any]) -> tuple[list[float], list[float]]:
    gt_total = sum(len(image["annotations"]) for image in dataset["images"])
    if gt_total == 0:
        return [], []
    nodes = sorted_nodes(dataset, None)
    matched = [
        [[False] * len(image["annotations"]) for image in dataset["images"]]
        for _ in dataset["classes"]
    ]
    precision: list[float] = []
    recall: list[float] = []
    tp = 0
    fp = 0
    for _, image_index, order in nodes:
        image = dataset["images"][image_index]
        prediction = image["predictions"][order]
        class_id = prediction["class_id"]
        best_iou = float("-inf")
        best_annotation = None
        for annotation_index, annotation in enumerate(image["annotations"]):
            if annotation["class_id"] != class_id or matched[class_id][image_index][annotation_index]:
                continue
            candidate = iou(prediction["bbox"], annotation["bbox"])
            if candidate > best_iou:
                best_iou = candidate
                best_annotation = annotation_index
        if best_annotation is not None and best_iou >= IOU_THRESHOLDS[0]:
            matched[class_id][image_index][best_annotation] = True
            tp += 1
        else:
            fp += 1
        precision.append(tp / (tp + fp))
        recall.append(tp / gt_total)
    return precision, recall


def evaluate(dataset: dict[str, Any]) -> dict[str, Any]:
    class_reports = []
    map_by_threshold = [0.0 for _ in IOU_THRESHOLDS]
    evaluated_classes = 0
    for class_id in range(len(dataset["classes"])):
        gt_count = sum(
            1
            for image in dataset["images"]
            for annotation in image["annotations"]
            if annotation["class_id"] == class_id
        )
        report = evaluate_class(dataset, class_id, gt_count,
                                sorted_nodes(dataset, class_id))
        if gt_count > 0:
            evaluated_classes += 1
            for index, ap in enumerate(report["ap_by_threshold"]):
                map_by_threshold[index] += ap
        class_reports.append(report)
    if evaluated_classes > 0:
        map_by_threshold = [value / evaluated_classes for value in map_by_threshold]
    overall_precision, overall_recall = evaluate_overall_at_50(dataset)

    return {
        "image_count": len(dataset["images"]),
        "gt_count": sum(len(image["annotations"]) for image in dataset["images"]),
        "prediction_count": sum(len(image["predictions"]) for image in dataset["images"]),
        "class_reports": class_reports,
        "map_by_threshold": map_by_threshold,
        "overall_precision_curve_50": overall_precision,
        "overall_recall_curve_50": overall_recall,
    }


def build_report(dataset: dict[str, Any]) -> dict[str, Any]:
    evaluation = evaluate(dataset)
    map_by_threshold = evaluation["map_by_threshold"]
    map50 = map_by_threshold[0]
    map50_95 = sum(map_by_threshold) / len(map_by_threshold)

    classes = []
    for class_id, name in enumerate(dataset["classes"]):
        report = evaluation["class_reports"][class_id]
        ap50_95 = (
            None
            if report["gt_count"] == 0
            else sum(report["ap_by_threshold"]) / len(report["ap_by_threshold"])
        )
        classes.append({
            "class_id": class_id,
            "class_name": name,
            "gt_count": report["gt_count"],
            "evaluated": report["gt_count"] > 0,
            "tp_at_iou_50": report["tp_at_50"],
            "fp_at_iou_50": report["fp_at_50"],
            "recall_at_iou_50": report["recall50"],
            "ap50": report["ap_by_threshold"][0],
            "ap50_95": ap50_95,
            "ap_by_iou_threshold": [
                {"iou": threshold, "ap": ap}
                for threshold, ap in zip(IOU_THRESHOLDS, report["ap_by_threshold"])
            ],
            "precision_recall_at_iou_50": {
                "recall": report["recall_curve_50"],
                "precision": report["precision_curve_50"],
            },
        })

    return {
        "schema_version": 1,
        "kind": "detection-map-evaluation",
        "dataset": dataset["name"],
        "license": dataset["license"],
        "provenance": dataset["provenance"],
        "expected_image_count": dataset["expected_image_count"],
        "image_count": evaluation["image_count"],
        "class_names": dataset["classes"],
        "iou_thresholds": IOU_THRESHOLDS,
        "gt_count": evaluation["gt_count"],
        "prediction_count": evaluation["prediction_count"],
        "classes": classes,
        "map50": map50,
        "map50_95": map50_95,
        "map_by_iou_threshold": [
            {"iou": threshold, "map": value}
            for threshold, value in zip(IOU_THRESHOLDS, map_by_threshold)
        ],
        "overall_precision_recall_at_iou_50": {
            "recall": evaluation["overall_recall_curve_50"],
            "precision": evaluation["overall_precision_curve_50"],
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", help="labeled-detections JSON document")
    parser.add_argument("--output", help="write the report to this path instead of stdout")
    args = parser.parse_args(argv)

    try:
        with open(args.dataset, encoding="utf-8") as handle:
            document = json.load(handle)
        report = build_report(parse_dataset(document))
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"detection_map_reference: {error}", file=sys.stderr)
        return 1

    rendered = json.dumps(report, indent=2, sort_keys=True)
    if args.output:
        with open(args.output, "w", encoding="utf-8") as handle:
            handle.write(rendered + "\n")
    else:
        print(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())