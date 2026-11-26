# AXWindows 对 Orca / Ghostty 返回空数组：诊断

> **2026-11-26 注：** CLI 入口已合并为 `spool status --windows`；RPC 方法 `dump` 保留。下文命令拼写为当时记录。

> 2026-11-25 13:38–13:58 CST。分支 `wxxxcxx/axwindows-empty`，基 main `55f8c0d2`。
> 机器：macOS 27.0.1（26A434），arm64，单显示器 1920×1080（Mi Monitor）。
> 方法：只读。只用 AX 读、`CGWindowListCopyWindowInfo`、SkyLight 的 Space 查询与 `spool dump/tree/status`；
> 没有点按、没有移动 / 最小化 / 关闭任何窗口、没有切 Space、没有重启或停止 daemon。
> 测量期间另一个验证 worker 在桌面与 daemon 上活动（见 §6 的环境噪声）。

## 0. 结论

1. **不是 Orca / Ghostty 的特例，也不是 Electron / 自绘窗口的问题。** `AXWindows` 返回的是
   **「该应用在当前活动 Space 上、WindowServer 报告 on-screen 的窗口」这个子集**，不是应用窗口全集。
   当应用的所有窗口都在别的 Space（或被最小化 / 隐藏）时，它会**成功返回空数组**（code 0），
   这是 macOS 的合法答案，不是错误、不是超时、不是权限。
2. **同一窗口元素仍然可达、facts 仍然可读。** `AXFocusedWindow` / `AXMainWindow` 在 `AXWindows`
   为空时照样返回该窗口的 `AXUIElement`，`_AXUIElementGetWindow` 能解析出 CGWindowID，
   `AXRole/AXSubrole/AXTitle/AXPosition/AXSize/AXCloseButton/IsAttributeSettable` 全部正常。
   所以空的只是**枚举**这一个属性，窗口本身没有坏。
3. **对 Spool 的实际影响是「facts 缺失 + 写入找不到元素 + 观察者注册不到窗口」，不是窗口消失。**
   CG 仍是 inventory，窗口不会从快照或树里掉出去（ADR-0032 也明确保护已有链成员）；
   但整代快照没有这些窗口的 facts、`locate_window` 返回 `None`、observer 不会为它们注册通知，
   而 `AXWindows` 的空结果**不产生任何错误记录**，所以诊断上无从区分「没有窗口」和「这次读不到」。

一句话：**把 `AXWindows` 当成「当前 Space 的窗口清单」，不要当成「应用窗口全集」；
空数组必须被当成「这一代没有枚举到」，直到 CG 证明这个应用确实没有窗口。**

## 1. 复现与界定

### 1.1 会话中的自然翻转

本次会话里另一个 worker 把当前 Space 从 **#1** 切到 **#3987**（Ghostty 的 Space）。同一台机器、
同样的应用、相隔几分钟，`AXWindows` 的行为完全翻转——这比人为切 Space 更干净，且我全程只读。

**A. Space #1 活动时（13:40–13:47，12 次采样、间隔 200 ms）**

| 应用 | pid | CG 真实窗口（layer 0） | 窗口所在 Space | on-screen | `AXWindows`（12 次） | code | `AXChildren` | `AXFocusedWindow` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Orca** | 47110 | 1（1920×1050） | 3794（非当前） | 0 | **0 ×12** | 0 | 2（只有 AXMenuBar ×2） | 0 / wid 179858 |
| **Ghostty** | 1021 | 5 | 3987 ×3、1 ×1、未映射 ×1 | 0 | **0 ×12** | 0 | 1（只有 AXMenuBar） | 0 / wid 183472 |
| Ghostty | 14071 / 14976 / 15267 | 各 2 | 1（非当前） | 0 | 0 ×6 | 0 | 1 | -25212 |
| Terminal（基线） | 53953 | 1（839×1020） | 1（当前） | 1 | **1 ×12** | 0 | 2（AXWindow + AXMenuBar） | 0 / wid 182650 |
| Activity Monitor（基线） | 1023 | 1（740×601） | 1（当前） | 1 | **1 ×12** | 0 | 2 | 0 / wid 98 |
| Telegram（基线） | 1019 | 1 | 1（当前） | 1 | 1 ×12 | 0 | 3 | 0 / wid 74 |
| FlClash（基线） | 37879 | 1 | 1（当前） | 1 | 1 ×12 | 0 | 3 | 0 / wid 2776 |
| Notification Center | 1077 | 0 个 layer-0（面板层） | 当前 Space | — | 4 ×12 | 0 | 5（AXWindow ×4） | -25212 |
| magpie / UU远程 / OPPO 互联 | — | 各 1–2 | 1（当前） | **0**（不可见） | 0 ×6 | 0 | 2（只有 AXMenuBar） | -25212 |
| Antigravity | 39465 | 1 | 未映射 | 0 | -1 ×6 | **-25211** | — | -25211 |

**B. Space #3987 活动时（13:50–13:56，同一批应用）**

| 应用 | Space | on-screen | `AXWindows`（12 次） | code | `AXChildren` | `AXFocusedWindow` |
| --- | --- | --- | --- | --- | --- | --- |
| **Ghostty 1021** | 3987 ×3（当前） | **3** | **3 ×12** | 0 | 4（3 × AXWindow + AXMenuBar） | 0 / wid 183472 |
| Terminal | 1（非当前） | 0 | **0 ×12** | 0 | 1（只剩 AXMenuBar） | **0 / wid 182650** |
| Activity Monitor | 1（非当前） | 0 | **0 ×12** | 0 | 1（只剩 AXMenuBar） | **0 / wid 98** |
| Orca | 3794（非当前） | 0 | **0 ×12** | 0 | 2（只有 AXMenuBar ×2） | 0 / wid 179858 |
| Ghostty 14071 / 14976 / 15267 | 1（非当前） | 0 | 0 ×5（回路） | 0 | 1 | -25212 |

关键细节：Ghostty 1021 在 Space #3987 活动时持有 **5 个真实 layer-0 窗口**，其中 3 个在 #3987
且 on-screen、1 个在 #1（wid 174804，不可见）、1 个 Space 未映射（wid 182435）。
`AXWindows` 返回的是 **3**，正好是当前 Space 上 on-screen 的那 3 个——不是 0，也不是 5。
这说明该属性是**按 Space/可见性过滤后的清单**，而不是「有 / 没有」的二值。

### 1.2 稳定性与耗时

- Orca 与 Ghostty 在各自「没有真实窗口出现在活动 Space 的 on-screen 清单里」的状态下，
  `AXWindows` **稳定返回空**：12/12、20/20 次都是 `code = 0`，没有一次成功返回非空、
  也没有一次报错。
- 空读本身很快：Orca 中位 **133 µs**、Ghostty 中位 **212 µs**（20 次），与 survey 里 `AXWindows`
  的 75 µs 中位同一量级。**不是超时、不是挂起**。
- 不是「时而空」：在同一个 Space 状态下 12 次采样完全一致；翻转只发生在 Space 切换时。

### 1.3 紧回路

把「`AXWindows` 空不空」和「该应用有没有当前 Space 上的 on-screen 真实窗口」对照，
得到一条 5 秒内可重复的判据（脚本见 §5；下面是摘录）：

```
OK   Ghostty        windows=5 onActive=3 spaces=[1, 3987] counts=[3,3,3,3,3] codes=[0] -> expected non-empty
OK   Orca           windows=1 onActive=0 spaces=[3794]     counts=[0,0,0,0,0] codes=[0] -> expected empty
OK   Terminal       windows=1 onActive=0 spaces=[1]        counts=[0,0,0,0,0] codes=[0] -> expected empty
OK   Activity Monitor windows=1 onActive=0 spaces=[1]      counts=[0,0,0,0,0] codes=[0] -> expected empty
OK   magpie / UU远程 / OPPO 互联 ...                        counts=[0,0,0,0,0] codes=[0] -> expected empty
OK   Antigravity    ...                                    codes=[-25211] -> AX error, outside the empty-array rule
PASS: AXWindows emptiness tracks the active Space for every app
```

17 个 pid（含 4 个 AutoFill、loginwindow 与多个 Ghostty 实例）全部符合；唯一的例外是 Antigravity 的
`-25211`（apiDisabled），那是**错误码**，不是「成功但空数组」，属于另一类问题。

## 2. 机制

### 2.1 判据

> **`AXWindows` 只包含该应用「WindowServer 当前报告 on-screen、且位于活动 Space」的窗口。**
> 其他窗口（在别的 Space、被最小化、被隐藏）不出现；应用仍有这些窗口，其他属性照样能读到。

这不是 Apple 文档写明的契约，是经验事实。本仓库、本机早就有一次受控实验：

- `.scratch/standin-spaces/issues/02-startup-does-not-tile.md:18`：
  「在 Space 131 上读 Orca/OPPO/Chrome/Telegram 的 `AXWindows`，四个应用全部返回 **0 个窗口**；
  Finder 返回 1 个但 `_AXUIElementGetWindow` 拿到的 ID 不是目标窗口。**切到它们所在的 Space 1 之后，
  同一批查询全部命中。**」
  这与本次观察到的 Ghostty 0 → 3、Terminal 1 → 0 是同一现象，只是方向相反。

外部也有同样的复现（社区反向工程，不是 Apple 契约）：

- trycua/cua #3458：所有窗口都在别的 Space 的应用（Safari/Chrome/TextEdit）`AXWindows` 为 0，
  但 `AXMainWindow`/`AXFocusedWindow` 仍返回窗口；把窗口移到当前 Space 后恢复。
- openclaw/Peekaboo #1154：`AXWindows` 成功返回空数组，而同一窗口可从 `AXFocusedWindow` 拿到。

### 2.2 排除项

| 假设 | 观测 | 结论 |
| --- | --- | --- |
| 应用框架 / 自绘窗口（Electron、Chromium、libghostty） | Ghostty 是原生 AppKit（窗口是 `AXStandardWindow`，见 2.3）；magpie/UU远程/OPPO 也复现；外部报告里 Safari 也复现 | 排除 |
| 非标准窗口结构（无标题栏、RemoteView、AXUnknown 子元素） | 通过 `AXFocusedWindow` 拿到的 Orca / Ghostty 窗口都是 `AXStandardWindow`，有 `AXCloseButton/AXMinimizeButton/AXFullScreenButton`、`AXPosition/AXSize` 可读且 settable | 排除 |
| 应用不在前台 | `AXWindows` 为空时 **Ghostty 1021 就是 frontmost**（`NSWorkspace.frontmostApplication`），`AXHidden=false`、未终止 | 排除 |
| 应用被隐藏 | 所有被测应用 `AXHidden=false`；`NSRunningApplication.isHidden=false` | 排除 |
| 超时 / 无响应 | 空读 133–270 µs、`code=0`；同进程其他属性（`AXFocusedWindow`、facts）全部秒回 | 排除 |
| AX 权限 | `AXIsProcessTrusted=true`；Window Server 的 `-25204` 是系统级现象，Antigravity 的 `-25211` 是单应用 apiDisabled | 排除（本问题） |
| `AXEnhancedUserInterface` | Orca=true、Ghostty 不同实例 true/false 都有；Telegram=true 正常返回 | 排除 |
| Rosetta / 架构 | Ghostty 是 universal binary（同时含 x86_64 与 arm64 slice）；Orca 与 Ghostty 现象完全一致 | 排除 |
| `AXChildren` 递归能找到窗口 | 空态下应用的 `AXChildren` 只有 1–2 个 `AXMenuBar`，没有任何 `AXWindow`；递归也找不到 | 排除（不是替代路径） |
| `_AXUIElementCopyWindowList` | 该符号在 macOS 27 的 HIServices **不存在**（见 §4.6） | 排除 |
| 「成功但空数组 = 应用没有窗口」 | 同应用的 `AXFocusedWindow` 返回窗口、`_AXUIElementGetWindow` 解析出 CGWindowID、facts 可读；CG 也看得见 | 排除 |

### 2.3 两个应用各自的窗口结构

两者都**不是**非标准窗口：

- **Ghostty 1021**：`AXFocusedWindow` / `AXMainWindow` → `wid=183472`、`AXRole=AXWindow`、
  `AXSubrole=AXStandardWindow`、`AXTitle="~"`、`AXPosition/AXSize/AXCloseButton` 全部 code 0、
  `AXPosition/AXSize` settable；子元素 8 个（3 × `AXGroup`、3 × `AXButton`、`AXImage`、`AXStaticText`）。
  原生 AppKit + libghostty 自绘内容，窗口级 AX 完全健康。
- **Orca 47110**：同样的 `AXWindow/AXStandardWindow`、`AXTitle="Orca"`、按钮与位置可读；
  但子元素只有 **1 个 `AXGroup`**。这是 Electron/Chromium 的**懒加载 a11y**：应用元素的
  `AXManualAccessibility` 存在且读回 **false**，渲染进程的内容树没有构建。
  注意：这只影响**窗口内容**，不影响窗口本身，也**不是** `AXWindows` 为空的原因
  （窗口列表来自原生 NSWindow，与渲染树无关；本次 Orca 与 Ghostty 同时为空，而 Ghostty 并没有
  这个属性）。

## 3. 用户可见影响（结合现有代码）

### 3.1 `window_snapshot`：窗口不会消失，但整代没有 facts

`capture()`（`crates/spool-platform/src/window_snapshot.rs:585`）的 inventory 来自
`cg::enumerate_all()`，不是 AX。窗口按 CG 事实保留在 `WindowSnapshot.windows` 里；
AX 只用于 enrichment：

```rust
let elements = match accessibility::window_elements(pid) { ... };
for element in elements {
    let Ok(Some(window_id)) = accessibility::window_id_of(&element) else { continue };
    match accessibility::read_facts(&element) { Ok(facts) => facts_by_window.insert(..), ... }
}
```

`window_elements`（`accessibility.rs:113`）把「数组为空」直接翻译成 `Ok(Vec::new())`，
所以这些窗口 **facts 缺失**、**不产生 `errors_by_pid` / `errors_by_window`**，
`WindowSnapshot` 本身也**不保留旧值**（旧值在另一层，见 3.2）。

### 3.2 dump / 保留事实：显示的是旧值

`publish()`（`window_snapshot.rs:273-300`）只对**这一代读到了 facts** 的窗口刷新
`recent_window_facts`；读不到的窗口保留上一代。`spool dump` 的 title / pid / onscreen
全部来自 `recent_window_snapshot`（`engine_host.rs:2352`），所以：

- Space #1 活动时（旧 daemon 59102），dump 里 Space #3987 的 3 个 Ghostty 窗口仍然显示
  `title="~"`、`onscreen=true`、`visible=false`——**那是上次 Space 活动时读到的保留事实**，
  而同一时刻 `AXWindows` 是空的。
- 这正是「读不到 facts 时看起来像旧值」的来源：窗口不会消失，但 dump 的标题/最小化态
  可能已经过期。

### 3.3 `live_window`：缺失 facts 被投影成「不可移动 / 不可缩放 / 无标题栏」

`accessibility::live_window`（`accessibility.rs:547`）在 `facts=None` 时把
`has_titlebar/is_movable/is_resizable/is_minimized/is_full_screen` 全部填 `false`、
`title/subrole/frame` 填 `None`。这些是 `LiveWindow` 的合法值，不是 Option，
所以下游看到的是「这个窗口没有标题栏、不能移动、不能缩放、没有最小化」。

`LiveWindow::has_accessibility_facts()`（`spool-domain/src/window.rs`）能识别这种形态，
ADR-0032 因此规定：

- **已在链里的窗口**：`classified == Floating && already_in_chain && !has_accessibility_facts()`
  → 保持 `Tiled`（`known_spaces.rs:1154-1166`）。**不会掉出链。**
- **第一次见到的窗口**：没有 facts 就只能是保守的 `Floating`；等下一次可读的 pass 再
  `classify == Tiled` 时插回链（`known_spaces.rs:1170-1180`）。**表现为延迟收养，不是永久丢失。**

### 3.4 `locate_window`：写入找不到元素

`locate_window`（`accessibility.rs:138`）同样只走 `AXWindows`。空数组 → `Ok(None)` →
`system_window_writer::element` 抛 `WindowWriteError::WindowNotFound`。受影响的写入：
`place`（移动 / 缩放）、`raise/activate`、`minimize`、`close`、`enter_fullscreen`、
`control_capabilities`（`accessibility.rs:247`）。

日常布局不会去写别的 Space 的窗口：写入前有 `LiveWindow::is_layout_writable()`
（`spool-domain/src/window.rs:60`）把关，它要求 `is_on_screen`；非当前 Space 的窗口在 CG 里
`is_on_screen=false`（`window.rs` 的注释明确把这条当作 off-Space 的事实）。风险集中在
**Space 切换/启动的过渡窗口**：CG 已经报告 on-screen、而 `AXWindows` 还没恢复的那一代，
写入会得到假的「窗口不存在」。ADR-0032「失败向前」+ 现有的 settled-mismatch 重试是
这一层的主要保护。

### 3.5 observer：注册不到窗口通知

`register_windows_in`（`system_observation.rs:370`）用 `window_elements(pid)` 枚举窗口，
对每个窗口 `AXObserverAddNotification`（moved/resized/miniaturized/deminiaturized/destroyed）。
`AXWindows` 为空时**一个窗口通知都不会注册**，而重注册只发生在：

- `observe_one` 首次观察该 pid 时（`system_observation.rs:203`）；
- `AXWindowCreated` 事件（`system_observation.rs:341`）。

`queue_observe` 对已在 `tracked_pids` 里的 pid 直接跳过（`system_observation.rs:612`）。
因此**如果 daemon 启动（或首次观察某应用）时它的窗口全在别的 Space，这个应用的窗口在
Space 切回来之后仍然没有通知注册**，直到它新建一个窗口。后果不是窗口消失，而是
`AXWindowMoved/AXWindowResized` 缺失 → 外部移动/缩放只能靠后续的写入、对账或事件兜底，
表现为反应变慢或几何纠偏滞后。这是本次诊断里最值得单独立项的一条。

### 3.6 诊断：空数组是静默的

空 `AXWindows` 既不是 `ReadError::Unavailable`，也不是 `AccessibilityDenied`，什么都不记。
survey 的结论 9 说「成功但空数组必须先当作读不到」——现在可以补上机制：
**它确实是「当前 Space 没有可枚举窗口」，但代码把它当成了「应用没有窗口」。**
`select_standard_windows`（`system_desktop.rs:104-131`）用
`standard.unwrap_or(window.layer == WindowLayer::Normal)` 兜底，所以窗口仍被接受，
但没有任何地方能说明这批窗口为什么没有 facts。

### 3.7 一个容易误读的旁证

`spool status` 的 `Active System Windows` 显示
`(Window list unavailable: AX window snapshot is warming is unavailable)`。这是
`SnapshotCacheState::valid_snapshot`（`window_snapshot.rs:190-205`）的**快照代次**
状态（warming / invalidated），不是本问题的空 `AXWindows`；不要把它当成证据。

## 4. 修法候选（未实现）

按「证据强度 × 风险」排序。

### 4.1 诊断先行：区分「空」与「没有」（推荐，最低风险）

在 `window_elements` / `capture` 里把 `AXWindows` 的三种结果分开：
`read(n)` / `empty while CG shows the app owns ≥1 real window` / `error`。
对第二种记一条 per-PID 的 `Unavailable("no window on the active Space")`
（或专门的 `enumeration_unavailable`），不要记成成功。

- 收益：`dump` / 日志 / 未来的 `spool status` 终于能回答「为什么这个应用没有 facts」。
- 风险：菜单栏型 agent（AutoFill、loginwindow 等）本来就没有窗口，会产生噪声——
  只在 CG 确实列出该 pid 的真实窗口（layer 0、>50×50）时记。
- 权限：无。

### 4.2 `AXFocusedWindow` / `AXMainWindow` 单窗口回退（已验证可行）

`AXWindows` 为空时，读 `AXFocusedWindow`，失败再读 `AXMainWindow`；用
`_AXUIElementGetWindow` 校验它确实属于该 pid 的一个 CG 窗口，然后 `read_facts`。

- 已验证：Terminal / Activity Monitor / Orca / Ghostty 在**窗口不在当前 Space** 时，
  这个路径返回的元素仍是 `AXStandardWindow`，`AXPosition/AXSize/AXTitle/AXCloseButton/
  IsAttributeSettable` 全部 code 0（本次实测，见 §1.1 与 §2.3）。
- 局限：**每个应用只能恢复一个窗口**。Ghostty 的 3 个窗口里只有 focused/main 那个能拿到
  facts；Orca 同理。对「用户正在看的那个窗口」足够，对整应用的 facts 不够。
- 风险：`AXMainWindow` 可能指向已关闭/不在 CG inventory 的窗口，必须用 CGWindowID 匹配；
  没有 focused/main 的应用（返回 -25212，如 magpie）无收益。
- 权限：无。

### 4.3 快照按 Space 过滤，别为不可枚举的应用付 AX 往返

`capture()` 对 CG 里出现的每个 pid 都读一次 `AXWindows`。对「所有窗口都不在当前 Space」的
pid，这次读注定是空。可以用引擎已经在用的 SkyLight Space 事实先判断，直接记
`facts unavailable (off-space)` 并跳过 AX。顺带减少每代快照的 AX 负载。

- 风险：Space 事实与 AX 可见性之间有时间差（切换瞬间），跳过可能把「刚要恢复」的代次
  也跳过；必须保证下一次 invalidate/重试会重新尝试，不能变成永久跳过。
- 权限：无（SkyLight 读取已有代码路径）。

### 4.4 observer：在 Space 激活 / 枚举恢复时重注册窗口

在 `ActiveSpaceDidChange`（`system_event_sources.rs:52-62/192` 已有通知与快照 invalidate）
之后，对已 `tracked_pids` 的应用重新 `register_windows(pid)`；或在某一代快照里
`window_elements` 从空变为非空时触发。

- 需要处理的细节：`register_windows_in` 现在对已有元素也会 `AXObserverAddNotification`，
  重复注册可能返回 `-25209`（already registered），而它用 `?` 传播错误会中断后面所有窗口；
  重注册路径应先跳过 `observation.windows` 里已有的 `element_key`。
- 风险：每次 Space 切换多一轮 AX 往返（每应用一次 `AXWindows` + 每窗口 5 次注册）；
  必须在 worker 线程做，不能阻塞主线程。
- 权限：无。

### 4.5 `AXUIElementCopyElementAtPosition`（不推荐作为通用回退）

公开 API，用窗口中心点反查元素。只在该窗口位于当前 Space 且该点没有被别的窗口遮挡时
才返回它；否则返回遮挡者或别的应用。坐标还要处理 CG 左上原点与 AX 的转换。

- 结论：只适合「focused 窗口连 `AXFocusedWindow` 都没有」的最后兜底，且必须校验
  `_AXUIElementGetWindow` 与目标 CGWindowID 相等。不建议进快照路径。

### 4.6 `_AXUIElementCopyWindowList`：不存在

在 macOS 27 的 HIServices 导出表里没有这个符号（`dyld_info -exports` 与 `dlsym` 均确认）。
同表里存在的是 `_AXUIElementGetWindow`、`_AXUIElementCreateWithRemoteToken`、
`_AXUIElementCopyHierarchy`。`CreateWithRemoteToken` 需要已有 token，不能从 CGWindowID
凭空造元素；`CopyHierarchy` 是未文档化的树遍历，大概率仍受同一个 AX provider 的
「当前 Space 可见性」约束，未经实验不应依赖。**这条候选可以划掉。**

### 4.7 Electron 的 `AXManualAccessibility`（不是本问题的修法）

Orca 的该属性存在且为 false。设为 true 可以让 Chromium 构建渲染进程的内容树
（现在窗口下只有 1 个 `AXGroup`）。但：

- 它**不改变** `AXWindows` 的 Space 过滤（Ghostty 没有这个属性也照样为空）；
- 它是对**别的进程**的写，会改变该应用的 a11y 行为与 CPU，且每次启动都要重设；
- 需要用户/产品层面的同意，不能作为快照的隐式副作用。

如果将来 Spool 需要 Electron 应用的**窗口内容**（而不只是几何），再单独设计。

### 4.8 建议

1. 先做 **4.1**（可观测性），让这个现象不再静默；
2. 做 **4.2**（单窗口回退），覆盖「用户正在看的窗口」；
3. 单独开票做 **4.4**（observer 重注册），这是唯一会造成持续功能缺失的一条；
4. **4.3** 视快照开销再决定；**4.5–4.7** 不进默认路径。

## 5. 复现

一次性只读脚本（Swift，编译后运行；不写任何东西、不移动窗口）。核心是「CG 真实窗口 →
Space 归属 → `AXWindows` 计数」三者对照：

```swift
import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

typealias CGSConnectionID = UInt32
@_silgen_name("CGSMainConnectionID") func CGSMainConnectionID() -> CGSConnectionID
@_silgen_name("CGSCopyManagedDisplaySpaces") func CGSCopyManagedDisplaySpaces(_ cid: CGSConnectionID) -> CFArray?
@_silgen_name("CGSCopyWindowsWithOptionsAndTags") func CGSCopyWindowsWithOptionsAndTags(
    _ cid: CGSConnectionID, _ owner: UInt32, _ spaces: CFArray, _ options: UInt32,
    _ setTags: UnsafeMutablePointer<UInt64>?, _ clearTags: UnsafeMutablePointer<UInt64>?) -> CFArray?

func copyAttr(_ e: AXUIElement, _ n: String) -> (Int32, CFTypeRef?) {
    var v: CFTypeRef?
    return (AXUIElementCopyAttributeValue(e, n as CFString, &v).rawValue, v)
}

let cid = CGSMainConnectionID()
let displays = CGSCopyManagedDisplaySpaces(cid) as? [[String: Any]] ?? []
var windowToSpace: [UInt32: UInt64] = [:]
var currentSpaces = Set<UInt64>()
for display in displays {
    let current = (display["Current Space"] as? [String: Any])?["id64"] as? NSNumber
    for space in display["Spaces"] as? [[String: Any]] ?? [] {
        guard let id = (space["id64"] as? NSNumber)?.uint64Value else { continue }
        if id == current?.uint64Value { currentSpaces.insert(id) }
        var setTags: UInt64 = 0, clearTags: UInt64 = 0
        let windows = CGSCopyWindowsWithOptionsAndTags(
            cid, 0, [NSNumber(value: id)] as CFArray, 0x7, &setTags, &clearTags) as? [UInt32] ?? []
        for w in windows { windowToSpace[w] = id }
    }
}

let info = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
struct RealWindow { var onscreen: Bool; var space: UInt64? }
var byPid: [Int32: (name: String, windows: [RealWindow])] = [:]
for e in info {
    guard let pid = e[kCGWindowOwnerPID as String] as? Int32, pid > 0,
          let id = e[kCGWindowNumber as String] as? UInt32,
          (e[kCGWindowLayer as String] as? NSNumber)?.intValue == 0 else { continue }
    let b = e[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let w = (b["Width"] as? NSNumber)?.doubleValue ?? 0
    let h = (b["Height"] as? NSNumber)?.doubleValue ?? 0
    guard w > 100, h > 100 else { continue }
    let name = e[kCGWindowOwnerName as String] as? String ?? ""
    byPid[pid, default: (name, [])].windows.append(RealWindow(
        onscreen: (e[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue ?? false,
        space: windowToSpace[id]))
}

var contradictions = 0
for (pid, entry) in byPid.sorted(by: { $0.value.name < $1.value.name }) {
    if pid == Int32(ProcessInfo.processInfo.processIdentifier) || pid == 419 { continue }
    let app = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(app, 0.5)
    var counts: [Int] = [], codes: [Int32] = []
    for i in 0..<5 {
        let (code, value) = copyAttr(app, "AXWindows")
        counts.append((value as? [AXUIElement])?.count ?? -1)
        codes.append(code)
        if i < 4 { Thread.sleep(forTimeInterval: 0.12) }
    }
    let onActive = entry.windows.filter {
        $0.onscreen && $0.space.map { currentSpaces.contains($0) } == true
    }
    let axError = codes.contains { $0 != 0 }
    let observedEmpty = !axError && counts.allSatisfy { $0 == 0 }
    let consistent = axError || (onActive.isEmpty == observedEmpty)
    if !consistent { contradictions += 1 }
    let spaces = Set(entry.windows.compactMap(\.space)).sorted()
    print("\(consistent ? "OK  " : "FAIL") \(entry.name) windows=\(entry.windows.count) "
        + "onActive=\(onActive.count) spaces=\(spaces) counts=\(counts) codes=\(Set(codes).sorted())")
}
print(contradictions == 0 ? "PASS: AXWindows emptiness tracks the active Space"
                           : "FAIL: \(contradictions) contradiction(s)")
```

编译与运行：

```sh
swiftc -O -swift-version 5 axwindows_space_loop.swift -o /tmp/axwindows_space_loop
/tmp/axwindows_space_loop   # exit 0 = 判据成立
```

单窗口 facts 的验证（§4.2 的依据）：对任一「`AXWindows` 为空」的 pid，取
`AXUIElementCreateApplication(pid)` 的 `AXFocusedWindow`，再读
`AXRole/AXSubrole/AXTitle/AXPosition/AXSize/AXCloseButton` 与
`_AXUIElementGetWindow`。本次对 Terminal（wid 182650）、Activity Monitor（wid 98）、
Orca（wid 179858）、Ghostty（wid 183472）全部返回 code 0 且 subrole = `AXStandardWindow`。

## 6. 环境噪声与 caveat

- **Space 不是我切的。** 13:47 左右另一个 worker 把当前 Space 从 #1 切到 #3987，正好形成
  §1.1 的前后对照。我全程只读；没有点按、没有移动 / 最小化 / 关闭窗口、没有切 Space
  或重启 daemon。
- **daemon 重启了几次。** 观察期间 `spool run` 的 pid 从 59102 → 74007（13:53:43）→ 74857
  （13:55:48），不是我发起的（我只跑了 `dump/tree/status`）。因此 §3.2 的 dump 截取带 pid
  与时刻；`tree` 里 Space 数量变化是「新 daemon 只在启动时的当前 Space 上建树」，
  **不是** Space 被 prune，也不是本问题。
- **survey 的「CG 有 2/3 个在屏窗口」不可从产物复现。**
  `results/ax-support-matrix-2026-11-25.json` 只存 AX 结果，不存 CG 窗口列表；
  矩阵的 pid 来自 `optionOnScreenOnly`，但一个应用出现在那个列表里只证明它有**某个**
  窗口在屏（例如每应用的 1920×30 layer-0 辅助窗口），不证明真实窗口在活动 Space 上。
  本仓库 2026-11-11 的受控实验（`standin-spaces #02`）和本次的 0↔3 翻转足以定机制。
- **最小化 / 隐藏窗口是否同样被排除**：magpie / UU远程 / OPPO 互联 的窗口在活动 Space 上
  但 `onscreen=false`，`AXWindows` 同为 0，方向一致；但本次没有做「把窗口最小化再读」的
  受控实验（任务禁止），所以「最小化也被排除」只有相关证据，没有单独钉死。
- **单机、单屏、单个 macOS 版本**（27.0.1 / 26A434）。`AXWindows` 的 Space 过滤是经验行为，
  升级系统后应重跑 §5 的回路。
- **Antigravity 的 -25211** 是另一个独立问题（目标应用 apiDisabled），本诊断不覆盖。

## 7. 对 survey 的修订

`ax-api-survey.md` §0.9 与 §2.6 的「成功但空数组 ≠ 应用没有窗口」应补上机制：

> `AXWindows` 是**当前活动 Space 上 on-screen 窗口**的清单，不是应用窗口全集。
> 应用的全部窗口在别的 Space（或被最小化 / 隐藏）时，它会成功返回空数组；
> 此时 `AXFocusedWindow` / `AXMainWindow` 仍能返回单个窗口元素，facts 可读。
> 空数组必须被当作「这一代没有枚举到」，不能当作「应用没有窗口」。
