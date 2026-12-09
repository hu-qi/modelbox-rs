#!/usr/bin/env python3
"""Capture P0-01 Mac mini Release transport measurements without inventing data.

Run on the actual Apple Silicon Mac mini from the repository root:
  python3 scripts/capture-yolov8-transport-macos.py --environment "idle, AC power"

The script runs the real `bench-transport-yolov8` command, rejects reports that
do not match the P0-01 acceptance contract, records machine/Rust provenance, and
writes the baseline archive. It refuses to overwrite an existing archive.

An already archived baseline can be re-checked without a Mac:
  python3 scripts/capture-yolov8-transport-macos.py --verify-only \
    benchmarks/baselines/<date>-macos-arm64-yolov8n-owned-transport-release.json
"""
import argparse
import datetime
import json
import platform
import subprocess
import sys
from pathlib import Path

EXPECTED_BYTES = 4_915_200
EXPECTED_MACHINE = "arm64"
EXECUTION_TIMEOUT_SECONDS = 1800
PROBE_TIMEOUT_SECONDS = 30
METADATA_KEYS = (
    "capture_date_local",
    "machine",
    "macos_version",
    "cpu_brand",
    "rustc_version_verbose",
    "git_commit",
    "git_dirty",
    "power_and_load_conditions_user_reported",
    "runner",
)
# Provenance that must carry a real, observed value; None/"" means the probe
# failed and the run must not be archived as if it were complete.
REQUIRED_PROVENANCE_KEYS = (
    "macos_version",
    "cpu_brand",
    "rustc_version_verbose",
    "git_commit",
)


def is_number(value):
    """Numeric sample check: bool is a subclass of int and must not pass as a measurement."""
    return type(value) in (int, float)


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
    if any(not is_number(v) or not -1e9 < v < 1e9 for v in values):
        raise ValueError("invalid paired delta")
    for path in ("graph_identity_ms", "direct_owned_identity_ms"):
        stats = report.get(path)
        if not isinstance(stats, dict):
            raise ValueError(f"missing {path}")
        samples = []
        for key in ("min", "mean", "p50", "p95", "max"):
            value = stats.get(key)
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                raise ValueError(f"invalid {path} timing")
            if not 0 <= value < 1e9:
                raise ValueError(f"invalid {path} timing")
            samples.append(float(value))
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
    for key in REQUIRED_PROVENANCE_KEYS:
        value = meta[key]
        if not isinstance(value, str) or not value.strip():
            raise ValueError(f"capture_metadata.{key} must be an observed, non-empty string")
    if not isinstance(meta["capture_date_local"], str) or not meta["capture_date_local"].strip():
        raise ValueError("capture_metadata.capture_date_local must be a non-empty string")
    if meta["machine"] != EXPECTED_MACHINE:
        raise ValueError(
            f"capture_metadata.machine: expected {EXPECTED_MACHINE!r}, got {meta['machine']!r}"
        )
    if type(meta["git_dirty"]) is not bool:
        raise ValueError("capture_metadata.git_dirty must be an observed boolean (git state unknown)")
    if not meta["power_and_load_conditions_user_reported"]:
        raise ValueError("power/load conditions must be recorded, not guessed")
    return report


def command_output(*args, timeout=PROBE_TIMEOUT_SECONDS):
    """Return stripped stdout, or None when the probe cannot be run (never a fabricated value)."""
    try:
        return subprocess.check_output(
            args, text=True, stderr=subprocess.DEVNULL, timeout=timeout
        ).strip()
    except (OSError, subprocess.SubprocessError):
        return None


def capture_metadata(environment):
    dirty = command_output("git", "status", "--porcelain")
    return {
        "capture_date_local": datetime.date.today().isoformat(),
        "machine": platform.machine(),
        "macos_version": platform.mac_ver()[0] or None,
        "cpu_brand": command_output("sysctl", "-n", "machdep.cpu.brand_string"),
        "rustc_version_verbose": command_output("rustc", "-Vv"),
        "git_commit": command_output("git", "rev-parse", "HEAD"),
        # None means "git state unknown", not "clean tree".
        "git_dirty": None if dirty is None else bool(dirty),
        "power_and_load_conditions_user_reported": environment,
        "runner": "user-operated local Mac (not GitHub Actions)",
    }


def fail(message):
    print(message, file=sys.stderr)
    return 1


def verify_only(path):
    try:
        report = json.loads(Path(path).read_text(encoding="utf-8"))
        verify_archive(report)
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        return fail(f"invalid baseline archive: {exc}")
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
        return fail("--environment must describe actual observed conditions")
    if platform.system() != "Darwin" or platform.machine() != EXPECTED_MACHINE:
        return fail("P0-01 capture requires a native Apple Silicon macOS machine")
    if not Path("Cargo.toml").is_file():
        return fail("run from the repository root")
    if not Path(args.image).is_file():
        return fail(f"image missing: {args.image}; run bash scripts/fetch-yolov8n-demo.sh")

    cmd = ["cargo", "run", "--release", "-p", "modelbox-cli",
           "--features", "onnx", "--", "bench-transport-yolov8",
           args.image, "21", "5"]
    print("Running: " + " ".join(cmd), file=sys.stderr)
    try:
        completed = subprocess.run(
            cmd,
            text=True,
            capture_output=True,
            check=False,
            timeout=EXECUTION_TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired:
        return fail(f"benchmark timed out after {EXECUTION_TIMEOUT_SECONDS}s")
    if completed.returncode:
        print(completed.stderr, file=sys.stderr)
        return fail(f"benchmark failed with exit code {completed.returncode}")
    try:
        report = verify(json.loads(completed.stdout))
    except (ValueError, json.JSONDecodeError) as exc:
        return fail(f"invalid Release report: {exc}")

    metadata = capture_metadata(args.environment.strip())
    report["capture_metadata"] = metadata
    try:
        verify_archive(report)
    except ValueError as exc:
        return fail(f"incomplete provenance: {exc}")

    date = metadata["capture_date_local"]
    out = args.output or Path(
        f"benchmarks/baselines/{date}-macos-arm64-yolov8n-owned-transport-release.json"
    )
    if out.exists():
        return fail(f"refusing to overwrite existing baseline: {out}")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Saved validated local baseline: {out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())