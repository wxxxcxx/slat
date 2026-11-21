# 01: Session 窗口集合观察与 1 秒轮询

Status: resolved

**需要构建：** Spool 能通过一个系统能力 port 持续观察整个用户会话的窗口存在性与 on-screen 状态；1 秒内发生窗口出现、消失或可见性变化时，只向 Layout Scheduler 产生一个幂等 Dirty Mark，普通无变化轮询不触发对账。

**阻塞于：** 无（可立即开始）


- [x] `SpoolOS` 提供一个小接口的 Session Window Set 观察 port，报告出现、消失和 on-screen 状态变化；调用方不需要知道 `CGWindowList` 或 Timer。
- [x] 生产 adapter 使用整个 session 的窗口元数据而不是只查屏上窗口；轮询间隔固定为 1 秒，并排除 Spool 自身进程、桌面元素和低于现有最小尺寸阈值的辅助窗口。
- [x] 快照未变化时不调用回调；查询失败时保留上一次有效快照、不产生空集合、不置脏，并留下可诊断记录。
- [x] `TilingCoordinator` 注入该观察 port；观察回调只调用 Layout Scheduler 的置脏入口，不直接执行对账。
- [x] 观察器跟 daemon 生命周期绑定：start 注册 Timer，stop 取消 Timer，停止后不再回调。
- [x] 普通点击和鼠标移动不再作为独立 Dirty Mark 来源；现有 AX 窗口事实仍保留为快速路径。
- [x] 测试通过可注入的 schedule 和 fake 观察器验证：无变化不置脏、单次变化置脏、多次变化合并、停止后不回调、查询失败不误删窗口。
- [x] 新增 ADR 或修订既有 ADR，记录 1 秒 session-wide 轮询的裁决、实测成本与适用边界。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不得下降，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支：合并提交 `46f81d4`（实现提交 `dc7af33`）。

- `SpoolOS` 新增 session-wide 窗口元数据观察 port 与 1 秒生产 adapter；快照不变不回调，查询失败保留旧快照并写诊断，合法空集合与失败可区分。
- `TilingCoordinator` 只把观察变化接到 `LayoutScheduler.setNeedsLayout()`；AX 窗口事实快速路径和 0.3 秒调度节拍保留，普通鼠标点击/移动没有新增独立置脏来源。
- observer 的 start/stop 与 coordinator 生命周期绑定，停止后不再回调。
- 新增 ADR-0011 修订 ADR-0010，记录 session-wide 轮询裁决、本机 `.optionAll` 约 4.924 ms/次（315 窗口）的成本及适用边界。
- 验证：`swift test` → 455 tests / 50 suites / 0 failures；测试声明数从 449 增至 455。

真机能耗、WindowServer 唤醒和 Instruments 证据仍按 ticket 06 验收，不在本票伪造结论。
