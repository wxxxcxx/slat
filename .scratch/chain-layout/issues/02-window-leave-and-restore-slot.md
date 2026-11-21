# 02: 窗口离开屏幕后按原槽位恢复

Status: resolved

Blocked by: 01 - Window Chain 成为布局真值并持久化 Slot Profile

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/chain-layout/evidence-02.json

**需要构建：** 用户关闭、最小化、隐藏应用、进入全屏或把窗口移出当前 Space 时，该窗口离开 Window Chain，后续窗口前移并按新槽位比例重塑；窗口重新出现时插回原槽位，原槽位已越界则追加并取得焦点。

- [x] 关闭、最小化、应用隐藏、进入全屏和离开当前 Space 都按离开屏幕处理，从当前 Window Chain 移除，而不是保留不可写的幽灵槽位。
- [x] 窗口离开时记住它在当前 Known Space 的最后槽位；恢复只影响该 Known Space。
- [x] 恢复时执行 `insert(clamp(lastSlot, 0..=链长))`；槽位越界时追加到链尾。
- [x] 恢复成功后焦点指向恢复窗口；同一轮多个恢复窗口的顺序稳定。
- [x] 关闭中间窗口后，后继窗口前移并立即按新槽位 profile 重塑；链与 profile 不发生身份绑定。
- [x] 焦点窗口离开后，优先选择同位置后继，再选择前任；平铺链为空时按既有规则回退到 Floating Layer 或 `None`。
- [x] 被隐藏、最小化、全屏或移出 Space 的窗口不被布局写入，也不出现在替身/把手的目标集合中。
- [x] 已有跨 Space、跨 Display 移动能力继续以 Window Chain 工作，目标 Space 接纳窗口后能恢复到正确槽位或追加。
- [x] EngineHost + scripted desktop 覆盖关闭中间窗口、恢复原槽、恢复越界、焦点回退和跨 Space 恢复；真实机器证据覆盖真实 helper 窗口的关闭/恢复边界。

## Answer

已实现 Window Chain 的离开与恢复语义：每个 Known Space 独立保存窗口最后一次占用的 Slot；单窗和同轮批量离开都会先快照原槽，再删除并让后继前移。恢复按 `insert(clamp(lastSlot, 0..=链长))` 执行，原槽越界时追加；同轮多个恢复窗口按原槽稳定排序，恢复路径会激活取得焦点的窗口。焦点离开时保持“同位置后继 → 前任 → Floating Layer → None”的回退顺序，并统一用 `LiveWindow::is_layout_writable()` 排除 hidden、minimized、fullscreen、off-screen 与非 normal layer 窗口。

EngineHost + ScriptedDesktop 已覆盖真实关闭中间窗口、恢复原槽、越界追加、同轮多次恢复、焦点回退、profile 驱动的后继重塑、后台 Space 批量离场和跨 Space 恢复；既有跨 Display 与 Space 移动测试继续通过。`w-code-review` 规范轴与规格轴复核后均无剩余高/中代码问题。

验收命令均通过：

```shell
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
```

Runtime commit: `c963e05f000e00fd0d37b1106499428ed55d206c`。

真实机器验收待补：本轮按用户要求未运行 `test-system` / `real-machine-regression`，不声明真实 helper 窗口关闭、隐藏、最小化、全屏或跨 Space 恢复边界为真机 PASS。

## Comments

- 2026-11-22: 首轮 review 发现同轮恢复排序、后台跨 Space 批量离场槽位快照与“关闭中窗”测试覆盖问题；均已修复并由双轴复核确认无剩余高/中代码问题。
- 2026-11-22: 真机 helper 窗口关闭/恢复边界仍待补证；本轮 deterministic、contract、fast/e2e 与 scripted desktop 证据不等同于真机 PASS。
