# Issue #61 / P2-05 — 版本与兼容边界（实现方案）

## 结论

以“机读兼容清单 + 人类文档 + 兼容性测试”三件套定义边界，不改变现有 `GraphSpec` 字段与示例，避免破坏既有测试。版本号通过 Rust 常量与 `compatibility_manifest()` 暴露，CLI 增加 `compatibility --json`，测试校验版本声明与“无 C++ ABI / 无 C ABI”事实。

## 方案

### 1. 核心模块 `crates/modelbox-core/src/compatibility.rs`

- 版本常量：
  - `GRAPH_JSON_SCHEMA_VERSION = "0.1"`
  - `FLOWUNIT_RUST_API_VERSION = "0.1"`
  - `LEGACY_DOT_TOML_READ_API_VERSION = "0.1"`
  - `C_ABI_VERSION: Option<&str> = None`（v0.5 规划）
- 枚举 `CompatibilityStatus`：`Stable` / `Experimental` / `ReadOnlySubset` / `Planned` / `NotProvided`。
- 结构：
  - `CompatibilityBoundary { surface, version, status, binary_abi, notes }`
  - `CompatibilityManifest { core_version, graph_json_schema_version, flowunit_rust_api_version, legacy_dot_toml_read_api_version, c_abi_version, cpp_abi_binary_compatible, boundaries }`
- `compatibility_manifest()` 返回静态边界清单。

### 2. 导出

`lib.rs` 增加 `mod compatibility;` 与 `pub use compatibility::{...}`。

### 3. CLI `modelbox compatibility --json`

在 `main.rs` 增加命令分支，输出 `compatibility_manifest()` 的 pretty JSON；更新 `usage()`。

### 4. 文档 `docs/versioning.md`

记录四条兼容面的版本、稳定级别、二进制 ABI 状态、迁移路径、变更策略、验证方式。

### 5. 测试 `crates/modelbox-core/tests/compatibility.rs`

- `manifest_reports_current_versions`：版本常量正确。
- `manifest_denies_cpp_abi_binary_compat`：`cpp_abi_binary_compatible == false`，对应边界 `NotProvided` 且 `binary_abi == true`。
- `manifest_has_no_shipped_c_abi`：`c_abi_version == None`，C ABI 边界 `Planned`。
- `manifest_surfaces_are_unique_and_documented`：surface 唯一、notes 非空。
- `native_graph_schema_shape_matches_manifest`：`GraphSpec` 序列化后的真实键集与 Graph Schema 版本声明一致。
- `native_graph_schema_round_trips_through_graph_spec`：`examples/hello.json` 经 `from_value` 反序列化为 `GraphSpec` 后仍保持同一形状。
- `manifest_serializes_to_stable_structure`：JSON 序列化后关键字段存在且类型正确。

### 6. CI

rust job 增加 `modelbox compatibility --json` smoke，并用 Python 断言关键字段与“无 C++ ABI”。

> 状态：受阻塞，未落地。bot token 缺 workflow scope，本 PR 未修改 `.github/workflows/ci.yml`；CI 目前仅在 `cargo test` 步骤中执行 `tests/compatibility.rs`，CLI smoke 待维护者补充。

## 风险与回退

- 不改 `GraphSpec` 字段 → 无 fixture 迁移风险。
- 新增只读命令与模块 → 对现有 runtime 零行为影响。
- 若 CLI 契约字段不符，按 runbook 降级：先删附加字段，保留 title/head/base。

## 验收映射

| 验收标准 | 交付物 |
| --- | --- |
| 版本/兼容边界文档与 Schema 版本字段 | `docs/versioning.md` + `compatibility.rs` 常量 |
| 兼容性测试或校验器 | `tests/compatibility.rs` + CI smoke |
| 明确无 C++ ABI 二进制兼容 | manifest 字段 + 文档 + 测试断言 |