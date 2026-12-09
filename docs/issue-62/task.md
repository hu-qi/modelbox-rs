# Task Breakdown: v0.3 Edge AI 集成骨架（Issue #62）

> 约定：每个任务单独可验证；完成顺序按依赖；`[ ]` → `[x]` 仅在测试/命令实测通过后勾选。

## Task 1: 设备缓冲区池与所有权

**Description:** 实现 `DeviceBufferPool` / `DeviceLease`，管理固定容量设备缓冲区，支持 acquire、
release、上下文重置 recovery（epoch 递增）、teardown 与统计。

**Acceptance criteria:**
- [x] 正常 acquire/release 平衡，统计准确。
- [x] 容量耗尽时 `acquire` 返回错误；`acquire_with_recovery` 重置后成功。
- [x] 重置前的旧租约 `is_live=false`，release 为幂等无副作用。
- [x] 租约绑定池身份：外来池租约 `is_live=false`，release 返回显式错误、计入 `stale_releases` 且不释放本池活槽。
- [x] teardown 后不可再 acquire，重复 teardown 安全。
- [x] 非法构造（容量/大小 0）返回错误。

**Verification:** `cargo test -p modelbox-core edge::device_buffer`

**Dependencies:** None

**Files:** `crates/modelbox-core/src/edge/device_buffer.rs`, `crates/modelbox-core/src/edge/mod.rs`

## Task 2: Watchdog 心跳监督

**Description:** 实现 `Watchdog`，按注入毫秒时间戳判定 healthy / late / restart，支持重启复位。

**Acceptance criteria:**
- [x] 及时心跳 healthy；超过 timeout 计 miss；达到 max_misses 请求 restart。
- [x] restart 后复位；非法策略（timeout=0 或 max_misses=0）报错。
- [x] beat/check/restart 均拒绝倒退时间戳（restart 倒退返回错误且不改状态）。

**Verification:** `cargo test -p modelbox-core edge::watchdog`

**Dependencies:** None

**Files:** `crates/modelbox-core/src/edge/watchdog.rs`

## Task 3: RTSP 重连状态机

**Description:** 实现 `ReconnectPolicy` 指数退避（带上限）与 `RtspSession` 状态机。

**Acceptance criteria:**
- [x] 断连返回带退避的重连动作；成功连接复位计数。
- [x] 连续失败达到上限返回 GiveUp。
- [x] 退避指数增长且不超过上限；统计计数准确。

**Verification:** `cargo test -p modelbox-core edge::rtsp`

**Dependencies:** None

**Files:** `crates/modelbox-core/src/edge/rtsp.rs`

## Task 4: RKNN 适配契约与推理会话

**Description:** 定义 `RknnBackend` trait、确定性 `SimulatedRknnBackend`，并实现整合设备缓冲区的
`RknnSession`（acquire→copy input→infer→copy output→release，含错误路径释放）。

**Acceptance criteria:**
- [x] 模拟推理输出确定、缓冲池租约在成功/失败路径均回收。
- [x] 池耗尽时自动 recovery 后完成推理；teardown 后报错。（由 `reserve_buffer` 预占租约 + `infer` 同池耗尽触发，断言
  `recoveries=1`、`recovered_allocations=1`，覆盖 Task 4 AC）
- [x] 输入尺寸不匹配返回错误且不泄漏租约。

**Verification:** `cargo test -p modelbox-core edge::rknn` + `tests/edge_runtime.rs`

**Dependencies:** Task 1

**Files:** `crates/modelbox-core/src/edge/rknn.rs`, `crates/modelbox-core/tests/edge_runtime.rs`

## Task 5: CLI `edge-sim`

**Description:** 新增确定性 `edge-sim` 子命令，输出设备缓冲、模拟推理、重连、watchdog 的 JSON
证据，含 `hardware=false` 与真实硬件待补录说明。

**Acceptance criteria:**
- [x] 输出稳定 JSON，字段含 buffer/inference/rtsp/watchdog 与边界声明。
- [x] 重复运行结果一致（无真实时钟/随机数）。

**Verification:** `cargo run -p modelbox-cli -- edge-sim`

**Dependencies:** Task 1–4

**Files:** `crates/modelbox-cli/src/edge_sim.rs`, `crates/modelbox-cli/src/main.rs`

## Task 6: 板卡脚本与文档

**Description:** 提供 `scripts/rk3588-edge-smoke.sh` 采集板卡环境与运行证据；编写
`docs/edge-v0.3.md` 说明能力边界与补录流程。

**Acceptance criteria:**
- [x] 脚本在无板卡环境安全退出并说明缺失项，不伪造实测。
- [x] 文档明确真实 RKNN 待补录、模拟证据不构成硬件验证。

**Verification:** `sh -n scripts/rk3588-edge-smoke.sh`; 本地执行返回明确说明

**Dependencies:** Task 5

**Files:** `scripts/rk3588-edge-smoke.sh`, `docs/edge-v0.3.md`

## Task 7: CI 与路线图说明

**Description:** CI rust job 增加 `edge-sim` smoke；README/roadmap 说明 v0.3 首个切片与边界。

**Acceptance criteria:**
- [ ] CI 可运行 edge-sim smoke（未完成：需维护者补 workflow scope，coding 范围外）。
- [x] 文档不把模拟当硬件实测；roadmap 保持未验收项不虚勾。

**Verification:** 本地 `cargo run -p modelbox-cli -- edge-sim` 作为 CI 步骤等价命令通过

**Dependencies:** Task 5

**Files:** `.github/workflows/ci.yml`, `README.md`, `docs/roadmap.md`