# 02: 窗口离开屏幕后按原槽位恢复

Status: ready-for-agent

Blocked by: 01 - Window Chain 成为布局真值并持久化 Slot Profile

Requires: macos-27, accessibility, screen-recording

**需要构建：** 用户关闭、最小化、隐藏应用、进入全屏或把窗口移出当前 Space 时，该窗口离开 Window Chain，后续窗口前移并按新槽位比例重塑；窗口重新出现时插回原槽位，原槽位已越界则追加并取得焦点。

- [ ] 关闭、最小化、应用隐藏、进入全屏和离开当前 Space 都按离开屏幕处理，从当前 Window Chain 移除，而不是保留不可写的幽灵槽位。
- [ ] 窗口离开时记住它在当前 Known Space 的最后槽位；恢复只影响该 Known Space。
- [ ] 恢复时执行 `insert(clamp(lastSlot, 0..=链长))`；槽位越界时追加到链尾。
- [ ] 恢复成功后焦点指向恢复窗口；同一轮多个恢复窗口的顺序稳定。
- [ ] 关闭中间窗口后，后继窗口前移并立即按新槽位 profile 重塑；链与 profile 不发生身份绑定。
- [ ] 焦点窗口离开后，优先选择同位置后继，再选择前任；平铺链为空时按既有规则回退到 Floating Layer 或 `None`。
- [ ] 被隐藏、最小化、全屏或移出 Space 的窗口不被布局写入，也不出现在替身/把手的目标集合中。
- [ ] 已有跨 Space、跨 Display 移动能力继续以 Window Chain 工作，目标 Space 接纳窗口后能恢复到正确槽位或追加。
- [ ] EngineHost + scripted desktop 覆盖关闭中间窗口、恢复原槽、恢复越界、焦点回退和跨 Space 恢复；真实机器证据覆盖真实 helper 窗口的关闭/恢复边界。
