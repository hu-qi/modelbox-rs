# Issue #63 — 任务拆解（task）

| # | 任务 | 产出 | 验收 |
|---|------|------|------|
| 1 | car_detection 上游图 fixture | `examples/legacy_modelbox_car_detection.toml` | 可被 `normalize_legacy` 解析 |
| 2 | 归一化中间表示 | `scripts/legacy_import.py::normalize_legacy` | 节点/边/端口归一化，无静默丢弃 |
| 3 | 显式 unsupported 报告 | `report.unsupported_nodes` | 逐节点 code/detail/node_id |
| 4 | legacy 导出 | `scripts/legacy_import.py::export_legacy` | 支持子集 TOML+DOT |
| 5 | round-trip 无损 | `scripts/legacy_import.py::round_trip` | 深度相等 `lossless: true` |
| 6 | 视频帧流水线演示 | `examples/car_detection_video_pipeline.json` | Rust validate + run-value 3 帧一致 |
| 7 | Studio bridge round-trip | `scripts/studio_bridge.py` `/api/round-trip` | 契约测试 |
| 8 | 测试 | python + rust | 全绿 |
| 9 | 文档 | `docs/legacy-migration.md`、`docs/roadmap.md` | 迁移指南与限制 |
