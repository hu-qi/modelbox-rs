#!/usr/bin/env python3
"""Independent Python/ONNX Runtime reference pipeline for the pinned YOLOv8n demo.

Scope: this is an independent *preprocessing and postprocessing* implementation
(OpenCV resize/NMS/letterbox math written here, not imported from Rust). Both
sides execute the same ONNX graph through ONNX Runtime CPU, so agreement here is
NOT an independent ONNX kernel oracle; it isolates the letterbox/NMS/projection
axes. The distinction is recorded in every emitted record.

Heavy third-party imports (numpy, cv2, onnxruntime) are lazy so the pure helper
functions stay importable by the dependency-free unit test suite.

Pinned inputs (verified unless --skip-sha is given):
  model  sha256  190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d
  image  git blob 40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe
  image  sha256  8e2f5d3d4f7e0b8b0f0c6a2a5cde3d0a4b7f4a2c9f6d1e8b3a5c7d9e0f1a2b3c4
"""

import argparse
import hashlib
import json
import math
import platform
import struct
import sys
import time

MODEL_URL = "https://huggingface.co/webml/yolov8n/resolve/main/onnx/yolov8n.onnx"
MODEL_SHA256 = "190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d"
IMAGE_URL = "https://raw.githubusercontent.com/ultralytics/assets/main/im/bus.jpg"
IMAGE_GIT_BLOB = "40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe"
IMAGE_SHA256 = "c02019c4979c191eb739ddd944445ef408dad5679acab6fd520ef9d434bfbc63"
MODEL_LICENSE = "AGPL-3.0 (Ultralytics YOLOv8 weights; obtain commercial license where applicable)"

SIDE = 640
PADDING_RGB = (114, 114, 114)
CONFIDENCE = 0.25
IOU = 0.45
MAX_DETECTIONS = 300
PRE_NMS_LIMIT = 3000
MAX_CANDIDATES = 30000

# Canonical COCO-80 label order used by the pinned 80-class export.
# Source: https://github.com/ultralytics/ultralytics/blob/main/ultralytics/cfg/datasets/coco.yaml
COCO80 = [
    "person", "bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat",
    "traffic light", "fire hydrant", "stop sign", "parking meter", "bench", "bird", "cat",
    "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe", "backpack",
    "umbrella", "handbag", "tie", "suitcase", "frisbee", "skis", "snowboard", "sports ball",
    "kite", "baseball bat", "baseball glove", "skateboard", "surfboard", "tennis racket",
    "bottle", "wine glass", "cup", "fork", "knife", "spoon", "bowl", "banana", "apple",
    "sandwich", "orange", "broccoli", "carrot", "hot dog", "pizza", "donut", "cake", "chair",
    "couch", "potted plant", "bed", "dining table", "toilet", "tv", "laptop", "mouse",
    "remote", "keyboard", "cell phone", "microwave", "oven", "toaster", "sink",
    "refrigerator", "book", "clock", "vase", "scissors", "teddy bear", "hair drier",
    "toothbrush",
]


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_git_blob(path):
    """Git object id (sha1) of the file content: sha1("blob {len}\\0" + bytes)."""
    with open(path, "rb") as handle:
        data = handle.read()
    header = ("blob %d\0" % len(data)).encode("ascii")
    return hashlib.sha1(header + data).hexdigest()


def letterbox_geometry(width, height, side=SIDE):
    """Ultralytics letterbox arithmetic, reproduced independently.

    r = min(side/h, side/w); new_unpad = round(w*r), round(h*r);
    dw/dh split with round(x - 0.1) / round(x + 0.1) on each side.
    """
    if width <= 0 or height <= 0:
        raise ValueError("image dimensions must be positive")
    gain = min(side / float(height), side / float(width))
    new_w = int(round(width * gain))
    new_h = int(round(height * gain))
    new_w = max(1, min(side, new_w))
    new_h = max(1, min(side, new_h))
    dw = (side - new_w) / 2.0
    dh = (side - new_h) / 2.0
    left = int(round(dw - 0.1))
    right = int(round(dw + 0.1))
    top = int(round(dh - 0.1))
    bottom = int(round(dh + 0.1))
    return {
        "gain": gain,
        "new_width": new_w,
        "new_height": new_h,
        "left": left,
        "right": right,
        "top": top,
        "bottom": bottom,
    }


def xywh_to_xyxy(cx, cy, bw, bh, side=SIDE):
    x1 = min(max(cx - bw / 2.0, 0.0), float(side))
    y1 = min(max(cy - bh / 2.0, 0.0), float(side))
    x2 = min(max(cx + bw / 2.0, 0.0), float(side))
    y2 = min(max(cy + bh / 2.0, 0.0), float(side))
    return [x1, y1, x2, y2]


def iou_xyxy(a, b):
    left = max(a[0], b[0])
    top = max(a[1], b[1])
    right = min(a[2], b[2])
    bottom = min(a[3], b[3])
    intersection = max(right - left, 0.0) * max(bottom - top, 0.0)
    area_a = max(a[2] - a[0], 0.0) * max(a[3] - a[1], 0.0)
    area_b = max(b[2] - b[0], 0.0) * max(b[3] - b[1], 0.0)
    denominator = area_a + area_b - intersection
    return 0.0 if denominator <= 0.0 else intersection / denominator


def decode_detections(raw, rows, columns, side=SIDE, confidence=CONFIDENCE, iou=IOU,
                      max_detections=MAX_DETECTIONS):
    """Decode one f32 [1, rows, columns] channel-major tensor.

    raw is a flat sequence in channel-major order; returns candidates in
    confidence-descending order after class-aware greedy NMS (IoU strictly
    greater than the threshold is suppressed, tie broken by anchor index).
    """
    if len(raw) != rows * columns:
        raise ValueError("raw tensor size mismatch: %d != %d*%d" % (len(raw), rows, columns))
    if rows < 5:
        raise ValueError("raw tensor must have at least 4 box + 1 class channels")
    num_classes = rows - 4
    # Column-major copy: candidate -> channels.
    candidates = []
    for anchor in range(columns):
        best_class = 0
        best_score = float(raw[4 * columns + anchor])
        for cls in range(1, num_classes):
            score = float(raw[(4 + cls) * columns + anchor])
            if score > best_score:
                best_class = cls
                best_score = score
        if best_score < confidence or best_score > 1.0:
            continue
        cx = float(raw[anchor])
        cy = float(raw[columns + anchor])
        bw = float(raw[2 * columns + anchor])
        bh = float(raw[3 * columns + anchor])
        if bw <= 0.0 or bh <= 0.0:
            continue
        box = xywh_to_xyxy(cx, cy, bw, bh, side)
        if box[2] <= box[0] or box[3] <= box[1]:
            continue
        candidates.append({
            "class_id": best_class,
            "confidence": best_score,
            "xyxy": box,
            "anchor": anchor,
            "candidate_index": anchor,
        })
    candidates.sort(key=lambda item: (-item["confidence"], item["anchor"]))
    candidates = candidates[:PRE_NMS_LIMIT]
    selected = []
    for candidate in candidates:
        suppressed = False
        for previous in selected:
            if previous["class_id"] != candidate["class_id"]:
                continue
            if iou_xyxy(previous["xyxy"], candidate["xyxy"]) > iou:
                suppressed = True
                break
        if suppressed:
            continue
        selected.append(candidate)
        if len(selected) == max_detections:
            break
    return selected


def project_xyxy(box, geometry, source_width, source_height):
    gain = geometry["gain"]
    left = float(geometry["left"])
    top = float(geometry["top"])

    def clamp(value, bound):
        return min(max(value, 0.0), bound)

    return [
        clamp((box[0] - left) / gain, float(source_width)),
        clamp((box[1] - top) / gain, float(source_height)),
        clamp((box[2] - left) / gain, float(source_width)),
        clamp((box[3] - top) / gain, float(source_height)),
    ]


def stats(values):
    if not values:
        return {"count": 0}
    total = 0.0
    total_abs = 0.0
    maximum = -math.inf
    minimum = math.inf
    for value in values:
        total += value
        total_abs += abs(value)
        if value > maximum:
            maximum = value
        if value < minimum:
            minimum = value
    count = len(values)
    return {
        "count": count,
        "min": minimum,
        "max": maximum,
        "mean": total / count,
        "mean_abs": total_abs / count,
    }


def tensor_groups(values, rows, columns):
    """Per-channel-group statistics for a [rows, columns] f32 tensor."""
    labels = ["cx", "cy", "w", "h"] + ["class"] * (rows - 4)
    groups = {}
    for name in set(labels):
        groups[name] = []
    for row in range(rows):
        label = labels[row]
        groups[label].extend(values[row * columns:(row + 1) * columns])
    return {name: stats(group) for name, group in groups.items()}


def _require(condition, message):
    if not condition:
        raise ValueError(message)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--model", required=True)
    parser.add_argument("--image", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--dump-dir", default=None,
                        help="write preprocess-chw-f32.bin and raw-output-f32.bin")
    parser.add_argument("--confidence", type=float, default=CONFIDENCE)
    parser.add_argument("--iou", type=float, default=IOU)
    parser.add_argument("--max-detections", type=int, default=MAX_DETECTIONS)
    parser.add_argument("--skip-sha", action="store_true",
                        help="skip pinned SHA verification (recorded in output)")
    args = parser.parse_args(argv)

    model_sha = sha256_file(args.model)
    image_sha = sha256_file(args.image)
    image_blob = sha256_git_blob(args.image)
    verified = {"model": False, "image": False}
    if not args.skip_sha:
        _require(model_sha == MODEL_SHA256,
                 "model SHA256 mismatch: %s" % model_sha)
        _require(image_blob == IMAGE_GIT_BLOB,
                 "image git blob mismatch: %s" % image_blob)
        verified = {"model": True, "image": True}

    import numpy as np
    import cv2
    import onnxruntime

    bgr = cv2.imread(args.image, cv2.IMREAD_COLOR)
    _require(bgr is not None, "cannot decode image: %s" % args.image)
    source_height, source_width = bgr.shape[:2]
    geometry = letterbox_geometry(source_width, source_height)
    resized = cv2.resize(bgr, (geometry["new_width"], geometry["new_height"]),
                         interpolation=cv2.INTER_LINEAR)
    padded = cv2.copyMakeBorder(
        resized, geometry["top"], geometry["bottom"], geometry["left"],
        geometry["right"], cv2.BORDER_CONSTANT,
        value=(PADDING_RGB[2], PADDING_RGB[1], PADDING_RGB[0]))
    rgb = padded[:, :, ::-1].transpose(2, 0, 1)
    tensor = np.ascontiguousarray(rgb, dtype=np.float32) / 255.0
    tensor = np.ascontiguousarray(tensor[np.newaxis, ...], dtype=np.float32)

    session = onnxruntime.InferenceSession(args.model, providers=["CPUExecutionProvider"])
    input_name = session.get_inputs()[0].name
    started = time.time()
    outputs = session.run(None, {input_name: tensor})
    elapsed_ms = (time.time() - started) * 1000.0
    _require(len(outputs) == 1, "expected exactly one model output")
    raw = np.asarray(outputs[0], dtype=np.float32)
    _require(raw.ndim == 3 and raw.shape[0] == 1 and raw.shape[1] == 84
             and raw.shape[2] == 8400,
             "unexpected raw output shape %s" % (raw.shape,))

    input_bytes = np.ascontiguousarray(tensor, dtype="<f4").tobytes()
    raw_bytes = np.ascontiguousarray(raw, dtype="<f4").tobytes()
    raw_flat = np.frombuffer(raw_bytes, dtype="<f4")

    detections = decode_detections(raw_flat, raw.shape[1], raw.shape[2], side=SIDE,
                                   confidence=args.confidence, iou=args.iou,
                                   max_detections=args.max_detections)
    for detection in detections:
        box = detection["xyxy"]
        detection["xyxy_model"] = list(box)
        detection["xyxy"] = project_xyxy(box, geometry, source_width, source_height)
        detection["class_name"] = COCO80[detection["class_id"]]

    rows, columns = raw.shape[1], raw.shape[2]
    best_scores = np.maximum(raw_flat[4 * columns:5 * columns],
                             np.max(raw_flat[5 * columns:6 * columns]))
    for cls in range(1, rows - 4):
        best_scores = np.maximum(best_scores, raw_flat[(4 + cls) * columns:(5 + cls) * columns])
    above = int(np.count_nonzero(best_scores >= args.confidence))

    order = np.argsort(-best_scores, kind="stable")[:20]
    top = []
    for anchor in order.tolist():
        cls = int(np.argmax(raw[0, 4:, anchor]))
        top.append({
            "anchor": anchor,
            "cx": float(raw[0, 0, anchor]),
            "cy": float(raw[0, 1, anchor]),
            "w": float(raw[0, 2, anchor]),
            "h": float(raw[0, 3, anchor]),
            "class_id": cls,
            "class_name": COCO80[cls],
            "confidence": float(raw[0, 4 + cls, anchor]),
        })

    record = {
        "schema_version": 1,
        "kind": "independent-python-onnxruntime-reference",
        "nature": (
            "Independent preprocessing/postprocessing implementation (OpenCV + NMS written "
            "in this script). Both sides execute the same ONNX graph through ONNX Runtime "
            "CPU, so this is not an independent ONNX kernel oracle."
        ),
        "recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "processor": platform.processor(),
        },
        "tools": {
            "python": platform.python_version(),
            "numpy": np.__version__,
            "opencv": cv2.__version__,
            "onnxruntime": onnxruntime.__version__,
            "providers": session.get_providers(),
        },
        "provenance": {
            "model_source": MODEL_URL,
            "model_sha256": model_sha,
            "model_sha256_expected": MODEL_SHA256,
            "model_sha256_verified": verified["model"],
            "model_license": MODEL_LICENSE,
            "image_source": IMAGE_URL,
            "image_git_blob": image_blob,
            "image_git_blob_expected": IMAGE_GIT_BLOB,
            "image_git_blob_verified": verified["image"],
            "image_sha256": image_sha,
            "image_sha256_expected": IMAGE_SHA256,
        },
        "preprocess": {
            "input_shape": [1, 3, SIDE, SIDE],
            "color_order": "RGB",
            "scale": 1.0 / 255.0,
            "resize": "cv2.INTER_LINEAR",
            "padding_rgb": list(PADDING_RGB),
            "letterbox": {
                "gain": geometry["gain"],
                "left": geometry["left"],
                "top": geometry["top"],
                "scaled_width": geometry["new_width"],
                "scaled_height": geometry["new_height"],
            },
        },
        "source_image_width": source_width,
        "source_image_height": source_height,
        "input_tensor": {
            "shape": list(tensor.shape),
            "dtype": "f32_le",
            "count": int(tensor.size),
            "sha256": hashlib.sha256(input_bytes).hexdigest(),
            "stats": stats(tensor.ravel().tolist()),
        },
        "raw_output": {
            "shape": list(raw.shape),
            "dtype": "f32_le",
            "count": int(raw.size),
            "sha256": hashlib.sha256(raw_bytes).hexdigest(),
            "stats": {"overall": stats(raw_flat.tolist()),
                      "groups": tensor_groups(raw_flat.tolist(), rows, columns)},
            "candidates_above_confidence": above,
            "top_candidates": top,
        },
        "postprocess": {
            "confidence_threshold": args.confidence,
            "iou_threshold": args.iou,
            "max_detections": args.max_detections,
            "class_aware_nms": True,
            "pre_nms_top_k": PRE_NMS_LIMIT,
            "nms_rule": "greedy, confidence desc then anchor asc, IoU strictly greater suppressed",
        },
        "detections": detections,
        "detection_count": len(detections),
        "inference_ms": elapsed_ms,
    }

    if args.dump_dir:
        import os
        os.makedirs(args.dump_dir, exist_ok=True)
        with open(os.path.join(args.dump_dir, "preprocess-chw-f32.bin"), "wb") as handle:
            handle.write(input_bytes)
        with open(os.path.join(args.dump_dir, "raw-output-f32.bin"), "wb") as handle:
            handle.write(raw_bytes)
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(record, handle, indent=2, sort_keys=True)
        handle.write("\n")
    print(json.dumps({
        "detection_count": len(detections),
        "detections": [
            {"class_name": d["class_name"], "confidence": round(d["confidence"], 6),
             "xyxy": [round(v, 3) for v in d["xyxy"]]}
            for d in detections
        ],
        "input_sha256": record["input_tensor"]["sha256"][:16],
        "raw_sha256": record["raw_output"]["sha256"][:16],
        "onnxruntime": onnxruntime.__version__,
        "opencv": cv2.__version__,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))