# 发布清单（Release checklist）

首个版本：`v0.1.0`（2026-12-11）。本文记录**发布前必须逐项确认**的内容，以及发布时
**明确不做**的承诺——目的是让「发布」有可核对的边界，而不是打了 tag 就算完成。

## 1. 版本与 tag

| 项 | 规则 |
|---|---|
| 版本号 | workspace 内所有 crate 与 tag 一致（`v0.1.0` ↔ `crates/*/Cargo.toml` 的 `version`） |
| tag | annotated tag，指向 **main 上 CI 全绿的提交** |
| CHANGELOG | `CHANGELOG.md` 有对应条目，且「已知边界」段落与实际一致 |
| 语义化 | `0.x` 阶段 minor 可含破坏性变更，但必须写进 CHANGELOG 的「变更」段 |

## 2. 发布前门禁（全部必须为绿）

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p modelbox-core --features onnx --all-targets -- -D warnings
cargo test --workspace --features onnx
python3 -m unittest discover -s scripts/tests -p 'test_*.py'
cd studio && npm test && npm run test:e2e
```

CI 侧对应 5 个 job：Ubuntu / macOS / Windows 核心 job、ONNX CPU（Linux + 原生 Apple Silicon）、
Studio web build + local bridge tests。

## 3. 许可证与资产审计

```bash
python3 scripts/verify_licensing.py
```

- 仓库代码：Apache-2.0（`LICENSE`）。
- **不随发布产物分发**：YOLOv8n 权重（AGPL-3.0）、`bus.jpg`、MNIST IDX、GPL-2.0 的
  `mnist-test-10.csv`（入仓但 copyleft，不进入产物）。
- 依据：[docs/licensing.md](licensing.md) 与 `third_party/asset-manifest.json`。

## 4. 产物矩阵

| 产物 | 是否发布 | 说明 |
|---|---|---|
| 源码（GitHub tag + source archive） | 是 | Apache-2.0 |
| `modelbox` CLI 二进制 | **否**（v0.1.0） | 未做跨平台构建矩阵与签名；需要者用 `cargo install --path crates/modelbox-cli` |
| crates.io 发布（`modelbox-core`/`-cli`/`-ffi`） | **否**（v0.1.0） | 需先确定 crate 命名与 API 稳定性承诺 |
| Python SDK（`packages/modelbox-py`） | 否 | 随仓库提供，未发布到索引 |
| 模型权重 / 示例图片 | 否 | 许可限制，见第 3 节 |

## 5. 兼容性承诺（v0.1.0 级别）

| 面 | 承诺 |
|---|---|
| `GraphSpec` JSON（`name`/`queue_capacity`/`nodes`/`edges`） | 0.x 内保持字段语义；新增字段必须可选 |
| 张量 JSON 封皮 | `v` 版本化；缺省字段按当前版本处理，显式非法值报错 |
| CLI 子命令名与必填参数 | 0.x 内尽量稳定；破坏性变更写进 CHANGELOG |
| Rust crate API | **不承诺** SemVer 稳定；0.x 允许破坏性变更 |
| C ABI / Python SDK | 0.x 内可能调整；调用方需锁定版本 |

## 6. 发布后核对

1. `gh release view v0.1.0` 的 release notes 与 `CHANGELOG.md` 一致；
2. tag 指向的提交在 CI 上全绿（`gh run list --branch main`）；
3. 归档的基线文件（`benchmarks/baselines/`）里的 `git_commit` 与发布提交的对应关系仍可查；
4. 若发现发布内容与许可审计冲突，**撤回 release 优先于**修改文档掩盖。
