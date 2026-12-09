#!/usr/bin/env python3
"""Unit tests for the independent YOLOv8n reference helpers (no ML deps needed)."""

import hashlib
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import reference_yolov8n as reference  # noqa: E402


class LetterboxGeometryTest(unittest.TestCase):
    def test_portrait_photo_pads_left(self):
        geometry = reference.letterbox_geometry(810, 1080)
        self.assertAlmostEqual(geometry["gain"], 640.0 / 1080.0, places=12)
        self.assertEqual((geometry["new_width"], geometry["new_height"]), (480, 640))
        self.assertEqual((geometry["left"], geometry["right"]), (80, 80))
        self.assertEqual((geometry["top"], geometry["bottom"]), (0, 0))

    def test_wide_image_pads_top_and_bottom(self):
        geometry = reference.letterbox_geometry(2, 1)
        self.assertEqual((geometry["new_width"], geometry["new_height"]), (640, 320))
        self.assertEqual((geometry["left"], geometry["top"]), (0, 160))
        self.assertEqual((geometry["bottom"],), (160,))

    def test_rejects_zero_dimension(self):
        with self.assertRaises(ValueError):
            reference.letterbox_geometry(0, 10)


class BoxMathTest(unittest.TestCase):
    def test_xywh_to_xyxy_centers_and_clips(self):
        self.assertEqual(reference.xywh_to_xyxy(100, 100, 100, 100), [50.0, 50.0, 150.0, 150.0])
        self.assertEqual(reference.xywh_to_xyxy(2, 2, 20, 20, side=10), [0.0, 0.0, 10.0, 10.0])

    def test_iou_is_one_for_identical_and_zero_for_disjoint(self):
        box = [0.0, 0.0, 10.0, 10.0]
        self.assertEqual(reference.iou_xyxy(box, box), 1.0)
        self.assertEqual(reference.iou_xyxy(box, [20.0, 20.0, 30.0, 30.0]), 0.0)
        self.assertEqual(reference.iou_xyxy([0.0, 0.0, 0.0, 0.0], box), 0.0)

    def test_project_reverses_letterbox_and_clamps(self):
        geometry = {
            "gain": 2.0, "left": 0, "top": 160,
            "new_width": 640, "new_height": 320, "right": 0, "bottom": 0,
        }
        self.assertEqual(
            reference.project_xyxy([40.0, 180.0, 400.0, 440.0], geometry, 320, 160),
            [20.0, 10.0, 200.0, 140.0],
        )
        self.assertEqual(
            reference.project_xyxy([0.0, 0.0, 640.0, 640.0], geometry, 320, 160),
            [0.0, 0.0, 320.0, 160.0],
        )


def fixture_rows():
    """[1, 6, 3] channels-first fixture: two overlapping classes plus a third anchor."""
    rows = [[0.0] * 3 for _ in range(6)]
    for anchor, (cx, cy, w, h) in enumerate(((100, 100, 100, 100), (110, 110, 100, 100),
                                             (100, 100, 100, 100))):
        rows[0][anchor] = cx
        rows[1][anchor] = cy
        rows[2][anchor] = w
        rows[3][anchor] = h
    rows[4] = [0.9, 0.8, 0.1]
    rows[5] = [0.2, 0.1, 0.85]
    return [value for row in rows for value in row]


class DecodeTest(unittest.TestCase):
    def test_suppresses_same_class_but_preserves_other_classes(self):
        detections = reference.decode_detections(fixture_rows(), 6, 3, confidence=0.25, iou=0.5)
        self.assertEqual([(d["class_id"], d["candidate_index"]) for d in detections], [(0, 0), (1, 2)])
        self.assertEqual(detections[0]["xyxy"], [50.0, 50.0, 150.0, 150.0])

    def test_confidence_threshold_and_max_detections(self):
        self.assertEqual(reference.decode_detections(fixture_rows(), 6, 3, confidence=0.95), [])
        self.assertEqual(len(reference.decode_detections(fixture_rows(), 6, 3, max_detections=1)), 1)

    def test_rejects_shape_mismatch_and_missing_channels(self):
        with self.assertRaises(ValueError):
            reference.decode_detections(fixture_rows(), 6, 4)
        with self.assertRaises(ValueError):
            reference.decode_detections([0.0] * 4, 4, 1)

    def test_drops_degenerate_boxes(self):
        zero = [10.0, 10.0, 0.0, 0.0, 0.9, 0.1]
        self.assertEqual(reference.decode_detections(zero, 6, 1), [])


class StatsTest(unittest.TestCase):
    def test_stats_reports_bounds_and_means(self):
        result = reference.stats([1.0, -2.0, 3.0])
        self.assertEqual((result["min"], result["max"], result["count"]), (-2.0, 3.0, 3))
        self.assertAlmostEqual(result["mean"], 2.0 / 3.0)
        self.assertAlmostEqual(result["mean_abs"], 2.0)

    def test_tensor_groups_splits_boxes_and_classes(self):
        values = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 0.5, 0.25, 0.75, 0.5]
        groups = reference.tensor_groups(values, 6, 2)
        self.assertEqual(groups["cx"]["max"], 1.0)
        self.assertEqual(groups["h"]["max"], 7.0)
        self.assertEqual(groups["class"]["count"], 4)  # two class rows share one group


class ProvenanceTest(unittest.TestCase):
    def test_git_blob_hash_matches_git_object_id(self):
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "hello.txt")
            with open(path, "wb") as handle:
                handle.write(b"hello")
            self.assertEqual(reference.sha256_git_blob(path),
                             "b6fc4c620b67d95f953a5c1c1230aaab5db5a1b0")
            self.assertEqual(reference.sha256_file(path), hashlib.sha256(b"hello").hexdigest())


if __name__ == "__main__":
    unittest.main()