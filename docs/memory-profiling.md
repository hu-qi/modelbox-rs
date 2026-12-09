# 内存 / RSS / 分配次数 profiling（Issue #60，P2-04）

本文件记录 `modelbox-rs` 的内存观测入口、字段语义、平台边界与可复现流程。
时间维度的观测另见 [runtime-telemetry.md](runtime-telemetry.md)；两者互不重复，可对同一 graph 交叉使用。

## 1. 与既有观测的分工

| 命令 | 观测维度 | 回答的问题 | 不回答 |
| --- | --- | --- | --- |
| `run-profile` | 时间 | 每个 FlowUnit 的 `process_owned` 累计用时 | 内存、分配、线程调度归属以外的耗时 |
| `run-trace` | 时间 | 逐帧处理区间时间线 | 内存、队列驻留时间 |
| `run-transport` | 时间 | Channel send/receive API 墙钟 | 内存、精确队列驻留 |
| `run-edges` | 时间 | 逐边投递尝试到接收完成区间 | 内存、网络延迟 |
| **`run-memory`** | **内存** | 一次图执行的分配/释放次数、活动字节、RSS | **任何时间、延迟、吞吐** |

交叉使用方式：对同一 graph 与同一输入，分别执行 `run-memory` 与 `run-profile`/`run-trace`，
把「分配次数/活动字节」与「处理用时」并列解读；两条命令各自独立进程、互不插桩影响，
**不得**把内存计数当作时间归因，也不得把时间插桩开销当作分配开销。

## 2. 命令

```bash
cargo run --release -p modelbox-cli --features mem-profile -- \
  run-memory examples/hello.json studio-memory
# 多帧（观察输出缓存/保留内存随帧数增长）：
cargo run --release -p modelbox-cli --features mem-profile -- \
  run-memory examples/hello.json a b c d
```

- 需要显式 `--features mem-profile`：默认构建**不**包装全局分配器，既有 `bench-*` 的
  无插桩计时语义保持不变（沿用 P0-03「instrumentation 有开销且可开关」原则）。
- 测量区间：`Runtime::run_plan` 本体（worker/channel 建立、worker 线程、帧处理、输出捕获）。
  区间外：graph JSON 读取/解析、plan 编译、输入帧构造、结果 JSON 序列化、CLI 启动。
- 每次调用在区间前先执行 **3 次预热**（同一 graph、同一输入），预热不计入计数。目的是让
  std 线程/TLS 的进程级懒初始化提前发生，否则新建进程的第一次窗口会多出少量一次性分配，
  使跨进程对比失真。
- 返回既有 `result`（与 `run`/`run-batch` 语义一致，多帧时 `input_count` = 帧数）与 `memory` 块。

## 3. `memory` 字段语义

| 字段 | 含义 | 确定性 |
| --- | --- | --- |
| `scope` | 测量区间说明（字符串） | 固定 |
| `platform` | `std::env::consts::OS` | 固定 |
| `warmup_runs` | 区间外预热次数（当前固定 3） | 固定 |
| `frames` | 本次执行的输入帧数 | 固定 |
| `counters_are_process_wide` | 计数为进程级（含所有 worker 线程），**非逐节点归因** | 固定 |
| `allocations` / `deallocations` / `reallocations` | 分配 / 释放 / 重分配**次数** | 同构建下稳定 |
| `allocated_bytes` / `deallocated_bytes` | 请求字节数累计（重分配按增量计） | 同构建下稳定 |
| `live_bytes_before` / `live_bytes_after` | 区间前后活动字节（保留内存，含输出捕获） | 稳定 |
| `live_bytes_delta` | 区间净增长；多帧时反映**输出缓存/捕获保留量** | 稳定 |
| `peak_live_bytes` | 计数器记账的**进程生命周期**峰值活动字节，因此是区间峰值的上界 | 受调度影响 |
| `rss_kb_before` / `rss_kb_after` | OS 观测的当前常驻集 | 受环境影响 |
| `peak_rss_kb` | OS 暴露的进程峰值常驻集 | 仅 Linux 可得 |
| `rss_source` | 取值来源或不可用原因 | 固定 |
| `notes` | 解释性边界说明 | 固定 |

语义约束：

1. 计数是**进程级**的，包含本次执行的所有 worker 线程；不提供逐节点分配归因
   （分配器回调内无法安全做线程级归属）。
2. `peak_live_bytes` 是进程生命周期峰值，不是单次区间的精确峰值；它与 `live_bytes_before`
   一起用于判断上界。
3. `allocations` 对零大小分配也计 1 次、`allocated_bytes` 计 0；`reallocations` 成功才计数，
   失败的重分配不计入。
4. 计数不含输入帧构造（`Value::Text` 的 `String` 克隆）与结果序列化。

## 4. 平台边界（不估算、不伪造）

| 平台 | 当前常驻（RSS） | 峰值 RSS | 来源 |
| --- | --- | --- | --- |
| Linux | `/proc/self/status` 的 `VmRSS` | `VmHWM`（真实峰值） | `rss_source = "procfs:/proc/self/status"` |
| macOS / 其他 Unix | `ps -o rss= -p <pid>` | **null**（需要 getrusage 类 API，当前不引入依赖） | `"ps:-o rss"` |
| Windows | null | null | `"unavailable-on-this-platform"` |
| 读取失败 | null | null | `"procfs-unreadable"` / `"ps-unavailable"` |

分配计数在所有平台都可用的（不依赖 OS）；Malloc 之外的 C 侧分配（如 ONNX Runtime 内部
`malloc`）不计入 Rust 分配器计数——因此对 ONNX 图，本命令只覆盖 Rust 侧分配。

## 5. 可复现流程

```bash
# 1) 构建带内存插桩的二进制（Release 用于对比，Debug 仅冒烟）
cargo build --release -p modelbox-cli --features mem-profile

# 2) 多次独立进程采样并生成报告
python3 scripts/profile_memory.py \
  --binary target/release/modelbox \
  --graph examples/hello.json \
  --text studio-memory \
  --repeats 7 \
  --out memory-report.json \
  --assert-reproducible

# 3) 与归档基线对比（发现回归时退出码 1）
python3 scripts/profile_memory.py \
  --binary target/release/modelbox \
  --graph examples/hello.json \
  --text studio-memory \
  --repeats 5 \
  --baseline benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json \
  --fail-on-regression
```

为什么每轮**独立进程**：峰值 RSS 与 `peak_live_bytes` 是进程生命周期量，进程内多轮会把前一轮
残留混入后一轮，失去可归因性。

报告结构（`schema_version = 1`）：

| 段 | 内容 |
| --- | --- |
| `environment` | platform / machine / OS / rustc / 构建 profile / git commit 与 tracked 改动标记 |
| `workload` | graph 路径、graph 的 SHA256、输入文本 |
| `settings` | 采样次数、CLI 预热次数、帧数、各容差 |
| `runs[]` | 每次独立进程的完整 `memory` 块 |
| `aggregate` | 每个计数字段的 min / median / max |
| `reproducibility` | 逐字段 `identical`、`spread`、`allowed_spread`、`within_tolerance` 与总判定 |
| `baseline_comparison` | 逐字段的 baseline/current 中位值、delta、判定与 regression/improvement 列表 |
| `caveats[]` | 解释边界（进程级计数、峰值上界、平台 RSS 缺失、时间无关） |

默认容差与理由：

| 字段 | 默认容差 | 理由 |
| --- | --- | --- |
| 分配/释放/重分配次数、累计字节、活动字节 | 5% 且绝对值 4（`--count-tolerance` / `--absolute-count-slack`） | 同构建下应稳定；少量 std 懒初始化瞬态分配需要余量 |
| `peak_live_bytes` | 10%（`--live-tolerance`） | 峰值与线程调度交错有关 |
| `peak_rss_kb` | 30%（`--rss-tolerance`） | 页粒度、环境、allocator 行为影响大 |

判定规则：当前中位值超出基线中位值 ×（1+容差）且超过绝对容差 → `regression`；低于同幅度 → `improvement`；
其余 `stable`。`--fail-on-regression` 才让退出码变为 1，默认只报告，避免跨平台抖动误红。

`--assert-reproducible` 在任一计数/内存字段超出容差时退出码 2；用于 CI 判定「同一构建同一 workload
采样一致」，而不是判定性能好坏。

## 6. 实测基线

[benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json](../benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json)
由上述脚本在本机 Linux x86_64（`Linux 5.15.0-173-generic`，`rustc 1.99.1`，Release，7 次独立进程，
`examples/hello.json` + `studio-memory`，单帧）实测产出，测量时代码为 `main` 之后的 `a7836a2`：

| 指标 | median | min–max |
| --- | ---: | ---: |
| `allocations` | 65 | 65–69 |
| `deallocations` | 63 | 63–67 |
| `reallocations` | 3 | 3–3 |
| `allocated_bytes` | 7391 | 7391–7679 |
| `deallocated_bytes` | 6810 | 6810–7098 |
| `live_bytes_after` | 6099 | 6099–6099 |
| `peak_live_bytes` | 11263 | 11250–11870 |
| `peak_rss_kb` | 1416 | 1208–1476 |

同一提交上用 `--baseline` 复测的对比结果：`allocations` 中位 65（delta 0，`stable`），
`regressions` / `improvements` / `not_comparable` 均为空。

多帧观察（Release，同一 graph）：

| 帧数 | `allocations` | `allocated_bytes` | `live_bytes_after` | `live_bytes_delta` |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 67 | 7525 | 6089 | 591 |
| 4 | 100 | 9134 | 6378 | 710 |

`live_bytes_delta` 随帧数增长的部分即本次执行**保留下来**的输出/捕获内存；这是「输出缓存账面」的
观测入口，不是稳态内存或长时间 soak 结论。

**边界**：以上是容器/单机 Linux 上的一次实测，不能当成 Mac mini Release 基线、不能当成生产
内存上限，也不能跨硬件比较。硬件、OS、rustc、构建 profile 与 workload SHA256 已在基线文件中记录。

## 7. CI 接入（需 workflow 权限）

本 PR **未包含** `.github/workflows/ci.yml` 改动：本次会话的 VCS 凭据缺少 GitHub `workflow` scope，
推送被平台拒绝（`refusing to allow a Personal Access Token to create or update workflow`）。
需要具备 `workflow` 权限的维护者在合并前追加下面两步；在此之前，本特性仅在本机按第 5 节验证。

`rust` job（Ubuntu / macOS / Windows）追加命令可用性冒烟：

```yaml
      - name: Memory profiling CLI smoke
        run: cargo run -p modelbox-cli --features mem-profile -- run-memory examples/hello.json studio-memory
```

`studio` job（Ubuntu，Python 3.11，已有 `cargo build -p modelbox-cli` 步骤）追加可复现性冒烟：

```yaml
      - name: Reproducible memory profile smoke
        run: |
          cargo build -p modelbox-cli --features mem-profile
          python3 scripts/profile_memory.py --binary target/debug/modelbox \
            --graph examples/hello.json --text studio-memory --repeats 3 \
            --count-tolerance 0.10 --absolute-count-slack 6 --live-tolerance 0.15 \
            --assert-reproducible --out memory-profile.json
          python3 -c 'import json; r=json.load(open("memory-profile.json")); assert r["report"]=="modelbox-memory-profile"; assert len(r["runs"])==3; assert r["settings"]["frames"]==1; assert r["settings"]["cli_warmup_runs"]==3; assert r["aggregate"]["allocations"]["median"] >= 1; assert r["reproducibility"]["reproducible_within_tolerance"]'
```

`studio` job 用 Debug 构建，标准库懒初始化在 Debug 下残余抖动更大，因此该步放宽为
`--count-tolerance 0.10 --absolute-count-slack 6 --live-tolerance 0.15`，只验证「流程可复现、字段齐全」；
Release 回归对照仍使用第 5 节的默认容差。

脚本单测已并入既有 `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`（`test_memory_profile.py`），
无需额外步骤。

CI **不**做跨平台性能/内存阈值断言：分配计数受 rustc/标准库版本影响，RSS 受 runner 环境影响；
阈值只用于同一机器同一构建的回归对照，由人工按第 5 节流程执行。

## 8. 局限与后续

- 不提供逐节点分配归因；需要时应在 FlowUnit 边界用专用 accounting 而不是全局分配器。
- 不含 C 侧（ONNX Runtime）内部 `malloc`，ONNX 图的内存观测需以 RSS 为主。
- 无 Windows 峰值 RSS；引入 getrusage/Windows 进程内存 API 属于独立依赖变更（P2-06 审核范围）。
- 长时间 soak、内存泄漏检测与输出缓存策略（池化/复用）不在本任务范围。