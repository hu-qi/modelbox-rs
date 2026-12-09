#!/usr/bin/env python3
"""Audit license compatibility across the ModelBox workspace.

Scans every crate manifest under `crates/`, verifies the declared license,
and reports the distribution matrix. Exits non-zero when a crate declares a
license incompatible with the workspace baseline (Apache-2.0).

Dependency-free so it can run in the release pipeline without network access.
"""

import json
import os
import sys

EXPECTED = "Apache-2.0"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def parse_manifest_license(path: str):
    license_value = None
    crate = None
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            stripped = line.strip()
            if stripped.startswith("name =") and crate is None:
                crate = stripped.split("=", 1)[1].strip().strip('"')
            elif stripped.startswith("license.workspace"):
                license_value = EXPECTED
            elif stripped.startswith("license ="):
                license_value = stripped.split("=", 1)[1].strip().strip('"')
    return crate, license_value


def main() -> int:
    crates_dir = os.path.join(ROOT, "crates")
    crate_licenses = {}
    mismatches = []

    for entry in sorted(os.listdir(crates_dir)):
        manifest = os.path.join(crates_dir, entry, "Cargo.toml")
        if not os.path.isfile(manifest):
            continue
        crate, license_value = parse_manifest_license(manifest)
        if crate is None:
            continue
        crate_licenses[crate] = license_value
        if license_value is None:
            mismatches.append({"crate": crate, "reason": "missing license field"})
        elif license_value != EXPECTED:
            mismatches.append(
                {"crate": crate, "reason": f"unexpected license {license_value}"}
            )

    root_manifest = os.path.join(ROOT, "Cargo.toml")
    _, root_license = parse_manifest_license(root_manifest)

    report = {
        "expected_license": EXPECTED,
        "root_license": root_license,
        "crates": crate_licenses,
        "mismatches": mismatches,
        "status": "pass" if not mismatches and root_license == EXPECTED else "fail",
    }

    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())