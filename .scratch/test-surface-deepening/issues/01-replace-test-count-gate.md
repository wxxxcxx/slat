# 01: 替换测试计数硬门

**需要构建：** 维护者可以因为测试接口收拢而正常减少测试声明，同时无法无说明地删除测试。提交钩子报告真实 `@Test` 数量；数量下降且迁移账本未更新时拒绝提交，账本同步更新时允许提交。仓库规范明确不再是“数量只能上升”。

**阻塞于：** 无（可立即开始）

Status: resolved

- [x] 提交钩子只统计实际测试声明，不再把测试函数名重复计入。
- [x] 测试数量下降且迁移账本没有更新时，提交被拒绝。
- [x] 测试数量下降且迁移账本同步更新时，提交通过。
- [x] 仓库规范说明迁移期间允许“有替代的下降”，禁止 `--no-verify`。
- [x] 现行 481 条测试基线不受影响，`swift test` 全绿。

## Answer

实现提交：`d5b8879`（`Replace test count gate with migration ledger check`）。
合并提交：`835737c`（`Merge ticket 01 test count gate replacement`）。

提交钩子的可版本控制源码位于 `.githooks/pre-commit`，由 `scripts/install-pre-commit.sh` 安装到共享 Git 目录。钩子只统计 staged `Tests/**/*.swift` 中的真实 `@Test` 声明，当前仓库报告为 **481**，不再把旧式 `func test...` 名称重复计入原有的 602。声明数下降时，若 `.scratch/test-surface-deepening/spec.md` 未在同一提交中更新则拒绝；账本已暂存更新则允许。删除账本不能充当授权。

`scripts/test-pre-commit.sh` 在临时 Git 仓库中通过真实 `git commit` 覆盖四条行为：只数 `@Test`、无账本下降拒绝、同提交更新账本允许、删除账本仍拒绝，结果 **4/4 passed**。

验证：

- 开工前：`swift test` — **481 tests / 52 suites passed**。
- 提交前：`swift test` — **481 tests / 52 suites passed**。
- 钩子自测：`./scripts/test-pre-commit.sh` — **4 hook tests passed**。
- 实现提交由已安装的新钩子检查，输出 `@Test declarations: 481 -> 481`，未使用 `--no-verify`。

文档修订：`AGENTS.md` 明确允许“有替代的下降”并继续禁止 `--no-verify`；`.scratch/test-surface-deepening/spec.md` 的硬约束替换段更新为实际实现；`.scratch/architecture-reset/spec.md` 保留原硬约束并增加 supersedes 修订与 R11；`.scratch/standin-spaces/spec.md` 保留原规则并增加 supersedes 说明。历史 ticket 的 Answer/记录未改写。
