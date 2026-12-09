#!/usr/bin/env python3
"""Repeat `modelbox run-memory` in independent processes and write a profile report.

Each repeat is a fresh process: resident-set peaks are process-lifetime values, so
re-running inside one process would blend earlier runs into later ones. The script
collects the structured `memory` block, aggregates it, checks whether the
deterministic counters reproduced, and can compare the result with an archived
baseline. Standard library only; no third-party dependencies.

Usage:
    python3 scripts/profile_memory.py \
        --binary target/release/modelbox \
        --graph examples/hello.json \
        --text studio-memory \
        --repeats 5 \
        --out memory-report.json \
        --baseline benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json

Exit codes: 0 ok, 1 baseline regression (with --fail-on-regression),
2 non-reproducible counters (with --assert-reproducible), 3 execution/setup error.
"""

import argparse
import hashlib
import json
import os
import pathlib
import platform
import statistics
import subprocess
import sys
from datetime import datetime, timezone

REPORT_NAME = "modelbox-memory-profile"
SCHEMA_VERSION = 1

COUNT_FIELDS = (
    "allocations",
    "deallocations",
    "reallocations",
    "allocated_bytes",
    "deallocated_bytes",
    "live_bytes_after",
)
RATIO_FIELDS = ("peak_live_bytes",)
RSS_FIELDS = ("peak_rss_kb",)
COMPARED_FIELDS = COUNT_FIELDS + RATIO_FIELDS + RSS_FIELDS
REQUIRED_FIELDS = COMPARED_FIELDS + ("frames", "warmup_runs")

CAVEATS = [
    "Counters are process-wide deltas of a counting global allocator; they are not per-node attribution.",
    "peak_live_bytes is a process-lifetime peak of live bytes and is scheduler dependent; it is an upper bound for the measured window, not a per-run maximum.",
    "peak_rss_kb comes from the OS and is only exposed on Linux (/proc/self/status VmHWM); other platforms report null.",
    "A few transient allocations inside std's thread/TLS initialization can differ between debug processes; compare Release builds for regression work.",
    "This report measures memory only. It carries no latency data and does not replace run-profile, run-trace, run-transport or run-edges.",
]


def fail(message):
    raise ValueError(message)


def run_once(binary, graph, text, timeout):
    """Execute one profiled run in a fresh process and return its memory block."""
    command = [binary, "run-memory", graph, text]
    completed = subprocess.run(
        command, capture_output=True, text=True, timeout=timeout, check=False
    )
    if completed.returncode != 0:
        raise ValueError(
            "run-memory failed (exit {}): {}".format(
                completed.returncode, completed.stderr.strip() or completed.stdout.strip()
            )
        )
    try:
        payload = json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        raise ValueError(
            "run-memory did not return JSON: {}\n{}".format(error, completed.stdout[:400])
        ) from error
    if not isinstance(payload, dict):
        raise ValueError("run-memory output is not a JSON object")
    memory = payload.get("memory")
    if not isinstance(memory, dict):
        raise ValueError("run-memory output is missing the memory block")
    missing = [field for field in REQUIRED_FIELDS if field not in memory]
    if missing:
        raise ValueError("memory block is missing fields: {}".format(", ".join(missing)))
    if memory.get("frames") != 1:
        # One text argument is passed per process; a different frame count means
        # the CLI argument contract changed and the report would mix workloads.
        raise ValueError(
            "expected a single measured frame, got {!r}".format(memory.get("frames"))
        )
    return memory


def summarize(values):
    present = [value for value in values if value is not None]
    if not present:
        return None
    return {
        "min": min(present),
        "median": statistics.median(present),
        "max": max(present),
    }


def aggregate(runs):
    """Summarize every numeric memory field across the sampled runs."""
    if not runs:
        fail("cannot aggregate an empty run list")
    fields = {}
    for field in COMPARED_FIELDS:
        summary = summarize([run.get(field) for run in runs])
        if summary is not None:
            fields[field] = summary
    return fields


def spread_verdict(field, runs, count_tolerance, absolute_slack, live_tolerance, rss_tolerance):
    values = [run[field] for run in runs if run.get(field) is not None]
    if not values:
        return {"identical": False, "spread": 0, "within_tolerance": False, "samples": 0}
    median = statistics.median(values)
    spread = max(values) - min(values)
    if field in RSS_FIELDS:
        tolerance = rss_tolerance
    elif field in RATIO_FIELDS:
        tolerance = live_tolerance
    else:
        tolerance = count_tolerance
    allowed = max(median * tolerance, absolute_slack if field in COUNT_FIELDS else 0)
    return {
        "identical": len(set(values)) == 1,
        "samples": len(values),
        "spread": spread,
        "allowed_spread": allowed,
        "within_tolerance": len(values) == len(runs) and spread <= allowed,
    }


def reproducibility(runs, count_tolerance, absolute_slack, live_tolerance, rss_tolerance):
    fields = {}
    for field in COMPARED_FIELDS:
        if not any(run.get(field) is not None for run in runs):
            continue
        fields[field] = spread_verdict(
            field, runs, count_tolerance, absolute_slack, live_tolerance, rss_tolerance
        )
    reproducible = all(entry["within_tolerance"] for entry in fields.values())
    also_exact = all(entry["identical"] for entry in fields.values())
    return {
        "fields": fields,
        "reproducible_within_tolerance": reproducible,
        "exactly_identical": also_exact,
        "tolerances": {
            "count_tolerance": count_tolerance,
            "absolute_count_slack": absolute_slack,
            "live_bytes_tolerance": live_tolerance,
            "rss_tolerance": rss_tolerance,
        },
    }


def compare(baseline, aggregate_fields, count_tolerance, absolute_slack, live_tolerance, rss_tolerance):
    """Compare aggregates with a baseline report; higher memory is a regression."""
    baseline_fields = baseline.get("aggregate") or {}
    fields = {}
    regressions = []
    improvements = []
    not_comparable = []
    for field in COMPARED_FIELDS:
        current = aggregate_fields.get(field)
        previous = baseline_fields.get(field)
        if current is None or previous is None:
            not_comparable.append(field)
            continue
        current_median = current["median"]
        baseline_median = previous["median"]
        delta = current_median - baseline_median
        if field in RSS_FIELDS:
            tolerance = rss_tolerance
        elif field in RATIO_FIELDS:
            tolerance = live_tolerance
        else:
            tolerance = count_tolerance
        allowed_delta = max(baseline_median * tolerance, absolute_slack if field in COUNT_FIELDS else 0)
        relative = (delta / baseline_median) if baseline_median else None
        if delta > allowed_delta:
            verdict = "regression"
            regressions.append(field)
        elif -delta > allowed_delta:
            verdict = "improvement"
            improvements.append(field)
        else:
            verdict = "stable"
        fields[field] = {
            "baseline_median": baseline_median,
            "current_median": current_median,
            "delta": delta,
            "relative_delta": relative,
            "allowed_delta": allowed_delta,
            "verdict": verdict,
        }
    return {
        "baseline_path": baseline.get("baseline_path"),
        "baseline_generated_at": baseline.get("generated_at"),
        "baseline_commit": (baseline.get("environment") or {}).get("git_commit"),
        "fields": fields,
        "regressions": regressions,
        "improvements": improvements,
        "not_comparable": not_comparable,
    }


def infer_profile(binary):
    lowered = str(binary).lower()
    if "{}release{}".format(os.sep, os.sep) in lowered:
        return "release"
    if "{}debug{}".format(os.sep, os.sep) in lowered:
        return "debug"
    return "unknown"


def git_probe(repo_root):
    def git(*args):
        try:
            completed = subprocess.run(
                ["git", *args], cwd=str(repo_root), capture_output=True, text=True, check=False
            )
        except OSError:
            return None
        if completed.returncode != 0:
            return None
        return completed.stdout.strip()

    commit = git("rev-parse", "HEAD")
    dirty = git("status", "--porcelain", "--untracked-files=no")
    return {
        "git_commit": commit,
        "git_dirty_tracked_files": bool(dirty),
    }


def rustc_probe():
    try:
        completed = subprocess.run(
            ["rustc", "-V"], capture_output=True, text=True, check=False
        )
    except OSError:
        return None
    return completed.stdout.strip() or None


def environment(binary, repo_root):
    uname = platform.uname()
    info = {
        "platform": sys.platform,
        "machine": uname.machine,
        "os": "{} {}".format(uname.system, uname.release),
        "rustc": rustc_probe(),
        "profile": infer_profile(binary),
    }
    info.update(git_probe(repo_root))
    return info


def workload(graph, text):
    path = pathlib.Path(graph)
    try:
        payload = path.read_bytes()
    except OSError as error:
        fail("cannot read graph {}: {}".format(graph, error))
    return {
        "graph": str(graph),
        "graph_sha256": hashlib.sha256(payload).hexdigest(),
        "text": text,
    }


def utc_now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", default="target/release/modelbox", help="modelbox binary built with --features mem-profile")
    parser.add_argument("--graph", default="examples/hello.json", help="graph JSON to execute")
    parser.add_argument("--text", default="studio-memory", help="single text input frame")
    parser.add_argument("--repeats", type=int, default=5, help="independent processes to sample (1-50)")
    parser.add_argument("--out", help="write the JSON report here instead of stdout")
    parser.add_argument("--baseline", help="baseline report to compare against")
    parser.add_argument("--count-tolerance", type=float, default=0.05, help="relative tolerance for allocation counters")
    parser.add_argument("--absolute-count-slack", type=int, default=4, help="absolute counter slack absorbing std lazy initialization")
    parser.add_argument("--live-tolerance", type=float, default=0.10, help="relative tolerance for peak_live_bytes")
    parser.add_argument("--rss-tolerance", type=float, default=0.30, help="relative tolerance for peak RSS")
    parser.add_argument("--timeout", type=float, default=300.0, help="per-run timeout in seconds")
    parser.add_argument("--assert-reproducible", action="store_true", help="exit 2 when counters drift beyond tolerance")
    parser.add_argument("--fail-on-regression", action="store_true", help="exit 1 when a baseline regression is detected")
    parser.add_argument("--repo-root", default=".", help="repository root used for git metadata")
    args = parser.parse_args(argv)
    if not 1 <= args.repeats <= 50:
        parser.error("--repeats must be between 1 and 50")
    return args


def build_report(args):
    runs = [
        run_once(args.binary, args.graph, args.text, args.timeout)
        for _ in range(args.repeats)
    ]
    report = {
        "report": REPORT_NAME,
        "schema_version": SCHEMA_VERSION,
        "generated_at": utc_now(),
        "environment": environment(args.binary, args.repo_root),
        "workload": workload(args.graph, args.text),
        "settings": {
            "repeats": args.repeats,
            "cli_warmup_runs": runs[0].get("warmup_runs"),
            "frames": runs[0].get("frames"),
            "count_tolerance": args.count_tolerance,
            "absolute_count_slack": args.absolute_count_slack,
            "live_bytes_tolerance": args.live_tolerance,
            "rss_tolerance": args.rss_tolerance,
        },
        "runs": runs,
        "aggregate": aggregate(runs),
        "reproducibility": reproducibility(
            runs,
            args.count_tolerance,
            args.absolute_count_slack,
            args.live_tolerance,
            args.rss_tolerance,
        ),
        "caveats": CAVEATS,
    }
    if args.baseline:
        path = pathlib.Path(args.baseline)
        baseline = None
        try:
            baseline = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            raise ValueError("cannot read baseline {}: {}".format(args.baseline, error)) from error
        if not isinstance(baseline, dict):
            raise ValueError("baseline {} is not a JSON object".format(args.baseline))
        baseline.setdefault("baseline_path", str(path))
        report["baseline_comparison"] = compare(
            baseline,
            report["aggregate"],
            args.count_tolerance,
            args.absolute_count_slack,
            args.live_tolerance,
            args.rss_tolerance,
        )
    return report


def print_summary(report, stream=sys.stdout):
    aggregate_fields = report["aggregate"]
    lines = [
        "memory profile: {} repeats, cli warmup {} (excluded), frames {}".format(
            report["settings"]["repeats"],
            report["settings"]["cli_warmup_runs"],
            report["settings"]["frames"],
        ),
        "allocations median={} min={} max={}".format(
            aggregate_fields["allocations"]["median"],
            aggregate_fields["allocations"]["min"],
            aggregate_fields["allocations"]["max"],
        ),
        "allocated_bytes median={}".format(aggregate_fields["allocated_bytes"]["median"]),
        "peak_live_bytes median={}".format(aggregate_fields.get("peak_live_bytes", {}).get("median")),
        "peak_rss_kb median={}".format(aggregate_fields.get("peak_rss_kb", {}).get("median")),
        "counters reproducible: {}".format(
            "yes" if report["reproducibility"]["reproducible_within_tolerance"] else "no"
        ),
    ]
    comparison = report.get("baseline_comparison")
    if comparison:
        lines.append(
            "baseline: regressions={} improvements={} not_comparable={}".format(
                comparison["regressions"] or "none",
                comparison["improvements"] or "none",
                comparison["not_comparable"] or "none",
            )
        )
    print("\n".join(lines), file=stream)


def main(argv=None):
    args = parse_args(argv)
    try:
        report = build_report(args)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print("profile_memory: {}".format(error), file=sys.stderr)
        return 3

    payload = json.dumps(report, indent=2, sort_keys=True)
    if args.out:
        pathlib.Path(args.out).write_text(payload + "\n", encoding="utf-8")
        print_summary(report)
        print("report written to {}".format(args.out))
    else:
        print(payload)

    comparison = report.get("baseline_comparison") or {}
    if args.fail_on_regression and comparison.get("regressions"):
        print("baseline regression detected: {}".format(comparison["regressions"]), file=sys.stderr)
        return 1
    if args.assert_reproducible and not report["reproducibility"]["reproducible_within_tolerance"]:
        print("memory counters did not reproduce within tolerance", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())