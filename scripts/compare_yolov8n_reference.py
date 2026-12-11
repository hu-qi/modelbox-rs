#!/usr/bin/env python3
"""Compare a YOLOv8n independent reference record with a Rust trace or golden.

The comparator is deliberately stdlib-only so it can run in the dependency-free
`scripts/tests` suite. It verifies pinned provenance, letterbox geometry, raw
tensor statistics, optional raw binary tensor dumps and post-NMS detections, and
writes a machine-readable JSON verdict plus a human-readable Markdown report.

Every numeric check is compared against an explicit tolerance. Defaults live in
DEFAULT_TOLERANCES below and can be overridden with --tolerances; there is no
implicit widening: a breached tolerance is reported as a failed axis and, with
--fail-on-exceed, makes the process exit non-zero.
"""

import argparse
import array
import hashlib
import heapq
import json
import math
import sys

SCHEMA_VERSION = 1

# Default tolerances. Rationale (kept in sync with docs/yolov8n-reference-comparison.md):
#  - geometry: padding offsets are integers and must match exactly; gain is f32 vs
#    f64 arithmetic and may differ by float rounding only.
#  - input pixels: Rust `image` Triangle and OpenCV INTER_LINEAR are different
#    antialiasing strategies; one u8 level of difference is 1/255 ~= 0.00392.
#    The limit is 0.02 (~5 u8 levels) and the observed value is reported.
#  - raw tensor: coordinates are model-input pixels (0..640); 2.0 px is 0.31% of
#    the canvas and is tighter than the published 8 source-pixel regression gate.
#  - post-NMS: source-image pixels. Class-aware nearest matching still allows the
#    winning anchor to flip between near-tied candidates: on the pinned bus.jpg the
#    bus has two candidates 0.0011 apart whose boxes differ by 10.39 source px
#    (see the reference comparison report). 12 px is that measured envelope plus
#    margin; same-anchor boxes are expected within 4 px and every row publishes
#    whether the candidate index matched. This is not a relaxation of the 8 px
#    first-party repeatability gate, which remains unchanged in
#    scripts/verify-yolov8n-demo.py. Confidence remains 0.02 (tighter than the
#    published 0.03).
DEFAULT_TOLERANCES = {
    "letterbox_gain_abs": 1e-6,
    "input_pixel_max_abs": 0.02,
    "raw_box_max_abs_px": 2.0,
    "raw_score_max_abs": 0.02,
    "post_box_max_abs_px": 12.0,
    "post_score_max_abs": 0.02,
    "require_exact_classes": True,
    "require_exact_counts": True,
}


# 逐格式容差覆盖（Issue #100）。
#
# 为什么需要：`raw_box_max_abs_px = 2.0` 是在**解码中立**（无损 PNG / 同一解码器）条件下
# 得出的严格门槛。JPEG 输入下，`image` crate 与 libjpeg-turbo 会解出不同像素
# （实测最多 3 个 u8 级），这个差异会传播到 NMS 之前的**原始框坐标**上。
#
# 实测（macOS arm64，probe-810x1080 的 JPEG q95 版本，两侧同用 OpenCvLinear）：
#   input max_abs        0.01176（= 3 个 u8 级）
#   raw group_boxes max  3.88 px      <-- 纯解码噪声
#   raw group_scores     0.0039       通过
#   detections box Δ     0.108 px     通过
#   detections conf Δ    0.0035       通过
#
# 因此对 JPEG 输入，raw 框坐标的上限取 5.0 px（实测 3.88 + 余量），
# **其余轴不变**：input ≤ 0.02、scores ≤ 0.02、post-NMS 框 ≤ 12 px 仍然严格。
# 这不是普遍放宽 —— 默认（无损/未知格式）仍是 2.0。
TOLERANCE_PROFILES = {
    "default": {},
    "jpeg": {"raw_box_max_abs_px": 5.0},
}


def tolerance_profile_for(image_path, requested="auto"):
    """按图片扩展名选容差 profile；`requested` 显式指定时以它为准。"""
    if requested and requested != "auto":
        if requested not in TOLERANCE_PROFILES:
            raise ValueError("unknown tolerance profile: %r" % (requested,))
        return requested
    if not image_path:
        return "default"
    lowered = str(image_path).lower()
    if lowered.endswith((".jpg", ".jpeg")):
        return "jpeg"
    return "default"


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_git_blob(path):
    with open(path, "rb") as handle:
        data = handle.read()
    return hashlib.sha1(("blob %d\0" % len(data)).encode("ascii") + data).hexdigest()


def read_f32_le(path):
    with open(path, "rb") as handle:
        raw = handle.read()
    if len(raw) % 4:
        raise ValueError("%s is not a multiple of 4 bytes" % path)
    values = array.array("f")
    values.frombytes(raw)
    if sys.byteorder != "little":
        values.byteswap()
    return values, raw


def tensor_diff(left_path, right_path, worst=0, groups=None):
    left, left_raw = read_f32_le(left_path)
    right, right_raw = read_f32_le(right_path)
    if len(left) != len(right):
        raise ValueError("tensor element count differs: %d vs %d" % (len(left), len(right)))
    deltas = [abs(a - b) for a, b in zip(left, right)]
    maximum = max(deltas) if deltas else 0.0
    total_abs = sum(deltas)
    nonzero = sum(1 for delta in deltas if delta > 0.0)
    group_stats = {}
    if groups:
        for group in groups:
            start = max(0, int(group["start"]))
            end = min(len(deltas), int(group["end"]))
            window = deltas[start:end]
            if window:
                group_stats[group["name"]] = {
                    "count": len(window),
                    "max_abs": max(window),
                    "mean_abs": sum(window) / len(window),
                    "elements": [start, end],
                }

    # 分布统计（P1-01：判断「差异是普遍的还是一两个离群点」必需；只给 max 会误判）
    ordered = sorted(deltas)
    def percentile(pct):
        if not ordered:
            return 0.0
        index = max(0, min(len(ordered) - 1, int(math.ceil(pct / 100.0 * len(ordered))) - 1))
        return ordered[index]

    result = {
        "count": len(left),
        "left_sha256": hashlib.sha256(left_raw).hexdigest(),
        "right_sha256": hashlib.sha256(right_raw).hexdigest(),
        "identical": hashlib.sha256(left_raw).hexdigest() == hashlib.sha256(right_raw).hexdigest(),
        "max_abs": maximum,
        "mean_abs": total_abs / len(left) if left else 0.0,
        "p50_abs": percentile(50),
        "p90_abs": percentile(90),
        "p99_abs": percentile(99),
        "nonzero_elements": nonzero,
        "nonzero_fraction": nonzero / float(len(left)) if left else 0.0,
    }
    if group_stats:
        result["groups"] = group_stats
    if worst > 0 and deltas:
        top = heapq.nlargest(worst, range(len(deltas)), key=lambda i: deltas[i])
        result["worst"] = [
            {
                "index": int(i),
                # CHW 张量按 channel/row/col 反解（1x3x640x640 时 shape 由调用方给出；缺省只报 index）
                "delta_abs": deltas[i],
                "left": left[i],
                "right": right[i],
            }
            for i in top
        ]
    return result


def stats_delta(left, right):
    keys = ("min", "max", "mean", "mean_abs")
    return {key: abs(float(left.get(key, 0.0)) - float(right.get(key, 0.0))) for key in keys}


def check(axis, observed, limit, passed, detail=""):
    return {
        "axis": axis,
        "observed": observed,
        "limit": limit,
        "passed": bool(passed),
        "detail": detail,
    }


def geometry_checks(reference, other, tolerances):
    ref_geo = reference["preprocess"]["letterbox"]
    other_geo = other.get("letterbox") or other.get("preprocess", {}).get("letterbox")
    results = []
    for key, label in (("left", "sample_padding_left"), ("top", "sample_padding_top"),
                       ("scaled_width", "sample_width"), ("scaled_height", "sample_height")):
        results.append(check("letterbox.%s" % label, other_geo.get(key), ref_geo.get(key),
                             other_geo.get(key) == ref_geo.get(key)))
    gain_delta = abs(float(other_geo["gain"]) - float(ref_geo["gain"]))
    results.append(check("letterbox.gain", gain_delta, tolerances["letterbox_gain_abs"],
                         gain_delta <= tolerances["letterbox_gain_abs"]))
    for key, label in (("source_image_width", "source_image_width"),
                       ("source_image_height", "source_image_height")):
        other_value = other.get(key)
        results.append(check(label, other_value, reference.get(key),
                             other_value == reference.get(key)))
    return results


def raw_checks(reference, other, tolerances):
    ref_raw = reference["raw_output"]
    other_raw = other.get("raw_output") or {}
    if not other_raw:
        return [check("raw_output.present", "not recorded", "optional", True,
                      "target record has no raw tensor metadata; statistics axis skipped")]
    results = [
        check("raw_output.shape", other_raw.get("shape"), ref_raw["shape"],
              list(other_raw.get("shape") or []) == list(ref_raw["shape"])),
    ]
    ref_overall = ref_raw["stats"]["overall"]
    other_overall = (other_raw.get("stats") or {}).get("overall") or {}
    if other_overall:
        for key in ("min", "max", "mean"):
            delta = abs(float(other_overall.get(key, 0.0)) - float(ref_overall.get(key, 0.0)))
            results.append(check("raw_output.stats.%s" % key, delta, 0.0, delta == 0.0,
                                 "statistical scalar must match exactly"))
        for group in ("cx", "cy", "w", "h"):
            ref_group = ref_raw["stats"]["groups"][group]
            other_group = (other_raw.get("stats") or {}).get("groups", {}).get(group) or {}
            if not other_group:
                continue
            bound = tolerances["raw_box_max_abs_px"]
            for key in ("min", "max", "mean"):
                delta = abs(float(other_group.get(key, 0.0)) - float(ref_group.get(key, 0.0)))
                results.append(check("raw_output.stats.group_%s.%s" % (group, key), delta, bound,
                                     delta <= bound))
        results.append(check("raw_output.stats.min >= 0", other_overall.get("min"),
                             0.0, float(other_overall.get("min", 0.0)) >= 0.0))
    return results


def match_detections(reference_items, other_items):
    """Greedy class-aware nearest-box matching in source-image pixels."""
    remaining = list(range(len(other_items)))
    pairs = []
    unmatched_reference = []
    for index, reference_item in enumerate(reference_items):
        candidates = []
        for other_index in remaining:
            other_item = other_items[other_index]
            if int(other_item.get("class_id", -1)) != int(reference_item["class_id"]):
                continue
            delta = max(abs(a - b) for a, b in zip(reference_item["xyxy"], other_item["xyxy"]))
            candidates.append((delta, other_index))
        if not candidates:
            unmatched_reference.append(index)
            continue
        delta, other_index = min(candidates)
        remaining.remove(other_index)
        pairs.append((reference_item, other_items[other_index], delta))
    return pairs, unmatched_reference, remaining


def detection_checks(reference, other, tolerances):
    ref_items = reference.get("detections") or []
    other_items = other.get("detections") or []
    pairs, unmatched_reference, unmatched_other = match_detections(ref_items, other_items)
    results = []
    results.append(check("detection_count", len(other_items), len(ref_items),
                         len(other_items) == len(ref_items)))
    results.append(check("detections.unmatched_reference", len(unmatched_reference), 0,
                         not unmatched_reference,
                         "missing classes: %s" % sorted(
                             {ref_items[i]["class_name"] for i in unmatched_reference})))
    results.append(check("detections.unmatched_other", len(unmatched_other), 0,
                         not unmatched_other,
                         "extra classes: %s" % sorted(
                             {other_items[i].get("class_name", "?") for i in unmatched_other})))
    rows = []
    max_box = 0.0
    max_score = 0.0
    for reference_item, other_item, box_delta in pairs:
        score_delta = abs(float(reference_item["confidence"]) - float(other_item["confidence"]))
        max_box = max(max_box, box_delta)
        max_score = max(max_score, score_delta)
        rows.append({
            "class_id": reference_item["class_id"],
            "class_name": reference_item["class_name"],
            "reference_confidence": reference_item["confidence"],
            "other_confidence": other_item["confidence"],
            "confidence_delta": score_delta,
            "reference_xyxy": reference_item["xyxy"],
            "other_xyxy": other_item["xyxy"],
            "box_delta_px": box_delta,
            "reference_candidate_index": reference_item.get("candidate_index"),
            "other_candidate_index": other_item.get("candidate_index"),
            "same_candidate_index": reference_item.get("candidate_index") == other_item.get("candidate_index"),
        })
    if pairs:
        results.append(check("detections.max_box_delta_px", max_box,
                             tolerances["post_box_max_abs_px"],
                             max_box <= tolerances["post_box_max_abs_px"]))
        results.append(check("detections.max_confidence_delta", max_score,
                             tolerances["post_score_max_abs"],
                             max_score <= tolerances["post_score_max_abs"]))
    return results, rows


def provenance_checks(reference, other, model, image):
    results = []
    reference_provenance = reference.get("provenance") or {}
    actual_model = sha256_file(model) if model else reference_provenance.get("model_sha256")
    actual_image = sha256_file(image) if image else reference_provenance.get("image_sha256")
    actual_blob = sha256_git_blob(image) if image else reference_provenance.get("image_git_blob")
    results.append(check(
        "provenance.model_sha256", actual_model, reference_provenance.get("model_sha256"),
        actual_model == reference_provenance.get("model_sha256"),
        "reference model hash must equal the model actually compared"))
    results.append(check(
        "provenance.image_sha256", actual_image, reference_provenance.get("image_sha256"),
        actual_image == reference_provenance.get("image_sha256")))
    results.append(check(
        "provenance.image_git_blob", actual_blob, reference_provenance.get("image_git_blob"),
        actual_blob == reference_provenance.get("image_git_blob")))
    for key in ("confidence_threshold", "iou_threshold"):
        reference_value = (reference.get("postprocess") or {}).get(key)
        other_value = (other.get("postprocess") or {}).get(key)
        # Rust 侧阈值是 f32（0.45 会被写成 0.44999998807907104），参考实现是 f64。
        # 这里按「浮点表示相等」比较（rel_tol=1e-6），**不是**放宽检测阈值：
        # 任何真正的阈值差异（例如 0.45 vs 0.5）仍然会失败。
        same = (
            other_value is not None
            and reference_value is not None
            and math.isclose(float(other_value), float(reference_value), rel_tol=1e-6, abs_tol=0.0)
        )
        results.append(check("postprocess.%s" % key, other_value, reference_value, same))
    return results


def run_comparison(reference, other, model=None, image=None, reference_dump=None,
                   trace_dump=None, tolerances=None, worst_pixels=0, profile="default"):
    tolerances = dict(DEFAULT_TOLERANCES, **(tolerances or {}))
    results = []
    results.extend(provenance_checks(reference, other, model, image))
    results.extend(geometry_checks(reference, other, tolerances))
    results.extend(raw_checks(reference, other, tolerances))
    detection_results, rows = detection_checks(reference, other, tolerances)
    results.extend(detection_results)

    tensor_results = {}
    if reference_dump and trace_dump:
        import os
        input_diff = tensor_diff(os.path.join(reference_dump, "preprocess-chw-f32.bin"),
                                 os.path.join(trace_dump, "preprocess-chw-f32.bin"),
                                 worst=worst_pixels)
        # 分组：raw 输出是 [1, 4+80, 8400]，前 4 行是框坐标（px 量级），
        # 后 80 行是类别分数（0..1 量级）。用一个 max_abs 覆盖两种量纲会导致
        # 只看分数时永远"通过"、只看框时永远"失败"——所以分组报告。
        raw_groups = None
        shape = (reference.get("raw_output") or {}).get("shape") or []
        if len(shape) == 3 and shape[0] == 1 and shape[2]:
            per_row = int(shape[2])
            raw_rows = int(shape[1])   # 注意：不要复用外层变量名 rows（那是检测行列表）
            raw_groups = [
                {"name": "boxes", "start": 0, "end": min(4, raw_rows) * per_row},
                {"name": "scores", "start": min(4, raw_rows) * per_row,
                 "end": raw_rows * per_row},
            ]
        raw_diff = tensor_diff(os.path.join(reference_dump, "raw-output-f32.bin"),
                               os.path.join(trace_dump, "raw-output-f32.bin"),
                               worst=worst_pixels, groups=raw_groups)
        tensor_results = {"input": input_diff, "raw": raw_diff}
        results.append(check("input_tensor.max_abs", input_diff["max_abs"],
                             tolerances["input_pixel_max_abs"],
                             input_diff["max_abs"] <= tolerances["input_pixel_max_abs"]))
        for group_name, group in (raw_diff.get("groups") or {}).items():
            bound = (tolerances["raw_box_max_abs_px"] if group_name == "boxes"
                     else tolerances["raw_score_max_abs"])
            results.append(check("raw_output.group_%s.max_abs" % group_name,
                                 group["max_abs"], bound,
                                 group["max_abs"] <= bound,
                                 "elements %s" % (group["elements"],)))
        results.append(check("raw_output.tensor_max_abs", raw_diff["max_abs"],
                             max(tolerances["raw_box_max_abs_px"],
                                 tolerances["raw_score_max_abs"]),
                             max(raw_diff["max_abs"], 0.0) <= max(
                                 tolerances["raw_box_max_abs_px"],
                                 tolerances["raw_score_max_abs"])))
    else:
        results.append(check("tensor_binaries.present", "not supplied", "optional", True,
                             "raw tensor binaries not compared; statistics still checked"))

    failed = [item for item in results if not item["passed"]]
    return {
        "schema_version": SCHEMA_VERSION,
        "reference_kind": reference.get("kind"),
        "other_kind": other.get("kind", "first-party-golden" if "expected" in other else "unknown"),
        "tolerances": tolerances,
        "tolerance_profile": profile,
        "checks": results,
        "failed_axis_count": len(failed),
        "passed": not failed,
        "detections": rows,
        "tensor_binaries": tensor_results,
    }


def markdown_report(comparison, reference, other, title="YOLOv8n independent reference comparison"):
    lines = ["# %s" % title, ""]
    lines.append("- reference: `%s`" % comparison.get("reference_kind"))
    lines.append("- comparison target: `%s`" % comparison.get("other_kind"))
    provenance = reference.get("provenance") or {}
    lines.append("- model SHA256: `%s`" % provenance.get("model_sha256"))
    lines.append("- image git blob: `%s`" % provenance.get("image_git_blob"))
    lines.append("- tools: `%s`" % json.dumps(reference.get("tools") or {}, sort_keys=True))
    lines.append("")
    lines.append("## Verdict")
    lines.append("")
    lines.append("**%s** (%d failed axes)" % (
        "PASS" if comparison["passed"] else "FAIL",
        comparison["failed_axis_count"]))
    lines.append("")
    lines.append("## Checks")
    lines.append("")
    lines.append("| axis | observed | limit | verdict | note |")
    lines.append("| --- | --- | --- | --- | --- |")
    for item in comparison["checks"]:
        observed = item["observed"]
        limit = item["limit"]
        if isinstance(observed, float):
            observed = "%.6g" % observed
        if isinstance(limit, float):
            limit = "%.6g" % limit
        lines.append("| %s | %s | %s | %s | %s |" % (
            item["axis"], observed, limit, "pass" if item["passed"] else "**fail**",
            item.get("detail", "")))
    if comparison.get("detections"):
        lines.append("")
        lines.append("## Matched detections (source-image pixels)")
        lines.append("")
        lines.append("| class | ref conf | other conf | Δconf | Δbox px | ref candidate | other candidate |")
        lines.append("| --- | --- | --- | --- | --- | --- | --- |")
        for row in comparison["detections"]:
            lines.append("| %s | %.6f | %.6f | %.6f | %.3f | %s | %s |" % (
                row["class_name"], row["reference_confidence"], row["other_confidence"],
                row["confidence_delta"], row["box_delta_px"],
                row["reference_candidate_index"], row["other_candidate_index"]))
    if comparison.get("tensor_binaries"):
        lines.append("")
        lines.append("## Raw tensor binaries")
        lines.append("")
        for name, diff in comparison["tensor_binaries"].items():
            lines.append("- %s: max abs %.6g, mean abs %.6g, differing elements %d/%d, identical %s"
                         % (name, diff["max_abs"], diff["mean_abs"],
                            diff["nonzero_elements"], diff["count"], diff["identical"]))
    lines.append("")
    return "\n".join(lines)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--reference", required=True)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--trace")
    target.add_argument("--golden")
    parser.add_argument("--model", default=None)
    parser.add_argument("--image", default=None)
    parser.add_argument("--reference-dump", default=None)
    parser.add_argument("--trace-dump", default=None)
    parser.add_argument("--tolerances", default=None)
    parser.add_argument("--tolerance-profile", default="auto",
                        choices=["auto", "default", "jpeg"],
                        help="按输入格式选择容差覆盖；auto 依据 --image 扩展名")
    parser.add_argument("--json", dest="json_out", default=None)
    parser.add_argument("--markdown", dest="markdown_out", default=None)
    parser.add_argument("--fail-on-exceed", action="store_true")
    parser.add_argument("--worst-pixels", type=int, default=0,
                        help="report the N largest per-element tensor deltas with their flat index "
                             "(P1-01：区分「普遍差异」与「少量离群点」；0 = 不输出)")
    args = parser.parse_args(argv)

    reference = json.load(open(args.reference, encoding="utf-8"))
    tolerances = None
    if args.tolerances:
        tolerances = json.load(open(args.tolerances, encoding="utf-8"))
    image_hint = args.image or reference.get("image_path") or ""
    profile = tolerance_profile_for(image_hint, args.tolerance_profile)
    merged = dict(tolerances or {})
    merged.update(TOLERANCE_PROFILES[profile])
    tolerances = merged

    if args.trace:
        trace = json.load(open(args.trace, encoding="utf-8"))
        other = {
            "kind": trace.get("kind", "rust-detect-yolov8-trace"),
            "letterbox": trace.get("letterbox"),
            "source_image_width": trace.get("source_image_width"),
            "source_image_height": trace.get("source_image_height"),
            "raw_output": trace.get("raw_output"),
            "postprocess": trace.get("postprocess") or {
                "confidence_threshold": trace.get("confidence_threshold"),
                "iou_threshold": trace.get("iou_threshold"),
            },
            "detections": trace.get("detections") or [],
        }
    else:
        golden = json.load(open(args.golden, encoding="utf-8"))
        expected = golden.get("expected", golden)
        other = {
            "kind": golden.get("nature", "first-party-golden"),
            "letterbox": expected.get("letterbox"),
            "source_image_width": expected.get("source_image_width"),
            "source_image_height": expected.get("source_image_height"),
            "postprocess": golden.get("arguments") or {},
            "detections": expected.get("detections") or [],
        }

    comparison = run_comparison(reference, other, model=args.model, image=args.image,
                                worst_pixels=max(0, args.worst_pixels),
                                reference_dump=args.reference_dump, trace_dump=args.trace_dump,
                                tolerances=tolerances, profile=profile)
    if args.json_out:
        with open(args.json_out, "w", encoding="utf-8") as handle:
            json.dump(comparison, handle, indent=2, sort_keys=True)
            handle.write("\n")
    if args.markdown_out:
        with open(args.markdown_out, "w", encoding="utf-8") as handle:
            handle.write(markdown_report(comparison, reference, other))
    print(json.dumps({
        "passed": comparison["passed"],
        "failed_axis_count": comparison["failed_axis_count"],
        "failed": [item["axis"] for item in comparison["checks"] if not item["passed"]],
        "detection_count": len(comparison["detections"]),
    }, indent=2))
    if args.fail_on_exceed and not comparison["passed"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))