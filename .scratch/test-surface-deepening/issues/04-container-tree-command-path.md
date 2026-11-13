# 04: 收拢 `ContainerTree` 命令路径

**需要构建：** 方向词或命令输入经树接口产生可观察的焦点、换位和布局结果。槽位、比例与节点身份通过少量序列和不变式场景验证，不再为每种树形各保留一条孤立例子。

**阻塞于：** 01（替换测试计数硬门）

**状态：** resolved

- [x] dwindle、插入、删除和 singleton split 折叠由连续操作场景覆盖。
- [x] 删除、换位和方向翻转都验证槽位/比例绑定、节点身份和 child order。
- [x] focus 导航覆盖方向规则、focus stack、`on/off/force` wrapping 和父子导航。
- [x] 方向词与命令拼写只保留一份输入契约，不重复树行为。
- [x] `swift test` 全绿，迁移账本中对应条目完成。


## Answer

实现提交：本分支 HEAD（`test-surface-deepening/04-container-tree-command-path`）。

`ContainerTreeTests` 收敛为 12 条连续操作与不变式场景，覆盖 dwindle 长边交替、局部插入、删除后的比例重绑定与 singleton collapse、方向导航、focus stack、父子导航、`on/off/force` wrapping、固定 slot 比例的方向换位、跨层换位和整条祖先链 orientation 翻转。每次结构操作后统一检查节点/窗口身份唯一、split ratios 与 children 对齐，以及 focus 指向仍存在的节点。

`LayoutCommandTests` 与 `SwapCommandTests` 的树行为重复断言已删除；`CommandInputTests` 用 3 条契约测试保留 direction words、orientation words 和全部 RPC wire names。命令词与 raw value 不再在树行为测试中重复。

迁移账本已更新 03、18、41 三行：本 ticket 提交时声明数由 **481（52 suites）** 降至 **451（51 suites）**；树行为由新的 12 条深接口场景承接，命令输入由 3 条单一契约承接。合并最新集成分支（含 ticket 05）后，分支 HEAD 为 **432 tests / 50 suites**。开工前、ticket 提交前和集成分支 merge 后均运行 `swift test`，全绿。

合并后的集成分支：`swift test` — **373 tests / 47 suites passed**。

**合并提交：** `eb058daa3e829b8d407774a43d066e221b7fb438`。
