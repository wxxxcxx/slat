# Issue tracker：本地 Markdown

本仓库的 issue 与规格（spec）以 Markdown 文件形式存放在 `.scratch/` 下。

## 约定

- 一个功能一个目录：`.scratch/<feature-slug>/`
- 规格位于 `.scratch/<feature-slug>/spec.md`
- 实现 ticket 一 ticket 一文件，位于 `.scratch/<feature-slug>/issues/<NN>-<slug>.md`，从 `01` 起编号——绝不合并成单个 ticket 文件
- 状态记在每个 issue 文件顶部附近的 `Status:` 行
- `Blocked by:` 记录真正的前置 ticket；没有前置项时写 `none`。前置 ticket 的实现 commit 合入集成分支后即解除 frontier 阻塞；前置 ticket 仍可在最终 review 前保持 `claimed`
- `Requires:` 记录验收所需的 environment profile；没有硬件或平台前提时写 `none`
- `Evidence:` 指向机器可读的 evidence JSON；`Requires` 非 `none` 的 resolved ticket 必须声明。JSON 是 profile、命令、run ID 和 outcome 的单一真相来源，Markdown Answer 只做人类可读摘要
- evidence JSON 必须属于该票据自己的 feature 目录（`.scratch/<feature>/<name>.json`）。守卫按 `Evidence:` 字段发现票据，不维护跨 feature 的路径清单；刷新一个 feature 的证据因此不需要改动任何其他 feature 的文件
- `runtime_commit` 等于 `## Current HEAD Evidence` 记录的运行时提交的 evidence 文档，才逐个 run 与该小节交叉校验；记录更早提交的文档按历史证据接受，但仍必须是该提交本身或它的祖先
- 同一个 run ID 出现在多个 evidence 文档里时，`case`、`duration_seconds` 与 `window_ids`（包括 core run 内嵌的 case）必须一致；某个字段只有一份文档声明时，以声明了的那份为准，缺字段不算冲突
- evidence 文档是 run 事实的权威来源，守卫只读版本控制里的数据，不读 `.build/real-machine-regression/`；因此每个记录的 run 必须声明 `"dirty": false`。该字段是运行者自述——守卫只校验取值，没有 manifest 可以独立复核它；manifest 与 stdout 是运行时原始产物，可能已被清理，仅供人工复核
- `Status:` 的初始值使用 `triage-labels.md` 中的五个分诊角色；ticket 只有在验收项全部完成、`## Answer` 记录结果、`Evidence:` 校验通过、相关 review 无高/中遗留问题后，才能置为 `resolved`。`resolved` 是本地闭环状态，不是第六个分诊标签
- 真机验收项无法执行时保持未勾选，并在该项写明 `待人工验收`、`UNVERIFIED` 或 `environment-blocked`；这是唯一允许 `resolved` ticket 携带未勾选验收框的情形，相关 profile 在 evidence 中保持非 `PASS`
- 不使用本地化字段名（例如 `状态:`）表达状态
- 评论与对话历史追加到文件末尾的 `## Comments` 标题之下

## 技能说「发布到 issue tracker」时

在 `.scratch/<feature-slug>/` 下新建文件，目录不存在则创建。

## 技能说「取回相关 ticket」时

读取所引用路径的文件。用户通常会直接给出路径或 ticket 号。

## 探路操作

由 `/w-wayfinder` 使用。**地图**是一个文件，每张 ticket 对应一个**子**文件。

- **地图**：`.scratch/<effort>/map.md`，正文含 Notes / Decisions-so-far / 迷雾三节
- **子 issue**：`.scratch/<effort>/issues/NN-<slug>.md`，从 `01` 起编号，正文写问题。`Type:` 行记录 ticket 类型（`research`／`prototype`／`grilling`／`task`），`Status:` 行记录 `claimed`／`resolved`
- **阻塞**：顶部附近的 `Blocked by: NN, NN` 行。所列文件全部为 `resolved` 时，该 ticket 解除阻塞
- **frontier**：扫描 `.scratch/<effort>/issues/`，取未关闭、未阻塞、未被认领的文件，编号最小者优先
- **认领**：动工前先写 `Status: claimed` 并保存
- **解决**：在 `## Answer` 标题下追加答案，置 `Status: resolved`，再把一条上下文指针（摘要加链接）追加到 `map.md` 的 Decisions-so-far

## 证据契约允许改什么（authoritative）

真机运行记录（`## Current HEAD Evidence` 里那个 runtime commit）之后，只允许**纯证据后继提交**。允许改动的字段集合由 `scripts/check-doc-contracts` 的 `post_runtime_allowed_changes()` 单点定义，失败信息也引用它；本文与它必须一致：

| 路径 | 允许改动 |
| --- | --- |
| `.scratch/<feature>/issues/*.md` | `Status:`、`Evidence:`、验收框状态、`## Answer`、`## Comments` |
| `docs/agents/real-machine-regression.md` | 只允许 `## Current HEAD Evidence` 小节 |
| `.scratch/<feature>/spec.md`（closeout 名单内） | 只允许 `Status:` |
| `.scratch/<feature>/evidence.json` | 只需保持 schema 合法 |
| 新建的 ticket／spec | 允许；它在 runtime commit 上不存在，因此不可能改写已冻结内容 |
| `crates/` 下纯 `#[cfg(test)]` 代码 | 允许；判定要求整份 diff 都落在测试模块内，包括 `#[cfg(test)] mod tests;` 声明的子模块文件 |

两条推论值得记住：

- `Evidence:` 属于允许字段——把 `Evidence:` 补进一张漏写的 ticket 是合法收尾，不需要新 runtime commit。
- 任何改动**生产**代码的提交都是新的 runtime commit，必须重跑所需真机用例并更新 `## Current HEAD Evidence`；不存在只改代码不重跑真机的合法路径。
