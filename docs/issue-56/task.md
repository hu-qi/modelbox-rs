# Issue #56（P1-04）任务拆解与验收

## 任务清单

| # | 任务 | 交付物 | 状态 |
|---|------|--------|------|
| 1 | 需求理解与现状核对 | `docs/issue-56/spec.md` | 完成 |
| 2 | 方案设计 | `docs/issue-56/plan.md` | 完成 |
| 3 | 许可核查清单与发布合规说明 | `docs/licensing.md` | 完成 |
| 4 | 机器可读资产清单 | `third_party/asset-manifest.json` | 完成 |
| 5 | 校验器实现 | `scripts/verify_licensing.py` | 完成 |
| 6 | 校验器单元测试 | `scripts/tests/test_verify_licensing.py` | 完成 |
| 7 | CI 接线与文档指针 | 现有 Python unittest discovery（`test_verify_licensing.py` 含仓库一致性测试）+ `README.md`、`NOTICE`、`docs/TODO.md`、`docs/NEXT-SESSION-CONTEXT.md` | 完成 |
| 8 | 运行校验器 + unittest | 终端输出 | 完成 |
| 9 | 提交/推送/PR/评论/A2A | PR 与 Issue 评论 | 完成 |

## 验收映射

- [x] `python3 scripts/verify_licensing.py` 输出 `OK`。
- [x] `python3 -m unittest discover -s scripts/tests -p 'test_verify_licensing.py'` 全绿。
- [x] `docs/licensing.md` 覆盖：模型、图片、MNIST ONNX、MNIST 子集、MNIST IDX、依赖、再分发边界、AGPL-3.0 义务、复核流程。
- [x] `third_party/asset-manifest.json` 每条资产含 id/kind/checksum/license/tracked_in_git/redistribution/commercial_use。
- [x] manifest、下载脚本常量、文档三者一致。
- [x] `redistribution.in_repo` 必为布尔且与 `tracked_in_git` 一致，`redistribution.in_release_artifacts` 必为枚举（`prohibited`/`permitted_with_notice`），copyleft 与下载型资产的该字段均为 `prohibited`。
- [x] `git status` 无新增模型/照片二进制。
- [x] 合规门禁由现有 unittest discovery 自动执行，无需新增 workflow 步骤。

## 约束

- 不修改运行时/推理行为；不新增依赖。
- 不 vendoring 权重/照片；不删除既有第三方许可文本。
- 文档措辞不得把"可下载"写成"可自由商用"。