#!/usr/bin/env python3
"""Compare a fresh YOLOv8n stage benchmark against a recorded baseline.

Per-stage mean/p50/p95 deltas only. This is a descriptive regression check, not
an independent accuracy evaluation, and `1000 / mean_ms` is never a measured
video FPS. Workloads with different model/output shapes or thresholds are
refused rather than silently compared.
"""

import argparse
import json
import pathlib
import sys

STAGES = (
    "decode_file_and_rgb",
    "letterbox_and_chw",
    "graph_including_onnx_cpu",
    "nms_and_project_boxes",
    "end_to_end",
)
FIELDS = ("mean", "p50", "p95")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def load_json(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


def validate_comparable(baseline, rerun):
    for field in ("model_shape", "output_shape", "thresholds"):
        require(field in baseline, f"baseline missing {field}")
        require(field in rerun, f"rerun missing {field}")
        require(
            baseline[field] == rerun[field],
            f"{field} differs: baseline={baseline[field]!r} rerun={rerun[field]!r}",
        )
    for label, document in (("baseline", baseline), ("rerun", rerun)):
        require("latency_ms" in document, f"{label} missing latency_ms")
        missing = [stage for stage in STAGES if stage not in document["latency_ms"]]
        require(not missing, f"{label} missing stages: {missing}")


def delta_ms(baseline_value, rerun_value):
    return rerun_value - baseline_value


def delta_pct(baseline_value, rerun_value):
    if baseline_value == 0:
        return None
    return (rerun_value - baseline_value) / baseline_value * 100.0


def compare_stages(baseline, rerun, noise_tolerance_pct=5.0):
    validate_comparable(baseline, rerun)
    stages = {}
    for stage in STAGES:
        baseline_stats = baseline["latency_ms"][stage]
        rerun_stats = rerun["latency_ms"][stage]
        stages[stage] = {
            "baseline": {field: baseline_stats.get(field) for field in FIELDS},
            "rerun": {field: rerun_stats.get(field) for field in FIELDS},
            "delta_ms": {
                field: delta_ms(baseline_stats[field], rerun_stats[field])
                for field in FIELDS
                if field in baseline_stats and field in rerun_stats
            },
            "delta_pct": {
                field: delta_pct(baseline_stats[field], rerun_stats[field])
                for field in FIELDS
                if field in baseline_stats and field in rerun_stats
            },
        }

    overall = stages["end_to_end"]
    mean_delta_pct = overall["delta_pct"]["mean"]
    if mean_delta_pct is None:
        verdict = "incomparable"
    elif mean_delta_pct <= -noise_tolerance_pct:
        verdict = "improved"
    elif mean_delta_pct >= noise_tolerance_pct:
        verdict = "regressed"
    else:
        verdict = "within_noise"

    cold_start = {
        "baseline": baseline.get("cold_start_ms"),
        "rerun": rerun.get("cold_start_ms"),
        "note": "cold start is reported separately and must not be added to warmed stage latency",
    }
    if cold_start["baseline"] is None:
        cold_start["comparison"] = "n/a: baseline has no cold_start_ms"

    return {
        "noise_tolerance_pct": noise_tolerance_pct,
        "stages": stages,
        "overall": {
            "stage": "end_to_end",
            "baseline_mean_ms": overall["baseline"]["mean"],
            "rerun_mean_ms": overall["rerun"]["mean"],
            "delta_ms": overall["delta_ms"]["mean"],
            "delta_pct": mean_delta_pct,
            "verdict": verdict,
        },
        "cold_start": cold_start,
        "is_measured_video_fps": False,
        "fps_note": "1000/mean_ms is a sequential reciprocal-of-mean estimate, not measured video FPS.",
    }


def format_table(result):
    lines = [
        "stage                          baseline mean  rerun mean  delta ms  delta %",
        "-----------------------------  -------------  ----------  --------  -------",
    ]
    for stage in STAGES:
        entry = result["stages"][stage]
        lines.append(
            f"{stage:29}  {entry['baseline']['mean']:13.4f}  "
            f"{entry['rerun']['mean']:10.4f}  {entry['delta_ms']['mean']:8.4f}  "
            f"{entry['delta_pct']['mean']:7.2f}"
        )
    overall = result["overall"]
    lines.append("")
    lines.append(
        f"end_to_end verdict: {overall['verdict']} "
        f"(mean {overall['delta_pct']:.2f}% vs baseline, tolerance "
        f"±{result['noise_tolerance_pct']:.1f}%)"
    )
    lines.append(result["fps_note"])
    return "\n".join(lines)


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=pathlib.Path)
    parser.add_argument("--rerun", required=True, type=pathlib.Path)
    parser.add_argument(
        "--noise-tolerance-pct",
        type=float,
        default=5.0,
        help="end_to_end mean delta percent treated as noise (default: 5.0)",
    )
    parser.add_argument(
        "--json-out",
        action="store_true",
        help="print the full comparison JSON instead of the human table",
    )
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(argv)
    try:
        result = compare_stages(
            load_json(args.baseline),
            load_json(args.rerun),
            noise_tolerance_pct=args.noise_tolerance_pct,
        )
    except ValueError as error:
        print(f"cannot compare benchmarks: {error}", file=sys.stderr)
        return 2
    if args.json_out:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        print(format_table(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())