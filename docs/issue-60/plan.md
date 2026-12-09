# Issue #60 plan — 设计与实现方案

## 1. 架构位置

```
crates/modelbox-core/src/memstat.rs      新增：OS 级内存读数（RSS / 峰值 RSS），纯 std
crates/modelbox-core/src/lib.rs          导出 process_memory / ProcessMemory
crates/modelbox-core/tests/…             通过 core 单测覆盖解析与平台读取
crates/modelbox-cli/src/memory_profile.rs 新增：CountingAllocator + run-memory 命令 + 单测
crates/modelbox-cli/src/main.rs          接线 run-memory / usage
crates/modelbox-cli/Cargo.toml           新增 feature mem-profile（默认关闭）
scripts/profile_memory.py                新增：多次独立进程采样 + 报告 + 基线对比
scripts/tests/test_memory_profile.py     新增：聚合/对比/环境采集单测
benchmarks/baselines/…-memory-hello.json 新增：实测基线（脚本产物）
docs/memory-profiling.md                 新增：流程与语义边界文档
.github/workflows/ci.yml                 rust job + studio job 各加一步冒烟
docs/TODO.md / benchmarks/README.md      更新证据与入口
```

## 2. 关键设计决策

### 2.1 为什么内存测量不进 `run-profile`

`run-profile`/`run-trace`/`run-transport`/`run-edges` 都是**时间维度**且都依赖 `Instant` 插桩；
内存与分配是正交维度，混入会破坏既有命令的输出契约与「互斥/可加」语义。因此新增独立命令
`run-memory`，输出独立 `memory` 块，只与既有命令**交叉使用**（同 graph、同输入、分别运行）。

### 2.2 为什么用「计数型全局分配器」

分配次数无法由 `Runtime` 内部获知（分配发生在 `Vec`/`String`/`BTreeMap`/channel 内部）。
进程内唯一能可靠统计的位置是全局分配器。实现为 `System` 的包装：

- `alloc`/`alloc_zeroed`：成功时 `allocations += 1`、`allocated_bytes += size`、`live_bytes += size`
  并 `peak_live_bytes = max(peak_live_bytes, live_bytes)`。
- `dealloc`：`deallocations += 1`、`deallocated_bytes += size`、`live_bytes -= size`。
- `realloc`：`reallocations += 1`，按 `new_size - old_size` 调整字节与活动量（成功才调整）。
- 回调内只有 `AtomicU64` 操作，无分配、无锁、无 TLS，杜绝重入。

**feature 门控（`mem-profile`，默认关闭）**：全局分配器是静态选择，若常开，既有
Release 基准（`bench-*`、`bench-compare-yolov8` 等）会带上原子计数开销，违背仓库「保留无插桩基准」
的既有约定。默认构建保持原样，只有显式 `--features mem-profile` 的构建才启用计数与命令。

### 2.3 为什么用「每轮独立进程」而不是进程内迭代

峰值 RSS 是进程生命周期量，进程内多次迭代会把前一轮的峰值混入下一轮，失去可归因性。
脚本 `profile_memory.py` 每次 `subprocess` 启动一个新进程，逐次采样后聚合，
并对**确定性字段**（分配计数、累计字节、峰值活动字节）做逐次一致性断言。

### 2.4 峰值 RSS 的平台边界

- Linux：`/proc/self/status` 的 `VmHWM` 即真实峰值，`VmRSS` 即当前常驻。
- macOS 及其他 Unix：只能用 `ps -o rss=` 取当前常驻；峰值**返回 `null`**，不估算。
- Windows：两者均为 `null`，`rss_source` 说明不可用。

这是刻意的诚实降级：Issue 要求「峰值 RSS 测量入口」，Linux（CI 与开发机）提供真实峰值，
其他平台明确标注不可得，而不是用采样近似冒称峰值。

### 2.5 测量区间

`run-memory` 先 `compile` 再在 `run_plan` 前后取快照，因此 `memory.scope` 精确为
**图执行本身**（worker/channel 建立、worker 线程、帧处理、输出捕获），
排除 graph JSON 读取/解析、plan 编译、输入帧构造、结果 JSON 序列化，并在区间前做 3 次同图预热
以退休 std 线程/TLS 的进程级懒初始化（否则新建进程的第一次窗口会多出一次性分配）。这样：
- 同一 graph 的分配计数在不同机器/重复运行之间稳定（确定性）；
- 不会把 CLI 启动、serde 反序列化抖动、输入准备计入「运行时内存」。

### 2.6 基线对比判定

| 字段 | 默认容差 | 理由 |
| --- | --- | --- |
| 分配/释放/重分配次数、累计字节、峰值活动字节 | 2%（`--count-tolerance`） | 同机同构建应逐次一致；留极小余量吸收 rustc/标准库版本差异 |
| 峰值 RSS | 30%（`--rss-tolerance`） | 受环境、页大小、allocator 行为影响，仅作趋势 |

只有「当前中位值 > 基线中位值 × (1+容差)」记为 regression；下降只记为 improvement，不判定失败。
`--fail-on-regression` 才让退出码非零（默认仅报告），避免 CI 因跨平台抖动误红。

## 3. 失败模式与降级

| 情形 | 行为 |
| --- | --- |
| `/proc/self/status` 不可读 | `rss_*` 为 `null`，`rss_source="procfs-unreadable"`，命令不失败 |
| `ps` 不存在 / 调用失败 | `rss_*` 为 `null`，`source` 说明；不失败 |
| 未启用 `mem-profile` feature | `run-memory` 不注册，usage 提示需 `--features mem-profile`（与 `infer` 等既有 feature 命令一致） |
| 图校验或执行失败 | 走既有 `FlowError` + `MODELBOX_ERROR_JSON`，退出码 1 |
| 脚本基线缺字段 | 对比段落标注不可比，退出码非零并给出说明 |

## 4. 测试策略（TDD）

1. **core 单测**（RED 先写）：
   - `parse_proc_status` 解析标准内容、缺失字段、异常行、带 `kB` 后缀。
   - Linux 下 `process_memory()` 返回 `source=procfs` 且至少 `rss_kb` 非空。
2. **CLI 单测**：
   - `AllocCounters::delta` 的算术与饱和行为（纯函数，不依赖并发）。
   - `memory_json` 输出的字段集合、`peak_live_bytes >= live_bytes_after`、`null` RSS 的序列化形态。
3. **脚本单测**：`aggregate`、`compare`、`parse_proc_platform`/环境字段装配——全部纯函数，无真实子进程。
4. **端到端（手工 + CI）**：
   - `run-memory examples/hello.json` 真实输出检查（CI 三平台冒烟）。
   - `profile_memory.py --repeats 3 --assert-reproducible`（CI studio job）。
   - 本机 Release/Debug 实测记录归档为基线。

## 5. 提交切分（原子）

1. `docs(issue-60)`: spec/plan/task 三份文档。
2. `feat(core)`: memstat 采样与单测。
3. `feat(cli)`: 计数分配器 + `run-memory` + 单测 + feature。
4. `feat(scripts)`: `profile_memory.py` + 单测 + 实测基线。
5. `docs/ci(issue-60)`: CI 冒烟、`docs/memory-profiling.md`、TODO 与 benchmarks README。

## 6. 风险

- 全局分配器属安全敏感代码：只做转发，`unsafe` 块最小化，clippy `-D warnings` 必须干净。
- 计数在 bool/零大小分配上的语义：`Layout::size()==0` 仍计 1 次分配、字节 0（文档写明）。
- 分配计数跨平台可能因标准库实现不同而不同 → 基线按平台/构建记录，脚本报告带 `environment`。