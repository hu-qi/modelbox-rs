# Issue #57 — 任务拆解（task）

| # | 任务 | 产出 | 状态 |
|---|------|------|------|
| 1 | 需求确认：读 Issue #57 / `docs/TODO.md` P2-01 / `docs/roadmap.md` v0.2，核对现有 `run_plan` 边界 | 需求理解 | 完成 |
| 2 | 方案与文档：spec / plan / task，锁定接口与生命周期语义 | `docs/issue-57/*.md` | 完成 |
| 3 | 错误类型：新增 `FlowError::Stream` | `src/error.rs` | 完成 |
| 4 | Runtime 打通：`Worker` 增 `source_stream`/`egress`，`dispatch` 终端分支，`send_terminal`，`wire_channels` 抽取，`open_stream`/`stream` | `src/runtime.rs` | 完成 |
| 5 | 流式会话：`FrameId`/`StreamOptions`/`StreamFrame`/`StreamSummary`/`StreamSession`（ingest、next_frame、finish/close/cancel、drain+join） | `src/stream.rs` | 完成 |
| 6 | 导出面：`mod stream` + `pub use` | `src/lib.rs` | 完成 |
| 7 | 测试：持续 ingest 端到端、并发生产/消费、frame ID 关联、ingress 背压、egress 背压、finish/close 生命周期、单元错误传播、容量校验 | `tests/streaming.rs` | 完成 |
| 8 | 自审查（正确性/安全/性能/可维护性/测试）并修复 | 自审查记录 | 完成 |
| 9 | 验证：`cargo fmt --check`、`cargo clippy -- -D warnings`、`cargo test -p modelbox-core` | 验证输出 | 完成 |
| 10 | 文档同步：`docs/TODO.md` P2-01 勾选、`docs/architecture.md` 流式契约、README 边界说明 | 文档 | 完成 |
| 11 | 原子提交 → 推送 `feat/issue-57` → 建 PR（base `main`） | PR | 完成 |
| 12 | Issue 评论告知 + A2A 交办 QA 审查 | 评论 / A2A | 完成 |

## 关键约束（实现时必须守住）

- `run_plan(vec)` 的输出、顺序、背压与取消行为**不得改变**（既有 dataflow 用例是回归基线）。
- ingress/egress 必须有界，且容量可配置、越界被拒绝。
- frame ID 从 1 起单调递增，同一帧在所有终端端口上 ID 相同。
- `finish` 必须边 drain 边 join（防止 egress 满时死锁）；`close` 必须在有限时间内返回。
- 不做「第三方阻塞 FlowUnit 可强制终止」的承诺（P2-02 边界）。
- 每个提交只做一个原子变更；不触碰 Issue 之外的代码。