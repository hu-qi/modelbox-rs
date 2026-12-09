# Issue #60 task breakdown

任务按依赖顺序排列；每项完成后勾选，验收命令写在行内。范围严格限定在 Issue #60。

## T1 文档与方案（feature 必做）

- [x] T1.1 `docs/issue-60/spec.md`：需求、验收映射、功能/非功能需求、范围外声明。
- [x] T1.2 `docs/issue-60/plan.md`：模块划分、设计决策（feature 门控、独立进程采样、平台降级）、测试策略、提交切分、风险。
- [x] T1.3 `docs/issue-60/task.md`：本清单。
- [x] T1.4 Issue 评论告知方案（`[Coding Agent]`）。

验证：`docs/issue-60/` 三文件存在且与实现一致。

## T2 core：OS 内存读数（FR-1）

- [x] T2.1 `crates/modelbox-core/src/memstat.rs`：`ProcessMemory { rss_kb, peak_rss_kb, source }`。
- [x] T2.2 Linux：解析 `/proc/self/status` 的 `VmRSS` / `VmHWM`（`parse_proc_status` 纯函数）。
- [x] T2.3 其他 Unix：`ps -o rss= -p <pid>` 取当前 RSS，峰值 `None`；Windows/失败：`None` + 说明 source。
- [x] T2.4 `lib.rs` 导出；模块内单测覆盖正常/缺字段/异常行。
- [x] T2.5 core 集成测试断言 Linux 下 `process_memory()` 可用且 `peak >= rss`。

验证：`cargo test -p modelbox-core`。

## T3 CLI：计数分配器与 `run-memory`（FR-2、FR-3）

- [x] T3.1 `crates/modelbox-cli/Cargo.toml` 新增 `mem-profile` feature（默认关闭）。
- [x] T3.2 `memory_profile.rs`：`CountingAllocator`（alloc/alloc_zeroed/dealloc/realloc 全转发 + 原子计数 + `peak_live_bytes`）。
- [x] T3.3 `AllocCounters` 快照与 `delta`（饱和算术，纯函数可测）。
- [x] T3.4 `run-memory` 命令：compile → 快照 → `run_plan` → 快照 → 输出 `{result, memory}`；参数/usage 校验。
- [x] T3.5 `main.rs` 接线（feature 门控）+ usage 行；`result` 与 `run` 语义一致。
- [x] T3.6 单测：delta 算术、`memory_json` 字段与不变式、RSS 不可得的 `null` 形态。

验证：`cargo run -p modelbox-cli --features mem-profile -- run-memory examples/hello.json hi`。

## T4 脚本与基线（FR-4、FR-5）

- [x] T4.1 `scripts/profile_memory.py`：独立进程重复采样、环境采集（platform/machine/os/git/rustc/profile）、
      workload sha256、aggregate、reproducibility、baseline comparison、退出码策略。
- [x] T4.2 `scripts/tests/test_memory_profile.py`：聚合/对比/容差/回归判定单测（纯函数）。
- [x] T4.3 本机实测并归档 `benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json`。
- [x] T4.4 用 `--baseline` 对本机新采样做一次真实对比，记录结果。

验证：`python3 -m unittest discover -s scripts/tests -p 'test_*.py'`；
`python3 scripts/profile_memory.py --binary target/debug/modelbox --graph examples/hello.json --text studio-memory --repeats 3 --assert-reproducible --out /tmp/report.json`。

## T5 CI 与文档（FR-5）

- [x] T5.1 `rust` job `run-memory` 三平台冒烟片段已在 `docs/memory-profiling.md` §7 给出（**未提交**：
  本轮 token 缺 GitHub `workflow` scope，推送 workflow 改动被拒）。
- [x] T5.2 `studio` job 脚本可复现性冒烟片段同样见 §7（未提交，原因同上）；本机已按该参数实际执行通过。
- [x] T5.3 `docs/memory-profiling.md`：命令、字段语义、平台限制、基线记录/对比流程、与时间/trace 的交叉使用、与既有观测的分工表。
- [x] T5.4 `docs/TODO.md` P2-04 证据更新（保留未勾选项：输出缓存、错误上下文子项）。
- [x] T5.5 `benchmarks/README.md`：内存 profile 入口与基线约定。

验证：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace --all-targets`。

## T6 交付（本提交之后执行）

- 五轴自审查：通过（正确性/安全/性能/可维护性/测试，结论见 PR 描述与 plan.md §4）。
- 原子提交并推送 `feat/issue-60`；创建 PR（base `main`、关联 Issue #60、`auto_close_issues` + `prune_source_branch`）；
  Issue 评论告知；A2A 通知 QA（先查 pipeline 防重复）。
- 交付动作的实际结果以 Issue 评论、PR 与 A2A 记录为准，不回填本文档状态。

## 验收总表

| Issue 验收标准 | 对应任务 |
| --- | --- |
| RSS/分配次数测量命令与可复现报告 | T2、T3、T4 |
| profiling 流程文档化、可与基线对比 | T4、T5 |
| 与既有时间/trace 不重复、可交叉使用 | T3 独立命令、T5.3 分工表 |