# 02: 所有 Known Space 的全局成员对账

Status: resolved

**需要构建：** 所有已经初始化、Spool 已知的 Space 都能根据 session-wide 窗口事实同步成员；关闭或离开某 Space 的窗口会从其树中移除，明确迁移到另一已知 Space 的窗口会同步两边树，不可见 Space 只做内存整理且不写真实窗口。

**阻塞于：** 01 — Session 窗口集合观察与 1 秒轮询


- [x] 对账读取一次 session-wide 窗口存在性与 Space 归属，并对所有 Known Space 的统一成员快照执行对账，而不是只处理当前 Space。
- [x] 完全关闭的窗口从所有 Known Space 树中移除；不再属于某 Space 的窗口从该树移除；明确迁入另一 Known Space 的窗口更新两边树。
- [x] 不可见 Space 中仅 `onscreen=false` 的窗口不会被误判为关闭；只有窗口不存在或 Space 归属消失时才在不可见树中移除。
- [x] 不可见 Space 的成员对账不调用 `place`、`park`、`raise` 或 `activate`，不读取不必要的主窗口 AX 活状态。
- [x] 移除叶容器后使用现有容器树折叠规则，保留仍有效槽位的比例、嵌套形状和节点身份。
- [x] 清理移除窗口对应的缓存、截图注册和 proxy，避免后台 Space 留下悬挂任务。
- [x] 测试覆盖两个 Known Space：不可见 Space 关闭窗口后树槽位释放且 writer 零写入；窗口跨 Space 迁移后两边树同步。
- [x] 测试证明普通窗口仍在不可见 Space 时不会因 `onscreen=false` 被误删。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不得下降，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支：合并提交 `ca00e0d`（实现提交 `b59d2b9`）。

- 对账改为消费一次 session-wide 窗口元数据与每个候选窗口的 Space 归属，并对全部 Known Space 同步成员。
- 窗口完全消失或不再归属某 Space 时从对应树移除；跨 Known Space 迁移会同步两边树。不可见 Space 中仅 `onscreen=false` 的窗口保留。
- 不可见 Space 的成员对账不读单窗口 AX 活状态，也不调用 `place` / `park` / `raise` / `activate`。
- 容器删除后保留其余槽位的比例与嵌套形状；同时清理失效窗口的分类缓存、截图注册、proxy 与后续截图目标。
- 验证：`swift test` → 462 tests / 51 suites / 0 failures；测试声明数 575 → 583。

Visible Space 集合、首次可见强制完整对账和多显示器几何仍由 ticket 03/04 完成。
