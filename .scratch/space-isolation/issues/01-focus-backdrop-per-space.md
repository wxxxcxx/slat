# 01 — 聚焦气泡按 Space 独立保存与复用

Status: resolved
Blocked by: —

Type: task

## 目标

每个 Space 拥有自己的聚焦气泡窗口。切换 Space 时，旧 Space 的气泡随 Space 隐藏，目标 Space 的气泡随 Space 显示；切回来时复用原窗口，不出现短暂的错误气泡，也不经过 `hide → 重建 → show`。

## 背景

真机现象：切换 Space 时，气泡会突然出现然后消失。

根因有三处：

1. `FocusBackdropWindow` 使用 `.canJoinAllSpaces`，同一个气泡窗口会进入所有 Space。
2. `FocusBackdrop` 只持有一个窗口，无法表达每个 Space 的独立容器焦点与几何。
3. `adoptPendingSpace()` 在换树前调用 `hideBackdrop()`，把旧气泡显式隐藏。

## 修复

- `FocusBackdrop` 改为 `SpaceID → FocusBackdropWindow` 的懒创建映射，同一 Space 始终复用同一窗口。
- 气泡窗口使用 `[.transient, .ignoresCycle]`，不再加入所有 Space。
- Space 切换不再隐藏气泡；暂停与退出仍通过 `hideAllBackdrops()` 隐藏全部窗口。
- 浮动焦点、全屏等单 Space 隐藏规则仍只作用于当前 Space 的气泡。

## 测试

- 气泡窗口不含 `.canJoinAllSpaces`，含 `.transient`，不进入 Mission Control。
- A→B→A 只创建两个窗口；返回 A 时复用第一次创建的窗口，不创建第三个。

## 真机验收

尚未执行。步骤：

1. Space A 有聚焦容器与气泡，切到 Space B。
2. 切换过程中不得在 B 看到 A 的气泡闪现。
3. B 显示自己的气泡；切回 A 时立即恢复 A 的原气泡。
4. 反复切换，确认气泡数量不增长、位置不跳动。

## Answer

根因：气泡窗口设置 `.canJoinAllSpaces`，且全局只有一个实例；Space 切换又会显式隐藏它，于是形成“错误 Space 闪现后消失”的链路。修复后按 `SpaceID` 懒创建并复用窗口，使用 `.transient` 单 Space 亲和性，切换时不再隐藏。

真机验收：2026-11-14 在启动新 daemon 后实际切换 Space，用户确认“现在感觉没有问题了”。`swift test`：252 tests / 45 suites 全绿。
