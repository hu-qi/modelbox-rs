# Plan — Issue #51（P0-04）

## 设计要点

1. **不改默认路径**：`run` / `run_many` / `run_plan` 保持 threaded worker/channel 语义；新增入口是独立开关，回滚即停止调用。
2. **复用同一份 `ExecutionPlan`**：单帧路径不新增编译规则，只在 `runtime.rs` 内按 `plan` 的节点/边执行。
3. **拓扑序**：`ExecutionPlan::compile` 只做环检测、不重排节点，因此新增 `pub(crate) topological_order()`（Kahn，按声明顺序打破平局），保证 fan-in 节点在全部上游之后执行。
4. **所有权**：单读者直接 move；fan-out 只对多余读者 `clone`，与原 `dispatch` 一致（PR #24 的指针不变保证保留）。
5. **错误语义**：节点内错误统一包为 `NodeExecution { node_id, message }`，message 取内部错误 `to_string()`，与 threaded 路径逐字一致；失败即返回，不执行下游。
6. **端子 capture**：沿用 `plan.terminal_names()` 的键，单帧每端子 1 个值，天然有序。

## 变更文件

| 文件 | 变更 |
|---|---|
| `crates/modelbox-core/src/graph.rs` | `topological_order()`（crate 内可见） |
| `crates/modelbox-core/src/runtime.rs` | `run_single_frame()`、`run_single()`（opt-in） |
| `crates/modelbox-core/src/runtime.rs` | 失败优先于断连：`execute(&mut self)` + 断连/丢流判定查询已记录错误 |
| `crates/modelbox-core/tests/single_frame_path.rs` | 9 个等价性/负例测试 |
| `crates/modelbox-core/tests/dataflow.rs` | 20 轮 cancellation 错误优先级回归测试 |
| `crates/modelbox-core/examples/single_frame_ab.rs` | 同进程 release A/B 与归因控制 |
| `benchmarks/baselines/2026-12-09-linux-aarch64-single-frame-graph-ab.json` | 三次独立运行的实测归档 |
| `docs/issue-51/{spec,plan,task}.md` | 需求/方案/任务 |
| `docs/TODO.md` | 勾选 P0-04 并注明范围与遗留 |

## 风险与对策

| 风险 | 对策 |
|---|---|
| 拓扑序与声明序不一致导致 fan-in 读到空帧 | `topological_order` + `expect("single frame must reach every input once")`；fanout.json 测试覆盖 |
| 错误文本/`node_id` 漂移 | 两个负例测试逐字比较 threaded 与 single 的 `to_string()` 和 `node_id()` |
| 大张量被隐式复制 | 指针相等测试（单读者）与 A/B 内的指针断言 |
| 被误用为多帧批处理 | API 只接收单个 `Value`；文档注明多帧继续走 threaded |
| 把空算子结果当模型延迟 | A/B JSON 中 `onnx_model_loaded=false` + note，spec 明示边界 |
| 节点失败被上游断连错误抢占（既有竞态） | worker 以 `&mut self` 执行并在记录错误后再释放通道端点；断连路径查询错误槽；20 轮回归 |

## 执行顺序

1. RED：先写 `single_frame_path.rs`（编译失败）。
2. GREEN：实现 `topological_order` + `run_single_frame`/`run_single`。
3. A/B：`single_frame_ab` 三次独立运行，归档 JSON。
4. 回归：`cargo test --release -p modelbox-core`、`cargo fmt --check`、`cargo clippy -D warnings`。
5. 竞态修复：定位并修复节点失败/下游断连错误优先级（`dataflow.rs` 回归 20 轮）。
6. 自审查五轴 → 提交 → PR。

## 回滚

删除/不调用 `run_single`、`run_single_frame` 即回到原路径；默认入口未改，无需数据或配置回滚。