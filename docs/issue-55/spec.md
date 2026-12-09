# Spec: 图像前后处理鲁棒性 fixture 与异常路径覆盖 (P1-03)

## Objective

补齐 YOLOv8 图像前后处理（解码 → Letterbox → NMS → 原图坐标反投影）以及 MNIST PNG 解码的
鲁棒性 fixture，覆盖异常与边界输入，保证类型与内存边界安全，并把此前只写在文档里的隐性契约
（插值差异、坐标取整、COCO80 类别表、Raw YOLOv8 单输出布局、支持格式范围）用可执行测试和
文档显式固定下来。

## Scope

涉及模块：

- `crates/modelbox-cli/src/yolo_infer.rs` — Letterbox 预处理与原图坐标反投影。
- `crates/modelbox-cli/src/yolo_post.rs` — Raw YOLOv8 单输出解码 / 阈值 / NMS / 边界裁剪。
- `crates/modelbox-cli/src/mnist_png.rs` — 28x28 8-bit 灰度 PNG 解码。

不改变模型推理语义、不引入新依赖、不新增模型或图片下载。

## Explicit Contracts (验收要求逐条落点)

1. **像素插值**：Letterbox resize 使用 `image::FilterType::Triangle`，
   是对 OpenCV `INTER_LINEAR` 的近似，**不保证**逐像素相等；测试断言只覆盖确定性几何
   （尺寸、padding、通道顺序），不断言与 OpenCV 一致的插值数值。
2. **原图坐标取整策略**：`project_xyxy` 输出保持 f32 像素坐标，通过 `clamp(0, source_*)`
   裁剪到原图画布，**不做**整数四舍五入/截断；退化框由调用方在 `<=` 比较中丢弃。
3. **Letterbox 奇数 padding**：`pad_left = (SIDE - scaled_width) / 2`、
   `pad_top = (SIDE - scaled_height) / 2`，使用整数向下取整；当差值为奇数时右侧/下侧
   比左侧/上侧多 1 像素（Ultralytics `round(dw-0.1)` 的等价下取整行为）。
4. **COCO80 类别表**：`class_id` 直接索引固定的 COCO80 顺序表（0=person … 79=toothbrush），
   数据源与顺序固化在 `yolo_infer.rs` 常量中。
5. **Raw YOLOv8 单输出布局**：`[1, 4 + num_classes, num_predictions]`，channels-first，
   通道 0..4 为 model-input 像素下的 `cx,cy,w,h`，其余为每类已激活置信度；本仓库固定
   `[1,84,8400]` 80 类导出。不是 YOLOv5 objectness、不是 end-to-end `[1,300,6]`。
6. **RGB/BGR**：`to_rgb8()` 后按 RGB 通道顺序写入 CHW，不做 BGR 交换。
7. **支持格式仅限实际验证范围**：
   - YOLO 图片解码依赖 `image` crate 仅开启 `jpeg` + `png` 特性 → 实际支持 JPEG/PNG。
   - MNIST 仅支持 **28x28、8-bit、非动画 Grayscale PNG**；RGB/RGBA/调色板/16-bit 均拒绝。
   - 不声称支持 GIF/BMP/WebP/TIFF 或任意检测模型输出。

## Required Coverage

| 场景 | 落点 |
|------|------|
| 非方形 / 奇数边长 | yolo_infer 几何测试 |
| 极宽 / 极高图 | yolo_infer 几何测试 |
| 高分辨率 | yolo_infer 高分辨率降采样测试 |
| 无目标 / 空输出 | yolo_post 空检测测试 |
| 阈值边界 | yolo_post 含边界/越界断言 |
| Letterbox 奇数 padding | yolo_infer 奇数 padding 测试 |
| RGB/BGR | yolo_infer 通道顺序测试 |
| 框裁剪 | yolo_post 与 project_xyxy 裁剪测试 |
| 恶意损坏文件 | yolo_infer 损坏图片、yolo_post 损坏 JSON、mnist_png 损坏/截断 PNG |
| 类型/内存边界 | 0/超限尺寸、超量候选、错误布局均返回 Err 不 panic |

## Commands

- 编译检查（含 onnx 测试代码）：`cargo check -p modelbox-cli --features onnx --all-targets`
- 无 onnx 单测（yolo_post）：`cargo test -p modelbox-cli --bin modelbox`
- onnx 单测：`cargo test -p modelbox-cli --features onnx`
- 格式：`cargo fmt --all -- --check`

## Boundaries

- Always: 断言只覆盖确定性行为（不依赖时序/随机）；异常输入必须返回错误而非 panic。
- Ask first: 新增依赖、修改模型下载脚本、改变公开 CLI 输出字段。
- Never: 声称与 OpenCV/Ultralytics 像素级等价、声称 mAP/精度结论、引入未经许可素材。

## Success Criteria

- 上述每个场景至少有一个可执行单元测试，并在 CI `--features onnx` 测试中通过。
- 损坏/超限输入路径均 `is_err()` 或为空结果，测试不触发 panic。
- 文档明确插值差异、取整策略、COCO80、Raw YOLOv8 布局与支持格式边界。