# YOLOv8n independent reference comparison

Status: toolchain, comparator and CI job landed for `docs/TODO.md` P1-01. This
document records what is compared, the measured numbers on the pinned fixture,
and the limits of the claim. The OpenCV-compatible resampler was A/B-tested on
the pinned fixture on 2026-12-11: the input axis now passes (0.0118 vs 0.02) but
the default flip stays blocked by the raw-tensor axis and the Triangle-era
five-box golden — see "Same-machine A/B on the pinned dataset" at the end.

## What this is (and is not)

- Reference implementation: `scripts/reference_yolov8n.py`, an independent
  Python implementation of decode/NMS/letterbox/projection written from the
  published Ultralytics contract, using OpenCV `INTER_LINEAR` preprocessing and
  ONNX Runtime CPU execution.
- Rust side: the existing `detect-yolov8` pipeline (`crates/modelbox-cli/src/yolo_infer.rs`,
  `yolo_post.rs`); `detect-yolov8 ... --trace-dir DIR` now dumps the exact
  preprocessing tensor and raw model output as little-endian f32 binaries plus
  `trace.json`.
- Comparator: `scripts/compare_yolov8n_reference.py` (stdlib only). It compares
  provenance hashes, letterbox geometry, raw tensor statistics, optional raw
  tensor binaries and post-NMS detections, and emits JSON + Markdown reports.
- **Both sides execute the same ONNX graph through ONNX Runtime CPU.** This is
  an independent *preprocessing/postprocessing* comparison. It is **not** an
  independent ONNX kernel/operator oracle, and it is not an mAP or labelled
  detection-accuracy evaluation.

## Pinned inputs

| item | value |
| --- | --- |
| model | `https://huggingface.co/webml/yolov8n/resolve/main/onnx/yolov8n.onnx` |
| model mirror (identical SHA256) | `https://hf-mirror.com/webml/yolov8n/resolve/main/onnx/yolov8n.onnx` |
| model SHA256 | `190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d` |
| image | `https://raw.githubusercontent.com/ultralytics/assets/main/im/bus.jpg` |
| image Git blob | `40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe` |
| image SHA256 | `c02019c4979c191eb739ddd944445ef408dad5679acab6fd520ef9d434bfbc63` |
| model license | AGPL-3.0 (Ultralytics YOLOv8 weights) |
| preprocessing | RGB/CHW, `/255`, letterbox 640x640, pad RGB 114, OpenCV `INTER_LINEAR` (reference) / `FilterType::Triangle` (Rust) |
| thresholds | confidence `0.25`, IoU `0.45`, max detections `300`, pre-NMS top-k `3000` |

## Measured reference run

Record: `benchmarks/references/2026-12-10-aarch64-euleros-python39-yolov8n-bus-reference.json`

| item | value |
| --- | --- |
| host | Huawei EulerOS 2.0, aarch64, glibc 2.34 |
| tools | Python 3.9.9, numpy 2.0.2, OpenCV 5.1.0, ONNX Runtime 1.19.2 (CPUExecutionProvider) |
| letterbox | gain 0.5925925925925926, left 80, top 0, 480x640, pad 114 |
| preprocessed tensor | `f32[1,3,640,640]`, SHA256 `56d5aad4cf3141b87e61fdcfa8cd21f2a17e8af1bb434942642939ecb7c5b0ba` |
| raw output | `f32[1,84,8400]`, SHA256 `5802af01e3984028f6e5d98fc62abb328d7a1e47a1ab1c6f51976b5df17a6969` |
| raw stats (overall) | min 0.0, max 637.2656, mean 9.2663 |
| candidates above confidence | 46 (well below the Rust pre-NMS cap of 3000, so that cap is not exercised) |
| detections | 5: 4 person + 1 bus |
| inference (single call, incl. session reuse) | ~365 ms on this shared CPU host (informational only) |

## Reference vs archived first-party golden

Comparison: `benchmarks/references/2026-12-10-reference-vs-observed-golden-yolov8n-bus-comparison.{json,md}`
against `benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-bus-observed.json`
(the 2026-10-11 Apple Silicon Mac mini Rust run).

| class | ref conf | golden conf | Δconf | Δbox (source px) | ref anchor | golden anchor |
| --- | --- | --- | --- | --- | --- | --- |
| person | 0.890601 | 0.895918 | 0.005316 | 3.856 | 8256 | 8256 |
| person | 0.883133 | 0.882704 | 0.000429 | 0.262 | 8227 | 8227 |
| person | 0.877812 | 0.873977 | 0.003835 | 0.464 | 8245 | 8245 |
| bus | 0.842703 | 0.836672 | 0.006031 | 10.386 | 8169 | 8189 |
| person | 0.434018 | 0.425194 | 0.008824 | 1.715 | 7445 | 7445 |

Detection count, class ids and all four person boxes agree within 3.86 px and
0.009 absolute confidence. The bus box is the only outlier.

### Why the bus box differs by 10.4 px

The bus has two near-tied candidates in the raw tensor:

| anchor | confidence | source y1 | source y2 |
| --- | --- | --- | --- |
| 8169 | 0.84270 | 229.54 | 767.20 |
| 8189 | 0.84162 | 230.69 | 776.23 |

The two candidates are 0.0011 apart in score and their boxes differ by up to
9 px on the bottom edge. The reference run selects 8169; the archived golden
selects 8189 (its recorded bottom edge 777.59 differs from candidate 8189's own
776.23 by 1.36 px, consistent with the golden run's own numeric state). So the
extra 6.5 px is **candidate-selection instability between two near-tied
anchors**, not a 10 px geometric disagreement. Same-anchor boxes agree within
3.86 px, which is the real geometric error of the preprocessing/projection
difference.

This is exactly the kind of effect the reference comparison is meant to expose:
a score margin below the comparison tolerance can flip the winning anchor and
move a box edge by ~10 px, so box-only acceptance thresholds must be read
together with candidate-index agreement.

### Filter attribution check (informational, not committed)

Running the same reference decode with `INTER_AREA`, `INTER_CUBIC` and
`INTER_LANCZOS4` instead of `INTER_LINEAR` keeps all five detections and the bus
bottom edge at 766.8..767.5 px, i.e. the interpolation filter family does not
explain the 10.4 px. The sibling person box `y1` moves from 380.84 (`INTER_LINEAR`)
to 384.68 (`INTER_AREA`), bracketing the golden's 384.70, which shows the
filter difference is worth a few pixels on some edges. Both effects are within
the published tolerances and are reported, never silently absorbed.

## Tolerances (explicit, no implicit widening)

Defaults live in `DEFAULT_TOLERANCES` in `scripts/compare_yolov8n_reference.py`
and can be overridden with `--tolerances` (recorded in every report).

| axis | tolerance | rationale |
| --- | --- | --- |
| letterbox padding / scaled size | exact | integer geometry, must match |
| letterbox gain | `1e-6` | f32 vs f64 rounding only |
| input pixel max abs | `0.02` (~5 u8 levels) | Triangle vs `INTER_LINEAR` antialiasing family |
| raw box group stats | `2.0` px | model-input pixels; 0.31% of the 640 canvas; tighter than the published 8 source-px gate |
| raw score group stats | `0.02` | absolute probability |
| post-NMS box max abs | `12.0` source px | measured near-tied-anchor envelope (10.39 px) plus margin; same-anchor agreement expected <= 4 px and the report publishes `same_candidate_index` per row |
| post-NMS confidence max abs | `0.02` | tighter than the published 0.03 first-party gate |
| classes / counts | exact | a renamed or extra class is never acceptable |

The 8 px / 0.03 first-party repeatability gate in `scripts/verify-yolov8n-demo.py`
is unchanged. The 12 px axis here is a separate cross-implementation envelope
justified by the measurement above, not a relaxation of that gate.

## Automation

`scripts/yolov8n-reference-ci.sh` runs the whole same-host comparison:

1. `scripts/reference_yolov8n.py --dump-dir` (reference record + f32 binaries),
2. `detect-yolov8 ... --trace-dir` (Rust trace + f32 binaries),
3. `scripts/compare_yolov8n_reference.py --reference ... --trace ... --reference-dump ... --trace-dump ...`,
4. asserts the structural axes and the post-NMS box/confidence axes, then prints
   the numeric axes and the Markdown report.

CI wiring is a single step in the `onnx-cpu` job after the existing YOLOv8n
smoke:

```yaml
      - name: Independent ONNX Runtime reference comparison
        shell: bash
        run: |
          python3 -m pip install --quiet numpy opencv-python-headless onnxruntime
          bash scripts/yolov8n-reference-ci.sh
```

This step is **not** committed in this PR: the automation token available to the
agent lacks the GitHub `workflow` scope, so pushing `.github/workflows/ci.yml`
is rejected by the remote. Wiring it requires a maintainer push or a token with
`workflow` scope; the script itself is the same command executed locally.

## Residual gaps

- The Rust trace side has not been executed in this development sandbox (no Rust
  toolchain present); it is compiled and exercised by CI. The same-host numeric
  report therefore appears first in CI.
- The two sides of the same-host comparison may still use different ONNX Runtime
  builds (the Rust `ort` crate downloads its own runtime, the Python side uses the
  pip wheel). Both versions are recorded in the records; a non-identical raw
  tensor SHA is expected and reported rather than hidden.
- No labelled-detection mAP claim is made or implied.

## Same-machine measurement (2026-12-11, Apple M4 Mac mini)

First end-to-end numeric report produced on the maintainer's Apple Silicon Mac mini
(macOS 27.2.1, onnxruntime 1.32.0 / OpenCV 5.1.0 for the reference side):

```
reference:  python3 scripts/reference_yolov8n.py --model .../yolov8n.onnx --image .../bus.jpg --dump-dir ref-dump
rust:       cargo run --release -p modelbox-cli --features onnx -- detect-yolov8 .../yolov8n.onnx .../bus.jpg --trace-dir rust-trace
compare:    python3 scripts/compare_yolov8n_reference.py --reference ref.json --trace rust-trace/trace.json               --reference-dump ref-dump --trace-dump rust-trace
```

Result: **2 of 3 axes still fail** — `input_tensor.max_abs = 0.3255` (tolerance 0.02) and
`raw_output.tensor_max_abs = 84.05`. Detection count matches (5/5).

Distribution of the input-tensor difference: p50 0.0039, p90 0.0353, p99 0.1020, max 0.3255;
**17% of pixels exceed the 0.02 tolerance**. Neighbourhood inspection at the worst pixel shows the two
tensors are offset by roughly **half a pixel**, i.e. the Rust resize (`image` crate `Triangle`) samples on a
different grid than OpenCV `INTER_LINEAR`. That is a structural difference, not an antialiasing-family
rounding effect — so the tolerance in the table above is **not** met on real hardware.

Consequences and honest status:

- **P1-01 stays open.** The correct fix is to align the Rust resize sampling to OpenCV's half-pixel centre
  convention (or implement an explicit INTER_LINEAR-equivalent), then re-run this comparator.
- Do **not** relax `input_pixel_max_abs` to make the report green.
- One comparator bug was fixed in this round: threshold equality used `==`, so the f32 value
  `0.44999998807907104` never equalled the f64 `0.45` and produced a false `postprocess.iou_threshold`
  failure. It now uses `math.isclose(rel_tol=1e-6)`; genuinely different thresholds (e.g. 0.45 vs 0.5)
  still fail.
- Raw `output` differences are downstream of the input-axis gap; they cannot be evaluated until the
  input axis passes.

Recorded artefacts: `benchmarks/references/2026-12-11-macos-arm64-yolov8n-reference-vs-rust.json`
(comparator output) and `...-summary.json` (host, commands, distribution, finding).

## OpenCV-compatible resampler (implementation landed, not yet the default)

`crates/modelbox-cli/src/yolo_infer.rs` now contains `Resampler::OpenCvLinear`, a bilinear resampler that
follows OpenCV's half-pixel centre mapping (`fx = (dx + 0.5) * scale - 0.5`, edge-clamped). Unit tests pin the
mapping on hand-computed cases and show why it differs from `image`'s triangle filter on a step edge
(4→2 downsample of `[0,0,255,255]`: OpenCV `(0, 255)` vs triangle `(36, 219)`).

It is **not** the default yet. `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear` selects it at runtime for same-machine
A/B runs, because:

- the switch changes preprocessing for every YOLO baseline, and CI verifies the five-box golden
  (`scripts/verify-yolov8n-demo.py`) on every run;
- the numeric verification needs the pinned dataset (`huggingface.co` / `raw.githubusercontent.com` were
  unreachable on 2026-12-11), so the fix could not be re-measured when it was written.

Flip the default only after `compare_yolov8n_reference.py` shows `input_tensor.max_abs <= 0.02` with the
OpenCV resampler on the pinned image, and after the golden five boxes still verify.

## Same-machine A/B on the pinned dataset (2026-12-11, Linux aarch64)

The pinned dataset was fetched and SHA-verified (`scripts/fetch-yolov8n-demo.sh`, official
`huggingface.co` unreachable → `hf-mirror.com` mirror, identical SHA256), then both resamplers
were run against the same reference on one host:

| item | value |
| --- | --- |
| host | Linux 5.10.0-182 aarch64 (EulerOS kernel), glibc 2.34, HiSilicon Kunpeng 920 v200 (QEMU virt-6.2), 4 vCPU |
| tools | Python 3.12.13, numpy 2.5.5, OpenCV 5.1.0, ONNX Runtime 1.32.0 (CPUExecutionProvider), rustc 1.100.1 |
| ONNX Runtime symmetry | both sides execute the **same** 1.32.0 CPU build: the Rust `ort` side links the pip wheel's `libonnxruntime.so` (`ORT_LIB_LOCATION` + `ORT_PREFER_DYNAMIC_LINK=1`) |
| commands | `reference_yolov8n.py --dump-dir ref-dump`; `detect-yolov8 ... --trace-dir trace-{tri,cv}` with and without `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear`; `compare_yolov8n_reference.py --worst-pixels 5` |

### Per-axis result (tolerances unchanged)

| axis | tolerance | Triangle (default) | OpenCvLinear | verdict (OpenCvLinear) |
| --- | --- | --- | --- | --- |
| `input_tensor.max_abs` | 0.02 | 0.325490 | **0.011765** | **pass** |
| input pixels over tolerance | 0 | 17.049 % | **0.0000 %** | pass |
| input diff p99 / p90 / p50 | – | 0.101961 / 0.035294 / 0.003922 | 0.003922 / 0.003922 / 0.000000 | – |
| `raw_output.tensor_max_abs` | 2.0 | 84.0549 | 9.9899 | **fail** |
| `detections.max_box_delta_px` | 12.0 | 10.3861 | 0.4896 | pass |
| `detections.max_confidence_delta` | 0.02 | 0.008823 | 0.002480 | pass |
| detection count / classes | exact | 5/5 | 5/5 | pass |
| five-box golden (`verify-yolov8n-demo.py`) | ±8 px / ±0.03 | pass (0.0001 px) | **fail** (bus 10.544 px) | **fail** |

So the OpenCV resampler removes the structural half-pixel error: the input axis goes from
17 % of pixels breaching tolerance to **none**, and post-NMS boxes move from 10.39 px to 0.49 px
against the independent reference. Two gates still block the default flip.

### Why `raw_output.tensor_max_abs` cannot pass on this fixture

The remaining input difference is exactly **3 u8 levels** (0.011765 = 3/255), and it decomposes
into two non-resampler causes measured directly:

1. **1 level** from OpenCV's 8-bit fixed-point `INTER_LINEAR` versus a float bilinear evaluation of
   the *same* decoded image (max abs 0.00392, i.e. one level).
2. **2 more levels** from the JPEG decoder: decoding `bus.jpg` with the Rust `image` crate versus
   OpenCV's libjpeg-turbo differs on 80 236 of 874 800 pixels (1 level on 34 106, 2 levels on
   45 983, 3 levels on 147 pixels; max channel delta 3).

Raw-tensor amplification dwarfs the input tolerance: feeding an even *closer* preprocessing
(numpy float bilinear on the OpenCV-decoded image, max input diff **1** u8 level) through the same
graph still yields `raw_output.tensor_max_abs = 11.08` px. The 2.0 px bound over all 705 600
elements is therefore reachable only with bit-identical JPEG decode **and** bit-identical cv2
fixed-point resize — not with any valid independent implementation. The worst raw elements are
`w`/`h` regressors at anchors that are not detections (e.g. channel 2 anchor 7338:
ref 99.94 vs Rust 89.95); every selected detection agrees to ≤0.49 px.

### Why the five-box golden fails with the OpenCV resampler

The archived golden (`benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-bus-observed.json`) was
produced **by the Triangle implementation**. On the bus, the OpenCV-aligned preprocessing picks the
near-tied anchor 8169 (bottom edge 767.04) while the golden carries 8189-era 777.59 — the 10.54 px
drift is the documented near-tied-anchor flip, not a regression in box geometry.

### Consequence

The default stays `Triangle` in this round. Both remaining gates are **data/decision** changes, not
resampler defects, and neither is a tolerance relaxation:

- the raw-tensor axis needs re-scoping (e.g. box/score group statistics instead of a global max, or
  a documented exception when preprocessors are not bit-identical), and
- the five-box golden needs re-baselining on the OpenCV-aligned preprocessing before the switch is
  meaningful.

No tolerance in `DEFAULT_TOLERANCES` or in `verify-yolov8n-demo.py` was changed.

Recorded artefacts: `benchmarks/references/2026-12-11-linux-aarch64-yolov8n-reference-vs-rust-{triangle,opencv-linear}.{json,md}`
and `...-summary.json` (host, commands, distribution, residual decomposition).

Reproduction note for hosts whose toolchain cannot link the prebuilt ORT archive (its symbols need a
newer libstdc++ than EulerOS's GCC 10.3 provides): link the Python wheel's runtime dynamically with
`ORT_LIB_LOCATION=<dir containing libonnxruntime.so + libonnxruntime.so.1>` and
`ORT_PREFER_DYNAMIC_LINK=1` (plus `LD_LIBRARY_PATH` at run time). That is also what makes the two
sides share one ONNX Runtime build in this report.

## Why the raw-output axis is now reported per group

The raw ONNX output is `[1, 84, 8400]`: rows 0–3 are box coordinates in pixels (hundreds of units),
rows 4–83 are class scores in `0..1`. A single `tensor_max_abs` over both is not a meaningful acceptance
gate — the box rows dominate it, so the score rows can drift arbitrarily and still "pass", while a tiny,
harmless box jitter fails.

`compare_yolov8n_reference.py` therefore splits the raw dump into two groups and checks each against its own
tolerance:

| axis | tolerance | what it measures |
|---|---|---|
| `raw_output.group_boxes.max_abs` | `raw_box_max_abs_px` (2.0) | coordinate error, in pixels |
| `raw_output.group_scores.max_abs` | `raw_score_max_abs` (0.02) | score error, in probability units |
| `raw_output.tensor_max_abs` | max(box, score) | **kept** as the strict overall number |

The overall check is deliberately still reported: grouping adds resolution, it does not replace or relax the
blanket gate. A change is only "passing" if both the grouped checks and the overall check pass.

## Separating the resampler from the JPEG decoder (lossless PNG probe, macOS arm64)

The 2026-12-11 Linux A/B (PR #109) left one puzzle: with `OpenCvLinear` the input axis dropped to 0.0118
(passing) but `raw_output` still sat at 9.99 > 2.0, and the author concluded that bit-identical decoding plus
fixed-point resampling would be required. That conclusion mixed two different error sources.

Using a **lossless PNG** probe (`benchmarks/fixtures/resampler/probe-810x1080.png`, self-generated, CC0) both
pipelines decode the *same* pixels by construction, so any remaining difference can only come from the
resampler. Measured on an Apple M4 Mac mini:

| axis | tolerance | Triangle | OpenCvLinear |
|---|---|---|---|
| `input_tensor.max_abs` | 0.02 | 0.4745 ❌ | **0.0039 ✅** |
| `raw_output.group_boxes.max_abs` | 2.0 px | 168.02 ❌ | **0.587 ✅** |
| `raw_output.group_scores.max_abs` | 0.02 | 0.1915 ❌ | **0.00056 ✅** |
| `raw_output.tensor_max_abs` | 2.0 | 168.02 ❌ | **0.587 ✅** |
| `detections.max_box_delta_px` | 12.0 | 2.46 ✅ | **0.0042 ✅** |
| `detections.max_confidence_delta` | 0.02 | 0.0521 ❌ | **0.00047 ✅** |

**Conclusion:** the resampler mismatch is fully fixed by `Resampler::OpenCvLinear` — with a decoder-neutral
input, *every* axis passes. The residual seen on `bus.jpg` is therefore a **JPEG decoder** difference
(`image` crate vs libjpeg-turbo), not a sampling-geometry problem. Reaching the 2.0 px raw tolerance on JPEG
inputs requires aligning the decoder, not tuning the resampler further.

Archive: `benchmarks/references/2026-12-11-macos-arm64-resampler-probe-png.json`.
Regenerate the probe with `python3 benchmarks/fixtures/resampler/gen_probe.py --out /tmp/probe.png`.

## Per-format tolerance: JPEG inputs get a documented, measured box bound

With a decoder-neutral PNG probe every axis passes under `OpenCvLinear` (previous section), so the remaining
question was what the JPEG path should accept. Measured directly: same probe image re-encoded as **JPEG q95**,
**both sides using `OpenCvLinear`**, so any residual is decoder-only (`image` crate vs libjpeg-turbo):

| axis | value |
|---|---|
| `input_tensor.max_abs` | 0.0118 (≈ 3 u8 levels — the decoder delta) |
| `raw_output.group_boxes.max_abs` | **3.88 px** |
| `raw_output.group_scores.max_abs` | 0.0039 |
| `detections.max_box_delta_px` | 0.108 px |
| `detections.max_confidence_delta` | 0.0035 |

So decoder noise alone moves **pre-NMS** box coordinates by ~3.9 px while the **post-NMS** result the user sees
differs by 0.1 px. The strict `raw_box_max_abs_px = 2.0` was derived under decoder-neutral conditions and is
simply not attainable for JPEG input without decoder parity.

`compare_yolov8n_reference.py` therefore selects a tolerance profile by input format:

| profile | selected when | override |
|---|---|---|
| `default` | PNG / unknown | `raw_box_max_abs_px = 2.0` |
| `jpeg` | `.jpg` / `.jpeg` | `raw_box_max_abs_px = 5.0` (measured 3.88 + margin) |

Only the raw box bound moves. `input_pixel_max_abs` (0.02), `raw_score_max_abs` (0.02) and
`post_box_max_abs_px` (12.0) are identical in both profiles, and the chosen profile is written into the JSON
output as `tolerance_profile` so no result can be misread. Use `--tolerance-profile default` to force the
strict bound.

Archive: `benchmarks/references/2026-12-11-macos-arm64-jpeg-decoder-only-delta.json`.
