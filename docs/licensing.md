# 模型与素材许可证核查清单与发布合规说明

> 版本：compliance/1.0  
> 核对日期：2026-12-09  
> 代码基准：`f17a157`  
> 机器可读清单：`third_party/asset-manifest.json`  
> 自动校验：`python3 scripts/verify_licensing.py`

## 0. 适用范围与免责声明

- 本文档是**许可证核查清单与发布合规说明**，不是法律意见，也不构成任何一方的商业授权。
- 核心结论：**可下载（downloadable）不等于可自由商用（not a commercial license）**。第三方模型与素材的商用授权须与相应权利方单独确认。
- 仓库代码的 Apache-2.0 许可**不覆盖**第三方模型权重、图片或数据集；两者边界见第 2、5 节。

## 1. 结论摘要

| 资产类别 | 可否随仓库分发 | 可否随发布产物分发 | 商用状态 |
|---|---|---|---|
| 仓库代码（Apache-2.0） | 是 | 是 | 按 Apache-2.0 |
| `examples/mnist.onnx`（MIT，已跟踪） | 是 | 是，保留归属与许可 | 允许 |
| `benchmarks/fixtures/mnist-test-10.csv`（GPL-2.0，已跟踪） | 是 | **否**（copyleft，不随发布产物分发） | 未确认 |
| YOLOv8n 权重（AGPL-3.0） | **否** | **否** | 需 Ultralytics 单独授权 |
| `bus.jpg` 照片（上游 AGPL-3.0，图片级待确认） | **否** | **否** | 需单独确认/授权 |
| MNIST IDX 测试集（上游许可未确认） | **否** | **否** | 未确认 |

## 2. 资产总览

| id | kind | 位置 / 来源 | 固定 SHA | SPDX | 入仓 | 发布产物 | 商用 |
|---|---|---|---|---|---|---|---|
| `yolov8n-onnx-weight` | model | `benchmarks/datasets/detection/yolov8n.onnx`，下载自 Hugging Face `webml/yolov8n` | SHA256 `190ba5f1e61411a001683e349d6b2cdb0804c0dc67a5e34cd8ff6fd00ee54b4d` | AGPL-3.0 | 否 | 禁止 | 需授权 |
| `bus-jpg-photo` | image | `benchmarks/datasets/detection/bus.jpg`，下载自 `ultralytics/assets` | Git blob SHA1 `40eaaf5c330d0c498fbe1dcacf9bb8bf566797fe` | AGPL-3.0（图片级待确认） | 否 | 禁止 | 需授权 |
| `mnist-onnx-model` | model | `examples/mnist.onnx` | Git blob SHA1 `fc1a3f733c6e6243dd23dacb125b7a372de55a50` | MIT | 是 | 允许，保留声明 | 允许 |
| `mnist-test-10-csv` | dataset | `benchmarks/fixtures/mnist-test-10.csv` | Git blob SHA1 `2eb1befad4869b1b824d9158df4e0f273fd86097` | GPL-2.0 | 是 | 禁止 | 未确认 |
| `mnist-idx-test-images` | dataset | `benchmarks/datasets/mnist/t10k-images-idx3-ubyte.gz`，下载自 CVDF 镜像 | SHA256 `8d422c7b0a1c1c79245a5bcf07fe86e33eeafee792b84584aec276f5a2dbc4e6` | 未确认 | 否 | 禁止 | 未确认 |
| `mnist-idx-test-labels` | dataset | `benchmarks/datasets/mnist/t10k-labels-idx1-ubyte.gz`，下载自 CVDF 镜像 | SHA256 `f7ae60f92e00ec6debd23a6088c31dbd2371eca3ffa0defaefb259924204aec6` | 未确认 | 否 | 禁止 | 未确认 |

## 3. 逐项核查

### 3.1 `yolov8n-onnx-weight`

- 上游：`https://huggingface.co/webml/yolov8n/resolve/main/onnx/yolov8n.onnx`。
- 许可证：AGPL-3.0。核查依据为 Ultralytics 上游仓库 `ultralytics/ultralytics` 的 LICENSE 元数据（GitHub license API，2026-12-09 返回 `agpl-3.0`）。Hugging Face 模型卡本次未能在隔离环境独立拉取，因此许可证结论**以 Ultralytics 上游为准**，并在每次复核时重新核对模型卡。
- 义务：分发或通过网络提供衍生作品时须履行 AGPL-3.0 源码提供义务（见第 5 节）；商用须获得 Ultralytics 的单独商业许可。
- 处理：**不 vendoring**；由 `scripts/fetch-yolov8n-demo.sh` 校验 SHA256 后下载到 gitignore 的目录。

### 3.2 `bus-jpg-photo`

- 上游：`https://raw.githubusercontent.com/ultralytics/assets/main/im/bus.jpg`。
- 许可证：`ultralytics/assets` 仓库 LICENSE 为 AGPL-3.0（GitHub license API，2026-12-09）。**图片本身的授权范围未单独确认**，因此按"可下载、不可擅自商用/再分发"处理。
- 处理：**不 vendoring**；下载脚本用 Git blob SHA1 校验。

### 3.3 `mnist-onnx-model`

- 来源：Microsoft ONNX Runtime Inference Examples，MIT。
- 归属与完整许可证见 `third_party/mnist/LICENSE`、`NOTICE`。
- 已跟踪、可再分发；发布时保留 MIT 声明与来源。

### 3.4 `mnist-test-10-csv`

- 来源：`makeyourownneuralnetwork` 的 10 行 MNIST 测试子集，上游为 GPL-2.0。
- 归属与完整许可证见 `third_party/mnist-test-10/LICENSE`、`README.md`。
- 仅 10 行，不构成准确率或统计显著性证据；与 Apache-2.0 实现代码保持许可隔离。

### 3.5 / 3.6 `mnist-idx-test-images`、`mnist-idx-test-labels`

- 来源：CVDF 的 Google-hosted MNIST 镜像（`storage.googleapis.com/cvdf-datasets/mnist`）。
- 上游许可：镜像仓库未提供可识别的许可证文件（GitHub license API 返回 404）；数据集条款**未由本项目确认**。
- 处理：CI 临时下载、仅落 `benchmarks/datasets/`（gitignore），不随仓库或发布产物分发。

## 4. 依赖许可证

| 依赖面 | 范围 | 许可证状态 | 核查方式 |
|---|---|---|---|
| Rust workspace | `crates/modelbox-core`、`crates/modelbox-cli` | workspace 声明 Apache-2.0；第三方 crate 许可证需按锁文件逐个核对 | `cargo metadata`（需联网/依赖可获取） |
| Node/Studio | `react`、`react-dom`、`@xyflow/react`、`vite`、`@playwright/test` | 上游均为 MIT/Apache-2.0 系；发布前复核 | `npm ls --all` / lockfile 审查 |
| Python 脚本 | `scripts/*.py` | Python 标准库 + `unittest`，无第三方依赖 | 代码审查 |

已知限制：仓库**未提交 `Cargo.lock`**，依赖图未完全固定；因此本清单不对 Rust 传递依赖作逐项 SPDX 断言。发布前须在可联网环境执行依赖清单核查并留存结果。

## 5. AGPL-3.0 义务清单（权重被分发时触发）

1. **源码提供**：分发对象形式的衍生作品时，须向接收者提供对应源码（AGPL §6）。
2. **网络交互**：若通过网络提供修改后的作品，须向用户提供获取源码的方式（AGPL §13）。
3. **声明保留**：保留版权、许可证与归属声明，不得附加额外限制。
4. **衍生边界**：与本仓库代码组合分发时，AGPL 部分不因 Apache-2.0 仓库许可而改变其许可状态。
5. **商用授权**：开源许可不替代商业许可；商用前须与 Ultralytics/权利方单独签约。

当前仓库**不分发**权重或照片，因此上述义务不因本仓库代码分发而自动触发；一旦发布产物包含权重，发布方须逐条履行。

## 6. 再分发边界与发布门禁

- 允许：仓库代码、MIT 的 `examples/mnist.onnx`。
- 禁止：YOLOv8n 权重、`bus.jpg`、GPL-2.0 的 10 行 MNIST 子集、MNIST IDX 数据进入发布 tarball、Docker 镜像或站点下载包。
- 若未来必须随产物分发 AGPL 资产：先完成 AGPL 合规评估、源码提供方案与商业授权确认，再由维护者批准。

## 7. 持续核查流程

1. 每次变更第三方资产或依赖后，更新 `third_party/asset-manifest.json` 的 `checksum`、`license`、`verified_at`。
2. 运行 `python3 scripts/verify_licensing.py`；CI 在 Python 环境就绪后自动执行。
3. 每季度或在收到权属变更通知时，重新核对上游许可证与模型卡。
4. 发布前按下节清单逐项确认；未完成项不得发布。

## 8. 发布前核查清单

- [ ] `python3 scripts/verify_licensing.py` 输出 OK。
- [ ] `third_party/asset-manifest.json` 与下载脚本、本文档三方一致。
- [ ] `git status` 无新增模型/照片/数据集二进制。
- [ ] `NOTICE`、`third_party/*/LICENSE` 完整保留。
- [ ] 发布产物中不含 AGPL-3.0 权重、`bus.jpg` 与 GPL-2.0 的 10 行子集。
- [ ] 商用场景已单独取得权利方授权。