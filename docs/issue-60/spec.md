# Issue #60 spec — 内存/RSS、分配次数与可复现 profiling（P2-04 内存可观测性）

## 1. 需求来源

- Issue #60 标题：`[P2-04] 内存/RSS、分配次数与可复现 profiling`。
- 依据：`docs/TODO.md` P2-04「内存与可观测性」；#2（峰值 RSS 缺口）。
- 现状（main `f17a157`）：已交付 `run-profile`（FlowUnit 处理用时）、`run-trace`（逐帧处理时间线）、
  `run-transport`（Channel API 用时）、`run-edges`（逐边投递事件）以及 Studio 面板；这些**全部是时间维度**，
  内存与分配次数没有任何测量入口，`docs/TODO.md` P2-04 未勾选。

## 2. 目标（对应 Issue 验收标准）

| 验收标准 | 本 Spec 的落点 |
| --- | --- |
| RSS/分配次数测量命令与可复现报告 | `modelbox run-memory`（进程级 RSS + 分配计数）+ `scripts/profile_memory.py`（多次独立进程采样、确定性断言、结构化报告） |
| profiling 流程文档化，结果可与基线对比 | `docs/memory-profiling.md` + `benchmarks/baselines/…-memory-hello.json` 实测基线 + 脚本 `--baseline` 容差对比与回归判定 |
| 与既有时间/trace 观测不重复、可交叉使用 | 新命令只测量内存/分配，不记录时间戳；文档给出「同一 graph 分别跑 `run-profile`/`run-trace` 与 `run-memory`」的交叉使用方式 |

## 3. 功能需求

### FR-1 `ProcessMemory`（core，始终可用，零常驻开销）

- 新增 `modelbox_core::process_memory()` → `ProcessMemory { rss_kb, peak_rss_kb, source }`。
- Linux：读 `/proc/self/status` 的 `VmRSS`（常驻）与 `VmHWM`（进程生命周期峰值）。
- 其他 Unix（含 macOS）：调用 `ps -o rss= -p <pid>` 取当前 RSS；峰值不可得 → `None`（**不估算、不伪造**）。
- Windows / 读取失败：字段为 `None`，`source` 说明不可用原因。
- 纯 std，无新依赖；解析函数与平台读取分离，可单测。

### FR-2 `run-memory`（CLI，`mem-profile` feature 门控）

- 用法：`modelbox run-memory <graph.json> <TEXT ...>`，接受单帧或多帧文本输入（多帧用于观察输出保留内存增长）。
- 输出：既有 `result`（与 `run`/`run-batch` 语义一致）+ `memory` 结构化块。
- 区间前固定执行 3 次预热（同一 graph/输入），预热不计入计数并在 `warmup_runs` 中报告。
- `memory` 字段：
  - `scope`：测量区间（`Runtime::run_plan` 本体，含 worker/channel 建立与输出捕获；
    不含 graph JSON 读取解析、plan 编译、输入帧构造、预热、结果 JSON 序列化）。
  - `frames` / `warmup_runs`：本次帧数与区间外预热次数。
  - `allocations` / `deallocations` / `reallocations`：分配/释放/重分配**次数**。
  - `allocated_bytes` / `deallocated_bytes`：请求字节数累计。
  - `live_bytes_before` / `live_bytes_after` / `live_bytes_delta`：活动字节量（保留内存）。
  - `peak_live_bytes`：计数器记账的进程生命周期峰值活动字节（≥ 窗口内峰值，语义在文档中写明）。
  - `rss_kb_before` / `rss_kb_after` / `peak_rss_kb`：OS 观测常驻内存；不可得为 `null`。
  - `rss_source` / `platform` / `counters_are_process_wide` / `notes`：解释性元数据。

### FR-3 计数分配器

- CLI 二进制内的 `CountingAllocator` 包装 `System`，用原子计数：alloc/dealloc/realloc 次数与字节，
  维护 `live_bytes` 与 `peak_live_bytes`（`fetch_max`）。
- **必须 `mem-profile` feature 门控**：默认构建不含分配器包装，既有 Release 基准与 `bench-*` 命令的
  计时语义不受插桩影响（沿用 P0-03「instrumentation 有开销且可开关」原则）。
- 分配器回调内只做原子操作，禁止分配/TLS/日志，避免重入。

### FR-4 可复现流程 `scripts/profile_memory.py`

- 每次采样**一个独立进程**（不在一进程内重复跑，避免峰值 RSS 语义被前序迭代污染）。
- 参数：`--binary`、`--graph`、`--text`、`--repeats N`、`--out report.json`、
  `--baseline baseline.json`、`--count-tolerance`、`--rss-tolerance`、`--fail-on-regression`、
  `--assert-reproducible`。
- 报告：`environment`（platform/machine/os/git commit/rustc/profile）、`workload`（graph + sha256 + text）、
  `runs[]`（每次的完整 memory 块）、`aggregate`（min/median/max）、`reproducibility`
  （分配计数是否逐次一致）、`baseline_comparison`（相对基线的 delta 与判定）。
- 纯标准库，无第三方依赖；核心函数（聚合/对比/环境采集）可单测。

### FR-5 基线与 CI

- 归档一份**真实测得**的基线 JSON（本机构建 + 脚本产物，含环境与限制说明）。
- CI 接入片段（`rust` job 三平台 `run-memory` 冒烟 + `studio` job 脚本可复现性冒烟）写入
  `docs/memory-profiling.md` §7；**本轮未提交 workflow 改动**——会话 token 缺 GitHub `workflow` scope，
  推送被平台拒绝，需具备该权限的维护者在合并前追加。
- 脚本单测并入既有 `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`。

## 4. 非功能需求

- 不引入新 crate 依赖（保持 P2-06 依赖审核边界）。
- 失败/错误沿用 `FlowError` + `MODELBOX_ERROR_JSON` 现有通道，不新增错误体系。
- 只做**观测**：不改变 ExecutionPlan、队列容量、取消/错误传播与输出顺序语义。
- 文档必须显式声明测量边界，禁止把分配计数或 RSS 说成「模型内存占用」「稳态内存」或「时间维度归因」。

## 5. 明确不做（范围外）

- 不实现逐节点分配归因（分配器无法安全地在回调内做线程级归属）。
- 不实现输出缓存策略或内存池（P2-04 的独立子项）。
- 不实现 Windows 峰值 RSS（无第三方依赖下不可得）。
- 不接入 Studio 面板（后续任务）。
- 不给出绝对内存目标值或「已优化」结论；本任务只提供测量与可复现对比能力。

## 6. 验收清单

- [ ] `cargo test --workspace --all-targets` 通过；`cargo clippy --workspace --all-targets -- -D warnings` 通过；`cargo fmt --check` 通过。
- [ ] `cargo run -p modelbox-cli --features mem-profile -- run-memory examples/hello.json hi` 输出含 `memory` 全部字段且 `result` 与 `run` 一致。
- [ ] 同一 graph/输入下重复运行，`allocations`/`peak_live_bytes` 等计数逐次一致（脚本 `--assert-reproducible`）。
- [ ] `scripts/profile_memory.py --baseline benchmarks/baselines/…-memory-hello.json` 能给出 delta 与回归判定。
- [ ] `docs/memory-profiling.md` 写明命令、字段语义、平台限制、基线记录流程、与时间/trace 的交叉使用方式。