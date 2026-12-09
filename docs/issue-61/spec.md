# Issue #61 / P2-05 — 版本与兼容边界（需求文档）

## 背景

仓库已经具备原生 `GraphSpec` JSON、可注册的 Rust `FlowUnit` API、以及严格只读的 legacy DOT/TOML 导入子集（见 `docs/legacy-migration.md`），但缺少统一、可机读的版本与兼容声明。`docs/TODO.md` 的 P2-05 仍未勾选。

当前最容易误导用户的一点是：legacy 导入容易被误解为“与原 ModelBox 二进制兼容”。事实是：**当前不具备原 ModelBox C++ ABI / plugin 二进制兼容能力**，本项目是独立实现的 Rust 原型。

## 目标

为以下四条兼容面定义清晰的版本号、稳定级别与迁移路径，并让程序可自省、测试可校验：

1. 原生 Graph JSON Schema
2. 可选 legacy DOT/TOML 只读导入
3. FlowUnit Rust API
4. 未来 C ABI

## 期望

- 文档化每个兼容面的版本号与兼容策略。
- 明确“不支持项”与“未来迁移路径”。
- 明确“当前无 C++ ABI 二进制兼容”，不误导用户。

## 验收标准

- [ ] 版本/兼容边界文档，并存在可机读的 Schema/API 版本字段。
- [ ] 兼容性测试或校验器（自动校验版本声明与边界不变）。
- [ ] 明确当前无 C++ ABI 二进制兼容，文档 + 机读清单 + 测试共同保证不误导。

## 非目标

- 不实现 C ABI 库本身（属 v0.5）。
- 不改变原生 `GraphSpec` 的现有字段或破坏现有示例/测试。
- 不扩大 legacy 导入子集，也不声称 legacy 功能等价。
- 不承诺 1.0 语义化版本稳定，只声明当前原型的边界。

## 兼容面与版本（本次落定）

| 兼容面 | 版本 | 稳定级别 | 二进制 ABI |
| --- | --- | --- | --- |
| 原生 Graph JSON Schema | `0.1` | stable（原型内冻结，破坏性变更需升版本） | 否（交换格式） |
| legacy DOT/TOML 读取 | `0.1` | read_only_subset（fail-closed 子集） | 否 |
| FlowUnit Rust API | `0.1` | experimental（源级兼容扩展） | 否（trait object） |
| 未来 C ABI | 未发布 | planned（v0.5） | 是（规划中） |
| 原 ModelBox C++ plugin ABI | 无 | not_provided | 否 |

## 支持 / 不支持 / 迁移路径

- 支持：本仓库原生 Graph JSON、Rust FlowUnit trait、严格 CPU-text legacy 只读导入子集。
- 不支持：原 ModelBox C++/Python plugin 二进制加载、设备驱动、GPU/NPU、完整 Graphviz 语言、legacy 功能/性能等价。
- 迁移路径：
  - legacy 图 → 只读导入/预检 → 原生 Graph JSON（仅已审核映射的 CPU 文本算子）。
  - 需要 C++/其它语言互操作 → 未来稳定 C ABI（v0.5），而不是复用 Rust trait-object 内存布局。
  - 破坏性 Schema/API 变更 → 提升对应版本号并在 `docs/versioning.md` 记录。

## 交付物

- `crates/modelbox-core/src/compatibility.rs`：版本常量与可序列化兼容清单。
- `modelbox compatibility --json`：机读输出兼容边界。
- `docs/versioning.md`：版本/兼容策略与迁移路径。
- `crates/modelbox-core/tests/compatibility.rs`：兼容性校验器（断言版本、无 C++ ABI、无 C ABI、Schema 形状）。
- `docs/TODO.md` 勾选 P2-05 并链接本声明。