# Issue #102 — 任务拆解

| # | 任务 | 产出 | 验证 |
| --- | --- | --- | --- |
| 1 | 测试契约先行（RED） | `crates/modelbox-core/tests/otel_mapping.rs`、`crates/modelbox-cli/tests/otel_cli_contrast.rs` | `cargo test --workspace --features otel` 因缺少 `modelbox_core::otel` 失败 |
| 2 | core 映射（GREEN） | `crates/modelbox-core/src/otel.rs` + `lib.rs` 挂载 + core `Cargo.toml` feature | 单测断言 span 名称/属性/父子/时序 |
| 3 | 导出隔离（GREEN） | `SpanExporter`/`MemorySpanSink`/`OtlpSpanSink` | 不可达 endpoint 返回 `Err` 被计数，不 panic |
| 4 | CLI 接入 | `crates/modelbox-cli/src/otel_bridge.rs`、`main.rs`、cli `Cargo.toml` feature | 对照测试：stdout 不变、退出码 0、stderr 告警 |
| 5 | 文档 | `docs/otel-mapping.md`、`docs/runtime-telemetry.md` 指针、`docs/issue-102/*` | 评审对照 |
| 6 | 默认零依赖断言 + CI | `scripts/verify_otel_isolation.py`、`.github/workflows/ci.yml` 新 job | 默认 `cargo tree` 无 `opentelemetry*`；带 feature 有 |
| 7 | 全量回归 | — | `cargo test --workspace`、`cargo test --workspace --features otel`、`cargo clippy -- -D warnings`、`cargo fmt --check` |

顺序约束：1 → 2 → 3 → 4 → 5/6 可并行 → 7。禁止先实现后补测。