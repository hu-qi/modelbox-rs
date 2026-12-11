#!/usr/bin/env python3
"""Assert the `otel` feature stays optional (Issue #102).

Default dependency tree (no features) must not contain any `opentelemetry*`
crate; enabling `--features otel` on `modelbox-cli` must pull the exporter in.

Usage:
    python3 scripts/verify_otel_isolation.py [--offline]

Exits 0 on success, 1 on a leak or a missing opt-in dependency, 2 when cargo
itself cannot be executed.
"""

from __future__ import annotations

import shutil
import subprocess
import sys

PACKAGE = "modelbox-cli"
OTEL_FEATURE = "otel"
REQUIRED_WITH_FEATURE = ("opentelemetry", "opentelemetry_sdk", "opentelemetry-otlp")


def dependency_tree(features: str | None, offline: bool) -> set[str]:
    command = [
        "cargo",
        "tree",
        "--package",
        PACKAGE,
        "--edges",
        "normal",
        "--prefix",
        "none",
        "--format",
        "{p}",
    ]
    if features:
        command.extend(["--features", features])
    if offline:
        command.append("--offline")
    completed = subprocess.run(command, capture_output=True, text=True, check=False)
    if completed.returncode != 0:
        raise RuntimeError(
            f"`{' '.join(command)}` failed ({completed.returncode}): "
            f"{completed.stderr.strip() or completed.stdout.strip()}"
        )
    packages = set()
    for line in completed.stdout.splitlines():
        name = line.strip().split(" ")[0]
        if name:
            packages.add(name)
    return packages


def main(argv: list[str]) -> int:
    offline = "--offline" in argv
    if shutil.which("cargo") is None:
        print("error: cargo is not available on PATH", file=sys.stderr)
        return 2

    default_tree = dependency_tree(None, offline)
    opt_in_tree = dependency_tree(OTEL_FEATURE, offline)

    leaked = sorted(name for name in default_tree if name.startswith("opentelemetry"))
    if leaked:
        print(
            "error: the default build must not depend on OpenTelemetry, found: "
            + ", ".join(leaked),
            file=sys.stderr,
        )
        return 1

    missing = [name for name in REQUIRED_WITH_FEATURE if name not in opt_in_tree]
    if missing:
        print(
            "error: --features otel must pull in the exporter crates, missing: "
            + ", ".join(missing),
            file=sys.stderr,
        )
        return 1

    print(
        "ok: default {package} tree has no opentelemetry* crate; "
        "--features {feature} pulls {crates}".format(
            package=PACKAGE,
            feature=OTEL_FEATURE,
            crates=", ".join(REQUIRED_WITH_FEATURE),
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))