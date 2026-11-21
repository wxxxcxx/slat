# 05: 统一 Space/display 私有读取并固定点命中语义

Status: resolved

**需要构建：** 当布局需要窗口的 Space、显示器或指针下窗口事实时，系统能力层统一通过能力入口读取并校验；私有能力缺失时回退公开路径，点命中优化只有在保持完整层序契约时才启用。

**阻塞于：** 01 - 建立 WindowServerAccess 并打通单窗口 frame 私有读取；02 - 增加批量 live-window 读取并迁移布局热路径


- [x] 窗口 Space membership 与 display 归属可由批量快照提供，减少同一趟布局的分散查询。
- [x] 私有 Space/display 读取失败时回退现有公开读取，缺失与“无成员”保持可区分。
- [x] `SLSFindWindowAndOwner` 只提供 topmost window 时，不得替换 `windowIDs(at:)` 的完整从前到后层序契约。
- [x] 若点命中快速路径不能保持完整层序，生产实现保持现有 CG 路径，并有测试固定该决定。
- [x] 点命中能力不得改变容器命中、拖拽层序、浮动层或焦点判定。
- [x] 本轮不引入需要 SA/关闭 SIP 的 Space 写入或拓扑修改。
- [x] 测试覆盖多 Space、多显示器、无成员、私有失败回退和点命中语义。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

- `DesktopReading` 新增批量 `spaces(ofWindows:)` 与 `displays(ofWindows:)`，默认实现继续逐窗口委托，旧 fake 无需重写。
- `SystemDesktop` 的 Space membership 与 display ownership 优先经 `WindowServerAccess` 的批量入口读取；私有能力缺失时回退既有 `SLSCopySpacesForWindows` 单窗口路径和显示器几何归属。
- 批量 Space 结果用键是否存在区分“窗口读不到”和“空 membership”；空数组会原样保留。
- `WindowModel` 的一次对账只发起一次批量 membership 请求，不再为每个候选窗口分散调用。
- `windows(filter:on:)` 现在在传入 display 时按私有 display ownership 过滤。
- `SLSFindWindowAndOwner` 只能返回 topmost window，无法满足完整从前到后层序，因此生产 `windowIDs(at:)` 继续使用 CG `CGWindowListCopyWindowInfo` 路径。新增测试固定多窗口重叠时仍返回完整顺序，并用源码边界固定生产选择。
- 测试覆盖多 Space、多显示器、空 membership、缺失窗口、私有能力缺失、旧默认回退和点命中顺序。
- 2026-11-14 macOS 27.0.1、SIP-on 只读 smoke：两个现有普通窗口均返回 Space `311`，display 均为 `E92F715F-CCDC-44E8-9CFF-F80F7B16005A`。
- `swift test --package-path .`：285 tests / 49 suites，全绿。

未覆盖：Space 私有写与拓扑修改仍不在本轮范围。
