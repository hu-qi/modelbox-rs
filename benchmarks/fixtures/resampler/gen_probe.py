#!/usr/bin/env python3
"""生成确定性的重采样探针图（CC0，无第三方素材许可问题）。

用途：把「重采样器差异」与「JPEG 解码差异」分开测量。
- 纯 PNG（无损）：两侧解码必然一致，因此差异只可能来自重采样器。
- 含渐变、纯色块、圆形、斜细线/粗线：覆盖插值在边缘与高频细节上的表现。

    python3 benchmarks/fixtures/resampler/gen_probe.py --out probe-810x1080.png
"""
import argparse

import cv2
import numpy as np


def build(width: int = 810, height: int = 1080) -> np.ndarray:
    img = np.zeros((height, width, 3), dtype=np.uint8)
    xs = np.linspace(0, 255, width, dtype=np.float32)
    img[:, :, 0] = np.tile(xs, (height, 1)).astype(np.uint8)
    img[:, :, 1] = np.tile(xs[::-1], (height, 1)).astype(np.uint8)
    ys = np.linspace(0, 255, height, dtype=np.float32)[:, None]
    img[:, :, 2] = np.tile(ys, (1, width)).astype(np.uint8)
    cv2.rectangle(img, (120, 200), (700, 900), (255, 0, 0), -1)
    cv2.rectangle(img, (300, 400), (520, 700), (0, 255, 0), -1)
    cv2.circle(img, (405, 540), 120, (0, 0, 255), -1)
    for i in range(0, width, 60):
        cv2.line(img, (i, 0), (i + 40, height - 1), (255, 255, 255), 2)
    for i in range(0, height, 90):
        cv2.line(img, (0, i), (width - 1, i + 20), (0, 0, 0), 3)
    return img


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True)
    parser.add_argument("--width", type=int, default=810)
    parser.add_argument("--height", type=int, default=1080)
    args = parser.parse_args()
    image = build(args.width, args.height)
    cv2.imwrite(args.out, image)
    print(f"wrote {args.out} {image.shape}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
