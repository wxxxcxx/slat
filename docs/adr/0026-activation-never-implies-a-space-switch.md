# 窗口激活不隐含 Space 切换：Spool 只在可见 Space 上激活，只有显式指定目标的命令才切换

macOS 的 `NSRunningApplication.activate` 会在系统设置
"When switching to an application, switch to a Space with open windows"（默认开启）下，
把用户带到被激活 App 的窗口所在的 Space。Spool 的 `WindowWriting::activate`
原本使用 `activateWithOptions(.ActivateAllWindows)`，于是"把焦点交给某个窗口"这个动作
同时隐含了一次不受 Spool 控制的 Space 切换。Spool 的受管窗口通常集中在同一个 Space
（本仓库真机观测中全部在 Space #1），因此任何一次激活都会把用户拉回那个 Space；
在全屏 Space 上表现为"点一下就跳回第一个 Space"。

决定把两件事拆开：

- **Window Activation 只负责把系统焦点交给一个已知窗口**，不代表任何 Space 变更。
- **Space 变更只能由显式指定目标的命令发起。** 方向导航（`focus` 各方向、
  `focus tiling/floating`、display focus 的链内解析等）永不切换 Space：
  目标窗口不在 Visible Space 时视为「找不到窗口」，不激活、不切换，只记诊断；
  指针路径同样不激活跨 Space 的替身，因为点击是对当前可见内容的操作。
  只有 `space switch`、`space move --follow` 这类用户点名 Space/目标的命令
  走既有 `SpaceSwitching::switch_space` 路径显式切换。
- 任何一次激活前都必须用实时 `spaces_of_window` 确认目标窗口属于一个 Visible Space；
  实时 Space 读取失败或为空时**不激活**（fail closed）。
- 激活不再请求 `.ActivateAllWindows`，只抬目标窗口；聚焦语义仍由
  `AXRaise` + `AXMain` + `AXFocused` 保证。

判据：`ActivateAllWindows` 对调用方的唯一必要效果是"目标窗口获得焦点"，
而该效果已由后续 AX 动作完成；它额外带来的"抬升同 App 全部窗口"既无人消费，
又会扩大跨 Space 副作用面。可见 Space 判据用 `DesktopReading`，不下沉进
`spool-platform` 的 writer，保持平台 adapter 与 Space 策略解耦。

## 考虑过的方案

- **继续依赖 macOS 的隐式激活切 Space**：否决。是否切换取决于用户系统设置，
  行为不可预测；且目标 Space 由 App 的窗口分布决定，而不是用户当前操作的上下文。
- **方向导航跨 Space 时切换过去再激活**：否决（2026-11-23 owner 修订）。
  方向导航应当只作用于用户看得见的 Space；目标不在可见 Space 就是"找不到窗口"，
  切换会替用户改变上下文。
- **跨 Space 时不激活、只改焦点状态**：否决。用户会看到焦点状态变了但键盘输入
  还在旧窗口，违背"焦点必须可操作"的既有语义。方向导航因此在引擎里就只在
  可见 Space 链内解析，激活守卫的拒绝只是实时归属与引擎不一致时的兜底。
- **在全屏 Space 上硬跳过激活**：否决。替身绑定在各自 Space，不会出现在全屏 Space，
  "全屏 + 替身同时可见"并不存在；真实成因是替身命中缺少 Space 守卫
  （`stand_in_at` 按所有 Space 的 `presented_rects` 命中，命中即激活），引擎 adopt
  滞后只是加重条件。用可见 Space 判据 + fail closed 已覆盖，特判全屏只会掩盖真实条件。
- **在 `spool-platform` 的 writer 内部做 Space 判断**：否决。writer 是 Space 无关的
  窗口写入 port；把 Space 策略放进去会让平台 adapter 依赖桌面读数，破坏分层。
- **只在指针路径修，命令路径保持现状**：否决。命令路径（状态栏菜单/CLI/热键）
  同样会在别的 Space 触发跳转，且它是无竞态、最直接的一条。
- **保留 probe 的 `ActivateAllWindows`**：否决。probe 跑在真实桌面上，同样能造成
  跨 Space 抬升；现有 probe 只断言 App 激活或 focused window，不依赖抬升全部窗口。

## 后果

- 所有 daemon 激活点在调用 `WindowWriting::activate` 前共享同一条 Space 不变式；
  目标在 Visible Space 时的激活结果与改动前一致。
- 方向导航在目标不属于可见 Space 时不切换、不激活，只留下一条诊断；只有显式指定
  目标的命令（`space switch`、`space move --follow`）才会 `switch_space`。
- 指针命中的替身若属于不可见 Space，不再参与激活或拖拽；读取失败时行为是"什么都不做"。
- `check_and_update_focus` 不再把 `engine.current_space` 指向不可见 Space，
  当前树、气泡与分割把手只跟随可见 Space。
- 回归测试停在 `EngineHost` 的既有测试 seam（`TestDesktop` 的 `active_space` /
  `spaces_of_window`）；"用户不再被弹走"必须由带证据的真机 case 证明，
  缺 profile 时记为 `BLOCKED`。
