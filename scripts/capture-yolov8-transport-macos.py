#!/usr/bin/env python3
"""Capture P0-01 Mac mini Release transport measurements without inventing data.

Run on the actual Apple Silicon Mac mini from the repository root:
  python3 scripts/capture-yolov8-transport-macos.py --environment "idle, AC power"

The script runs the real `bench-transport-yolov8` command, rejects reports that
do not match the P0-01 acceptance contract, records machine/Rust provenance, and
writes the baseline archive. It refuses to overwrite an existing archive.

An already archived baseline can be re-checked without a Mac:
  python3 scripts/capture-yolov8-transport-macos.py --verify-only \
    benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-owned-transport-release.json
"""
import argparse
import datetime
import json
import platform
import subprocess
import sys
from pathlib import Path

EXPECTED_BYTES = 4_915_200
METADATA_KEYS = (
    "capture_date_local",
    "macos_version",
    "cpu_brand",
    "rustc_version_verbose",
    "git_commit",
    "power_and_load_conditions_user_reported",
    "runner",
)


def verify(report):
    """Reject a benchmark report that violates the P0-01 acceptance contract."""
    required = {
        "benchmark": "yolov8n_input_identity_graph_transport_control",
        "profile": "release",
        "input_tensor_bytes": EXPECTED_BYTES,
        "measured_pairs": 21,
        "warmup_pairs": 5,
        "onnx_model_loaded": False,
        "output_matches_input_exactly": True,
        "graph_tensor_buffer_reused": True,
        "direct_tensor_buffer_reused": True,
        "same_graph_topology_as_onnx": True,
        "preprocessing_and_input_clones_outside_timed_intervals": True,
    }
    for name, expected in required.items():
        if type(report.get(name)) is not type(expected) or report[name] != expected:
            raise ValueError(f"{name}: expected {expected!r}, got {report.get(name)!r}")
    values = report.get("paired_graph_minus_direct_ms")
    if not isinstance(values, list) or len(values) != 21:
        raise ValueError("21 paired deltas are required")
    if any(type(v) not in (int, float) or not -1e9 < v < 1e9 for v in values):
        raise ValueError("invalid paired delta")
    for path in ("graph_identity_ms", "direct_owned_identity_ms"):
        stats = report.get(path)
        if not isinstance(stats, dict):
            raise ValueError(f"missing {path}")
        samples = [stats.get(k) for k in ("min", "mean", "p50", "p95", "max")]
        if any(type(v) not in (int, float) or not 0 <= v < 1e9 for v in samples):
            raise ValueError(f"invalid {path} timing")
        smallest, mean, median, p95, largest = samples
        if not smallest <= median <= p95 <= largest or not smallest <= mean <= largest:
            raise ValueError(f"inconsistent {path} statistics")
    return report


def verify_archive(report):
    """Verify a written baseline, including its provenance metadata."""
    verify(report)
    meta = report.get("capture_metadata")
    if not isinstance(meta, dict):
        raise ValueError("missing capture_metadata")
    for key in METADATA_KEYS:
        if key not in meta:
            raise ValueError(f"missing capture_metadata.{key}")
    if not meta["power_and_load_conditions_user_reported"]:
        raise ValueError("power/load conditions must be recorded, not guessed")
    return report


def command_output(*args):
    try:
        return subprocess.check_output(args, text=True, stderr=subprocess.DEVNULL).strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def capture_metadata(environment):
    return {
        "capture_date_local": datetime.date.today().isoformat(),
        "machine": platform.machine(),
        "macos_version": platform.mac_ver()[0] or None,
        "cpu_brand": command_output("sysctl", "-n", "machdep.cpu.brand_string"),
        "rustc_version_verbose": command_output("rustc", "-Vv"),
        "git_commit": command_output("git", "rev-parse", "HEAD"),
        "git_dirty": bool(command_output("git", "status", "--porcelain")),
        "power_and_load_conditions_user_reported": environment,
        "runner": "user-operated local Mac (not GitHub Actions)",
    }


def verify_only(path):
    try:
        report = json.loads(Path(path).read_text(encoding="utf-8"))
        verify_archive(report)
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        print(f"invalid baseline archive: {exc}", file=sys.stderr)
        return 1
    print(f"validated baseline archive: {path}", file=sys.stderr)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--environment", help="Observed power/load conditions; do not guess")
    parser.add_argument("--image", default="benchmarks/datasets/detection/bus.jpg")
    parser.add_argument("--output", type=Path, help="Output archive path")
    parser.add_argument("--verify-only", metavar="PATH", help="Validate an existing archive")
    args = parser.parse_args()

    if args.verify_only:
        return verify_only(args.verify_only)
    if not args.environment or not args.environment.strip():
        parser.error("--environment must describe actual observed conditions")
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("P0-01 capture requires a native Apple Silicon macOS machine")
    if not Path("Cargo.toml").is_file():
        parser.error("run from the repository root")
    if not Path(args.image).is_file():
        parser.error(f"image missing: {args.image}; run bash scripts/fetch-yolov8n-demo.sh")

    cmd = ["cargo", "run", "--release", "-p", "modelbox-cli",
           "--features", "onnx", "--", "bench-transport-yolov8",
           args.image, "21", "5"]
    print("Running: " + " ".join(cmd), file=sys.stderr)
    completed = subprocess.run(cmd, text=True, capture_output=True, check=False)
    if completed.returncode:
        print(completed.stderr, file=sys.stderr)
        parser.error(f"benchmark failed with exit code {completed.returncode}")
    try:
        report = verify(json.loads(completed.stdout))
    except (ValueError, json.JSONDecodeError) as exc:
        parser.error(f"invalid Release report: {exc}")

    metadata = capture_metadata(args.environment.strip())
    report["capture_metadata"] = metadata
    try:
        verify_archive(report)
    except ValueError as exc:
        parser.error(f"incomplete provenance: {exc}")

    date = metadata["capture_date_local"]
    out = args.output or Path(
        f"benchmarks/baselines/{date}-macos-arm64-yolov8n-owned-transport-release.json"
    )
    if out.exists():
        parser.error(f"refusing to overwrite existing baseline: {out}")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Saved validated local baseline: {out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())