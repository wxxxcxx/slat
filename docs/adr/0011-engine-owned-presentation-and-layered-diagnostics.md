# 产品呈现规格归引擎，诊断按层分类

迁移后的 AppKit adapter 曾直接承载材料、颜色、层级、图标比例和 collection behavior。即使 Apple 类型没有泄漏到 domain，这仍把 Spool 的产品视觉与策略藏进了能力层，违反 `System Capability Layer` 的边界。与此同时，engine、desktop、capture 与 IPC 共用无 category 的诊断实现，无法从日志判断失败来自哪一层。

决定：

1. `spool-domain::presentation` 定义纯值 `StandInPresentationSpec`、`FocusBackdropPresentationSpec` 与 `InteractionPresentationSpec`，覆盖材质、blending、state、window level、collection behavior、颜色和比例；Slot Drag Handle、源 Slot 高亮、有效目标轮廓与 hover active 轮廓也属于该 interaction spec。
2. `spool-platform` 只负责把显式 spec 映射成 AppKit 对象；禁止在替身、焦点、拖拽或分割把手 adapter 内硬编码产品视觉常量。
3. 诊断事件统一写 subsystem `com.spool` 与 category `engine`、`desktop`、`capture`、`ipc`、`diagnostics`；daemon 为不同层装配独立 reporting 实例。

## 考虑过的方案

- **继续让 platform 拥有视觉常量**：否决。机械 guard 无法区分通用窗口原语与产品策略，下一次改主题仍会在业务层和平台层之间分裂。
- **让 domain 暴露 AppKit 枚举**：否决。会破坏 Apple token 隔离与纯 Rust 测试边界；domain 只持有窄的语义值，平台负责翻译。
- **只给日志正文加来源字段**：否决。category 必须是一等端口事实，才能按层过滤与给不同层注入不同 sink。

## 后果

- 调整替身、气泡、拖拽光圈、Slot Drag Handle 或 Slot 目标反馈视觉只需改 domain spec 与统一映射。
- `scripts/check-workspace` 拒绝 product visual token 回到 platform adapter。
- 日志查询可按 `subsystem == "com.spool" AND category == "capture"` 等条件归层。

## 修订一：增加 `standin-space` category

> 2026-11-23：由 ADR-0024「替身 Space 错位靠销毁重建收敛，不做迁移」触发。

原来的五类 `engine` / `desktop` / `capture` / `ipc` / `diagnostics` 无法表达「Spool 自有呈现事实与 engine 真值的对账结论」：它既不是系统事实读取（desktop），也不是布局引擎自身的写入结果（engine），更不是截图 worker 的失败（capture）。替身 Space 错位的发现、销毁、重建与放弃需要一条可按 `category == "standin-space"` 过滤的独立日志线。

因此 category 表扩为六类，新增 `standin-space`；诊断级别保持既有五档 `fault / error / notice / info / debug`，不新增第六档。daemon 为呈现宿主装配独立的 reporting 实例，不复用 engine sink。
