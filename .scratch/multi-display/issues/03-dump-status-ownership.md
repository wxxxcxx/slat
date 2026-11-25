# 03: `dump` / `status` 说清每个窗口属于哪块屏的哪个 Space

Status: ready-for-agent

Blocked by: 01（归属显示器只有一条推导规则）

Requires: none

**需要构建：** 用户不读代码也能回答“这个窗口属于哪块屏的哪个 Space，为什么”。`dump` 的层级保持显示器 → Space → 窗口，但分组、`current` 与 Space 种类都使用同一份归属事实；`status` 给出屏级摘要与当前焦点显示器。本票按 spec Q1 的推荐默认实现；答复改变默认时随之修订。

- [ ] `dump` 的 Space 分组使用 spec §1.3 的唯一归属规则，与呈现几何一致。
- [ ] 每个 `DumpSpace` 标出它是不是所属屏的当前 Space，并标出种类（普通桌面 / 全屏应用 / 其他），全屏 Space 一眼可辨。
- [ ] 每个 `DumpWindow` 的 `space_id` 与它所在 Known Space 一致；live Space 归属不可读时输出 `null` 而不是猜测。
- [ ] `status` 每块屏列出 `DisplayID`、frame、是否活动、Space 数量、当前 Space；并单独列出当前焦点显示器。
- [ ] 焦点显示器不可读时明确写“不可读”，不回退成主屏冒充。
- [ ] 单屏与双 fake 显示器各有快照测试；JSON 与人类可读输出都断言同一组事实。
- [ ] `dump` 仍然只读缓存事实，不触发 AX 读或布局写。

## Answer

（实现后填写。）
