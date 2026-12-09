# Tasks: P1-03 图像前后处理鲁棒性

## Task 1: yolo_post 异常路径覆盖
**Files:** `crates/modelbox-cli/src/yolo_post.rs`
- [x] 空输出（高阈值 / 零面积框 / 全被裁剪 → 空 Vec）。
- [x] 阈值包含边界（等于阈值保留，略低于阈值丢弃）。
- [x] 超量候选（>30000）与候选数 1 的边界。
- [x] 框裁剪到画布、退化框丢弃、单类别布局。
- [x] 损坏 / 错误结构 JSON 解析失败。

## Task 2: yolo_infer Letterbox / 反投影鲁棒性
**Files:** `crates/modelbox-cli/src/yolo_infer.rs`
- [x] 非方形、奇数边长、极宽、极高图。
- [x] 高分辨率降采样保持在 640 画布。
- [x] Letterbox 奇数 padding 向下取整与左右/上下差 1。
- [x] RGB 通道顺序（非 BGR）。
- [x] 零尺寸与超过 8192 尺寸拒绝。
- [x] 原图坐标反投影裁剪（负值/超界/退化）。
- [x] 损坏图片文件返回 Err 不 panic。

## Task 3: mnist_png 损坏文件覆盖
**Files:** `crates/modelbox-cli/src/mnist_png.rs`
- [x] 随机/空/截断 PNG 返回 Err 不 panic。
- [x] 错误尺寸/颜色（含调色板）拒绝。
- [x] 全 0 / 全 255 像素归一化结果断言。

## Task 4: 文档与验证
- [x] `docs/issue-55/spec.md` 明确插值/取整/COCO80/Raw 布局/支持格式。
- [x] 格式检查、编译检查、无 onnx 测试本地执行。