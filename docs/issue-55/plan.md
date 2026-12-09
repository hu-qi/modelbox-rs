# Plan: P1-03 图像前后处理鲁棒性

## 现状

- `yolo_post.rs` 已有正常样例回归（同类别抑制、跨类别保留、阈值/上限/错布局），
  但缺少空结果、阈值包含边界、超大候选数、损坏 JSON 的显式覆盖。
- `yolo_infer.rs` 只有 2x1 的对称 Letterbox 与一个反投影样例，缺少非方形、奇数边、
  极宽/极高、奇数 padding、RGB/BGR、裁剪边界、损坏图片、零/超限尺寸。
- `mnist_png.rs` 只覆盖尺寸/颜色错误的 2 个用例，缺少损坏/截断文件与非零断言。

## 依赖与顺序

1. 文档契约（spec）→ 2. yolo_post 异常路径测试 → 3. yolo_infer 几何/损坏测试 →
4. mnist_png 损坏/解码测试 → 5. 自审查与命令验证。

## 变更策略

- 纯新增 `#[cfg(test)]` 用例，不改业务逻辑语义；若测试暴露真实缺陷再最小修复。
- 测试仅断言确定性行为：几何尺寸/padding/通道、返回 `Err`/空 `Vec`，不对插值像素值
  做与 OpenCV 等价的断言。

## 验证

- `cargo check -p modelbox-cli --features onnx --all-targets`（测试代码可编译）。
- `cargo test -p modelbox-cli --bin modelbox`（无 onnx，yolo_post 用例执行）。
- `cargo fmt --all -- --check`。
- onnx 链接测试用例由 CI `cargo test -p modelbox-cli --features onnx` 执行。

## 风险

- 高分辨率 fixture 若尺寸过大将拖慢/占用 CI 内存：限制在 1920x1080 级别并复用几何断言。
- 本地 aarch64 环境 ORT 预编译库链接失败，无法本地执行 onnx 用例；以 `cargo check`
  验证编译，CI x86_64 执行。