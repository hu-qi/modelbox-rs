# YOLOv8n independent reference comparison

- reference: `independent-python-onnxruntime-reference`
- comparison target: `rust-detect-yolov8-trace`
- model SHA256: `190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d`
- image git blob: `40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe`
- tools: `{"numpy": "2.5.5", "onnxruntime": "1.32.0", "opencv": "5.1.0", "providers": ["CPUExecutionProvider"], "python": "3.12.13"}`

## Verdict

**FAIL** (1 failed axes)

## Checks

| axis | observed | limit | verdict | note |
| --- | --- | --- | --- | --- |
| provenance.model_sha256 | 190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d | 190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d | pass | reference model hash must equal the model actually compared |
| provenance.image_sha256 | c02019c4979c191eb739ddd944445ef408dad5679acab6fd520ef9d434bfbc63 | c02019c4979c191eb739ddd944445ef408dad5679acab6fd520ef9d434bfbc63 | pass |  |
| provenance.image_git_blob | 40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe | 40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe | pass |  |
| postprocess.confidence_threshold | 0.25 | 0.25 | pass |  |
| postprocess.iou_threshold | 0.45 | 0.45 | pass |  |
| letterbox.sample_padding_left | 80 | 80 | pass |  |
| letterbox.sample_padding_top | 0 | 0 | pass |  |
| letterbox.sample_width | 480 | 480 | pass |  |
| letterbox.sample_height | 640 | 640 | pass |  |
| letterbox.gain | 4.41516e-09 | 1e-06 | pass |  |
| source_image_width | 810 | 810 | pass |  |
| source_image_height | 1080 | 1080 | pass |  |
| raw_output.shape | [1, 84, 8400] | [1, 84, 8400] | pass |  |
| detection_count | 5 | 5 | pass |  |
| detections.unmatched_reference | 0 | 0 | pass | missing classes: [] |
| detections.unmatched_other | 0 | 0 | pass | extra classes: [] |
| detections.max_box_delta_px | 0.489643 | 12 | pass |  |
| detections.max_confidence_delta | 0.00248018 | 0.02 | pass |  |
| input_tensor.max_abs | 0.0117647 | 0.02 | pass |  |
| raw_output.tensor_max_abs | 9.98985 | 2 | **fail** |  |

## Matched detections (source-image pixels)

| class | ref conf | other conf | Δconf | Δbox px | ref candidate | other candidate |
| --- | --- | --- | --- | --- | --- | --- |
| person | 0.890601 | 0.890380 | 0.000221 | 0.490 | 8256 | 8256 |
| person | 0.883133 | 0.882572 | 0.000562 | 0.020 | 8227 | 8227 |
| person | 0.877812 | 0.879355 | 0.001543 | 0.051 | 8245 | 8245 |
| bus | 0.842703 | 0.841878 | 0.000825 | 0.158 | 8169 | 8169 |
| person | 0.434018 | 0.436499 | 0.002480 | 0.275 | 7445 | 7445 |

## Raw tensor binaries

- input: max abs 0.0117647, mean abs 0.000627224, differing elements 189445/1228800, identical False
- raw: max abs 9.98985, mean abs 0.0104966, differing elements 471699/705600, identical False
