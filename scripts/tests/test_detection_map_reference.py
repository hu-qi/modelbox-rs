#!/usr/bin/env python3
"""Unit tests for the independent detection mAP reference and comparator."""

import copy
import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import compare_detection_map as comparator  # noqa: E402
import detection_map_reference as reference  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "benchmarks" / "fixtures" / "detection-map-handcheck.json"
BASELINE = ROOT / "benchmarks" / "baselines" / "2026-12-10-detection-map-handcheck.json"


def single_image(annotations, predictions, classes=("a", "b")):
    return reference.parse_dataset({
        "dataset": "unit",
        "license": "CC0-1.0",
        "classes": list(classes),
        "images": [{
            "id": 1,
            "width": 100,
            "height": 100,
            "annotations": annotations,
            "predictions": predictions,
        }],
    })


def map50(dataset):
    return reference.evaluate(dataset)["map_by_threshold"][0]


def map50_95(dataset):
    values = reference.evaluate(dataset)["map_by_threshold"]
    return sum(values) / len(values)


class AveragePrecisionTest(unittest.TestCase):
    def test_perfect_match_scores_one(self):
        dataset = single_image(
            [{"class_id": 0, "bbox": [10, 10, 90, 90]}],
            [{"class_id": 0, "confidence": 0.9, "bbox": [10, 10, 90, 90]}],
        )
        self.assertAlmostEqual(map50(dataset), 1.0, places=12)
        self.assertAlmostEqual(map50_95(dataset), 1.0, places=12)

    def test_one_of_two_ground_truths_with_false_positive(self):
        dataset = single_image(
            [{"class_id": 0, "bbox": [0, 0, 10, 10]},
             {"class_id": 0, "bbox": [50, 50, 60, 60]}],
            [{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]},
             {"class_id": 0, "confidence": 0.8, "bbox": [70, 70, 80, 80]}],
        )
        # Recall reaches 0.5 before the false positive, so 51 of 101 levels keep
        # precision 1.0.
        self.assertAlmostEqual(map50(dataset), 51.0 / 101.0, places=12)

    def test_duplicate_detection_is_a_false_positive(self):
        dataset = single_image(
            [{"class_id": 0, "bbox": [0, 0, 10, 10]},
             {"class_id": 0, "bbox": [50, 50, 60, 60]}],
            [{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]},
             {"class_id": 0, "confidence": 0.8, "bbox": [0, 0, 10, 10]}],
        )
        evaluation = reference.evaluate(dataset)
        report = evaluation["class_reports"][0]
        self.assertEqual(report["tp_at_50"], 1)
        self.assertEqual(report["fp_at_50"], 1)
        self.assertAlmostEqual(report["recall50"], 0.5, places=12)
        self.assertAlmostEqual(map50(dataset), 51.0 / 101.0, places=12)

    def test_wrong_class_is_not_matched(self):
        dataset = single_image(
            [{"class_id": 0, "bbox": [0, 0, 10, 10]}],
            [{"class_id": 1, "confidence": 0.9, "bbox": [0, 0, 10, 10]}],
        )
        evaluation = reference.evaluate(dataset)
        self.assertEqual(evaluation["class_reports"][0]["tp_at_50"], 0)
        self.assertAlmostEqual(evaluation["map_by_threshold"][0], 0.0, places=12)

    def test_iou_exactly_fifty_percent_matches_only_threshold_050(self):
        dataset = single_image(
            [{"class_id": 0, "bbox": [0, 0, 10, 10]}],
            [{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 5]}],
        )
        values = reference.evaluate(dataset)["map_by_threshold"]
        self.assertAlmostEqual(values[0], 1.0, places=12)
        self.assertAlmostEqual(values[1], 0.0, places=12)
        self.assertAlmostEqual(map50_95(dataset), 0.1, places=12)

    def test_cross_image_prediction_is_a_false_positive(self):
        dataset = reference.parse_dataset({
            "license": "CC0-1.0",
            "classes": ["a"],
            "images": [
                {"id": 1, "width": 100, "height": 100,
                 "annotations": [{"class_id": 0, "bbox": [0, 0, 10, 10]}],
                 "predictions": []},
                {"id": 2, "width": 100, "height": 100,
                 "annotations": [],
                 "predictions": [{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]}]},
            ],
        })
        self.assertAlmostEqual(map50(dataset), 0.0, places=12)

    def test_validation_rejects_bad_documents(self):
        with self.assertRaises(ValueError):
            reference.parse_dataset({
                "classes": ["a"],
                "images": [{"id": 1, "width": 10, "height": 10,
                            "annotations": [], "predictions": []}],
            })
        with self.assertRaises(ValueError):
            single_image([{"class_id": 5, "bbox": [0, 0, 10, 10]}], [])
        with self.assertRaises(ValueError):
            single_image([{"class_id": 0, "bbox": [0, 0, 200, 10]}], [])
        with self.assertRaises(ValueError):
            single_image([], [{"class_id": 0, "confidence": 1.5, "bbox": [0, 0, 10, 10]}])


class FixtureTest(unittest.TestCase):
    def test_reference_matches_committed_baseline(self):
        with open(FIXTURE, encoding="utf-8") as handle:
            dataset = reference.parse_dataset(json.load(handle))
        with open(BASELINE, encoding="utf-8") as handle:
            baseline = json.load(handle)
        report = reference.build_report(dataset)
        checked = comparator.compare_reports(baseline, report, 1e-9)
        self.assertIn("map50", checked)
        self.assertAlmostEqual(report["map50"], 0.875, places=12)
        self.assertEqual(report["image_count"], 6)
        self.assertEqual(report["gt_count"], 9)
        self.assertEqual(report["prediction_count"], 12)


class ComparatorTest(unittest.TestCase):
    def test_detects_a_map_difference(self):
        with open(BASELINE, encoding="utf-8") as handle:
            baseline = json.load(handle)
        drifted = copy.deepcopy(baseline)
        drifted["map50"] = baseline["map50"] + 1e-6
        with self.assertRaises(comparator.Mismatch):
            comparator.compare_reports(baseline, drifted, 1e-9)

    def test_ignores_differences_inside_tolerance(self):
        with open(BASELINE, encoding="utf-8") as handle:
            baseline = json.load(handle)
        within = copy.deepcopy(baseline)
        within["map50"] = baseline["map50"] + 1e-12
        comparator.compare_reports(baseline, within, 1e-9)


if __name__ == "__main__":
    unittest.main()