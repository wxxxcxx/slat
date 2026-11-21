# Window Chain 与 Slot Profile 拥有平铺布局真值

> Status: Accepted. 2026-11-21.

每个 Known Space 的平铺布局真值改为一个有序 **Window Chain** 加一份 **Slot Profile**。Container Tree 仍可作为布局计算结构存在，但每次几何计算都从链与 profile 临时重建，不再是可编辑或持久化的状态。这样比例绑定槽位而不绑定窗口身份，插入、关闭、交换与恢复都能通过同一个线性模型表达，也不会再出现树操作与窗口顺序两套真相。

第 i 个链槽由第 i 层二叉脊柱占据，切分方向按深度交替。比例按槽位保存，默认 `1/φ`；新增窗口获得其槽位的比例，关闭中间窗口时后继内容前移并按新槽位重塑。Swap 只交换槽内内容，不改动 profile。

## 考虑过的方案

- **继续把 n 叉 Container Tree 当真值**：否决。树上的插入、删除、交换和焦点会同时携带结构与窗口顺序，无法保证“比例随槽位、内容随窗口”这两个独立事实。
- **把比例绑定到窗口身份**：否决。关闭、恢复或交换窗口会让用户调整过的几何跟着错误内容移动。
- **首期直接做 Grid 或保留任意 n 叉表达式**：否决。当前产品表达力只需要链；保留通用树编辑会扩大状态与测试面。

## 后果

- `KnownSpaces` 仍是 per-Space 状态的唯一 owner，但每个 Space 保存 Chain、Slot Profile、Floating Layer、Focus 与 Layout Memory；可变 Container Tree 不再跨趟次保存。
- 重启只持久化 Slot Profile，不持久化链、窗口身份或焦点；启动顺序由新的桌面快照与 `firstSeenSeq` 决定。
- 首期不提供原生窗口 drag-to-swap/insert、键盘比例微调或通用撤销栈；这些能力可以在链模型稳定后重新设计。
- 现有以 Container Tree 为真值的文档与测试必须通过实现切片逐项替换，不能用长期双写或运行时 fallback 兼容两种模型。
