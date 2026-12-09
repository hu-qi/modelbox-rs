import copy
import importlib.util
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "verify_licensing.py"
MANIFEST = ROOT / "third_party" / "asset-manifest.json"
SPEC = importlib.util.spec_from_file_location("licensing_verifier", SCRIPT)
verifier = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verifier)


def real_manifest():
    return json.loads(MANIFEST.read_text(encoding="utf-8"))


class ManifestContractTest(unittest.TestCase):
    def test_repository_manifest_and_docs_agree(self):
        errors, warnings = verifier.verify_all(MANIFEST, ROOT)
        self.assertEqual(errors, [])
        self.assertEqual(warnings, [])

    def test_every_asset_declares_provenance_fields(self):
        for asset in real_manifest()["assets"]:
            for field in verifier.REQUIRED_ASSET_FIELDS:
                self.assertIn(field, asset)
            self.assertIn(asset["checksum"]["algorithm"], verifier.CHECKSUM_ALGORITHMS)
            self.assertIn(asset["commercial_use"], verifier.COMMERCIAL_STATES)

    def test_missing_required_field_is_rejected(self):
        manifest = real_manifest()
        del manifest["assets"][0]["checksum"]
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("missing required field checksum" in error for error in errors))

    def test_duplicate_asset_id_is_rejected(self):
        manifest = real_manifest()
        manifest["assets"][1]["id"] = manifest["assets"][0]["id"]
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("duplicate id" in error for error in errors))

    def test_copyleft_asset_cannot_claim_commercial_permission(self):
        manifest = real_manifest()
        for asset in manifest["assets"]:
            if asset["license"]["spdx_id"] == "AGPL-3.0":
                asset["commercial_use"] = "permitted"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("must not claim commercial_use=permitted" in error for error in errors))

    def test_copyleft_family_prefix_matches_or_later_and_only_variants(self):
        for spdx in ("AGPL-3.0-only", "GPL-2.0-or-later", "LGPL-2.1-only", "MPL-2.0"):
            self.assertTrue(verifier.is_copyleft_spdx(spdx), spdx)
        for spdx in ("MIT", "Apache-2.0", "BSD-3-Clause", "unknown"):
            self.assertFalse(verifier.is_copyleft_spdx(spdx), spdx)

    def test_copyleft_only_variant_cannot_claim_commercial_permission(self):
        manifest = real_manifest()
        manifest["assets"][0]["license"]["spdx_id"] = "AGPL-3.0-only"
        manifest["assets"][0]["commercial_use"] = "permitted"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("copyleft asset AGPL-3.0-only" in error for error in errors))

    def test_copyleft_asset_release_artifact_must_be_prohibited(self):
        manifest = real_manifest()
        manifest["assets"][0]["redistribution"]["in_release_artifacts"] = "permitted"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(
            any("must set redistribution.in_release_artifacts=prohibited" in error for error in errors)
        )

    def test_download_only_asset_release_artifact_must_be_prohibited(self):
        manifest = real_manifest()
        asset = next(asset for asset in manifest["assets"] if asset["id"] == "mnist-idx-test-images")
        asset["license"]["spdx_id"] = "MIT"
        asset["redistribution"]["in_release_artifacts"] = "permitted_with_notice"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(
            any("must set redistribution.in_release_artifacts=prohibited" in error for error in errors)
        )

    def test_in_repo_must_match_tracked_in_git(self):
        manifest = real_manifest()
        manifest["assets"][0]["redistribution"]["in_repo"] = True
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("redistribution.in_repo must match tracked_in_git" in error for error in errors))

    def test_in_repo_must_be_boolean(self):
        manifest = real_manifest()
        manifest["assets"][2]["redistribution"]["in_repo"] = "yes"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("redistribution.in_repo must be a boolean" in error for error in errors))

    def test_in_release_artifacts_must_be_enum(self):
        manifest = real_manifest()
        manifest["assets"][2]["redistribution"]["in_release_artifacts"] = "banana"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(
            any("redistribution.in_release_artifacts must be one of" in error for error in errors)
        )

    def test_unknown_checksum_algorithm_is_rejected(self):
        manifest = real_manifest()
        manifest["assets"][0]["checksum"]["algorithm"] = "md5"
        errors = verifier.validate_manifest_structure(manifest)
        self.assertTrue(any("unsupported checksum algorithm" in error for error in errors))


class ChecksumTest(unittest.TestCase):
    def test_sha256_mismatch_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "asset.bin"
            path.write_bytes(b"not the pinned asset")
            errors = verifier.check_checksum(
                path, {"algorithm": "sha256", "value": "0" * 64}
            )
            self.assertTrue(any("checksum mismatch" in error for error in errors))

    def test_git_blob_hash_matches_tracked_mnist_model(self):
        actual = verifier.git_blob_sha1_file(ROOT / "examples" / "mnist.onnx")
        manifest = {asset["id"]: asset for asset in real_manifest()["assets"]}
        self.assertEqual(actual, manifest["mnist-onnx-model"]["checksum"]["value"])

    def test_git_blob_hash_mismatch_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "asset.bin"
            path.write_bytes(b"not the pinned asset")
            errors = verifier.check_checksum(
                path, {"algorithm": "git-blob-sha1", "value": "0" * 40}
            )
            self.assertTrue(any("checksum mismatch" in error for error in errors))


class AssetTrackingTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.directory.name)

    def tearDown(self):
        self.directory.cleanup()

    def test_download_only_asset_must_not_be_tracked(self):
        if not shutil.which("git"):
            self.skipTest("git is unavailable")
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        (self.root / "datasets").mkdir()
        asset_path = self.root / "datasets" / "weights.onnx"
        asset_path.write_bytes(b"weights")
        (self.root / ".gitignore").write_text("/datasets/\n", encoding="utf-8")
        subprocess.run(
            ["git", "add", "-f", "datasets/weights.onnx"], cwd=self.root, check=True
        )

        manifest = {
            "assets": [
                {
                    "id": "download-only-weight",
                    "kind": "model",
                    "local_path": "datasets/weights.onnx",
                    "download_url": "https://example.invalid/weights.onnx",
                    "checksum": {"algorithm": "sha256", "value": "0" * 64},
                    "license": {
                        "spdx_id": "AGPL-3.0",
                        "license_file": None,
                        "verified_at": "2026-12-09",
                        "verification_note": "fixture",
                    },
                    "tracked_in_git": False,
                    "redistribution": {"in_repo": False, "in_release_artifacts": "prohibited"},
                    "commercial_use": "requires_license",
                    "obligations": [],
                }
            ]
        }
        errors, _ = verifier.verify_assets(manifest, self.root)
        self.assertTrue(any("download-only asset is tracked in Git" in error for error in errors))

    def test_tracked_asset_missing_file_is_rejected(self):
        manifest = real_manifest()
        manifest["assets"] = [copy.deepcopy(manifest["assets"][2])]
        manifest["assets"][0]["local_path"] = "examples/does-not-exist.onnx"
        errors, _ = verifier.verify_assets(manifest, self.root)
        self.assertTrue(any("tracked asset missing" in error for error in errors))


class FetchScriptDriftTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.directory.name)
        (self.root / "scripts").mkdir()

    def tearDown(self):
        self.directory.cleanup()

    def test_detects_model_and_dataset_hash_drift(self):
        (self.root / "scripts" / "fetch-yolov8n-demo.sh").write_text(
            'MODEL_SHA256="' + "1" * 64 + '"\nIMAGE_GIT_BLOB="' + "2" * 40 + '"\n',
            encoding="utf-8",
        )
        (self.root / "scripts" / "fetch-mnist-test.sh").write_text(
            'fetch_verified "t10k-images-idx3-ubyte.gz" "' + "3" * 64 + '"\n'
            'fetch_verified "t10k-labels-idx1-ubyte.gz" "' + "4" * 64 + '"\n',
            encoding="utf-8",
        )
        errors = verifier.cross_check_fetch_scripts(real_manifest(), self.root)
        self.assertTrue(any("MODEL_SHA256 drift" in error for error in errors))
        self.assertTrue(any("IMAGE_GIT_BLOB drift" in error for error in errors))
        self.assertTrue(any("checksum drift for t10k-images-idx3-ubyte.gz" in error for error in errors))
        self.assertTrue(any("checksum drift for t10k-labels-idx1-ubyte.gz" in error for error in errors))

    def test_missing_constants_are_reported(self):
        (self.root / "scripts" / "fetch-yolov8n-demo.sh").write_text("#!/bin/sh\n", encoding="utf-8")
        (self.root / "scripts" / "fetch-mnist-test.sh").write_text("#!/bin/sh\n", encoding="utf-8")
        errors = verifier.cross_check_fetch_scripts(real_manifest(), self.root)
        self.assertTrue(any("MODEL_SHA256 constant not found" in error for error in errors))
        self.assertTrue(any("no fetch_verified checksums found" in error for error in errors))


class LicensingDocumentTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.directory.name)
        (self.root / "docs").mkdir()

    def tearDown(self):
        self.directory.cleanup()

    def write_doc(self, text):
        (self.root / "docs" / "licensing.md").write_text(text, encoding="utf-8")

    def test_missing_document_is_reported(self):
        errors = verifier.verify_licensing_doc(real_manifest(), self.root)
        self.assertTrue(any("docs/licensing.md is missing" in error for error in errors))

    def test_undocumented_asset_is_reported(self):
        self.write_doc(
            "downloadable, not a commercial license, AGPL-3.0\n"
            "mnist-onnx-model mnist-test-10-csv mnist-idx-test-images mnist-idx-test-labels "
            "yolov8n-onnx-weight\n"
        )
        errors = verifier.verify_licensing_doc(real_manifest(), self.root)
        self.assertTrue(any("does not document asset id 'bus-jpg-photo'" in error for error in errors))

    def test_forbidden_commercial_claim_is_rejected(self):
        self.write_doc(
            "downloadable, not a commercial license, AGPL-3.0\n"
            "free for commercial use\n"
            "yolov8n-onnx-weight bus-jpg-photo mnist-onnx-model mnist-test-10-csv "
            "mnist-idx-test-images mnist-idx-test-labels\n"
        )
        errors = verifier.verify_licensing_doc(real_manifest(), self.root)
        self.assertTrue(any("forbidden claim" in error for error in errors))


if __name__ == "__main__":
    unittest.main()