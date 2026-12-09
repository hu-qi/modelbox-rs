# Issue #63 — 方案设计（plan）

## 1. 归一化中间表示（NIR）

在 `scripts/legacy_import.py` 增加：

- `normalize_legacy(text, filename) -> (manifest, report)`
  - 解析 DOT-in-TOML 的 graph 名、节点、边。
  - 每个节点归一化为：
    `{id, type, legacy_unit, unit(可映射时), device, attrs, status}`
  - 每条边归一化为 `{from, to, from_port, to_port}`（端口显式化）。
  - 未映射 FlowUnit 不抛错，写入 `report.unsupported_nodes`。
- `report` 字段：
  `migration_status`、`node_count`、`edge_count`、`mapped_nodes`、
  `unsupported_nodes`（code/detail/node_id）、`device_types`、
  `requires_runtime_validation`、`notes`。

## 2. 导出 / 再导入无损闭环

- `export_legacy(graph) -> str`：把原生 GraphSpec（支持子集）渲染为
  TOML + `graphconf` DOT，保留节点 id、unit、config（如 `prefix`）与边端口。
- `round_trip(text, filename) -> (graph, report)`：
  导入 → 导出 → 再导入 → 对 `name/queue_capacity/nodes/edges` 做深度比较，
  返回 `lossless: true/false` 与差异明细。

## 3. 视频帧流水线演示

- `examples/car_detection_video_pipeline.json`：
  `frames(buffer.input)` → `passthrough(buffer.identity)` →
  `sink(buffer.output)`，`queue_capacity: 2`。
- 用带 `type=cpu_buffer` 的 typed JSON（3 帧）调用
  `modelbox-cli run-value`，验证输出帧数与字节/元数据一致。
- 明确标注：代理帧流水线，不含解码与模型推理。

## 4. Studio bridge

- 新增 `POST /api/round-trip`：接收原生 graph，执行 legacy 导出→再导入，
  返回 `lossless` 与差异，供 Studio 展示"导出并再导入"结果。
- 保持既有端点与 192 KiB / Origin / Content-Type 防护不变。

## 5. 测试

- `scripts/tests/test_legacy_import.py`：
  car_detection 报告、支持子集 round-trip 无损、未知 unit 显式报告。
- `scripts/tests/test_studio_bridge.py`：round-trip 端点契约。
- `crates/modelbox-core/tests/cpu_buffer_graph.rs`：帧流水线图执行。
- `cargo test --workspace --all-targets`、`python3 -m unittest discover
  -s scripts/tests -p 'test_*.py'`、`cd studio && npm test`。
