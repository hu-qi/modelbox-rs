# Tasks — Issue #51（P0-04）

## Task 1: 实测定位单一瓶颈

**Description:** 用 3 节点空算子 Identity Graph + YOLO 输入尺寸张量，在 release 下测量 `run_plan` 与 direct identity，并分离线程 spawn/通道创建成本。

**Acceptance criteria:**
- [x] 得到 p50/p95/配对差值，且线程 spawn/join 可量化。
- [x] 确认瓶颈是每轮 per-node worker 线程/通道，而非张量复制。

**Verification:** `single_frame_ab` 探针输出（后续固化为最终 A/B harness）。

**Dependencies:** 无（本地完成；Mac P0-01 数据缺失已如实标注）

**Files:** `crates/modelbox-core/examples/single_frame_ab.rs`

**Estimated scope:** Small

---

## Task 2: 等价性测试先行（RED）

**Description:** 先写单帧路径的等价性与负例测试：hello、fanout/fanin、typed CPU buffer、零拷贝指针、源类型拒绝、节点失败包装、输出类型不匹配、失败后停止下游、`run_single` 入口。

**Acceptance criteria:**
- [x] 测试在实现前编译失败（RED）。
- [x] 每个测试断言确定性行为，不依赖时序/随机。

**Verification:** `cargo test --release -p modelbox-core --test single_frame_path`

**Dependencies:** Task 1

**Files:** `crates/modelbox-core/tests/single_frame_path.rs`

**Estimated scope:** Medium

---

## Task 3: 实现 opt-in 单帧路径（GREEN）

**Description:** 新增 `topological_order()` 与 `run_single_frame()`/`run_single()`，保持默认 threaded 路径不变。

**Acceptance criteria:**
- [x] 9 个测试全绿。
- [x] 错误文本与 `node_id` 与 threaded 逐字一致。
- [x] 单读者张量指针不变。

**Verification:** `cargo test --release -p modelbox-core`

**Dependencies:** Task 2

**Files:** `crates/modelbox-core/src/graph.rs`, `crates/modelbox-core/src/runtime.rs`

**Estimated scope:** Medium

---

## Task 4: 同环境 A/B 与归档

**Description:** 固化 A/B harness（交替顺序、输入的 clone 在计时外、归因控制独立循环），三次独立运行并归档 JSON。

**Acceptance criteria:**
- [x] 201 对 ×3 次，配对差值 201/201 全为正。
- [x] 归档含真实 host/rustc/测量日期，`onnx_model_loaded=false` 与边界说明。

**Verification:** `taskset -c 2 ./target/release/examples/single_frame_ab 201 20` ×3

**Dependencies:** Task 3

**Files:** `crates/modelbox-core/examples/single_frame_ab.rs`, `benchmarks/baselines/2026-12-09-linux-aarch64-single-frame-graph-ab.json`

**Estimated scope:** Small

---

## Task 4b: 修复 cancellation 错误优先级竞态

**Description:** 验收「cancellation 测试通过」时复现既有偶发失败：失败节点退出时先丢弃接收端，上游先记录断连错误，抢占真实节点失败。改为 `execute(&mut self)` 并在记录错误后再释放 worker；断连/丢流判定查询已记录错误。

**Acceptance criteria:**
- [x] `cancellation_propagates_when_unit_fails` 与新增 20 轮回归稳定通过。
- [x] 失败错误的文本与 `node_id` 仍为失败节点。

**Verification:** `for i in $(seq 1 12); do cargo test --release -p modelbox-core --test dataflow; done` → 12/12 通过（修复前 15 次运行 7 次失败）。

**Dependencies:** Task 3

**Files:** `crates/modelbox-core/src/runtime.rs`, `crates/modelbox-core/tests/dataflow.rs`

**Estimated scope:** Small

---

## Task 5: 回归、自审查、PR

**Description:** 全量 core 测试、fmt、clippy；五轴自审查；提交并建 PR，Issue 评论与 A2A QA。

**Acceptance criteria:**
- [x] `cargo test --release -p modelbox-core` 全绿。
- [x] `cargo fmt --all --check`、`cargo clippy --all-targets -- -D warnings` 通过。
- [x] PR #72 创建（head `fdde32d`）、Issue #51 评论、A2A QA 交接。

**Verification:** CI/本地命令输出。

**Dependencies:** Task 4

**Files:** —

**Estimated scope:** Small

---

## Checkpoint: After Tasks 1-3

- [x] 瓶颈有实测归因。
- [x] 等价性测试全绿，默认路径未改。
- [x] 回滚方式明确（opt-in）。

## Out of scope

- ONNX 模型内核算子、MNIST 10,000 / YOLO 五框本机复跑（无模型/数据/ort 产物；保持既有 CI 覆盖）。
- Worker 池化/跨轮复用（P2-02）。
- CLI 默认切换（待 P0-05 端到端验证）。