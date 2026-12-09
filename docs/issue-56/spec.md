# Issue #56（P1-04）模型与素材许可证核查清单与发布合规说明

> 状态：spec 已定稿；实现见 `docs/licensing.md`、`third_party/asset-manifest.json`、`scripts/verify_licensing.py`。
> 依据：`docs/TODO.md` P1-04、Issue #56 正文、`docs/NEXT-SESSION-CONTEXT.md` §4。

## 1. 目标

为仓库内外的第三方模型、图片、数据集与代码依赖建立：

1. **来源（provenance）**：每条资产记录上游仓库/URL、固定 SHA、取得方式。
2. **许可证（license）核查清单**：模型/图片/依赖逐项标注 SPDX 许可证、许可证文件、核查状态。
3. **发布合规说明**：再分发边界、AGPL-3.0 义务、商用授权状态、CI 发布门禁。
4. **持续约束文档**：明确写出"可下载 ≠ 可自由商用"，禁止把第三方权重 vendoring 进仓库或发布产物。

## 2. 现状（main f17a157）

- 演示模型 `webml/yolov8n` 权重含 **AGPL-3.0** 义务；`bus.jpg` 来自 `ultralytics/assets`，上游仓库许可证为 AGPL-3.0，图片级授权需单独确认。
- 仓库代码为 **Apache-2.0**；MIT 许可的 `examples/mnist.onnx` 与 GPL-2.0 的 10 行 MNIST 子集被跟踪，属于已声明的例外。
- 已有下载脚本（`scripts/fetch-yolov8n-demo.sh`、`scripts/fetch-mnist-test.sh`）校验 SHA，但**没有**集中式许可清单、机器可读资产清单或 CI 合规门禁。
- `docs/TODO.md` P1-04 未勾选。

## 3. 期望

- 文档持续明确：第三方来源、SHA、许可证、不可擅自商用。
- 不随仓库 vendoring 模型二进制/照片；下载资产只落在 gitignore 的 `benchmarks/datasets/`。
- 机器可读清单与文档、下载脚本常量三方可交叉校验，防漂移。
- CI 自动执行许可校验，失败即阻断。

## 4. 验收标准映射

| 验收项 | 交付物 | 校验方式 |
| --- | --- | --- |
| 许可证核查清单（模型/图片/依赖） | `docs/licensing.md` §2–§4 | 文档审阅 + `scripts/verify_licensing.py` |
| 发布合规说明与再分发边界 | `docs/licensing.md` §5–§7 | 同上；CI 门禁 |
| 机器可读资产清单 | `third_party/asset-manifest.json` | `scripts/verify_licensing.py` |
| 清单与脚本/文档不漂移 | manifest + fetch 脚本 + docs | 三方交叉校验 |
| 持续合规 | 现有 Python unittest discovery（`scripts/tests/test_verify_licensing.py` 内含仓库一致性测试） | CI 绿 |

## 5. 需求边界与不变量

- **不修改**任何模型推理/运行时行为，不引入运行时依赖。
- **不提交** YOLOv8n 权重或 `bus.jpg`；`git status` 不出现新二进制。
- **不删除**既有 MIT/GPL-2.0 第三方许可文件与 NOTICE 归属。
- **不把** Apache-2.0 仓库许可扩展到 AGPL-3.0 权重；两者边界必须在文档中分离。
- 文档结论必须可追溯到证据（上游 license API、下载脚本常量、本地 git hash），不得把"可下载"写成"可商用"。

## 6. 非目标

- 不提供法律意见，不判定具体商用许可条款是否满足；商用需与 Ultralytics/权利方单独签约。
- 不在本 Issue 内完成端到端模型精度/mAP 核查（属 P1-01～P1-03）。
- 不引入 `cargo-deny` 等新工具链（依赖审计以命令清单 + 现有工具为限）。