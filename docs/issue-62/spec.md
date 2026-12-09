# Spec: v0.3 Edge AI — RK3588/RKNN + 视频管线 + 设备内存与 watchdog

> Issue: #62（对应 #4）
> 目标分支: `main`
> 状态: 首个可交付垂直切片（无板卡可复现，真实 RKNN 由维护者在板卡补录）

## Objective

把 v0.3「Edge AI」从路线图推进为**可审查、可在无硬件环境复现**的集成骨架，同时为 RK3588/RKNN
板卡保留受控的集成边界与复现脚本。具体目标：

1. **设备内存所有权**：提供显式的缓冲区池，租约带 epoch，支持分配、释放、设备上下文重置
   （allocation failure recovery）与 teardown；过期租约安全失效。
2. **RKNN 推理适配边界**：定义 `RknnBackend` 契约与一个确定性模拟后端，把设备缓冲区
   分配/回收纳入推理会话，验证「分配失败 → 重置恢复 → 重试」路径。
3. **RTSP 断连/重连**：以纯状态机表达断连检测、指数退避重连、达到上限后的放弃，并记录统计。
4. **长时 soak 与 watchdog/进程监督**：心跳监督器按注入时钟判定 healthy / late / restart。
5. **可复现证据**：新增 `modelbox edge-sim` 命令，输出确定性的 JSON 证据（无需板卡）；
   提供 RK3588 板卡采集脚本，供维护者在硬件上产出真实环境与运行记录。

## 非目标（明确不做，避免夸大）

- 不声称已在真实 RK3588 上完成 NPU 推理或达到任何 FPS/精度指标。
- 不引入需要厂商 SDK 才能编译的默认依赖；真实 RKNN FFI 适配留给后续 PR/板卡环境。
- 不实现 GStreamer/FFmpeg 的具体解码实现，只交付重连监督与缓冲区所有权等可测逻辑。
- 不改变现有 GraphSpec/ONNX CPU 行为；`edge` 模块为新增、默认编译、纯 Rust 无外部依赖。

## Tech Stack

- Rust 1.81+（workspace edition 2021）
- 无新增第三方依赖（复用 `serde`/`serde_json`）
- 现有 workspace: `modelbox-core` + `modelbox-cli`

## Commands

```bash
# 格式化
cargo fmt --all -- --check

# Lint
cargo clippy --workspace --all-targets -- -D warnings

# 全部测试（含新增 edge 模块单测/集成测试）
cargo test --workspace

# 确定性边缘集成证据（无需板卡）
cargo run -p modelbox-cli -- edge-sim

# 板卡环境采集（RK3588，需维护者在硬件上执行）
bash scripts/rk3588-edge-smoke.sh
```

## Project Structure

```text
crates/modelbox-core/src/edge/
  mod.rs            # 导出与公共类型
  device_buffer.rs  # DeviceBufferPool / DeviceLease（所有权 + recovery + teardown）
  rknn.rs           # RknnBackend trait / SimulatedRknnBackend / RknnSession
  rtsp.rs           # ReconnectPolicy / RtspSession 状态机
  watchdog.rs       # WatchdogPolicy / Watchdog / WatchdogVerdict
crates/modelbox-core/tests/edge_runtime.rs   # 跨模块集成测试
crates/modelbox-cli/src/edge_sim.rs           # edge-sim 子命令
scripts/rk3588-edge-smoke.sh                  # 板卡环境/运行采集脚本
docs/issue-62/{spec,plan,task}.md             # 本 Issue 文档
docs/edge-v0.3.md                             # 集成说明与硬件补录指南
```

## Code Style

遵循现有 crate 风格：`?` 传播 `FlowError`、纯函数优先、结构体字段私有 + 只读访问器、
模块内 `#[cfg(test)]` 单测 + `tests/` 集成测试。示例：

```rust
let mut pool = DeviceBufferPool::new(2, 64 * 1024)?;
let lease = pool.acquire_with_recovery()?;
assert!(pool.is_live(lease));
pool.release(lease)?;
```

## Testing Strategy

- 单元测试（模块内）：边界/错误路径/统计计数。
- 集成测试 `tests/edge_runtime.rs`：缓冲区池 + RKNN 模拟后端完整推理流程、恢复路径、teardown。
- 时间相关（watchdog / 重连退避）全部使用**注入的毫秒时间戳**，不使用真实时钟，保证确定性。
- 不依赖网络、硬件、随机数或真实运行时序。

## Boundaries

- Always: 保持默认 `cargo test --workspace` 通过；新增逻辑必须有测试；断言确定性。
- Ask first: 引入厂商 SDK 依赖、修改 CI 矩阵、改变现有 GraphSpec 语义。
- Never: 声称已在真实板卡验证；把模拟结果写成 NPU 实测性能；提交模型权重/凭据。

## Success Criteria

- [ ] `cargo test --workspace` 通过，新增 edge 相关测试全部通过。
- [ ] `cargo run -p modelbox-cli -- edge-sim` 输出确定性 JSON，包含设备缓冲区、RKNN 模拟推理、
      重连、watchdog 的结果与明确 `hardware=false` 声明。
- [ ] 设备缓冲区池覆盖：正常分配/释放、容量耗尽、recovery 重置、过期租约、teardown 幂等。
- [ ] RTSP 状态机覆盖：断连→退避重连→成功复位、连续失败→放弃、退避上限。
- [ ] watchdog 覆盖：健康心跳、超时累计、达到阈值请求重启、重启复位。
- [ ] 提供板卡脚本与文档，明确真实 RKNN 实测由维护者补录。

## Open Questions

- 真实 RKNN SDK 版本固定与 FFI 链接方式需维护者在板卡环境确认；本 PR 仅交付契约与模拟后端。
- GStreamer 与 FFmpeg 二选一或并存的最终形态，需结合板卡编解码能力再定。