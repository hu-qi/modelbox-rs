import copy
import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "compare-yolov8-baseline.py"
SPEC = importlib.util.spec_from_file_location("compare_yolov8_baseline", SCRIPT)
comparator = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(comparator)

STAGES = comparator.STAGES


def document(scale=1.0):
    latency = {}
    for index, stage in enumerate(STAGES):
        value = (index + 1) * 1.0 * scale
        latency[stage] = {"mean": value, "p50": value, "p95": value}
    return {
        "model_shape": [1, 3, 640, 640],
        "output_shape": [1, 84, 8400],
        "thresholds": {"confidence": 0.25, "iou": 0.45, "max_detections": 300},
        "latency_ms": latency,
    }


class CompareYoloBaselineTest(unittest.TestCase):
    def test_identical_rerun_is_within_noise(self):
        result = comparator.compare_stages(document(), document())
        self.assertEqual(result["overall"]["verdict"], "within_noise")
        self.assertEqual(result["overall"]["delta_ms"], 0)
        self.assertFalse(result["is_measured_video_fps"])

    def test_lower_rerun_is_improved(self):
        result = comparator.compare_stages(document(), document(scale=0.8))
        self.assertEqual(result["overall"]["verdict"], "improved")
        self.assertAlmostEqual(result["overall"]["delta_pct"], -20.0)

    def test_higher_rerun_is_regressed(self):
        result = comparator.compare_stages(document(), document(scale=1.2))
        self.assertEqual(result["overall"]["verdict"], "regressed")

    def test_small_change_is_within_noise(self):
        result = comparator.compare_stages(document(), document(scale=1.03))
        self.assertEqual(result["overall"]["verdict"], "within_noise")

    def test_rejects_shape_mismatch(self):
        rerun = document()
        rerun["model_shape"] = [1, 3, 320, 320]
        with self.assertRaises(ValueError):
            comparator.compare_stages(document(), rerun)

    def test_rejects_missing_stage(self):
        rerun = document()
        del rerun["latency_ms"]["end_to_end"]
        with self.assertRaises(ValueError):
            comparator.compare_stages(document(), rerun)

    def test_missing_baseline_cold_start_is_noted(self):
        rerun = document()
        rerun["cold_start_ms"] = {"total_cold_start_ms": 12.5}
        result = comparator.compare_stages(document(), rerun)
        self.assertEqual(result["cold_start"]["comparison"], "n/a: baseline has no cold_start_ms")

    def test_cold_start_is_never_added_to_stages(self):
        rerun = document()
        rerun["cold_start_ms"] = {"total_cold_start_ms": 999.0}
        result = comparator.compare_stages(document(), rerun)
        self.assertEqual(result["overall"]["rerun_mean_ms"], document()["latency_ms"]["end_to_end"]["mean"])


if __name__ == "__main__":
    unittest.main()