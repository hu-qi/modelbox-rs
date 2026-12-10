//! Evaluate labeled object-detection predictions with COCO-style mAP.
//!
//! The input is one self-contained JSON document: every image carries its
//! hand-verifiable ground-truth `annotations` and the `predictions` produced by
//! one fixed model/preprocessing setting. Evaluation never decodes images, so it
//! is deterministic and independent of an ONNX session. It computes TP/FP by
//! greedy IoU matching per image and class, precision/recall curves, and the
//! 101-point interpolated AP used by the COCO definition, then reports mAP@0.5
//! and mAP@0.5:0.95.
//!
//! Boxes are `[x1, y1, x2, y2]` in original-image pixels. A prediction is a true
//! positive only when its IoU with the best still-unmatched same-class
//! ground-truth box *in the same image* reaches the current threshold. Classes
//! with no ground truth are reported but kept out of the mean, matching the COCO
//! convention. No maxDets truncation is applied: every supplied prediction is
//! evaluated and the report says so explicitly.

use std::fs;

use modelbox_core::FlowError;
use serde_json::{json, Value as JsonValue};

const IOU_THRESHOLDS: [f64; 10] = [0.50, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80, 0.85, 0.90, 0.95];
const RECALL_STEPS: usize = 100;
const BOX_EPSILON: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
struct Annotation {
    class_id: usize,
    bbox: [f64; 4],
}

#[derive(Clone, Debug, PartialEq)]
struct Prediction {
    class_id: usize,
    confidence: f64,
    bbox: [f64; 4],
    order: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Image {
    id: usize,
    width: usize,
    height: usize,
    annotations: Vec<Annotation>,
    predictions: Vec<Prediction>,
}

#[derive(Clone, Debug, PartialEq)]
struct Dataset {
    name: String,
    license: String,
    provenance: JsonValue,
    classes: Vec<String>,
    expected_image_count: Option<usize>,
    images: Vec<Image>,
}

#[derive(Clone, Debug)]
struct ClassReport {
    gt_count: usize,
    tp_at_50: usize,
    fp_at_50: usize,
    recall50: f64,
    ap_by_threshold: Vec<f64>,
    precision_curve_50: Vec<f64>,
    recall_curve_50: Vec<f64>,
}

#[derive(Clone, Debug)]
struct Evaluation {
    image_count: usize,
    gt_count: usize,
    prediction_count: usize,
    class_reports: Vec<ClassReport>,
    map_by_threshold: Vec<f64>,
    overall_precision_curve_50: Vec<f64>,
    overall_recall_curve_50: Vec<f64>,
}

fn invalid(message: impl std::fmt::Display) -> FlowError {
    FlowError::Execution(format!("detection mAP: {message}"))
}

fn as_object<'a>(
    value: &'a JsonValue,
    context: &str,
) -> modelbox_core::Result<&'a serde_json::Map<String, JsonValue>> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{context} must be a JSON object")))
}

fn as_array<'a>(value: &'a JsonValue, context: &str) -> modelbox_core::Result<&'a Vec<JsonValue>> {
    value
        .as_array()
        .ok_or_else(|| invalid(format!("{context} must be a JSON array")))
}

fn usize_field(
    object: &serde_json::Map<String, JsonValue>,
    key: &str,
    context: &str,
) -> modelbox_core::Result<usize> {
    object
        .get(key)
        .and_then(JsonValue::as_u64)
        .map(|value| value as usize)
        .ok_or_else(|| invalid(format!("{context}.{key} must be a nonnegative integer")))
}

fn finite_number(value: &JsonValue, context: &str) -> modelbox_core::Result<f64> {
    let number = value
        .as_f64()
        .ok_or_else(|| invalid(format!("{context} must be a number")))?;
    if !number.is_finite() {
        return Err(invalid(format!("{context} must be finite")));
    }
    Ok(number)
}

fn parse_box(
    value: &JsonValue,
    width: usize,
    height: usize,
    context: &str,
) -> modelbox_core::Result<[f64; 4]> {
    let array = as_array(value, &format!("{context}.bbox"))?;
    if array.len() != 4 {
        return Err(invalid(format!(
            "{context}.bbox must hold exactly four coordinates"
        )));
    }
    let mut bbox = [0.0_f64; 4];
    for (index, raw) in array.iter().enumerate() {
        bbox[index] = finite_number(raw, &format!("{context}.bbox[{index}]"))?;
    }
    let [x1, y1, x2, y2] = bbox;
    if x2 <= x1 || y2 <= y1 {
        return Err(invalid(format!(
            "{context}.bbox must satisfy x2>x1 and y2>y1"
        )));
    }
    let w = width as f64;
    let h = height as f64;
    if x1 < -BOX_EPSILON || y1 < -BOX_EPSILON || x2 > w + BOX_EPSILON || y2 > h + BOX_EPSILON {
        return Err(invalid(format!(
            "{context}.bbox must lie within the {width}x{height} image canvas"
        )));
    }
    Ok([x1.max(0.0), y1.max(0.0), x2.min(w), y2.min(h)])
}

fn parse_class_id(
    object: &serde_json::Map<String, JsonValue>,
    class_count: usize,
    context: &str,
) -> modelbox_core::Result<usize> {
    let class_id = usize_field(object, "class_id", context)?;
    if class_id >= class_count {
        return Err(invalid(format!(
            "{context}.class_id {class_id} is outside the {class_count}-entry class mapping"
        )));
    }
    Ok(class_id)
}

fn parse_dataset(contents: &str) -> modelbox_core::Result<Dataset> {
    let root: JsonValue = serde_json::from_str(contents)
        .map_err(|error| invalid(format!("invalid JSON document: {error}")))?;
    let root = as_object(&root, "root")?;

    let name = root
        .get("dataset")
        .and_then(JsonValue::as_str)
        .unwrap_or("unnamed detection dataset")
        .to_owned();

    let license = root
        .get("license")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            invalid(
                "root.license is required and must state the dataset license/redistribution scope",
            )
        })?
        .to_owned();

    let provenance = root
        .get("provenance")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));

    let classes = match root.get("classes") {
        Some(JsonValue::Array(names)) => names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                name.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid(format!("classes[{index}] must be a string")))
            })
            .collect::<modelbox_core::Result<Vec<_>>>()?,
        Some(_) => return Err(invalid("root.classes must be a JSON array of strings")),
        None => return Err(invalid("root.classes is required")),
    };
    if classes.is_empty() {
        return Err(invalid("root.classes must contain at least one class"));
    }

    let expected_image_count =
        match root.get("expected_image_count") {
            Some(value) => Some(value.as_u64().map(|count| count as usize).ok_or_else(|| {
                invalid("root.expected_image_count must be a nonnegative integer")
            })?),
            None => None,
        };

    let raw_images = root
        .get("images")
        .ok_or_else(|| invalid("root.images is required"))
        .and_then(|value| as_array(value, "root.images"))?;
    if raw_images.is_empty() {
        return Err(invalid("dataset must contain at least one image"));
    }
    if let Some(expected) = expected_image_count {
        if expected != raw_images.len() {
            return Err(invalid(format!(
                "expected_image_count {expected} does not match the {} images in the document",
                raw_images.len()
            )));
        }
    }

    let class_count = classes.len();
    let mut images = Vec::with_capacity(raw_images.len());
    let mut seen_ids = std::collections::HashSet::with_capacity(raw_images.len());
    for (image_index, raw_image) in raw_images.iter().enumerate() {
        let image_context = format!("images[{image_index}]");
        let image = as_object(raw_image, &image_context)?;
        let id = usize_field(image, "id", &image_context)?;
        if !seen_ids.insert(id) {
            return Err(invalid(format!("{image_context}.id {id} is duplicated")));
        }
        let width = usize_field(image, "width", &image_context)?;
        let height = usize_field(image, "height", &image_context)?;
        if width == 0 || height == 0 {
            return Err(invalid(format!(
                "{image_context} dimensions must be positive"
            )));
        }

        let raw_annotations = image
            .get("annotations")
            .ok_or_else(|| invalid(format!("{image_context}.annotations is required")))
            .and_then(|value| as_array(value, &format!("{image_context}.annotations")))?;
        let mut annotations = Vec::with_capacity(raw_annotations.len());
        for (annotation_index, raw) in raw_annotations.iter().enumerate() {
            let context = format!("{image_context}.annotations[{annotation_index}]");
            let object = as_object(raw, &context)?;
            let class_id = parse_class_id(object, class_count, &context)?;
            let bbox = parse_box(
                object
                    .get("bbox")
                    .ok_or_else(|| invalid(format!("{context}.bbox is required")))?,
                width,
                height,
                &context,
            )?;
            annotations.push(Annotation { class_id, bbox });
        }

        let raw_predictions = image
            .get("predictions")
            .ok_or_else(|| invalid(format!("{image_context}.predictions is required")))
            .and_then(|value| as_array(value, &format!("{image_context}.predictions")))?;
        let mut predictions = Vec::with_capacity(raw_predictions.len());
        for (prediction_index, raw) in raw_predictions.iter().enumerate() {
            let context = format!("{image_context}.predictions[{prediction_index}]");
            let object = as_object(raw, &context)?;
            let class_id = parse_class_id(object, class_count, &context)?;
            let confidence = finite_number(
                object
                    .get("confidence")
                    .ok_or_else(|| invalid(format!("{context}.confidence is required")))?,
                &format!("{context}.confidence"),
            )?;
            if !(0.0..=1.0).contains(&confidence) {
                return Err(invalid(format!("{context}.confidence must be in [0, 1]")));
            }
            let bbox = parse_box(
                object
                    .get("bbox")
                    .ok_or_else(|| invalid(format!("{context}.bbox is required")))?,
                width,
                height,
                &context,
            )?;
            predictions.push(Prediction {
                class_id,
                confidence,
                bbox,
                order: prediction_index,
            });
        }

        images.push(Image {
            id,
            width,
            height,
            annotations,
            predictions,
        });
    }

    Ok(Dataset {
        name,
        license,
        provenance,
        classes,
        expected_image_count,
        images,
    })
}

fn area(bbox: [f64; 4]) -> f64 {
    (bbox[2] - bbox[0]).max(0.0) * (bbox[3] - bbox[1]).max(0.0)
}

fn iou(a: [f64; 4], b: [f64; 4]) -> f64 {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = a[2].min(b[2]);
    let bottom = a[3].min(b[3]);
    let intersection = (right - left).max(0.0) * (bottom - top).max(0.0);
    let union = area(a) + area(b) - intersection;
    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

fn average_precision(precision: &[f64], recall: &[f64]) -> f64 {
    if precision.is_empty() {
        return 0.0;
    }
    let mut suffix_max = vec![0.0_f64; precision.len()];
    let mut running = 0.0_f64;
    for index in (0..precision.len()).rev() {
        running = running.max(precision[index]);
        suffix_max[index] = running;
    }
    let mut total = 0.0_f64;
    let mut cursor = 0usize;
    for step in 0..=RECALL_STEPS {
        let level = step as f64 / RECALL_STEPS as f64;
        while cursor < recall.len() && recall[cursor] < level {
            cursor += 1;
        }
        if cursor < recall.len() {
            total += suffix_max[cursor];
        }
    }
    total / (RECALL_STEPS as f64 + 1.0)
}

fn sorted_detection_nodes(dataset: &Dataset, class_id: Option<usize>) -> Vec<(f64, usize, usize)> {
    let mut nodes = Vec::new();
    for (image_index, image) in dataset.images.iter().enumerate() {
        for prediction in &image.predictions {
            if class_id.is_some_and(|class_id| prediction.class_id != class_id) {
                continue;
            }
            nodes.push((prediction.confidence, image_index, prediction.order));
        }
    }
    nodes.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| dataset.images[left.1].id.cmp(&dataset.images[right.1].id))
            .then_with(|| left.2.cmp(&right.2))
    });
    nodes
}

fn evaluate_class(
    dataset: &Dataset,
    class_id: usize,
    gt_count: usize,
    nodes: &[(f64, usize, usize)],
) -> ClassReport {
    if gt_count == 0 {
        return ClassReport {
            gt_count,
            tp_at_50: 0,
            fp_at_50: 0,
            recall50: 0.0,
            ap_by_threshold: vec![0.0; IOU_THRESHOLDS.len()],
            precision_curve_50: Vec::new(),
            recall_curve_50: Vec::new(),
        };
    }
    let mut ap_by_threshold = Vec::with_capacity(IOU_THRESHOLDS.len());
    let mut precision_curve_50 = Vec::new();
    let mut recall_curve_50 = Vec::new();
    let mut tp_at_50 = 0usize;
    let mut fp_at_50 = 0usize;

    for (threshold_index, threshold) in IOU_THRESHOLDS.iter().enumerate() {
        let mut matched: Vec<Vec<bool>> = dataset
            .images
            .iter()
            .map(|image| vec![false; image.annotations.len()])
            .collect();
        let mut precision = Vec::with_capacity(nodes.len());
        let mut recall = Vec::with_capacity(nodes.len());
        let mut tp = 0usize;
        let mut fp = 0usize;
        for &(_, image_index, order) in nodes {
            let image = &dataset.images[image_index];
            let prediction = &image.predictions[order];
            let mut best_iou = f64::NEG_INFINITY;
            let mut best_annotation = usize::MAX;
            for (annotation_index, annotation) in image.annotations.iter().enumerate() {
                if annotation.class_id != class_id || matched[image_index][annotation_index] {
                    continue;
                }
                let candidate = iou(prediction.bbox, annotation.bbox);
                if candidate > best_iou {
                    best_iou = candidate;
                    best_annotation = annotation_index;
                }
            }
            if best_annotation != usize::MAX && best_iou >= *threshold {
                matched[image_index][best_annotation] = true;
                tp += 1;
            } else {
                fp += 1;
            }
            precision.push(tp as f64 / (tp + fp) as f64);
            recall.push(tp as f64 / gt_count as f64);
        }
        if threshold_index == 0 {
            precision_curve_50 = precision.clone();
            recall_curve_50 = recall.clone();
            tp_at_50 = tp;
            fp_at_50 = fp;
        }
        ap_by_threshold.push(average_precision(&precision, &recall));
    }

    let recall50 = if gt_count == 0 {
        0.0
    } else {
        tp_at_50 as f64 / gt_count as f64
    };
    ClassReport {
        gt_count,
        tp_at_50,
        fp_at_50,
        recall50,
        ap_by_threshold,
        precision_curve_50,
        recall_curve_50,
    }
}

fn evaluate_overall_at_50(dataset: &Dataset) -> (Vec<f64>, Vec<f64>) {
    let nodes = sorted_detection_nodes(dataset, None);
    let class_of =
        |image_index: usize, order: usize| dataset.images[image_index].predictions[order].class_id;
    let mut gt_total = 0usize;
    for image in &dataset.images {
        gt_total += image.annotations.len();
    }
    if gt_total == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut matched: Vec<Vec<Vec<bool>>> = dataset
        .classes
        .iter()
        .map(|_| {
            dataset
                .images
                .iter()
                .map(|image| vec![false; image.annotations.len()])
                .collect()
        })
        .collect();
    let mut precision = Vec::with_capacity(nodes.len());
    let mut recall = Vec::with_capacity(nodes.len());
    let mut tp = 0usize;
    let mut fp = 0usize;
    for &(_, image_index, order) in &nodes {
        let image = &dataset.images[image_index];
        let prediction = &image.predictions[order];
        let class_id = class_of(image_index, order);
        let mut best_iou = f64::NEG_INFINITY;
        let mut best_annotation = usize::MAX;
        for (annotation_index, annotation) in image.annotations.iter().enumerate() {
            if annotation.class_id != class_id || matched[class_id][image_index][annotation_index] {
                continue;
            }
            let candidate = iou(prediction.bbox, annotation.bbox);
            if candidate > best_iou {
                best_iou = candidate;
                best_annotation = annotation_index;
            }
        }
        if best_annotation != usize::MAX && best_iou >= IOU_THRESHOLDS[0] {
            matched[class_id][image_index][best_annotation] = true;
            tp += 1;
        } else {
            fp += 1;
        }
        precision.push(tp as f64 / (tp + fp) as f64);
        recall.push(tp as f64 / gt_total as f64);
    }
    (precision, recall)
}

fn evaluate(dataset: &Dataset) -> Evaluation {
    let mut class_reports = Vec::with_capacity(dataset.classes.len());
    let mut map_by_threshold = vec![0.0_f64; IOU_THRESHOLDS.len()];
    let mut evaluated_classes = 0usize;
    for class_id in 0..dataset.classes.len() {
        let gt_count = dataset
            .images
            .iter()
            .flat_map(|image| image.annotations.iter())
            .filter(|annotation| annotation.class_id == class_id)
            .count();
        let nodes = sorted_detection_nodes(dataset, Some(class_id));
        let report = evaluate_class(dataset, class_id, gt_count, &nodes);
        if gt_count > 0 {
            evaluated_classes += 1;
            for (map, ap) in map_by_threshold.iter_mut().zip(&report.ap_by_threshold) {
                *map += ap;
            }
        }
        class_reports.push(report);
    }
    if evaluated_classes > 0 {
        for map in &mut map_by_threshold {
            *map /= evaluated_classes as f64;
        }
    }
    let (overall_precision_curve_50, overall_recall_curve_50) = evaluate_overall_at_50(dataset);

    Evaluation {
        image_count: dataset.images.len(),
        gt_count: dataset
            .images
            .iter()
            .map(|image| image.annotations.len())
            .sum(),
        prediction_count: dataset
            .images
            .iter()
            .map(|image| image.predictions.len())
            .sum(),
        class_reports,
        map_by_threshold,
        overall_precision_curve_50,
        overall_recall_curve_50,
    }
}

fn parse_minimum(input: Option<&String>) -> modelbox_core::Result<f64> {
    match input {
        Some(value) => {
            let minimum = value
                .parse::<f64>()
                .map_err(|_| invalid("min_map50 must be a number in [0, 1]"))?;
            if !(0.0..=1.0).contains(&minimum) || !minimum.is_finite() {
                return Err(invalid("min_map50 must be a number in [0, 1]"));
            }
            Ok(minimum)
        }
        None => Ok(0.0),
    }
}

pub(crate) fn run(args: Vec<String>) -> modelbox_core::Result<()> {
    if !(1..=2).contains(&args.len()) {
        return Err(invalid(crate::usage()));
    }
    let dataset = parse_dataset(&fs::read_to_string(&args[0])?)?;
    let minimum = parse_minimum(args.get(1))?;
    let evaluation = evaluate(&dataset);
    let map50 = evaluation.map_by_threshold[0];
    let map50_95 =
        evaluation.map_by_threshold.iter().sum::<f64>() / evaluation.map_by_threshold.len() as f64;

    let class_reports: Vec<_> = dataset
        .classes
        .iter()
        .enumerate()
        .map(|(class_id, name)| {
            let report = &evaluation.class_reports[class_id];
            let ap50_95 = if report.gt_count == 0 {
                None
            } else {
                Some(
                    report.ap_by_threshold.iter().sum::<f64>()
                        / report.ap_by_threshold.len() as f64,
                )
            };
            json!({
                "class_id": class_id,
                "class_name": name,
                "gt_count": report.gt_count,
                "evaluated": report.gt_count > 0,
                "tp_at_iou_50": report.tp_at_50,
                "fp_at_iou_50": report.fp_at_50,
                "recall_at_iou_50": report.recall50,
                "ap50": report.ap_by_threshold[0],
                "ap50_95": ap50_95,
                "ap_by_iou_threshold": report
                    .ap_by_threshold
                    .iter()
                    .zip(IOU_THRESHOLDS)
                    .map(|(ap, threshold)| json!({"iou": threshold, "ap": ap}))
                    .collect::<Vec<_>>(),
                "precision_recall_at_iou_50": {
                    "recall": report.recall_curve_50,
                    "precision": report.precision_curve_50,
                }
            })
        })
        .collect();

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "kind": "detection-map-evaluation",
            "dataset": dataset.name,
            "license": dataset.license,
            "provenance": dataset.provenance,
            "expected_image_count": dataset.expected_image_count,
            "image_count": evaluation.image_count,
            "class_names": dataset.classes,
            "iou_thresholds": IOU_THRESHOLDS,
            "gt_count": evaluation.gt_count,
            "prediction_count": evaluation.prediction_count,
            "classes": class_reports,
            "map50": map50,
            "map50_95": map50_95,
            "map_by_iou_threshold": evaluation
                .map_by_threshold
                .iter()
                .zip(IOU_THRESHOLDS)
                .map(|(map, threshold)| json!({"iou": threshold, "map": map}))
                .collect::<Vec<_>>(),
            "overall_precision_recall_at_iou_50": {
                "recall": evaluation.overall_recall_curve_50,
                "precision": evaluation.overall_precision_curve_50,
            },
            "min_map50": minimum,
            "definitions": {
                "matching": "greedy per image and class; TP only when IoU with the best unmatched same-class annotation >= threshold",
                "ap": "COCO 101-point interpolated average precision (recall levels 0.00..=1.00 step 0.01)",
                "map50_95": "mean of the ten per-threshold class means over IoU 0.50,0.55,...,0.95",
                "classes_without_ground_truth": "reported but excluded from the mean (AP field is null)",
                "max_detections": "none; every supplied prediction is evaluated"
            },
            "warning": "This report scores the supplied predictions for one fixed model/preprocessing setting. The committed fixture is a self-authored CC0 conformance subset; it is not a real-model accuracy claim."
        }))?
    );

    if map50 < minimum {
        return Err(invalid(format!(
            "mAP@0.5 {map50:.6} is below the required minimum {minimum:.6}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{evaluate, parse_dataset, Dataset};

    fn dataset(images: &str) -> Dataset {
        parse_dataset(images).unwrap()
    }

    fn single_image_payload(annotations: &str, predictions: &str) -> String {
        format!(
            r#"{{
  "dataset": "unit",
  "license": "CC0-1.0",
  "classes": ["a", "b"],
  "images": [
    {{"id": 1, "width": 100, "height": 100,
      "annotations": [{annotations}],
      "predictions": [{predictions}]}}
  ]
}}"#
        )
    }

    fn map50(dataset: &Dataset) -> f64 {
        evaluate(dataset).map_by_threshold[0]
    }

    fn map50_95(dataset: &Dataset) -> f64 {
        let evaluation = evaluate(dataset);
        evaluation.map_by_threshold.iter().sum::<f64>() / evaluation.map_by_threshold.len() as f64
    }

    #[test]
    fn perfect_match_scores_one_at_every_threshold() {
        let data = dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [10, 10, 90, 90]}"#,
            r#"{"class_id": 0, "confidence": 0.9, "bbox": [10, 10, 90, 90]}"#,
        ));
        assert!((map50(&data) - 1.0).abs() < 1e-12);
        assert!((map50_95(&data) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn confidence_order_and_false_positive_yield_101_point_ap() {
        let data = dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [0, 0, 10, 10]}, {"class_id": 0, "bbox": [50, 50, 60, 60]}"#,
            r#"{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]}, {"class_id": 0, "confidence": 0.8, "bbox": [70, 70, 80, 80]}"#,
        ));
        // One of two ground truths matched before the false positive: recall
        // reaches 0.5 with precision 1.0, then drops. 51 of 101 recall levels
        // keep precision 1.0.
        assert!((map50(&data) - 51.0 / 101.0).abs() < 1e-12);
    }

    #[test]
    fn wrong_class_prediction_is_a_false_positive_not_a_match() {
        let data = dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [0, 0, 10, 10]}"#,
            r#"{"class_id": 1, "confidence": 0.9, "bbox": [0, 0, 10, 10]}"#,
        ));
        assert!((map50(&data) - 0.0).abs() < 1e-12);
        let evaluation = evaluate(&data);
        assert_eq!(evaluation.class_reports[0].gt_count, 1);
        assert_eq!(evaluation.class_reports[0].tp_at_50, 0);
        assert!(evaluation.class_reports[1].ap_by_threshold[0].abs() < 1e-12);
    }

    #[test]
    fn predictions_never_match_annotations_in_another_image() {
        let payload = r#"{
  "dataset": "cross-image",
  "license": "CC0-1.0",
  "classes": ["a"],
  "images": [
    {"id": 1, "width": 100, "height": 100,
      "annotations": [{"class_id": 0, "bbox": [0, 0, 10, 10]}],
      "predictions": []},
    {"id": 2, "width": 100, "height": 100,
      "annotations": [],
      "predictions": [{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]}]}
  ]
}"#;
        let data = dataset(payload);
        // The only class has ground truth, so it is evaluated; the cross-image
        // prediction is a false positive and the class AP is zero.
        assert!((map50(&data) - 0.0).abs() < 1e-12);
    }

    #[test]
    fn iou_at_exactly_fifty_percent_matches_only_the_050_threshold() {
        let data = dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [0, 0, 10, 10]}"#,
            r#"{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 5]}"#,
        ));
        let evaluation = evaluate(&data);
        assert!((evaluation.map_by_threshold[0] - 1.0).abs() < 1e-12);
        assert!(evaluation.map_by_threshold[1].abs() < 1e-12);
        // 1 of the 10 thresholds yields AP 1.0, the rest 0.0.
        assert!((map50_95(&data) - 0.1).abs() < 1e-12);
    }

    #[test]
    fn duplicate_detection_on_one_ground_truth_is_a_false_positive() {
        let data = dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [0, 0, 10, 10]}, {"class_id": 0, "bbox": [50, 50, 60, 60]}"#,
            r#"{"class_id": 0, "confidence": 0.9, "bbox": [0, 0, 10, 10]}, {"class_id": 0, "confidence": 0.8, "bbox": [0, 0, 10, 10]}"#,
        ));
        let evaluation = evaluate(&data);
        assert_eq!(evaluation.class_reports[0].tp_at_50, 1);
        assert_eq!(evaluation.class_reports[0].fp_at_50, 1);
        assert!((evaluation.class_reports[0].recall50 - 0.5).abs() < 1e-12);
        // Recall caps at 0.5, so AP stays at 51/101 (before the duplicate) and
        // is not inflated to 1.0.
        assert!((map50(&data) - 51.0 / 101.0).abs() < 1e-12);
    }

    #[test]
    fn fixture_is_licensed_and_totals_are_stable() {
        let data = dataset(include_str!(
            "../../../benchmarks/fixtures/detection-map-handcheck.json"
        ));
        assert!(!data.license.is_empty());
        assert_eq!(data.expected_image_count, Some(data.images.len()));
        let evaluation = evaluate(&data);
        assert_eq!(evaluation.image_count, 6);
        assert_eq!(evaluation.gt_count, 9);
        assert_eq!(evaluation.prediction_count, 12);
        assert!(evaluation.map_by_threshold[0] > 0.5);
        assert!((0.0..=1.0).contains(&evaluation.map_by_threshold[0]));
    }

    #[test]
    fn rejects_invalid_documents() {
        // Missing license.
        assert!(parse_dataset(
            r#"{"classes": ["a"], "images": [{"id": 1, "width": 10, "height": 10, "annotations": [], "predictions": []}]}"#
        )
        .is_err());
        // Class id outside the mapping.
        assert!(parse_dataset(&single_image_payload(
            r#"{"class_id": 5, "bbox": [0, 0, 10, 10]}"#,
            ""
        ))
        .is_err());
        // Box outside the canvas.
        assert!(parse_dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [0, 0, 200, 10]}"#,
            ""
        ))
        .is_err());
        // Inverted box.
        assert!(parse_dataset(&single_image_payload(
            r#"{"class_id": 0, "bbox": [10, 10, 0, 0]}"#,
            ""
        ))
        .is_err());
        // Confidence outside [0, 1].
        assert!(parse_dataset(&single_image_payload(
            "",
            r#"{"class_id": 0, "confidence": 1.5, "bbox": [0, 0, 10, 10]}"#
        ))
        .is_err());
        // Duplicate image ids.
        assert!(parse_dataset(
            r#"{"license": "CC0-1.0", "classes": ["a"], "images": [
                {"id": 1, "width": 10, "height": 10, "annotations": [], "predictions": []},
                {"id": 1, "width": 10, "height": 10, "annotations": [], "predictions": []}]}"#
        )
        .is_err());
        // Declared image count mismatch.
        assert!(parse_dataset(
            r#"{"license": "CC0-1.0", "expected_image_count": 2, "classes": ["a"], "images": [
                {"id": 1, "width": 10, "height": 10, "annotations": [], "predictions": []}]}"#
        )
        .is_err());
    }
}
