#!/usr/bin/env python3
"""Verify the third-party asset manifest and release compliance documentation.

Read-only, no network, no third-party dependencies. Fails closed: any structural
drift, checksum mismatch, accidental vendoring of a download-only asset, or
missing licensing statement is reported with a non-zero exit status.

Usage:
    python3 scripts/verify_licensing.py
    python3 scripts/verify_licensing.py --json
"""

import argparse
import hashlib
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = ROOT / "third_party" / "asset-manifest.json"

REQUIRED_ASSET_FIELDS = (
    "id",
    "kind",
    "local_path",
    "checksum",
    "license",
    "tracked_in_git",
    "redistribution",
    "commercial_use",
)
REQUIRED_LICENSE_FIELDS = ("spdx_id", "license_file", "verified_at", "verification_note")
CHECKSUM_ALGORITHMS = ("sha256", "git-blob-sha1")
COMMERCIAL_STATES = ("permitted", "requires_license", "unknown")
RELEASE_ARTIFACT_STATES = ("prohibited", "permitted_with_notice")
COPYLEFT_FAMILIES = ("AGPL", "GPL", "LGPL", "MPL")
DOC_REQUIRED_MARKERS = (
    "not a commercial license",
    "downloadable",
    "AGPL-3.0",
)
DOC_FORBIDDEN_MARKERS = ("free for commercial",)


def run_git(args, cwd):
    try:
        return subprocess.run(
            ["git", *args],
            cwd=str(cwd),
            capture_output=True,
            text=True,
            check=False,
        )
    except FileNotFoundError:
        return None


def git_available(root):
    completed = run_git(["rev-parse", "--is-inside-work-tree"], root)
    return completed is not None and completed.returncode == 0


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def git_blob_sha1_file(path):
    data = path.read_bytes()
    digest = hashlib.sha1()
    digest.update(b"blob %d\0" % len(data))
    digest.update(data)
    return digest.hexdigest()


def check_checksum(path, checksum):
    algorithm = checksum.get("algorithm")
    expected = checksum.get("value")
    if algorithm not in CHECKSUM_ALGORITHMS:
        return [f"unsupported checksum algorithm {algorithm!r}"]
    if not isinstance(expected, str) or not expected:
        return ["checksum value must be a non-empty string"]
    if algorithm == "sha256":
        actual = sha256_file(path)
    else:
        actual = git_blob_sha1_file(path)
    if actual != expected:
        return [f"checksum mismatch for {path.name}: expected {expected}, got {actual}"]
    return []


def is_tracked(root, relative_path):
    completed = run_git(["ls-files", "--error-unmatch", relative_path], root)
    if completed is None:
        return None
    return completed.returncode == 0


def is_ignored(root, relative_path):
    completed = run_git(["check-ignore", "-q", relative_path], root)
    if completed is None:
        return None
    return completed.returncode == 0


def is_copyleft_spdx(spdx_id):
    if not isinstance(spdx_id, str) or not spdx_id:
        return False
    normalized = spdx_id.upper()
    return any(
        normalized == family or normalized.startswith(family + "-")
        for family in COPYLEFT_FAMILIES
    )


def validate_manifest_structure(manifest):
    errors = []
    if not isinstance(manifest, dict):
        return ["manifest must be a JSON object"]
    if manifest.get("schema_version") != 1:
        errors.append("schema_version must be 1")
    if not isinstance(manifest.get("repository_license"), str) or not manifest.get("repository_license"):
        errors.append("repository_license must be a non-empty string")
    assets = manifest.get("assets")
    if not isinstance(assets, list) or not assets:
        return errors + ["assets must be a non-empty list"]

    seen_ids = set()
    for index, asset in enumerate(assets):
        label = f"assets[{index}]"
        if not isinstance(asset, dict):
            errors.append(f"{label} must be an object")
            continue
        for field in REQUIRED_ASSET_FIELDS:
            if field not in asset:
                errors.append(f"{label} missing required field {field}")
        asset_id = asset.get("id")
        if not isinstance(asset_id, str) or not asset_id:
            errors.append(f"{label} id must be a non-empty string")
        elif asset_id in seen_ids:
            errors.append(f"{label} duplicate id {asset_id}")
        else:
            seen_ids.add(asset_id)

        checksum = asset.get("checksum")
        if not isinstance(checksum, dict):
            errors.append(f"{label} checksum must be an object")
        elif checksum.get("algorithm") not in CHECKSUM_ALGORITHMS:
            errors.append(f"{label} unsupported checksum algorithm {checksum.get('algorithm')!r}")
        elif not isinstance(checksum.get("value"), str) or not checksum.get("value"):
            errors.append(f"{label} checksum value must be a non-empty string")

        license_info = asset.get("license")
        if not isinstance(license_info, dict):
            errors.append(f"{label} license must be an object")
        else:
            for field in REQUIRED_LICENSE_FIELDS:
                if field not in license_info:
                    errors.append(f"{label} license missing field {field}")
            if not isinstance(license_info.get("spdx_id"), str) or not license_info.get("spdx_id"):
                errors.append(f"{label} license.spdx_id must be a non-empty string")

        redistribution = asset.get("redistribution")
        if not isinstance(redistribution, dict):
            errors.append(f"{label} redistribution must be an object")
        else:
            for field in ("in_repo", "in_release_artifacts"):
                if field not in redistribution:
                    errors.append(f"{label} redistribution missing field {field}")
            if "in_repo" in redistribution and not isinstance(redistribution.get("in_repo"), bool):
                errors.append(f"{label} redistribution.in_repo must be a boolean")
            if (
                "in_release_artifacts" in redistribution
                and redistribution.get("in_release_artifacts") not in RELEASE_ARTIFACT_STATES
            ):
                errors.append(
                    f"{label} redistribution.in_release_artifacts must be one of "
                    f"{', '.join(RELEASE_ARTIFACT_STATES)}"
                )

        if asset.get("commercial_use") not in COMMERCIAL_STATES:
            errors.append(
                f"{label} commercial_use must be one of {', '.join(COMMERCIAL_STATES)}"
            )
        tracked = asset.get("tracked_in_git")
        if not isinstance(tracked, bool):
            errors.append(f"{label} tracked_in_git must be a boolean")

        spdx = (license_info or {}).get("spdx_id", "")
        copyleft = is_copyleft_spdx(spdx)
        if copyleft and asset.get("commercial_use") == "permitted":
            errors.append(f"{label} copyleft asset {spdx} must not claim commercial_use=permitted")

        if isinstance(redistribution, dict):
            in_repo = redistribution.get("in_repo")
            in_release = redistribution.get("in_release_artifacts")
            if isinstance(tracked, bool) and isinstance(in_repo, bool) and in_repo != tracked:
                errors.append(f"{label} redistribution.in_repo must match tracked_in_git")
            if (copyleft or tracked is False) and in_release != "prohibited":
                errors.append(
                    f"{label} copyleft or download-only asset must set "
                    "redistribution.in_release_artifacts=prohibited"
                )
    return errors


def verify_assets(manifest, root):
    errors = []
    warnings = []
    git_present = git_available(root)
    if not git_present:
        warnings.append("git not available; tracking and ignore checks were skipped")

    for asset in manifest.get("assets", []):
        asset_id = asset.get("id", "<unknown>")
        relative_path = asset.get("local_path")
        if not isinstance(relative_path, str) or not relative_path:
            errors.append(f"{asset_id}: local_path must be a non-empty string")
            continue
        path = root / relative_path
        tracked = asset.get("tracked_in_git")

        if tracked:
            if not path.is_file():
                errors.append(f"{asset_id}: tracked asset missing at {relative_path}")
                continue
            errors.extend(f"{asset_id}: {error}" for error in check_checksum(path, asset.get("checksum", {})))
        else:
            if not asset.get("download_url"):
                errors.append(f"{asset_id}: download-only asset must declare download_url")
            if git_present:
                tracked_result = is_tracked(root, relative_path)
                if tracked_result:
                    errors.append(f"{asset_id}: download-only asset is tracked in Git at {relative_path}")
                ignored_result = is_ignored(root, relative_path)
                if ignored_result is False:
                    errors.append(f"{asset_id}: download destination {relative_path} is not gitignored")

        license_info = asset.get("license", {})
        license_file = license_info.get("license_file")
        if license_file:
            license_path = root / license_file
            if not license_path.is_file() or license_path.stat().st_size == 0:
                errors.append(f"{asset_id}: declared license_file {license_file} is missing or empty")
        elif tracked:
            errors.append(f"{asset_id}: tracked asset must declare a license_file")
    return errors, warnings


def parse_yolo_fetch_constants(root):
    script = root / "scripts" / "fetch-yolov8n-demo.sh"
    if not script.is_file():
        return {}
    text = script.read_text(encoding="utf-8")
    constants = {}
    model = re.search(r'^MODEL_SHA256="([0-9a-f]{64})"', text, re.MULTILINE)
    image = re.search(r'^IMAGE_GIT_BLOB="([0-9a-f]{40})"', text, re.MULTILINE)
    if model:
        constants["model_sha256"] = model.group(1)
    if image:
        constants["image_git_blob"] = image.group(1)
    return constants


def parse_mnist_fetch_checksums(root):
    script = root / "scripts" / "fetch-mnist-test.sh"
    if not script.is_file():
        return {}
    text = script.read_text(encoding="utf-8")
    return {name: digest for name, digest in re.findall(r'fetch_verified "([^"]+)" "([0-9a-f]{64})"', text)}


def cross_check_fetch_scripts(manifest, root):
    errors = []
    by_id = {asset.get("id"): asset for asset in manifest.get("assets", [])}

    yolo_constants = parse_yolo_fetch_constants(root)
    model_asset = by_id.get("yolov8n-onnx-weight", {})
    expected_model = (model_asset.get("checksum") or {}).get("value")
    if "model_sha256" not in yolo_constants:
        errors.append("fetch-yolov8n-demo.sh: MODEL_SHA256 constant not found")
    elif expected_model != yolo_constants["model_sha256"]:
        errors.append(
            "fetch-yolov8n-demo.sh MODEL_SHA256 drift: "
            f"manifest {expected_model!r} vs script {yolo_constants['model_sha256']!r}"
        )

    image_asset = by_id.get("bus-jpg-photo", {})
    expected_image = (image_asset.get("checksum") or {}).get("value")
    if "image_git_blob" not in yolo_constants:
        errors.append("fetch-yolov8n-demo.sh: IMAGE_GIT_BLOB constant not found")
    elif expected_image != yolo_constants["image_git_blob"]:
        errors.append(
            "fetch-yolov8n-demo.sh IMAGE_GIT_BLOB drift: "
            f"manifest {expected_image!r} vs script {yolo_constants['image_git_blob']!r}"
        )

    mnist_checksums = parse_mnist_fetch_checksums(root)
    if not mnist_checksums:
        errors.append("fetch-mnist-test.sh: no fetch_verified checksums found")
    for filename, digest in mnist_checksums.items():
        matching = [
            asset
            for asset in manifest.get("assets", [])
            if str(asset.get("local_path", "")).endswith("/" + filename)
        ]
        if len(matching) != 1:
            errors.append(f"fetch-mnist-test.sh checksum has no unique manifest asset: {filename}")
            continue
        asset = matching[0]
        declaration = (asset.get("checksum") or {}).get("value")
        if declaration != digest:
            errors.append(
                f"fetch-mnist-test.sh checksum drift for {filename}: "
                f"manifest {declaration!r} vs script {digest!r}"
            )
    return errors


def verify_licensing_doc(manifest, root):
    errors = []
    path = root / "docs" / "licensing.md"
    if not path.is_file():
        return ["docs/licensing.md is missing"]
    text = path.read_text(encoding="utf-8")
    lowered = text.lower()
    for marker in DOC_REQUIRED_MARKERS:
        if marker.lower() not in lowered:
            errors.append(f"docs/licensing.md missing required statement {marker!r}")
    for marker in DOC_FORBIDDEN_MARKERS:
        if marker in lowered:
            errors.append(f"docs/licensing.md contains forbidden claim {marker!r}")
    for asset in manifest.get("assets", []):
        asset_id = asset.get("id", "")
        if asset_id and asset_id not in text:
            errors.append(f"docs/licensing.md does not document asset id {asset_id!r}")
    return errors


def verify_all(manifest_path, root):
    errors = []
    warnings = []
    try:
        manifest = json.loads(pathlib.Path(manifest_path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        return [f"cannot read manifest {manifest_path}: {error}"], []

    errors.extend(validate_manifest_structure(manifest))
    if errors:
        return errors, warnings

    asset_errors, asset_warnings = verify_assets(manifest, root)
    errors.extend(asset_errors)
    warnings.extend(asset_warnings)
    errors.extend(cross_check_fetch_scripts(manifest, root))
    errors.extend(verify_licensing_doc(manifest, root))
    return errors, warnings


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", default=str(DEFAULT_MANIFEST), help="manifest JSON path")
    parser.add_argument("--repo-root", default=str(ROOT), help="repository root")
    parser.add_argument("--json", action="store_true", help="machine-readable result")
    args = parser.parse_args(argv)

    errors, warnings = verify_all(pathlib.Path(args.manifest), pathlib.Path(args.repo_root))

    if args.json:
        print(
            json.dumps(
                {
                    "ok": not errors,
                    "errors": errors,
                    "warnings": warnings,
                },
                ensure_ascii=False,
            )
        )
    else:
        for warning in warnings:
            print(f"WARN: {warning}")
        for error in errors:
            print(f"FAIL: {error}")
        if not errors:
            print(f"OK: licensing manifest, fetch scripts and docs agree ({args.manifest})")
    return 0 if not errors else 1


if __name__ == "__main__":
    sys.exit(main())