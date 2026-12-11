//! End-to-end YOLOv8n ONNX image inference (single-output COCO80, 640x640).
//! NOTE: Ultralytics YOLO weights are AGPL-3.0 and downloaded separately;
//! this module does not bundle them or claim commercial licensing rights.

use std::sync::Arc;

use image::{imageops::FilterType, Rgb, RgbImage};
use modelbox_core::{FlowError, GraphSpec, OnnxCpuFlowUnit, Runtime, TensorF32, Value};
use serde_json::json;

use crate::{yolo_post, yolo_trace};

const SIDE: u32 = 640;
const PIXELS: usize = (SIDE as usize) * (SIDE as usize);
const COCO80: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

fn invalid(message: impl std::fmt::Display) -> FlowError {
    FlowError::Execution(format!("YOLO image inference: {message}"))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Letterbox {
    source_width: u32,
    source_height: u32,
    gain: f32,
    pad_left: u32,
    pad_top: u32,
    scaled_width: u32,
    scaled_height: u32,
}

/// 重采样实现选择。
///
/// `Triangle` 是历史默认（`image` crate 的三角滤波）；`OpenCvLinear` 按 OpenCV
/// `INTER_LINEAR` 的**半像素中心**约定实现，用于对齐 Ultralytics 参考管线（P1-01）。
/// 两者在锐利边缘上差异显著（实测输入张量 max abs 0.3255，见
/// `docs/yolov8n-reference-comparison.md`），因此切换默认值必须先重跑同机对照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resampler {
    Triangle,
    OpenCvLinear,
}

/// OpenCV `resize(..., INTER_LINEAR)` 的双线性实现（单通道平面）。
///
/// 映射：`fx = (dx + 0.5) * scale - 0.5`，`sx = floor(fx)`，`ax = fx - sx`，
/// 边界按 OpenCV 的复制行为钳制到 `[0, src-1]`（`sx+1` 同样钳制）。这正是与
/// `image` crate 卷积式重采样的关键差异：后者在缩小时使用覆盖式核，采样格点不同。
fn resize_bilinear_opencv(
    src: &[f32],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; dst_w * dst_h];
    let scale_x = src_w as f64 / dst_w as f64;
    let scale_y = src_h as f64 / dst_h as f64;
    for dy in 0..dst_h {
        let fy = (dy as f64 + 0.5) * scale_y - 0.5;
        let sy0 = fy.floor();
        let ay = (fy - sy0) as f32;
        let sy0 = sy0.max(0.0) as usize;
        let sy0 = sy0.min(src_h - 1);
        let sy1 = (sy0 + 1).min(src_h - 1);
        for dx in 0..dst_w {
            let fx = (dx as f64 + 0.5) * scale_x - 0.5;
            let sx0 = fx.floor();
            let ax = (fx - sx0) as f32;
            let sx0 = sx0.max(0.0) as usize;
            let sx0 = sx0.min(src_w - 1);
            let sx1 = (sx0 + 1).min(src_w - 1);
            let top = src[sy0 * src_w + sx0] * (1.0 - ax) + src[sy0 * src_w + sx1] * ax;
            let bottom = src[sy1 * src_w + sx0] * (1.0 - ax) + src[sy1 * src_w + sx1] * ax;
            out[dy * dst_w + dx] = top * (1.0 - ay) + bottom * ay;
        }
    }
    out
}

fn resize_rgb(rgb: &RgbImage, width: u32, height: u32, resampler: Resampler) -> RgbImage {
    match resampler {
        Resampler::Triangle => image::imageops::resize(rgb, width, height, FilterType::Triangle),
        Resampler::OpenCvLinear => {
            let (src_w, src_h) = (rgb.width() as usize, rgb.height() as usize);
            let (dst_w, dst_h) = (width as usize, height as usize);
            let mut planes: [Vec<f32>; 3] = [
                Vec::with_capacity(src_w * src_h),
                Vec::with_capacity(src_w * src_h),
                Vec::with_capacity(src_w * src_h),
            ];
            for y in 0..src_h {
                for x in 0..src_w {
                    let pixel = rgb.get_pixel(x as u32, y as u32);
                    for channel in 0..3 {
                        planes[channel].push(f32::from(pixel[channel]));
                    }
                }
            }
            let scaled: Vec<Vec<f32>> = planes
                .iter()
                .map(|plane| resize_bilinear_opencv(plane, src_w, src_h, dst_w, dst_h))
                .collect();
            let mut out = RgbImage::new(width, height);
            for y in 0..dst_h {
                for x in 0..dst_w {
                    let index = y * dst_w + x;
                    let pixel = Rgb([
                        scaled[0][index].round().clamp(0.0, 255.0) as u8,
                        scaled[1][index].round().clamp(0.0, 255.0) as u8,
                        scaled[2][index].round().clamp(0.0, 255.0) as u8,
                    ]);
                    out.put_pixel(x as u32, y as u32, pixel);
                }
            }
            out
        }
    }
}

/// 生产入口：默认 `Triangle`（历史行为），可用环境变量 `MODELBOX_LETTERBOX_RESAMPLER` 切到
/// `opencv_linear` 做同机 A/B（P1-01 对齐验证需要真实数据集，切换默认值必须先重跑对照）。
pub(crate) fn letterbox(rgb: &RgbImage) -> modelbox_core::Result<(TensorF32, Letterbox)> {
    letterbox_with(rgb, selected_resampler())
}

pub(crate) fn selected_resampler() -> Resampler {
    match std::env::var("MODELBOX_LETTERBOX_RESAMPLER").as_deref() {
        Ok("opencv_linear") | Ok("opencv") => Resampler::OpenCvLinear,
        _ => Resampler::Triangle,
    }
}

pub(crate) fn letterbox_with(
    rgb: &RgbImage,
    resampler: Resampler,
) -> modelbox_core::Result<(TensorF32, Letterbox)> {
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(invalid("source image dimensions must be 1..=8192"));
    }
    let gain = (SIDE as f32 / w as f32).min(SIDE as f32 / h as f32);
    let scaled_width = ((w as f32 * gain).round() as u32).clamp(1, SIDE);
    let scaled_height = ((h as f32 * gain).round() as u32).clamp(1, SIDE);
    let pad_left = (SIDE - scaled_width) / 2;
    let pad_top = (SIDE - scaled_height) / 2;

    // For an approximate Ultralytics/cv2 INTER_LINEAR preprocessing match,
    // resize and preserve centered 114 RGB padding.
    let resized = resize_rgb(rgb, scaled_width, scaled_height, resampler);
    let mut chw = vec![114.0_f32 / 255.0; 3 * PIXELS];
    for (x, y, pixel) in resized.enumerate_pixels() {
        let offset = (y + pad_top) as usize * SIDE as usize + (x + pad_left) as usize;
        for channel in 0..3 {
            chw[channel * PIXELS + offset] = f32::from(pixel[channel]) / 255.0;
        }
    }
    Ok((
        TensorF32::new(vec![1, 3, SIDE as usize, SIDE as usize], chw)?,
        Letterbox {
            source_width: w,
            source_height: h,
            gain,
            pad_left,
            pad_top,
            scaled_width,
            scaled_height,
        },
    ))
}

pub(crate) fn project_xyxy(coords: [f32; 4], geometry: Letterbox) -> [f32; 4] {
    let x1 = ((coords[0] - geometry.pad_left as f32) / geometry.gain)
        .clamp(0.0, geometry.source_width as f32);
    let y1 = ((coords[1] - geometry.pad_top as f32) / geometry.gain)
        .clamp(0.0, geometry.source_height as f32);
    let x2 = ((coords[2] - geometry.pad_left as f32) / geometry.gain)
        .clamp(0.0, geometry.source_width as f32);
    let y2 = ((coords[3] - geometry.pad_top as f32) / geometry.gain)
        .clamp(0.0, geometry.source_height as f32);
    [x1, y1, x2, y2]
}

pub(crate) fn run(args: Vec<String>) -> modelbox_core::Result<()> {
    let mut args = args;
    let mut trace_dir = None;
    if let Some(position) = args.iter().position(|value| value == "--trace-dir") {
        if position + 1 >= args.len() {
            return Err(invalid("--trace-dir requires a directory argument"));
        }
        trace_dir = Some(args.remove(position + 1));
        args.remove(position);
    }
    if !(2..=4).contains(&args.len()) {
        return Err(invalid(crate::usage()));
    }
    let optional_threshold = |index: usize, default: f32| -> modelbox_core::Result<f32> {
        match args.get(index) {
            Some(s) => s
                .parse()
                .map_err(|_| invalid("invalid confidence / IoU value")),
            None => Ok(default),
        }
    };
    let confidence = optional_threshold(2, 0.25)?;
    let iou = optional_threshold(3, 0.45)?;
    let (model_path, image_path) = (&args[0], &args[1]);
    let raw_image = image::open(image_path).map_err(invalid)?;
    let (tensor, geometry) = letterbox(&raw_image.to_rgb8())?;
    let trace_input = if trace_dir.is_some() {
        Some(tensor.clone())
    } else {
        None
    };

    let mut runtime = Runtime::default();
    runtime
        .registry_mut()
        .register(Arc::new(OnnxCpuFlowUnit::load(model_path)?))?;
    let graph: GraphSpec = serde_json::from_str(crate::ONNX_GRAPH)?;
    let result = runtime.run(&graph, Value::TensorF32(tensor))?;
    let output = match result.outputs.get("result.out").map(Vec::as_slice) {
        Some([Value::TensorF32(output)]) => output,
        _ => return Err(invalid("Graph must emit exactly one f32 output tensor")),
    };
    // Do not guess the layout of arbitrary ONNX object detectors.
    if output.shape() != [1, 84, 8400] {
        return Err(invalid(format!(
            "expected pinned 80-class YOLOv8n output [1,84,8400], got {:?}",
            output.shape()
        )));
    }
    let detections = yolo_post::decode(output, SIDE as usize, SIDE as usize, confidence, iou, 300)?;
    let mut objects = Vec::new();
    let mut traced = Vec::new();
    for detection in detections {
        let box_xyxy = project_xyxy(detection.xyxy, geometry);
        if box_xyxy[2] <= box_xyxy[0] || box_xyxy[3] <= box_xyxy[1] {
            continue;
        }
        objects.push(json!({
            "class_id": detection.class_id,
            "class_name": COCO80[detection.class_id],
            "confidence": detection.confidence,
            "xyxy": box_xyxy,
            "candidate_index": detection.anchor
        }));
        traced.push(json!({
            "class_id": detection.class_id,
            "class_name": COCO80[detection.class_id],
            "confidence": detection.confidence,
            "xyxy_model": detection.xyxy,
            "xyxy": box_xyxy,
            "candidate_index": detection.anchor
        }));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "model": model_path,
            "image": image_path,
            "source_image_width": geometry.source_width,
            "source_image_height": geometry.source_height,
            "model_input_shape": [1,3,640,640],
            "model_output_shape": output.shape(),
            "letterbox": {
                "gain": geometry.gain,
                "left": geometry.pad_left,
                "top": geometry.pad_top,
                "scaled_width": geometry.scaled_width,
                "scaled_height": geometry.scaled_height,
                "padding_rgb": [114,114,114],
                "resize_filter": "triangle_approximation_of_cv2_linear"
            },
            "coordinate_space": "source_image_pixels",
            "class_names": "COCO80",
            "confidence_threshold": confidence,
            "iou_threshold": iou,
            "detection_count": objects.len(),
            "detections": objects,
            "warning": "Trained weights may be AGPL-3.0; verify your model's license. Triangle RGB interpolation differs slightly from OpenCV/Ultralytics. This demo is not a labeled mAP or independent numerical-accuracy evaluation."
        }))?
    );
    if let (Some(dir), Some(input_tensor)) = (trace_dir, trace_input) {
        let metadata = json!({
            "schema_version": 1,
            "kind": "rust-detect-yolov8-trace",
            "model_path": model_path,
            "image_path": image_path,
            "source_image_width": geometry.source_width,
            "source_image_height": geometry.source_height,
            "model_input_shape": input_tensor.shape(),
            "model_output_shape": output.shape(),
            "letterbox": {
                "gain": geometry.gain,
                "left": geometry.pad_left,
                "top": geometry.pad_top,
                "scaled_width": geometry.scaled_width,
                "scaled_height": geometry.scaled_height,
                "padding_rgb": [114,114,114],
                "resize_filter": "triangle_approximation_of_cv2_linear"
            },
            "preprocess": {
                "input_shape": input_tensor.shape(),
                "color_order": "RGB",
                "scale": 1.0 / 255.0,
                "resize": "image::FilterType::Triangle",
                "padding_rgb": [114,114,114]
            },
            "postprocess": {
                "confidence_threshold": confidence,
                "iou_threshold": iou,
                "max_detections": 300,
                "class_aware_nms": true,
                "pre_nms_top_k": 3000
            },
            "input_tensor": {
                "shape": input_tensor.shape(),
                "dtype": "f32_le",
                "count": input_tensor.data().len()
            },
            "raw_output": {
                "shape": output.shape(),
                "dtype": "f32_le",
                "count": output.data().len()
            },
            "detections": traced,
            "detection_count": traced.len()
        });
        yolo_trace::write(&dir, &input_tensor, output, metadata)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage};

    use super::{letterbox, project_xyxy, Letterbox, PIXELS, SIDE};

    #[test]
    fn preprocesses_rgb_channels_with_letterbox_padding() {
        let mut img = RgbImage::new(2, 1);
        img.put_pixel(0, 0, Rgb([255, 0, 20]));
        img.put_pixel(1, 0, Rgb([0, 255, 30]));
        let (tensor, geometry) = letterbox(&img).unwrap();
        assert_eq!(tensor.shape(), &[1, 3, 640, 640]);
        assert_eq!((geometry.pad_left, geometry.pad_top), (0, 160));
        assert_eq!((geometry.scaled_width, geometry.scaled_height), (640, 320));
        assert_eq!(tensor.data()[0], 114.0 / 255.0);
        // The top-left red channel is 1 and green is 0 at first content pixel.
        let origin = 160 * 640;
        assert_eq!(tensor.data()[origin], 1.0);
        assert_eq!(tensor.data()[640 * 640 + origin], 0.0);
    }

    #[test]
    fn reverses_letterbox_and_clips_source_coordinates() {
        let g = Letterbox {
            source_width: 320,
            source_height: 160,
            gain: 2.0,
            pad_left: 0,
            pad_top: 160,
            scaled_width: 640,
            scaled_height: 320,
        };
        assert_eq!(
            project_xyxy([40.0, 180.0, 400.0, 440.0], g),
            [20.0, 10.0, 200.0, 140.0]
        );
        assert_eq!(
            project_xyxy([0.0, 0.0, 640.0, 640.0], g),
            [0.0, 0.0, 320.0, 160.0]
        );
        assert_eq!(
            project_xyxy([-50.0, -50.0, 900.0, 900.0], g),
            [0.0, 0.0, 320.0, 160.0]
        );
    }

    #[test]
    fn letterbox_handles_non_square_odd_and_extreme_aspects() {
        let (_, wide) = letterbox(&RgbImage::new(3, 1)).unwrap();
        assert_eq!((wide.scaled_width, wide.scaled_height), (640, 213));
        assert_eq!((wide.pad_left, wide.pad_top), (0, 213));

        let (_, tall) = letterbox(&RgbImage::new(1, 3)).unwrap();
        assert_eq!((tall.scaled_width, tall.scaled_height), (213, 640));
        assert_eq!((tall.pad_left, tall.pad_top), (213, 0));

        let (_, extreme_wide) = letterbox(&RgbImage::new(1000, 2)).unwrap();
        assert_eq!(
            (extreme_wide.scaled_width, extreme_wide.scaled_height),
            (640, 1)
        );
        assert_eq!((extreme_wide.pad_left, extreme_wide.pad_top), (0, 319));

        let (_, extreme_tall) = letterbox(&RgbImage::new(2, 1000)).unwrap();
        assert_eq!(
            (extreme_tall.scaled_width, extreme_tall.scaled_height),
            (1, 640)
        );
        assert_eq!((extreme_tall.pad_left, extreme_tall.pad_top), (319, 0));
    }

    #[test]
    fn letterbox_odd_padding_floors_left_and_top() {
        // 640 - 213 = 427 is odd: left/top use floor(427/2)=213, so the
        // right/bottom padding is one pixel larger, matching round(dw-0.1).
        let (tensor, geometry) = letterbox(&RgbImage::new(1, 3)).unwrap();
        assert_eq!(geometry.pad_left, 213);
        assert_eq!(geometry.pad_top, 0);
        let padding = 114.0 / 255.0;
        assert_eq!(tensor.data()[213 * 640 + 212], padding);
        assert_eq!(tensor.data()[213 * 640 + 213], 0.0);
    }

    #[test]
    fn letterbox_preserves_rgb_channel_order() {
        let mut img = RgbImage::new(1, 1);
        img.put_pixel(0, 0, Rgb([200, 10, 30]));
        let (tensor, geometry) = letterbox(&img).unwrap();
        assert_eq!((geometry.pad_left, geometry.pad_top), (0, 0));
        assert_eq!(tensor.data()[0], 200.0 / 255.0);
        assert_eq!(tensor.data()[PIXELS], 10.0 / 255.0);
        assert_eq!(tensor.data()[2 * PIXELS], 30.0 / 255.0);
    }

    #[test]
    fn letterbox_downscales_high_resolution_into_canvas() {
        let (tensor, geometry) = letterbox(&RgbImage::new(1920, 1080)).unwrap();
        assert_eq!(tensor.shape(), &[1, 3, 640, 640]);
        assert_eq!((geometry.scaled_width, geometry.scaled_height), (640, 360));
        assert_eq!(geometry.pad_left, 0);
        assert_eq!(geometry.pad_top, 140);
        assert!(geometry.scaled_width <= SIDE && geometry.scaled_height <= SIDE);
    }

    #[test]
    fn letterbox_rejects_zero_and_oversized_dimensions() {
        assert!(letterbox(&RgbImage::new(0, 8)).is_err());
        assert!(letterbox(&RgbImage::new(8, 0)).is_err());
        assert!(letterbox(&RgbImage::new(8193, 1)).is_err());
        assert!(letterbox(&RgbImage::new(1, 8193)).is_err());
    }

    #[test]
    fn run_rejects_corrupt_image_files_without_panicking() {
        let path =
            std::env::temp_dir().join(format!("modelbox-corrupt-image-{}.jpg", std::process::id()));
        std::fs::write(&path, b"not an image at all").unwrap();
        let result = super::run(vec![
            "missing.onnx".to_owned(),
            path.to_string_lossy().into_owned(),
        ]);
        std::fs::remove_file(&path).ok();
        assert!(result.is_err());
    }
    // ---- Issue #53 (P1-03)：前后处理鲁棒性补充用例 ----
    // 既有用例已覆盖：非方形 / 奇数边长 / 极端长宽比 / 通道与 padding / 坐标裁剪 / 阈值边界 /
    // 空输出 / IoU 边界 / 退化框。这里补三类此前缺失的异常路径。

    // ---- P1-01：OpenCV INTER_LINEAR 半像素约定的实现与自检 ----
    // 这些用例用手算值固定映射公式；真实图像上的对照（与 Python/OpenCV 参考管线）
    // 需要数据集，见 docs/yolov8n-reference-comparison.md 的同机报告。

    #[test]
    fn opencv_linear_uses_half_pixel_centre_convention() {
        // 源宽 3 → 目标宽 2：scale = 1.5
        //   dx=0 → fx = 0.5*1.5-0.5 = 0.25 → 0.75*0 + 0.25*10 = 2.5
        //   dx=1 → fx = 1.5*1.5-0.5 = 1.75 → 0.25*10 + 0.75*20 = 17.5
        let src = [0.0_f32, 10.0, 20.0];
        let out = super::resize_bilinear_opencv(&src, 3, 1, 2, 1);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 2.5).abs() < 1e-6, "dx=0 got {}", out[0]);
        assert!((out[1] - 17.5).abs() < 1e-6, "dx=1 got {}", out[1]);
    }

    #[test]
    fn opencv_linear_keeps_identity_and_clamps_edges() {
        // 同尺寸 → 恒等（映射退化为 fx = dx）
        let src: Vec<f32> = (0..4).map(|i| i as f32).collect();
        let out = super::resize_bilinear_opencv(&src, 2, 2, 2, 2);
        assert_eq!(out, src);
        // 放大时边缘必须钳制（不越界、不 panic）
        let out = super::resize_bilinear_opencv(&[7.0_f32], 1, 1, 4, 4);
        assert_eq!(out, vec![7.0_f32; 16]);
    }

    #[test]
    fn opencv_linear_differs_from_triangle_on_step_edge() {
        // 半像素约定 vs 覆盖式卷积：在阶跃边缘上两者必然不同，这正是 P1-01 的差异来源。
        let mut img = RgbImage::new(4, 1);
        img.put_pixel(0, 0, Rgb([0, 0, 0]));
        img.put_pixel(1, 0, Rgb([0, 0, 0]));
        img.put_pixel(2, 0, Rgb([255, 255, 255]));
        img.put_pixel(3, 0, Rgb([255, 255, 255]));
        let triangle = super::resize_rgb(&img, 2, 1, super::Resampler::Triangle);
        let opencv = super::resize_rgb(&img, 2, 1, super::Resampler::OpenCvLinear);
        assert_ne!(
            (triangle.get_pixel(0, 0)[0], triangle.get_pixel(1, 0)[0]),
            (opencv.get_pixel(0, 0)[0], opencv.get_pixel(1, 0)[0]),
            "two resamplers must not agree on a step edge"
        );
        // 半像素约定：4 → 2 时 fx = 0.5 与 2.5，即纯取样（不混合）
        assert_eq!(opencv.get_pixel(0, 0)[0], 0);
        assert_eq!(opencv.get_pixel(1, 0)[0], 255);
        // 同一输入下 `image` crate 的三角滤波给出 (36, 219)：缩小时它按覆盖面积加权，
        // 而 OpenCV 的半像素双线性只取最近两点，这就是 P1-01 输入差 0.3255 的来源。
        assert_eq!(
            (triangle.get_pixel(0, 0)[0], triangle.get_pixel(1, 0)[0]),
            (36, 219)
        );
    }

    #[test]
    fn letterbox_with_opencv_resampler_matches_geometry_of_default() {
        // 两种重采样必须给出**相同的几何**（gain/pad/scaled），只有像素值不同。
        let mut img = RgbImage::new(3, 2);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            *pixel = Rgb([(x * 40) as u8, (y * 80) as u8, 128]);
        }
        let (a, ga) = super::letterbox_with(&img, super::Resampler::Triangle).unwrap();
        let (b, gb) = super::letterbox_with(&img, super::Resampler::OpenCvLinear).unwrap();
        assert_eq!(a.shape(), b.shape());
        assert_eq!(ga.gain, gb.gain);
        assert_eq!((ga.pad_left, ga.pad_top), (gb.pad_left, gb.pad_top));
        assert_eq!(
            (ga.scaled_width, ga.scaled_height),
            (gb.scaled_width, gb.scaled_height)
        );
        // 内容像素不应完全相同（否则说明重采样没生效）
        assert_ne!(a.data(), b.data());
    }

    #[test]
    fn letterbox_accepts_max_supported_side_and_rejects_beyond() {
        // 8192 是维度上限：刚好接受。
        let edge = RgbImage::new(8192, 1);
        let (tensor, geometry) = letterbox(&edge).expect("8192 wide must be accepted");
        assert_eq!(tensor.shape(), &[1, 3, SIDE as usize, SIDE as usize]);
        assert_eq!(geometry.scaled_width, SIDE);
        assert_eq!(
            geometry.scaled_height, 1,
            "1px tall source keeps at least one row"
        );

        // 超过上限必须报错而不是 panic 或静默截断。
        let oversize = RgbImage::new(8193, 1);
        let error = letterbox(&oversize).expect_err("8193 wide must be rejected");
        assert!(
            error.to_string().contains("1..=8192"),
            "unexpected error text: {error}"
        );

        // 零尺寸同样拒绝（RgbImage::new(0,0) 是合法构造，但语义上不能 letterbox）。
        let empty = RgbImage::new(0, 0);
        assert!(
            letterbox(&empty).is_err(),
            "zero-sized image must be rejected"
        );
    }

    #[test]
    fn corrupted_image_file_is_rejected_without_panicking() {
        // 用真实文件走 `image::open` 的错误路径：只有 PNG/JPEG 被编译进来，
        // 损坏内容必须返回 Err（调用方 `yolo_infer::run` 会把它转成可读错误）。
        let mut path = std::env::temp_dir();
        path.push(format!("modelbox-corrupt-{}.png", std::process::id()));
        // 合法 PNG 魔数 + 垃圾数据：能识别格式但解码失败。
        std::fs::write(
            &path,
            [
                0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xde, 0xad, 0xbe, 0xef,
            ],
        )
        .expect("write fixture");
        let decoded = image::open(&path);
        let _ = std::fs::remove_file(&path);
        assert!(decoded.is_err(), "corrupted PNG must not decode");
    }

    #[test]
    fn grayscale_input_is_converted_to_rgb_channels() {
        // 口径：流水线只吃 RGB。灰色图经 `to_rgb8()` 转换后三通道相等，
        // 不会被当成 BGR 或单通道张量静默处理。
        let gray = image::GrayImage::from_pixel(2, 2, image::Luma([128]));
        let rgb = image::DynamicImage::ImageLuma8(gray).to_rgb8();
        let (tensor, _) = letterbox(&rgb).expect("grayscale must convert");
        let plane = PIXELS;
        let mut checked = 0usize;
        for index in 0..plane {
            let r = tensor.data()[index];
            let g = tensor.data()[plane + index];
            let b = tensor.data()[2 * plane + index];
            if r == 114.0 / 255.0 && g == r && b == r {
                continue; // padding
            }
            assert!((r - g).abs() < f32::EPSILON && (g - b).abs() < f32::EPSILON);
            checked += 1;
        }
        assert!(checked > 0, "expected at least one converted pixel");
    }
}
