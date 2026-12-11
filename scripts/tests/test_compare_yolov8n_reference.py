#!/usr/bin/env python3
"""Unit tests for the dependency-free YOLOv8n reference comparator."""

import array
import copy
import hashlib
import json
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import compare_yolov8n_reference as comparator  # noqa: E402

MODEL_BYTES = b"pinned-model-bytes"
IMAGE_BYTES = b"pinned-image-bytes"


def write_file(path, data):
    with open(path, "wb") as handle:
        handle.write(data)


def build_reference():
    return {
        "schema_version": 1,
        "kind": "independent-python-onnxruntime-reference",
        "provenance": {
            "model_sha256": hashlib.sha256(MODEL_BYTES).hexdigest(),
            "image_sha256": hashlib.sha256(IMAGE_BYTES).hexdigest(),
            "image_git_blob": hashlib.sha1(
                ("blob %d\0" % len(IMAGE_BYTES)).encode("ascii") + IMAGE_BYTES).hexdigest(),
        },
        "preprocess": {
            "letterbox": {"gain": 0.5925925925925926, "left": 80, "top": 0,
                          "scaled_width": 480, "scaled_height": 640},
        },
        "source_image_width": 810,
        "source_image_height": 1080,
        "raw_output": {
            "shape": [1, 84, 8400],
            "stats": {
                "overall": {"min": -12.5, "max": 637.25, "mean": 1.5, "mean_abs": 4.25},
                "groups": {
                    "cx": {"min": 0.1, "max": 636.2, "mean": 320.0, "mean_abs": 320.0},
                    "cy": {"min": 0.1, "max": 637.25, "mean": 321.0, "mean_abs": 321.0},
                    "w": {"min": 0.2, "max": 459.8, "mean": 40.0, "mean_abs": 45.0},
                    "h": {"min": 0.2, "max": 504.9, "mean": 44.0, "mean_abs": 49.0},
                    "class": {"min": 0.0, "max": 0.92, "mean": 0.05, "mean_abs": 0.08},
                },
            },
        },
        "postprocess": {"confidence_threshold": 0.25, "iou_threshold": 0.45},
        "detections": [
            {"class_id": 0, "class_name": "person", "confidence": 0.890601,
             "xyxy": [670.456, 380.84, 809.93, 879.672], "candidate_index": 8256},
            {"class_id": 5, "class_name": "bus", "confidence": 0.842703,
             "xyxy": [34.637, 229.541, 797.411, 767.2], "candidate_index": 8169},
        ],
    }


def build_trace():
    return {
        "kind": "rust-detect-yolov8-trace",
        "letterbox": {"gain": 0.5925925970077515, "left": 80, "top": 0,
                      "scaled_width": 480, "scaled_height": 640},
        "source_image_width": 810,
        "source_image_height": 1080,
        "postprocess": {"confidence_threshold": 0.25, "iou_threshold": 0.45},
        "raw_output": {
            "shape": [1, 84, 8400],
            "stats": {"overall": {}, "groups": {}},
        },
        "detections": [
            {"class_id": 0, "class_name": "person", "confidence": 0.8909,
             "xyxy": [670.9, 380.9, 809.5, 879.9], "candidate_index": 8256},
            {"class_id": 5, "class_name": "bus", "confidence": 0.8435,
             "xyxy": [35.1, 229.7, 796.4, 767.5], "candidate_index": 8169},
        ],
    }


class ComparisonTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.model = os.path.join(self.directory.name, "model.bin")
        self.image = os.path.join(self.directory.name, "image.bin")
        write_file(self.model, MODEL_BYTES)
        write_file(self.image, IMAGE_BYTES)

    def tearDown(self):
        self.directory.cleanup()

    def compare(self, reference=None, trace=None, **kwargs):
        return comparator.run_comparison(reference or build_reference(),
                                         trace or build_trace(),
                                         model=self.model, image=self.image, **kwargs)

    def test_identical_detections_pass(self):
        trace = build_trace()
        trace["detections"] = copy.deepcopy(build_reference()["detections"])
        result = self.compare(trace=trace)
        self.assertTrue(result["passed"], [c for c in result["checks"] if not c["passed"]])
        self.assertEqual(len(result["detections"]), 2)

    def test_box_drift_beyond_tolerance_fails(self):
        trace = build_trace()
        trace["detections"][0]["xyxy"][2] += 15.0
        result = self.compare(trace=trace)
        self.assertFalse(result["passed"])
        failed = {item["axis"] for item in result["checks"] if not item["passed"]}
        self.assertIn("detections.max_box_delta_px", failed)

    def test_threshold_relaxation_is_detected_by_provenance_axis(self):
        trace = build_trace()
        trace["postprocess"]["confidence_threshold"] = 0.05
        result = self.compare(trace=trace)
        failed = {item["axis"] for item in result["checks"] if not item["passed"]}
        self.assertIn("postprocess.confidence_threshold", failed)

    def test_class_mismatch_and_extra_detection_fail(self):
        trace = build_trace()
        trace["detections"][1]["class_id"] = 2
        trace["detections"][1]["class_name"] = "car"
        trace["detections"].append(
            {"class_id": 2, "class_name": "car", "confidence": 0.5,
             "xyxy": [10.0, 10.0, 20.0, 20.0], "candidate_index": 1})
        result = self.compare(trace=trace)
        failed = {item["axis"] for item in result["checks"] if not item["passed"]}
        self.assertIn("detections.unmatched_reference", failed)
        self.assertIn("detections.unmatched_other", failed)
        self.assertIn("detection_count", failed)

    def test_geometry_and_gain_mismatch_fail(self):
        trace = build_trace()
        trace["letterbox"]["scaled_width"] = 481
        trace["letterbox"]["gain"] = 0.60
        result = self.compare(trace=trace)
        failed = {item["axis"] for item in result["checks"] if not item["passed"]}
        self.assertIn("letterbox.sample_width", failed)
        self.assertIn("letterbox.gain", failed)

    def test_model_hash_mismatch_fails(self):
        write_file(self.model, b"different-model")
        result = self.compare()
        failed = {item["axis"] for item in result["checks"] if not item["passed"]}
        self.assertIn("provenance.model_sha256", failed)


class TensorDiffTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.directory.cleanup()

    def write(self, name, values):
        path = os.path.join(self.directory.name, name)
        data = array.array("f", values)
        if sys.byteorder != "little":
            data.byteswap()
        write_file(path, data.tobytes())
        return path

    def test_identical_buffer_reports_identical(self):
        left = self.write("left.bin", [0.0, 0.5, 1.0])
        right = self.write("right.bin", [0.0, 0.5, 1.0])
        diff = comparator.tensor_diff(left, right)
        self.assertTrue(diff["identical"])
        self.assertEqual(diff["max_abs"], 0.0)
        self.assertEqual(diff["nonzero_elements"], 0)

    def test_differing_buffer_reports_deltas(self):
        left = self.write("left.bin", [0.0, 0.5, 1.0])
        right = self.write("right.bin", [0.0, 0.5, 1.25])
        diff = comparator.tensor_diff(left, right)
        self.assertFalse(diff["identical"])
        self.assertAlmostEqual(diff["max_abs"], 0.25, places=6)
        self.assertEqual(diff["nonzero_elements"], 1)

    def test_reports_percentile_distribution(self):
        """P1-01：只给 max_abs 会误判「普遍差异 vs 少数离群点」，需输出分位。"""
        left = self.write("p_left.bin", [0.0] * 97 + [1.0, 2.0, 3.0])
        right = self.write("p_right.bin", [0.0] * 97 + [0.9, 1.8, 2.7])
        diff = comparator.tensor_diff(left, right)
        self.assertAlmostEqual(diff["max_abs"], 0.3, places=6)
        # 97/100 个元素完全相同 → p50 与 p90 都是 0；p99 落在最大的几个里
        self.assertEqual(diff["p50_abs"], 0.0)
        self.assertEqual(diff["p90_abs"], 0.0)
        self.assertGreater(diff["p99_abs"], 0.0)

    def test_worst_pixels_reports_largest_deltas_with_index(self):
        left = self.write("w_left.bin", [0.0, 0.0, 0.0, 0.0])
        right = self.write("w_right.bin", [0.0, 0.4, 0.1, 0.2])
        diff = comparator.tensor_diff(left, right, worst=2)
        worst = diff["worst"]
        self.assertEqual([item["index"] for item in worst], [1, 3])
        self.assertAlmostEqual(worst[0]["delta_abs"], 0.4, places=6)
        self.assertAlmostEqual(worst[1]["delta_abs"], 0.2, places=6)
        # 默认不输出，避免大张量把 JSON 撑爆
        self.assertNotIn("worst", comparator.tensor_diff(left, right))

    def test_groups_split_boxes_from_scores(self):
        """raw 输出是 [1, 4+80, 8400]：框坐标与分数是两种量纲，必须分开报。"""
        # 4 行 × 2 列：行 0..3 是框，行 4..5 是分数
        per_row = 2
        rows = 6
        left = [0.0] * (per_row * rows)
        right = [0.0] * (per_row * rows)
        right[0] = 9.0          # box 区一个 9 px 的偏差
        right[4 * per_row] = 0.01  # score 区一个 0.01 的偏差
        left_path = self.write("g_left.bin", left)
        right_path = self.write("g_right.bin", right)
        diff = comparator.tensor_diff(
            left_path, right_path,
            groups=[
                {"name": "boxes", "start": 0, "end": 4 * per_row},
                {"name": "scores", "start": 4 * per_row, "end": rows * per_row},
            ],
        )
        groups = diff["groups"]
        self.assertAlmostEqual(groups["boxes"]["max_abs"], 9.0, places=6)
        self.assertAlmostEqual(groups["scores"]["max_abs"], 0.01, places=6)
        self.assertEqual(groups["boxes"]["elements"], [0, 8])
        self.assertEqual(groups["scores"]["elements"], [8, 12])
        # 整体 max 被框区主导 —— 这正是「不分组的 max 会误导」的证据
        self.assertAlmostEqual(diff["max_abs"], 9.0, places=6)

    def test_group_bounds_are_clamped_to_the_tensor(self):
        left_path = self.write("c_left.bin", [0.0, 1.0])
        right_path = self.write("c_right.bin", [0.0, 2.0])
        diff = comparator.tensor_diff(
            left_path, right_path,
            groups=[{"name": "all", "start": 0, "end": 999}],
        )
        self.assertEqual(diff["groups"]["all"]["count"], 2)
        self.assertAlmostEqual(diff["groups"]["all"]["max_abs"], 1.0, places=6)

    def test_grouped_raw_dump_does_not_clobber_detection_rows(self):
        """回归：分组切分曾把外层 `rows`（检测列表）覆盖成 int，导致 CLI 输出崩溃。

        `run_comparison` 的 `detections` 必须是**检测行列表**，不是行数。
        这条用例通过真实调用 run_comparison（带 dumps）来守护，而不是只测 tensor_diff。
        """
        reference = build_reference()
        trace = build_trace()
        reference_dump = os.path.join(self.directory.name, "ref")
        trace_dump = os.path.join(self.directory.name, "tr")
        os.makedirs(reference_dump, exist_ok=True)
        os.makedirs(trace_dump, exist_ok=True)
        # 小尺寸 [1, 6, 2]：前 4 行 box、后 2 行 score，共 12 个元素
        values = [0.0] * 12
        self.write(os.path.join("ref", "raw-output-f32.bin"), values)
        self.write(os.path.join("tr", "raw-output-f32.bin"), values)
        self.write(os.path.join("ref", "preprocess-chw-f32.bin"), [0.0, 1.0])
        self.write(os.path.join("tr", "preprocess-chw-f32.bin"), [0.0, 1.0])
        groups = {name: {"min": 0.0, "max": 1.0, "mean": 0.5, "mean_abs": 0.5}
                  for name in ("cx", "cy", "w", "h")}
        stats = {"overall": {"min": 0.0, "max": 1.0, "mean": 0.5, "mean_abs": 0.5},
                 "groups": groups}
        reference["raw_output"] = {"shape": [1, 6, 2], "stats": stats}
        reference["preprocess"]["input_shape"] = [1, 1, 1, 2]
        trace["raw_output"] = {"shape": [1, 6, 2], "stats": stats}
        trace["preprocess"] = {"input_shape": [1, 1, 1, 2]}

        comparison = comparator.run_comparison(
            reference, trace, reference_dump=reference_dump, trace_dump=trace_dump)
        self.assertIsInstance(comparison["detections"], list)
        axes = {item["axis"] for item in comparison["checks"]}
        self.assertIn("raw_output.group_boxes.max_abs", axes)
        self.assertIn("raw_output.group_scores.max_abs", axes)

    def test_jpeg_inputs_use_the_documented_decoder_tolerance(self):
        """JPEG 输入的 raw 框坐标容差来自解码噪声实测（3.88 px → 5.0），其余轴不变。"""
        self.assertEqual(comparator.tolerance_profile_for("bus.jpg"), "jpeg")
        self.assertEqual(comparator.tolerance_profile_for("bus.JPEG"), "jpeg")
        self.assertEqual(comparator.tolerance_profile_for("probe.png"), "default")
        self.assertEqual(comparator.tolerance_profile_for(None), "default")
        self.assertEqual(comparator.tolerance_profile_for("bus.jpg", "default"), "default")
        with self.assertRaises(ValueError):
            comparator.tolerance_profile_for("bus.jpg", "nope")
        # profile 只覆盖 raw 框坐标；分数与 post-NMS 不变
        self.assertEqual(comparator.TOLERANCE_PROFILES["jpeg"], {"raw_box_max_abs_px": 5.0})
        self.assertEqual(comparator.TOLERANCE_PROFILES["default"], {})

    def test_element_count_mismatch_raises(self):
        left = self.write("left.bin", [0.0])
        right = self.write("right.bin", [0.0, 1.0])
        with self.assertRaises(ValueError):
            comparator.tensor_diff(left, right)

    def test_binary_comparison_feeds_input_axis(self):
        reference = build_reference()
        trace = build_trace()
        trace["raw_output"] = {"shape": [1, 84, 8400], "stats": {"overall": {}, "groups": {}}}
        reference_dump = os.path.join(self.directory.name, "reference")
        trace_dump = os.path.join(self.directory.name, "trace")
        os.makedirs(reference_dump)
        os.makedirs(trace_dump)
        for directory in (reference_dump, trace_dump):
            self.write(os.path.join(directory, "preprocess-chw-f32.bin"), [0.0, 0.5, 1.0])
            self.write(os.path.join(directory, "raw-output-f32.bin"), [0.0, 0.5, 1.0])
        result = comparator.run_comparison(reference, trace, reference_dump=reference_dump,
                                           trace_dump=trace_dump)
        axes = {item["axis"]: item for item in result["checks"]}
        self.assertTrue(axes["input_tensor.max_abs"]["passed"])
        self.assertTrue(axes["raw_output.tensor_max_abs"]["passed"])


class MarkdownTest(unittest.TestCase):
    def test_report_lists_axes_and_matched_detections(self):
        reference = build_reference()
        trace = build_trace()
        comparison = comparator.run_comparison(reference, trace)
        report = comparator.markdown_report(comparison, reference, trace)
        self.assertIn("## Checks", report)
        self.assertIn("detections.max_box_delta_px", report)
        self.assertIn("| bus |", report)


if __name__ == "__main__":
    unittest.main()