# v0.3 Edge AI — 集成骨架与硬件补录指南

> Issue: #62（对应 #4）
> 状态: 首个可交付垂直切片。默认编译、纯 Rust、无硬件依赖。

## 能力范围

本切片交付 edge 运行时的**可测逻辑骨架**，不声称已在真实 RK3588/RKNN 上运行。

### 已实现（可在任意平台验证）

- `modelbox-core::edge::device_buffer` — 设备缓冲区池：固定容量、租约 epoch、分配失败后
  设备上下文重置与重试、过期租约安全失效、租约绑定池身份（外来租约 release 显式报错）、
  teardown 幂等（epoch 溢出错误向上传播）、统计。
- `modelbox-core::edge::rknn` — `RknnBackend` 契约、确定性 `SimulatedRknnBackend`、
  整合缓冲区池的 `RknnSession`（成功/失败路径均回收租约；`reserve_buffer` 支持预占缓冲，
  预占租约可用时池耗尽才触发 recovery 重置）。
- `modelbox-core::edge::rtsp` — `ReconnectPolicy` 指数退避与 `RtspSession` 状态机。
- `modelbox-core::edge::watchdog` — 注入时钟的心跳监督与重启判定（beat/check/restart 拒绝倒退时间戳）。
- `modelbox edge-sim` — 输出确定性 JSON 证据，字段含 `hardware: false` 与 `mode: simulated`。

### 未实现（需后续 PR 或硬件）

- 真实 RKNN vendor FFI（`librknnrt` 绑定与 NPU 推理）。
- GStreamer/FFmpeg 具体解码与 RTSP socket 连接实现。
- 真实 RK3588 板卡上的 FPS、精度、长时 soak 实测。

## 复现命令

```bash
# 主机侧确定性证据（无需硬件）
cargo run -p modelbox-cli -- edge-sim

# 全部测试
cargo test --workspace
```

## 板卡采集

```bash
bash scripts/rk3588-edge-smoke.sh
```

脚本会采集 `uname`、板卡型号、`/dev/rknpu`、`librknnrt`、`gst-launch-1.0`、`ffmpeg` 信息，
并运行 `edge-sim` 写入 `rk3588-edge-smoke.json`。无板卡时脚本安全退出并提示
`hardware not ready: board facts incomplete; simulation only.`

## 硬件补录规则

1. 只有 `hardware_ready` 为真且维护者在板卡上实际运行后，才可将 `hardware_verified` 改为 true。
2. 真实证据必须包含 RKNN SDK 版本、内核/驱动版本、模型 SHA、命令与完整输出。
3. 不得把 `edge-sim` 的模拟输出写成 NPU 实测性能或精度。
4. 真实 RKNN 适配作为后续受控 PR，引入厂商 SDK 依赖前需确认许可与分发条款。