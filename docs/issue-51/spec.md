# Spec — Issue #51 (P0-04) 单帧 Graph 执行路径：只优化已证实瓶颈

## Objective

在已有的 Graph/Direct 配对基线上，用**实测数据**选定单一瓶颈，做最小、可回滚的优化，并以同环境 Release A/B 与完整回归证明收益。不得通过关闭类型验证、丢帧、绕过 Graph、取消超时检测等方式虚报加速。

本次实测环境：Huawei Cloud ECS aarch64（Kunpeng-920，4 vCPU，Linux 5.10.0-182 hce2，Rust 1.100.1，release profile）。**不是** Mac mini；Mac mini 数据仍归 P0-01/P0-05，本 PR 不外推。

## 事实来源与依赖状态

- `docs/TODO.md` P0-04 目标与验收条目。
- 仓库内已有的 Mac Release 基线（`benchmarks/baselines/2026-10-11-macos-arm64-yolov8n-graph-vs-direct-release.json`）证明 Graph 比 Direct 多 1.5037 ms（8.04%），但那是模型内 ONNX 会话的配对结果，不能直接当作纯调度开销。
- **P0-01 的 Mac `bench-transport-yolov8` 实测仍未归档**（`docs/NEXT-SESSION-CONTEXT.md` 第 90 行明确说明），因此本 PR 不引用任何 Mac 传输数字。
- P0-03 已有可用的可开关诊断（PR #37/#39：per-frame trace、channel API 计时），本次不加新的常驻 instrumentation。

## 实测证据（本次，release，同进程 A/B）

用 3 节点空算子 Identity Graph（`tensor.input → identity → tensor.output`），输入为 YOLOv8 实际尺寸 640×640×3 f32（4,915,200 bytes，与 P0-01 控制同尺寸），201 对交替顺序测量 ×3 次独立运行（taskset 固定 CPU 2）：

| 指标 | threaded `run_plan`（before） | `run_single_frame`（after） |
|---|---|---|
| p50 | 0.1346 / 0.1396 / 0.1515 ms | 0.0028 / 0.0032 / 0.0032 ms |
| p95 | 0.1727–0.1978 ms | 0.0059–0.0079 ms |
| 配对差值 median | 0.1312 / 0.1361 / 0.1487 ms，每次 201/201 全为正 | — |
| median 加速比（空算子控制） | — | 42.9× / 47.7× / 47.6× |

归因控制：3 线程空 spawn/join p50 ≈ 0.054–0.078 ms（约占 threaded 开销 1/3 以上），2 个 bounded channel 创建 ≈ 0.001 ms；其余为每轮 captures/worker 结构/调度唤醒等固定成本。结论：**单一瓶颈 = 每次 Graph 调用为每个节点新建 worker 线程与通道（每帧固定开销）**，不是张量复制（输入指针在两条路径均保持不变）。

### 顺带修复：节点失败 vs 下游断连的错误优先级竞态

验证验收项「cancellation 测试通过」时复现了既有偶发失败（本机 12 次并行测试中约 2 次）：失败节点先退出并丢弃接收端，使上游 `send_timeout` 先看到 `Disconnected` 并记录 `downstream of X disconnected unexpectedly`，而失败节点自身的错误尚未落盘（`Worker::execute(self)` 在返回时先丢弃通道端点，调用方之后才记录错误），首个错误被断连错误抢占。修复：`execute(&mut self)` 并在记录错误后再释放 worker，同时让断连/丢流判定在已记录错误时按取消处理。新增 20 轮回归测试，修复前 12 次运行 7 次失败，修复后 12 次 0 失败。

## 方案

新增**独立开关**的 opt-in 单帧同步执行路径：

- `Runtime::run_single_frame(&ExecutionPlan, Value)`：在调用线程上按拓扑序执行同一份已编译 plan；仍走 plan 的节点/端口/类型校验、端子 capture、NodeExecution 错误包装与 fan-out 所有权语义，只是不创建 per-run 线程与通道。
- `Runtime::run_single(&GraphSpec, Value)`：compile + 单帧执行的便捷入口。
- **默认 `run` / `run_many` / `run_plan` 行为完全不变**；回滚方式 = 不调用新入口（无需改配置或数据）。多帧批次继续走 threaded pipeline。

## 语义等价要求（验收）

- 同一输入下输出、`input_count`、端子键与顺序与 `run_plan` 一致。
- 错误文本与 `node_id` 与 threaded 路径逐字一致（含 "source frame 0"、输出个数/类型不匹配、单节点失败）。
- 单读者张量指针不变（零拷贝所有权不变）；fan-out 只对多余读者 clone。
- 失败后不再执行下游节点。
- 节点失败优先于由此产生的下游断连错误（错误文本与 `node_id` 仍为失败节点）。
- 空图/多帧/多源等既有校验行为不变（compile 层未改）。

## Commands

```
Build:  cargo build --release -p modelbox-core
Test:   cargo test --release -p modelbox-core
Fmt:    cargo fmt --all --check
Lint:   cargo clippy --all-targets -- -D warnings
A/B:    cargo run --release -p modelbox-core --example single_frame_ab 201 20
```

## Boundaries

- Always：保持默认线程路径不变；测试覆盖等价性与负例；A/B 只报本机实测值。
- Ask first：新增依赖、改动 compile 校验规则、把新路径设为默认。
- Never：关闭类型验证/丢帧/绕开 plan；把空算子控制说成模型延迟；引用未归档的 Mac 数字。

## Success Criteria

- [x] 9 个等价性/负例测试通过；core 全量 50 个测试通过。
- [x] 同环境 release A/B：配对差值全为正，after 明显低于 before。
- [x] 回滚方式明示且默认行为可回滚（opt-in）。
- [x] 归档 A/B JSON 到 `benchmarks/baselines/`，含真实环境字段。
- [x] cancellation 测试去竞态：新增 20 轮回归，修复后 12/12 次运行通过。
- [ ] ONNX 相关验收（MNIST 10,000、YOLO 五框、Graph/Direct 数值一致）在本环境无模型/数据/ort 产物，保持既有 CI 覆盖，不在本 PR 声称已在本机复跑。

## Open Questions

- 是否在 P0-05 将 CLI 的 `detect-yolov8`/`run` 单帧调用切到新入口（需要 Mac/ONNX 环境验证端到端收益后再定）。