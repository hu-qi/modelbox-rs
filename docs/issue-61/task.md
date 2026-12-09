# Issue #61 / P2-05 — 任务拆解

- [x] 读取 Issue 正文、TODO P2-05、现有 GraphSpec / FlowUnit / legacy 导入契约
- [x] 撰写 `docs/issue-61/spec.md` 与 `docs/issue-61/plan.md`
- [x] 新增 `crates/modelbox-core/src/compatibility.rs`（版本常量 + 兼容清单）
- [x] `lib.rs` 导出兼容 API
- [x] CLI 新增 `compatibility --json`
- [x] 新增 `docs/versioning.md`
- [x] 新增 `crates/modelbox-core/tests/compatibility.rs` 兼容性校验器
- [ ] CI 增加 compatibility smoke（未完成/受阻塞：bot token 缺 workflow scope，本 PR 未修改 `.github/workflows/ci.yml`；CI 目前仅在 `cargo test` 中执行 `tests/compatibility.rs`）
- [x] `cargo fmt` / `cargo clippy` / `cargo test` 全绿
- [ ] 提交、推送、建 PR、Issue 评论、A2A 通知 QA

## 关键约束

- 不改 `GraphSpec {name, queue_capacity, nodes, edges}` 现有字段。
- 不声称 C++/plugin ABI 兼容；`cpp_abi_binary_compatible = false`。
- C ABI 仅规划（v0.5），当前 `c_abi_version = None`。
- 不扩大 legacy 只读导入子集。