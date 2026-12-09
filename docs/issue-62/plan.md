# Implementation Plan: v0.3 Edge AI 集成骨架（Issue #62）

## Overview

新增 `modelbox-core::edge` 模块，覆盖设备缓冲区所有权、RKNN 推理适配契约、RTSP 重连状态机、
watchdog 心跳监督，并在 CLI 提供 `edge-sim` 命令输出确定性证据。真实 RK3588/RKNN 与
GStreamer/FFmpeg 的硬件验证通过板卡脚本与文档交给维护者补录，不在本 PR 声称实测。

## Architecture Decisions

1. **纯逻辑优先、硬件隔离**：设备内存/重连/watchdog 均实现为不依赖外部服务的纯 Rust 逻辑，
   可在任意平台确定性测试；真实 RKNN 以 trait 边界（`RknnBackend`）隔离，模拟后端用于契约测试。
2. **epoch 租约模型**：每个缓冲区租约携带 epoch；设备上下文重置（recovery）递增 epoch，
   旧租约自动失效，避免「设备内存已释放但句柄仍被当作有效」的隐患。
3. **恢复策略显式化**：`acquire_with_recovery` 在池耗尽时执行一次上下文重置并重试，计数
   `recovered_allocations`；无法恢复时返回错误，调用方可 teardown。会话层通过
   `RknnSession::reserve_buffer` 支持预占缓冲（采集/解码阶段），使恢复路径在「预占租约 +
   推理租用同一容量池」时真实可达。
4. **池身份绑定租约**：每个池分配单调 `pool_id` 并写入 `DeviceLease`；`is_live`/`release`
   校验池身份，外来租约计入 `stale_releases` 并返回显式错误，避免同配置池之间互释活槽。
5. **注入时钟**：watchdog 与重连退避不读系统时钟，由调用方传入毫秒时间戳，保证测试确定、
   避免偶发失败；`beat`/`check`/`restart` 均拒绝倒退时间戳。
6. **默认编译、无新依赖**：edge 模块不引入第三方依赖，`cargo test --workspace` 默认覆盖；
   真实 FFI 作为未来受控扩展点，不影响默认构建。

## Task List

### Phase 1: 基础原语
- [x] Task 1: `device_buffer.rs` — 缓冲区池、租约、recovery、teardown、统计
- [x] Task 2: `watchdog.rs` — 心跳监督与重启判定

### Checkpoint: Foundation
- [x] 两个模块单测通过，`cargo test -p modelbox-core` 绿

### Phase 2: 集成逻辑
- [x] Task 3: `rtsp.rs` — 重连策略与状态机、统计
- [x] Task 4: `rknn.rs` — 后端契约、模拟后端、整合缓冲区池的推理会话

### Checkpoint: Integration
- [x] `tests/edge_runtime.rs` 集成测试通过（推理 + 恢复 + teardown）

### Phase 3: 可复现交付
- [x] Task 5: CLI `edge-sim` 确定性 JSON 证据
- [x] Task 6: `scripts/rk3588-edge-smoke.sh` 板卡采集脚本 + `docs/edge-v0.3.md`
- [ ] Task 7: CI 增加 edge-sim smoke、README/roadmap 说明（README/roadmap 已完成；CI 步骤
  需维护者补 workflow scope，未在 coding 范围内）

### Checkpoint: Complete
- [x] `cargo fmt --all -- --check` / clippy -D warnings / test --workspace 全绿
- [x] `edge-sim` 输出可复现、明确 `hardware=false`

## Risks and Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| 被误解为已在真实 RKNN 上验证 | 高 | 所有证据标 `hardware=false`；文档/README 明确边界；roadmap 不虚勾 |
| recovery 自动释放在用缓冲区 | 中 | 以 epoch 使旧租约失效；仅作为分配失败后的显式恢复路径，并计数 |
| 新增公共 API 破坏兼容 | 低 | 仅新增模块/导出，不改现有类型语义 |
| 无法本地跑 Rust | 中 | 已确认 `/root/.cargo/bin` 有 stable 工具链，显式设置 PATH 验证 |

## Open Questions

- 真实 RKNN SDK 版本与链接参数需板卡确认（后续 PR）。
- GStreamer/FFmpeg 解码实现形态待板卡能力评估。