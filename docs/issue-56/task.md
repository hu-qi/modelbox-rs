# Issue #56（P1-04）任务拆解与验收

## 任务清单

| # | 任务 | 交付物 | 状态 |
|---|------|--------|------|
| 1 | 需求理解与现状核对 | `docs/issue-56/spec.md` | 完成 |
| 2 | 方案设计 | `docs/issue-56/plan.md` | 完成 |
| 3 | 许可核查清单与发布合规说明 | `docs/licensing.md` | 进行中 |
| 4 | 机器可读资产清单 | `third_party/asset-manifest.json` | 待办 |
| 5 | 校验器实现 | `scripts/verify_licensing.py` | 待办 |
| 6 | 校验器单元测试 | `scripts/tests/test_verify_licensing.py` | 待办 |
| 7 | CI 接线与文档指针 | 现有 Python unittest discovery（`test_verify_licensing.py` 含仓库一致性测试）+ `README.md`、`NOTICE`、`docs/TODO.md`、`docs/NEXT-SESSION-CONTEXT.md` | 完成 |
| 8 | 运行校验器 + unittest | 终端输出 | 待办 |
| 9 | 提交/推送/PR/评论/A2A | PR 与 Issue 评论 | 待办 |

## 验收映射

- [ ] `python3 scripts/verify_licensing.py` 输出 `OK`。
- [ ] `python3 -m unittest discover -s scripts/tests -p 'test_verify_licensing.py'` 全绿。
- [ ] `docs/licensing.md` 覆盖：模型、图片、MNIST ONNX、MNIST 子集、MNIST IDX、依赖、再分发边界、AGPL-3.0 义务、复核流程。
- [ ] `third_party/asset-manifest.json` 每条资产含 id/kind/checksum/license/tracked_in_git/redistribution/commercial_use。
- [ ] manifest、下载脚本常量、文档三者一致。
- [ ] `git status` 无新增模型/照片二进制。
- [ ] CI 新增步骤位于 Python 环境就绪之后。

## 约束

- 不修改运行时/推理行为；不新增依赖。
- 不 vendoring 权重/照片；不删除既有第三方许可文本。
- 文档措辞不得把"可下载"写成"可自由商用"。