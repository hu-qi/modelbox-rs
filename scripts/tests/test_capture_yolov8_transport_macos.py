"""Pure validation tests; fixture timings are synthetic, NOT Mac measurements."""
import contextlib
import importlib.util
import io
import json
import os
import pathlib
import subprocess
import tempfile
import unittest
from unittest import mock

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "capture-yolov8-transport-macos.py"
spec = importlib.util.spec_from_file_location("transport_capture", SCRIPT)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def metadata():
    return {
        "capture_date_local": "2026-10-11",
        "machine": "arm64",
        "macos_version": "15.0",
        "cpu_brand": "Apple M2",
        "rustc_version_verbose": "rustc 1.80.0 (abcd 2024-01-01)",
        "git_commit": "f17a157",
        "git_dirty": False,
        "power_and_load_conditions_user_reported": "idle, AC power",
        "runner": "user-operated local Mac (not GitHub Actions)",
    }


def sample():
    return {
        "benchmark": "yolov8n_input_identity_graph_transport_control",
        "profile": "release",
        "input_tensor_bytes": 4915200,
        "measured_pairs": 21,
        "warmup_pairs": 5,
        "onnx_model_loaded": False,
        "output_matches_input_exactly": True,
        "graph_tensor_buffer_reused": True,
        "direct_tensor_buffer_reused": True,
        "same_graph_topology_as_onnx": True,
        "preprocessing_and_input_clones_outside_timed_intervals": True,
        "paired_graph_minus_direct_ms": [0.1] * 21,
        "graph_identity_ms": {"min": 1, "mean": 2, "p50": 2, "p95": 3, "max": 4},
        "direct_owned_identity_ms": {"min": 0.1, "mean": 0.2, "p50": 0.2, "p95": 0.3, "max": 0.4},
    }


def archive():
    report = sample()
    report["capture_metadata"] = metadata()
    return report


def run_main(argv):
    """Invoke main() with argv; return exit code (SystemExit code coerced)."""
    with mock.patch.object(module.sys, "argv", ["capture"] + argv), \
            contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        try:
            return module.main()
        except SystemExit as exc:  # argparse usage errors
            return exc.code


class TransportCaptureValidationTests(unittest.TestCase):
    def test_accepts_structural_report(self):
        module.verify(sample())

    def test_accepts_archive_with_provenance(self):
        module.verify_archive(archive())

    def test_archive_requires_metadata(self):
        with self.assertRaises(ValueError):
            module.verify_archive(sample())

    def test_archive_requires_power_conditions(self):
        report = archive()
        report["capture_metadata"]["power_and_load_conditions_user_reported"] = ""
        with self.assertRaises(ValueError):
            module.verify_archive(report)

    def test_archive_requires_provenance_keys(self):
        for key in ("macos_version", "cpu_brand", "rustc_version_verbose", "git_commit"):
            with self.subTest(key=key):
                report = archive()
                del report["capture_metadata"][key]
                with self.assertRaises(ValueError):
                    module.verify_archive(report)

    def test_archive_rejects_empty_or_null_provenance_values(self):
        for key in ("macos_version", "cpu_brand", "rustc_version_verbose", "git_commit"):
            for bad in (None, "", "   "):
                with self.subTest(key=key, bad=bad):
                    report = archive()
                    report["capture_metadata"][key] = bad
                    with self.assertRaises(ValueError):
                        module.verify_archive(report)

    def test_archive_rejects_unknown_git_state(self):
        report = archive()
        report["capture_metadata"]["git_dirty"] = None
        with self.assertRaises(ValueError):
            module.verify_archive(report)

    def test_archive_rejects_non_apple_silicon_machine(self):
        for bad in ("x86_64", "", None):
            with self.subTest(machine=bad):
                report = archive()
                report["capture_metadata"]["machine"] = bad
                with self.assertRaises(ValueError):
                    module.verify_archive(report)

    def test_rejects_debug(self):
        report = sample()
        report["profile"] = "debug"
        with self.assertRaises(ValueError):
            module.verify(report)

    def test_rejects_missing_pair(self):
        report = sample()
        report["paired_graph_minus_direct_ms"].pop()
        with self.assertRaises(ValueError):
            module.verify(report)

    def test_rejects_missing_pointer_proof(self):
        report = sample()
        report["graph_tensor_buffer_reused"] = False
        with self.assertRaises(ValueError):
            module.verify(report)

    def test_rejects_bad_percentile_order(self):
        report = sample()
        report["graph_identity_ms"]["p95"] = 0.5
        with self.assertRaises(ValueError):
            module.verify(report)

    def test_rejects_wrong_size_and_wrong_pair_count(self):
        for key, bad in (("input_tensor_bytes", 12), ("measured_pairs", 3)):
            with self.subTest(key=key):
                report = sample()
                report[key] = bad
                with self.assertRaises(ValueError):
                    module.verify(report)

    def test_rejects_bool_as_measurement(self):
        report = sample()
        report["paired_graph_minus_direct_ms"][0] = True
        with self.assertRaises(ValueError):
            module.verify(report)
        report = sample()
        report["graph_identity_ms"]["p50"] = True
        with self.assertRaises(ValueError):
            module.verify(report)

    def test_capture_metadata_marks_unknown_git_state(self):
        with mock.patch.object(module, "command_output", return_value=None):
            meta = module.capture_metadata("idle, AC power")
        self.assertIsNone(meta["git_dirty"])

    def test_capture_metadata_records_clean_and_dirty_tree(self):
        for porcelain, expected in (("", False), (" M src/lib.rs\n", True)):
            with self.subTest(porcelain=porcelain):
                def fake_output(*args, **kwargs):
                    return porcelain if args[:2] == ("git", "status") else "value"

                with mock.patch.object(module, "command_output", side_effect=fake_output):
                    meta = module.capture_metadata("idle, AC power")
                self.assertIs(meta["git_dirty"], expected)


class TransportCaptureCliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = pathlib.Path(self._tmp.name)
        (self.root / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
        (self.root / "benchmarks/datasets/detection").mkdir(parents=True)
        (self.root / "benchmarks/datasets/detection/bus.jpg").write_bytes(b"jpeg")
        cwd = pathlib.Path.cwd()
        self.addCleanup(os.chdir, cwd)
        os.chdir(self.root)

    def test_verify_only_accepts_valid_archive(self):
        path = self.root / "archive.json"
        path.write_text(json.dumps(archive()), encoding="utf-8")
        self.assertEqual(run_main(["--verify-only", str(path)]), 0)

    def test_verify_only_rejects_missing_file(self):
        self.assertEqual(run_main(["--verify-only", "missing.json"]), 1)

    def test_verify_only_rejects_null_provenance(self):
        report = archive()
        report["capture_metadata"]["cpu_brand"] = None
        path = self.root / "archive.json"
        path.write_text(json.dumps(report), encoding="utf-8")
        self.assertEqual(run_main(["--verify-only", str(path)]), 1)

    def test_refuses_without_environment(self):
        self.assertEqual(run_main([]), 1)

    def test_refuses_non_apple_silicon(self):
        with mock.patch("platform.system", return_value="Linux"), \
                mock.patch("platform.machine", return_value="x86_64"), \
                mock.patch.object(module.subprocess, "run") as runner:
            self.assertEqual(run_main(["--environment", "idle"]), 1)
        runner.assert_not_called()

    def test_refuses_benchmark_failure(self):
        completed = subprocess.CompletedProcess(["cargo"], 101, stdout="", stderr="boom")
        with mock.patch("platform.system", return_value="Darwin"), \
                mock.patch("platform.machine", return_value="arm64"), \
                mock.patch.object(module.subprocess, "run", return_value=completed):
            self.assertEqual(run_main(["--environment", "idle"]), 1)

    def test_refuses_benchmark_timeout(self):
        with mock.patch("platform.system", return_value="Darwin"), \
                mock.patch("platform.machine", return_value="arm64"), \
                mock.patch.object(module.subprocess, "run",
                                  side_effect=subprocess.TimeoutExpired(["cargo"], 1)):
            self.assertEqual(run_main(["--environment", "idle"]), 1)

    def test_refuses_invalid_stdout(self):
        completed = subprocess.CompletedProcess(["cargo"], 0, stdout="{}", stderr="")
        with mock.patch("platform.system", return_value="Darwin"), \
                mock.patch("platform.machine", return_value="arm64"), \
                mock.patch.object(module.subprocess, "run", return_value=completed):
            self.assertEqual(run_main(["--environment", "idle"]), 1)

    def test_refuses_overwrite_existing_baseline(self):
        out = self.root / "existing.json"
        out.write_text("{}", encoding="utf-8")
        with mock.patch("platform.system", return_value="Darwin"), \
                mock.patch("platform.machine", return_value="arm64"), \
                mock.patch.object(module.subprocess, "run",
                                  return_value=subprocess.CompletedProcess(
                                      ["cargo"], 0, stdout=json.dumps(sample()), stderr="")), \
                mock.patch.object(module, "capture_metadata", return_value=metadata()):
            self.assertEqual(run_main(["--environment", "idle", "--output", str(out)]), 1)
        self.assertEqual(out.read_text(encoding="utf-8"), "{}")

    def test_writes_validated_archive(self):
        out = self.root / "fresh.json"
        with mock.patch("platform.system", return_value="Darwin"), \
                mock.patch("platform.machine", return_value="arm64"), \
                mock.patch.object(module.subprocess, "run",
                                  return_value=subprocess.CompletedProcess(
                                      ["cargo"], 0, stdout=json.dumps(sample()), stderr="")), \
                mock.patch.object(module, "capture_metadata", return_value=metadata()):
            self.assertEqual(run_main(["--environment", "idle", "--output", str(out)]), 0)
        written = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(written["capture_metadata"]["cpu_brand"], "Apple M2")


if __name__ == "__main__":
    unittest.main()