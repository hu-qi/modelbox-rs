#!/usr/bin/env python3
"""Compare two ``detection-map-evaluation`` reports with explicit tolerances.

Typical use: feed the same labeled-detections document to the Rust
``eval-detection-map`` command and to ``scripts/detection_map_reference.py``,
then assert the two reports agree numerically. The comparator never mutates the
reports and exits non-zero on any mismatch so it can be a CI gate.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from typing import Any

DEFAULT_TOLERANCE = 1e-9

SCALAR_FIELDS = ("image_count", "gt_count", "prediction_count")
FLOAT_FIELDS = ("map50", "map50_95")
CLASS_SCALAR_FIELDS = (
    "gt_count",
    "tp_at_iou_50",
    "fp_at_iou_50",
    "recall_at_iou_50",
    "ap50",
    "ap50_95",
)


class Mismatch(Exception):
    """Raised with a human-readable description of the first difference."""


def load(path: str) -> dict[str, Any]:
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def compare_scalar(label: str, reference: Any, observed: Any) -> None:
    if reference != observed:
        raise Mismatch(f"{label}: reference={reference!r} observed={observed!r}")


def compare_float(label: str, reference: Any, observed: Any, tolerance: float) -> None:
    if reference is None or observed is None:
        if reference is not observed:
            raise Mismatch(f"{label}: reference={reference!r} observed={observed!r}")
        return
    if isinstance(reference, (int, float)) and isinstance(observed, (int, float)):
        if not (math.isfinite(float(reference)) and math.isfinite(float(observed))):
            raise Mismatch(f"{label}: non-finite value reference={reference!r} observed={observed!r}")
        difference = abs(float(reference) - float(observed))
        if difference > tolerance:
            raise Mismatch(
                f"{label}: reference={reference!r} observed={observed!r} "
                f"abs_diff={difference:.3e} > tolerance={tolerance:.3e}"
            )
        return
    if reference != observed:
        raise Mismatch(f"{label}: reference={reference!r} observed={observed!r}")


def compare_series(label: str, reference: list[Any], observed: list[Any], tolerance: float) -> None:
    if len(reference) != len(observed):
        raise Mismatch(f"{label}.length: reference={len(reference)} observed={len(observed)}")
    for index, (left, right) in enumerate(zip(reference, observed)):
        compare_float(f"{label}[{index}]", left, right, tolerance)


def compare_reports(reference: dict[str, Any], observed: dict[str, Any],
                    tolerance: float) -> list[str]:
    checked: list[str] = []
    for field in SCALAR_FIELDS:
        compare_scalar(field, reference.get(field), observed.get(field))
        checked.append(field)
    for field in FLOAT_FIELDS:
        compare_float(field, reference.get(field), observed.get(field), tolerance)
        checked.append(field)

    compare_scalar("class_names", reference.get("class_names"), observed.get("class_names"))
    checked.append("class_names")

    reference_classes = reference.get("classes") or []
    observed_classes = observed.get("classes") or []
    if len(reference_classes) != len(observed_classes):
        raise Mismatch(
            f"classes.length: reference={len(reference_classes)} observed={len(observed_classes)}"
        )
    for index, (left, right) in enumerate(zip(reference_classes, observed_classes)):
        compare_scalar(f"classes[{index}].class_id", left.get("class_id"), right.get("class_id"))
        compare_scalar(f"classes[{index}].class_name", left.get("class_name"), right.get("class_name"))
        compare_scalar(f"classes[{index}].evaluated", left.get("evaluated"), right.get("evaluated"))
        for field in CLASS_SCALAR_FIELDS:
            compare_float(f"classes[{index}].{field}", left.get(field), right.get(field), tolerance)
        left_ap = [item.get("ap") for item in left.get("ap_by_iou_threshold") or []]
        right_ap = [item.get("ap") for item in right.get("ap_by_iou_threshold") or []]
        compare_series(f"classes[{index}].ap_by_iou_threshold", left_ap, right_ap, tolerance)
        left_curve = left.get("precision_recall_at_iou_50") or {}
        right_curve = right.get("precision_recall_at_iou_50") or {}
        compare_series(
            f"classes[{index}].precision_recall_at_iou_50.recall",
            left_curve.get("recall") or [],
            right_curve.get("recall") or [],
            tolerance,
        )
        compare_series(
            f"classes[{index}].precision_recall_at_iou_50.precision",
            left_curve.get("precision") or [],
            right_curve.get("precision") or [],
            tolerance,
        )
    checked.append("classes")

    left_map = [item.get("map") for item in reference.get("map_by_iou_threshold") or []]
    right_map = [item.get("map") for item in observed.get("map_by_iou_threshold") or []]
    compare_series("map_by_iou_threshold", left_map, right_map, tolerance)
    checked.append("map_by_iou_threshold")

    left_overall = reference.get("overall_precision_recall_at_iou_50") or {}
    right_overall = observed.get("overall_precision_recall_at_iou_50") or {}
    compare_series(
        "overall_precision_recall_at_iou_50.recall",
        left_overall.get("recall") or [],
        right_overall.get("recall") or [],
        tolerance,
    )
    compare_series(
        "overall_precision_recall_at_iou_50.precision",
        left_overall.get("precision") or [],
        right_overall.get("precision") or [],
        tolerance,
    )
    checked.append("overall_precision_recall_at_iou_50")
    return checked


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", help="report treated as the reference")
    parser.add_argument("observed", help="report treated as the observed implementation")
    parser.add_argument("tolerance", nargs="?", type=float, default=DEFAULT_TOLERANCE,
                        help=f"absolute tolerance (default {DEFAULT_TOLERANCE})")
    args = parser.parse_args(argv)

    if args.tolerance < 0:
        print("compare_detection_map: tolerance must be nonnegative", file=sys.stderr)
        return 2
    try:
        reference = load(args.reference)
        observed = load(args.observed)
        checked = compare_reports(reference, observed, args.tolerance)
    except Mismatch as error:
        print(f"detection mAP mismatch: {error}", file=sys.stderr)
        return 1
    except (OSError, json.JSONDecodeError) as error:
        print(f"compare_detection_map: {error}", file=sys.stderr)
        return 2

    print(json.dumps({
        "status": "match",
        "tolerance": args.tolerance,
        "checked": checked,
        "reference": args.reference,
        "observed": args.observed,
        "map50": observed.get("map50"),
        "map50_95": observed.get("map50_95"),
    }, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())