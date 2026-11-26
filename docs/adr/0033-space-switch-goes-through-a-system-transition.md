# 切 Space 必须走系统真实过渡：私有 set 不留降级路径

> Status: Accepted. 2026-11-25. 修订 2026-11-27：新增三种可配置的 Space 过渡模式，并更正两处与真机原型不符的事实。
> 实现见 item #56（分支 `wxxxcxx/space-restore-bug`）；模式设计见 [spec-108](../../.scratch/space-switch-animation/spec.md) 与 [原型真机证据](../../.scratch/space-switch-animation/prototype.md)。

`crates/spool-platform/src/skylight.rs:225` 的 `switch_space` 目前只调用私有
`SLSManagedDisplaySetCurrentSpace`。这个调用只改显示器「当前 Space」这一个指针，不维护
WindowServer 正在合成的 Space 集合；于是源 Space 的整条窗口列表（连同它自己的 WindowServer
菜单栏）继续被合成到当前屏上，目标 Space 的窗口也同时显示。owner 用 `alt+1`
（`switchSpace` 热键，默认绑定 Space 1）确定性复现了「两个 Space 的窗口全叠在一起」。
现有回读只检查 `current_space == target`，而这次部分写入恰好能让这一条通过，所以
`switch_space` 仍然返回 `Switched`。

## 决策

切 Space 一律走**系统真实过渡**，让 macOS 自己更新显示集合：

- **默认系统动画（`system`）**：合成 `Ctrl+Fn+←/→` 键盘事件（`HIDEventTap`），让 macOS
  播放自己的 Space 过渡。真机原型实测约 600 ms 的连续动画，菜单栏 distinctX 70–76，
  delta=2 时系统把两次键击合并成贯穿两个 Space 的一段动画（不叠加时长）。
- **配置可选拉伸 swipe（`stretch`）**：仍合成系统手势事件（私有 CGEvent 字段，
  `SessionEventTap`），但把 began → changed → ended 改为 began + N 个带**递增 progress**
  的 changed + ended，按配置的毫秒数播放（默认 250 ms）。每一步是 `DockControl(30)`，
  后面紧跟 `Gesture(29)` companion 事件，并在 CGEvent 字段 `4205` 里带一份序列化的原始
  IOHID payload（28 字节 queue header + 40 字节 fluid-touch gesture，ended 相位再追加
  28 字节 velocity）。macOS 27 的 Dock 会静默丢弃不带这两样的合成 swipe；payload、ended
  相位的 fling velocity（±9999）取自真机实测通过的构造
  （`.scratch/space-restore-bug/gesture-landing.md`）。**progress 必须递增到接近 0.9**
  （`easeInOut`，16 ms 间隔）；恒定 0.1 只得到静止的中间偏移，不是动画——这是原型的
  关键发现，取代原文「progress ±0.1」的构造描述。
- **配置可选瞬时（`instant`）**：沿用原先的单组 began → changed → ended、progress 固定
  ±0.1（原型 T=0 基线：仅 1 帧瞬态、读回 69–79 ms）。仍走系统过渡与读回判据；
  「瞬时」只是不刻意拉伸动画，不是绕道私有 set。
- 三种模式由**一个显式枚举配置键** `spaceSwitchAnimation`（`system` / `stretch` /
  `instant`）选择，默认 `system`；`spaceStretchDurationMs`（整数 0..=1000，默认 250）只
  对 `stretch` 生效。默认值从瞬时改为系统动画是有意的行为变更（owner 决定），
  配置经 ADR-0036 的单一校验器归一（见 spec-108）。
- **步数**由该显示器自己的 Space 顺序算出：目标下标减当前下标，正数向右、负数向左，
  为 0 时是 `Noop`；目标 Space 不在该显示器的列表里时明确失败。实现取自归档
  `a5be4b71:archive/src/manager.rs:177–276`。
- **不保留** `SLSManagedDisplaySetCurrentSpace` 作为降级路径。手势不可用或读回校验
  不通过时，明确失败并记诊断。

## 校验判据

切换后必须同时满足两条，且都在有界等待内成立：

1. 该显示器的 current Space 已到达目标；
2. on-screen 窗口列表里不再同时出现两个不同 Space 的 WindowServer 菜单栏。

只有第一条成立时，证据只够说明指针动了，不够说明显示状态正确。任一读取失败按失败处理：
读取失败不是「没有变化」（ADR-0032）。

## 为什么不保留私有 set 作为降级

`SLSManagedDisplaySetCurrentSpace` 不是「更快的等价路径」，而是一次**部分写入**：它能满足
「current Space 等于目标」这条回读，却恰好留下本 ADR 要消除的显示状态。降级路径只会在系统
过渡失败时被选中，而那正是显示集合最不可信的时刻；把最不可靠的写入安排在状态最不明的时刻，
再用一条部分写入本身就能伪造的判据宣布成功，等于把失败包装成 `Switched`。

校验一旦包含第二条判据，私有 set 无论成功与否都过不了它；所以它不是降级路径，只是
「不报告失败」的手段。宁可这一次切不过去——用户看得见，可以再按一次——也不要切过去之后
让两个 Space 一起显示：后者用户无法分辨哪些窗口属于哪个 Space，后续对账与 Space 事实也会
一起被污染。这符合 ADR-0032 的「失败向前」：只完成一部分的写入不是「已经到位」，失败留下
诊断，把处理交给下一次用户动作或下一次程序动作。

## 考虑过的方案

- **补齐 `SLSShowSpaces` + `SLSHideSpaces` + `SLSManagedDisplaySetCurrentSpace` 三件套**：
  否决。这些私有符号在 SIP-on 普通进程里是否生效没有实测
  （`docs/reference/macos-window-management-api-capabilities.md` §3.5 把它们列为
  SA payload 才调用的私有 API）；而且「Show 成功、Hide 失败」恰好会制造同一个 bug。
- **保留私有 set 作为手势失败时的降级**：否决。它就是本 bug 的根因，理由见上一节。
- **用 AppleScript 或无 API 驱动 Mission Control**：否决。没有可用的公开入口。

## 后果

- 需要 Accessibility 授权：手势与键盘都是合成事件。未授权时切换明确失败并记诊断，
  而不是绕道私有 set。
- 私有 CGEvent 字段、字段 `4205` 的 payload 字节布局与系统手势的私有语义随 macOS 升级可能失效。失效表现为明确失败
  （读回校验不过），不会静默产生错误的显示状态。
- 切换有过渡成本，比直接 set 慢；换来的是显示状态正确。
- 每次切换多几条 SLS 读（显示器 Space 列表、current Space、on-screen 窗口列表），
  用于算步数与校验。
- 修订（2026-11-27，原型实测）：把 `com.apple.symbolichotkeys` 的 79/81 `enabled` 改为 0
  后，合成 chord **仍然成功切换**（603/580 ms、读回 `Switched`、无双菜单栏）。原文
  「用户关闭快捷键时读回校验失败、按失败处理」的假设不成立，**不能把快捷键关闭当作
  读回判据能捕获的失败**。可能原因是合成 HID 事件绕过 symbolic hotkey 的 enabled 检查，
  或 WindowManager 缓存到重新登录；实验设置已逐字节还原。用户**改键**场景未实测，
  列为待人工验收；不因此新增或放宽读回判据。
- 拉伸 swipe 的时长可调范围只验证了 120/250/400 ms；上界 1000 ms 与 delta=2 的
  easeInOut 重复稳定性未经真机确认，见 spec-108 的开放问题。
- 现有 `RM-SPACE-001` 的 Pass 只读 current/active Space，区分不了指针切换与真实过渡；
  实现票必须把本 ADR 的两条判据带进真机 case，否则用例会继续在坏实现上通过。
