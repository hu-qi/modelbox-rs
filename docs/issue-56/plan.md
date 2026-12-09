# Issue #56（P1-04）实现方案

## 1. 总体方案

三条腿同时落地，保证"文档声明 → 机器清单 → CI 校验"闭环：

1. **人读文档** `docs/licensing.md`：许可证核查清单 + 发布合规说明 + AGPL-3.0 义务清单 + 再分发边界 + 复核流程。
2. **机器可读清单** `third_party/asset-manifest.json`：逐资产记录 id / kind / 上游 URL / SHA / 许可证 / 是否入库 / 再分发与商用状态 / 许可证文件。
3. **校验器** `scripts/verify_licensing.py` + `scripts/tests/test_verify_licensing.py`：校验 manifest 结构、本地哈希、git 跟踪状态、下载脚本常量、文档关键声明，并在 CI 执行。

## 2. 资产清单设计

每条资产字段：

| 字段 | 含义 |
| --- | --- |
| `id` | 稳定资产标识（如 `yolov8n-onnx`） |
| `kind` | `model` / `image` / `dataset` / `code-fixture` |
| `local_path` | 仓库内目标路径；下载型资产为下载落地路径（位于 gitignore 目录） |
| `download_url` | 上游 URL（下载型必填） |
| `checksum` | `{algorithm, value}`；`sha256` 或 `git-blob-sha1` |
| `license` | `{spdx_id, license_file, verified_at, verification_note}` |
| `tracked_in_git` | 是否被 Git 跟踪 |
| `redistribution` | `{in_repo, in_release_artifacts}` |
| `commercial_use` | `permitted` / `requires_license` / `unknown` |
| `obligations` | 义务列表（如 `AGPL-3.0-network-source-offer`） |

## 3. 校验器设计（fail-closed）

`scripts/verify_licensing.py` 依次执行：

1. **schema**：manifest 为 JSON 对象；必填字段齐全；`assets` 非空且 id 唯一；`redistribution.in_repo` 必为布尔且与 `tracked_in_git` 一致，`redistribution.in_release_artifacts` 必为枚举（`prohibited`/`permitted_with_notice`）；copyleft（SPDX 家族前缀匹配 AGPL/GPL/LGPL/MPL 及 `-only`/`-or-later` 变体）或下载型资产的 `redistribution.in_release_artifacts` 必须为 `prohibited`。
2. **本地哈希**：`tracked_in_git=true` 的资产文件存在，且哈希匹配声明的 `sha256` 或 `git-blob-sha1`（git blob 计算方式与 `git hash-object` 一致）。
3. **跟踪状态**：`tracked_in_git=false` 的下载型资产不得出现在 `git ls-files`；`benchmarks/datasets/` 必须被 gitignore 匹配。
4. **脚本交叉校验**：从 `scripts/fetch-yolov8n-demo.sh` 解析 `MODEL_SHA256`、`IMAGE_GIT_BLOB`；从 `scripts/fetch-mnist-test.sh` 解析 IDX 压缩包 SHA256，与 manifest 对应项比较。
5. **许可证文件**：声明了 `license_file` 的资产，文件必须存在且非空。
6. **文档声明**：`docs/licensing.md` 存在，包含每个资产 id，且包含关键免责声明（"not a commercial license"、"downloadable" 与 "commercial use" 边界）。禁止出现"free for commercial use"式断言。

失败输出 `FAIL: <原因>` 并退出码 1；全部通过输出 `OK: ...`。

## 4. 发布合规边界

| 对象 | 可入仓 | 可入发布产物 | 条件 |
| --- | --- | --- | --- |
| 仓库代码（Apache-2.0） | 是 | 是 | 保留 LICENSE/NOTICE |
| `examples/mnist.onnx`（MIT） | 是（既有） | 是 | 保留 `third_party/mnist/LICENSE` |
| `benchmarks/fixtures/mnist-test-10.csv`（GPL-2.0） | 是（既有） | **否** | copyleft 资产不随发布产物分发，保留许可证与归属 |
| YOLOv8n 权重（AGPL-3.0） | **否** | **否** | 需与 Ultralytics 单独商用授权；发布方须履行 AGPL-3.0 |
| `bus.jpg`（上游 AGPL-3.0，图片级待确认） | **否** | **否** | 需单独确认/授权 |
| MNIST IDX 测试集（上游许可未确认） | **否** | **否** | CI 临时下载，不随产物分发 |

## 5. 实施步骤

1. 写 `docs/issue-56/{spec,plan,task}.md`（本目录）。
2. 写 `docs/licensing.md`。
3. 写 `third_party/asset-manifest.json`。
4. 写 `scripts/verify_licensing.py`。
5. 写 `scripts/tests/test_verify_licensing.py`。
6. 更新 `docs/TODO.md`、`README.md`、`NOTICE`、`docs/NEXT-SESSION-CONTEXT.md`；CI 由现有 `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` 自动运行 `test_verify_licensing.py`（其中包含仓库清单一致性测试），无需另加 workflow 步骤。
7. 运行校验器与 unittest；提交、推送、建 PR、A2A。

## 6. 验证

```bash
python3 scripts/verify_licensing.py
python3 -m unittest discover -s scripts/tests -p 'test_verify_licensing.py'
git status --short   # 确认无新增模型/照片二进制
```

## 7. 风险与回退

- 上游许可证可能变化：清单记录 `verified_at`，校验器只校验结构与本地一致性，不联网断言许可证文本；复核周期写入文档。
- `git blob sha1` 计算在无 git 环境不可用：校验器在 git 不可用时降级为 sha256-only 检查并提示，不静默通过。
- 若 CI 失败：优先修复 manifest/文档漂移，不关闭校验步骤。