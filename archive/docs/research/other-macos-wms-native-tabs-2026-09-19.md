# 其他 macOS 窗口管理器如何处理原生 tab（native tabs）

调研日期：2026-09-19。范围：核对除 Rift / PaperWM.spoon
（见 [window-identity-yabai-rift-paper-2026-09-18.md](window-identity-yabai-rift-paper-2026-09-18.md)）
之外的 macOS 窗口管理器与窗口切换器，看是否有人正面研究过「原生 tab 造成的窗口身份问题」。
**yabai 在本文件里有比前一份更深的覆盖**（77 条评论 + 2026 年社区 POC）。

本文件回答一个具体问题：**Spool 在 Ghostty 收起到 1 个 tab 再展开时，
`AXTabGroup` 对象被销毁重造、`CFHash` 永不回来 —— 有没有别人遇到过，并提出了办法？**

---

## 0. 结论先行

**有。而且比预期深得多 —— 并且推翻了本次调研的原始前提。**

操作者的设想是「让同一个窗口**身份**跨 tab 存活」。**没有任何一家这样做，而且有证据表明这是个错的目标。**
业界收敛出的做法是**三层分离**：surface 身份（`CGWindowID`，每 tab 独立、会变）
≠ 组成员资格 ≠ **布局槽位**。切 tab 时**复用布局槽位**指向新 wid，
把隐藏 tab 只**标记为组成员而不给它槽位**。

| 工具 | 类型 | 处理原生 tab | 主键 | 跨 tab 保**窗口身份** | 保**布局槽位** |
| --- | --- | --- | --- | --- | --- |
| **Amethyst** | WM | **是**（最深，2017→2026） | `(pid, CGWindowID)` | 否 | **是**（`replace`） |
| **yabai 2026 POC** | WM | **是**（290 行，未合并） | `CGWindowID`+`WINDOW_TAB_MEMBER` | 否 | **是**（`view_swap_node_window`） |
| **AeroSpace** | WM | 研究最活跃，main 上**零实现** | `CGWindowID`（私有 `_AXUIElementGetWindow`） | 否 | 未实现 |
| **AltTab** | 切换器 | **是**（最完整） | `CGWindowID` | 否（不需要） | 不适用 |
| **yabai** | WM | 作者深挖 40+ 小时后放弃 | `CGWindowID` | 否 | — |
| **Rectangle / Loop / Ice** | 非 WM | **否**（结构上无此问题） | `CGWindowID` | 不适用 | 不适用 |

三条最硬的结论：

1. **没有任何实现让窗口身份跨 tab 存活。** yabai 作者：*"it is simply not possible"*（40+ 小时实测后）；
   AltTab 作者：*"there just ain't no clear approach to deal with these damn tabs"*。
2. **AltTab 的规格文档正面否证了「锚点对象可作持久键」** —— 它明确写着
   `AXTabGroup` 的 token *"is REPLACED by Merge All Windows and by every fullscreen transition —
   so it is a token windows agree on while it lives, **never a durable id**"*。
   这与 Spool 实测的「收起→重建后 CFHash 变化、旧对象永不回来」是**同一现象**。
3. **Spool 的 CGS 注册缺了关键的一半。** Spool 注册了 1326 却没注册 1325。
   两份独立一手来源（AltTab、yabai 2026 POC）都指出 **1325/1326 成对就是 tab 切换在 WindowServer 层的形状**。

---

## 1. Amethyst —— 唯一的生产级参考实现

`ianyh/Amethyst`，Swift/RxSwift。**这是全生态里唯一一个「以窗口管理器的身份需求去正面处理原生 tab」
且有多年生产验证的实现**，因此比 AltTab 更贴近 Spool 的问题域。

### 1.1 判据：锚点无关的「谁刚消失」

核心 `swapInTab`（[`Managers/WindowManager.swift:556`](https://github.com/ianyh/Amethyst/blob/development/Amethyst/Managers/WindowManager.swift#L556)），
候选判据（同文件 `:583-604`）：

```swift
let didLeaveScreen = (isActive || windows.isWindowActive(existingWindow)) && !existingWindow.isOnScreen()
let isInvalid = existingWindow.cgID() == kCGNullWindowID
...
guard didLeaveScreen || isInvalid else { continue }
let changeInterval = lastFocusDate.flatMap { abs($0.timeIntervalSinceNow) }
if let changeInterval = changeInterval, abs(changeInterval) < 0.1 && !isInvalid {
```

三条判据：
1. **曾 active 且现在不在屏幕**（`didLeaveScreen`）；
2. **`cgID == kCGNullWindowID`** —— tab 被销毁的可靠信号；
3. 同 app + **0.1 秒内无 focus 变化**（排除普通焦点切换）。

三种情况都**不读取也不需要 `AXTabGroup`**。命中后替换 id、保留位置
（[`Managers/Windows.swift:111`](https://github.com/ianyh/Amethyst/blob/development/Amethyst/Managers/Windows.swift#L111) 的 `replace(window:withWindow:)`）。

> **对 Spool 的关键价值**：这条路径**不要求锚点对象持续存在**。
> Spool 现在卡在「收起到 1 个 tab → tabgroup 对象没了 → 锚点判据失效」，
> 而 Amethyst 的判据基于「**刚刚离开屏幕**」这个瞬时事实，与 tabgroup 是否存活无关。
> 这是目前找到的**唯一一条在结构上绕开 Spool 死结的路径**。

### 1.2 作者自己承认这是猜测

issue [#633](https://github.com/ianyh/Amethyst/issues/633)（2017-07-29 开，2019-03-09 关，`state_reason: completed`，12 条评论）。

@ianyh 首帖（[issuecomment-318866118](https://github.com/ianyh/Amethyst/issues/633#issuecomment-318866118)）：

> "This appears to actually be a pretty big issue with tabbed windows (at least in Terminal). The tabs switch
> between windows, but they are windows with different window ids. They appear to be fully fledged windows.
> Their parents are the application. **Not sure how to get past this one.**"

关闭后，用户直接质问（[issuecomment-471530056](https://github.com/ianyh/Amethyst/issues/633#issuecomment-471530056)）：

> "…**this is technically just a guess**. Is that accurate (meaning the fix is just to get better at guessing)?"

@ianyh 最后一条回复（[issuecomment-471531571](https://github.com/ianyh/Amethyst/issues/633#issuecomment-471531571)）：

> "**It is technically a guess, yes.** For most windows there's no need for the tolerance as the tabs will be
> in the same frame, but some applications (e.g., Terminal) have some quirks."

### 1.3 最接近 Spool 场景的一份实测记录

@ianyh，2019-03-04（[issuecomment-469109795](https://github.com/ianyh/Amethyst/issues/633#issuecomment-469109795)）
—— 逐条实测，与 Spool 观察高度同源：

> - "Switching between existing tabs in a window does not seem to generate `created` notifications.
>   It **does** generate `mainWindowChanged` notifications."
> - "`mainWindowChanged` notifications are also generated when switching focus between windows. However,
>   such events are preceded by a `focusChanged` notification so are relatively easy to distinguish from tab
>   changes. I've tried a couple of time delta threshold. 1s was too much … but **0.1s seemed to be about
>   right**"
> - "…I used a combination of factors … same application and screen … **Frame comparison** … I've been working
>   with a **10pt tolerance**"
> - "Some behavioral notes about closing tabs: This does create a `destroyed` notification, but the
>   `mainWindowChanged` to the other tab notification **precedes** it. I've been able to work around this
>   because at the main window change time the destroyed tab is already invalid—more specifically,
>   **it has null window ID**."

### 1.4 关闭 ≠ 解决：此后 7 年反复 regression

| 时间 | 事件 |
| --- | --- |
| 2019-03 | #633 关闭（PR [#806](https://github.com/ianyh/Amethyst/pull/806)，merge `f6ea029`） |
| 2024-03 | [#1613](https://github.com/ianyh/Amethyst/issues/1613) 因 regression 重开；@ianyh：*"We try to associate tabs correctly already. Something might have regressed, though."* |
| 2025-12 | [#1821](https://github.com/ianyh/Amethyst/issues/1821) Ghostty 报告（duplicate） |
| 2026-01 | [#1832](https://github.com/ianyh/Amethyst/issues/1832)；@ianyh：*"it's actually **driving me crazy**, so I will probably have to fix it soon."* |
| 2026-03 | PR [#1831](https://github.com/ianyh/Amethyst/pull/1831)（merge `3299ceb`）大修，发布 **v0.24.2** |

v0.24.2 release notes 原句：

> "* **Improve handling of native tabs.**
>   * **Tested primarily with Finder, Terminal.app, and Ghostty.** It is a fairly significant change, so please
>     report issues."

维护者随后的保留（[#1613 评论](https://github.com/ianyh/Amethyst/issues/1613#issuecomment-3981233186)）：
*"Should be addressed in #1831, **though I can't test every application**."*

**误判是固有代价**：PR [#1360](https://github.com/ianyh/Amethyst/pull/1360) 标题即
**"Always treat quick swapped windows as \"tabs\""** —— 快速切换的两个**普通窗口**会被误当成 tab。

### 1.5 同款场景（Ghostty）上仍有未修 bug —— 活证据

| 编号 | 内容 | 状态 |
| --- | --- | --- |
| [#1875](https://github.com/ianyh/Amethyst/issues/1875) | "Closing a Ghostty tab retiles all the windows" | open（2026-08-11） |
| [#1871](https://github.com/ianyh/Amethyst/pull/1871) | "Scan for untracked windows after tab close" —— *"the newly revealed tab may never have been tracked… **Amethyst loses track of the remaining window, leaving a hole in the layout**"* | **open，未合并** |
| [#1884](https://github.com/ianyh/Amethyst/issues/1884) | "Amethyst silently crashes after moving Firefox tab to new window" | open（2026-09-14） |

> **这是对「照抄 Amethyst 即可」的降温**：它在**同一个应用（Ghostty）**上仍有开放的、与我们同源的缺陷。

---

## 2. AeroSpace —— 研究最活跃，实现为零

`nikitabobko/AeroSpace`。issue [#68](https://github.com/nikitabobko/AeroSpace/issues/68)
"Native macOS Big Sur tabs are considered windows"：**2023-12 开，至今 open，45 条评论，72 个 👍，
带 `1.0-blocker` 标签，已于 2025-06-26 锁帖**。

### 2.1 它列在 README 的 1.0 阻塞项里

[README.md:95](https://github.com/nikitabobko/AeroSpace/blob/main/README.md#L95)：

> ```
> - [ ] https://github.com/nikitabobko/AeroSpace/issues/1215 _Big refactoring_. …
>   - [ ] https://github.com/nikitabobko/AeroSpace/issues/68 The big refactoring will help us to support macOS native tabs
> ```

### 2.2 维护者的全部技术表态（就三条）

| 时间 | 原句 |
| --- | --- |
| 2023-12-24 | *"macOS accessibility API reports tabs as windows. … **Workaround: don't use this macOS feature.** AeroSpace offers accordion layout that can be used as a replacement"*（该评论收到 18 个 👎） |
| 2023-12-24 | *"**I'd like to keep it open because there might be ways to detect such windows**"* |
| 2025-06-26 | *"**After playing more with the AX APIs, I think it is possible to distinguish tabs vs windows without using private APIs.**"* —— 随后锁帖 |

**他从未说「不可能」。** 状态是「公认可解、被主动冻结」。

### 2.3 锁帖后社区仍在推进：6 组 PR

| PR | 方案 | 状态 |
| --- | --- | --- |
| [#1915](https://github.com/nikitabobko/AeroSpace/pull/1915) | 「tab 切换改了 window id，那就删掉旧 id」 | 关；维护者：*"**naive** … different tabs are **still considered different windows** … **don't waste your time**"* |
| [#1940](https://github.com/nikitabobko/AeroSpace/pull/1940) | CGWindowList 屏内交叉判定 | 关；维护者指出会破坏 Space 切换下的 workspace 归属 |
| [#2088/#2089/#2092](https://github.com/nikitabobko/AeroSpace/pull/2092) | 按 bundle-id 白名单 + `inheritedBinding` 保槽 | 关 |
| [#2027](https://github.com/nikitabobko/AeroSpace/pull/2027) | `isLikelyNativeTab`：不在屏上但同 app 有在屏窗口 | 关 |
| [#2206](https://github.com/nikitabobko/AeroSpace/pull/2206) | 继承旧窗口全部状态；**歧义即放弃**（`singleOrNil`） | **open** |
| **[#2225](https://github.com/nikitabobko/AeroSpace/pull/2225)** | **`retiredNativeTabWindowIds` 墓碑** | **open** |

### 2.4 ★ PR #2225 —— 与操作者设想几乎完全一致

这是本次调研中**最重要的单条外部佐证**。原句（`Sources/AppBundle/…/NativeTab…`）：

```swift
// Native tabs reuse one visible frame while swapping AX window IDs. Once an ID is replaced,
// keep it retired even if AXWindows reports it again transiently; focusing/detaching it makes
// it eligible again. Without this memory, periodic refreshes resurrect inactive tabs.
private let retiredNativeTabWindowIds: ThreadGuardedValue<Set<UInt32>> = .init([])
```

判定函数：

```swift
func nativeTabReplacementCandidate(
    previousFocusedWindowId: UInt32?, focusedWindowId: UInt32,
    liveWindowIds: Set<UInt32>, trackedWindowIds: Set<UInt32>, isMouseButtonDown: Bool,
) -> UInt32? {
    guard !isMouseButtonDown, let previousFocusedWindowId,
          previousFocusedWindowId != focusedWindowId,
          trackedWindowIds.contains(previousFocusedWindowId),
          !liveWindowIds.contains(previousFocusedWindowId)
    else { return nil }
    return previousFocusedWindowId
}
```

即：**「上一个聚焦窗口、曾在跟踪集中、现在不在 AXWindows 里」⇒ 它是被替换的旧 tab**。
—— 这与操作者提出的「记录锚点/墓碑，让后续窗口继承」是同一族设计。

### 2.5 ★ 他们缺的信号正是 Spool 已有的

@mayaanhafeez 在 #2225 的实验结论（[issuecomment-5472552799](https://github.com/nikitabobko/AeroSpace/pull/2225#issuecomment-5472552799)）：

> "**The public API experiments I ran support the underlying handover model: selected native tabs are in
> `AXWindows` and expose an `AXTabGroup`, while hidden tabs remain valid CG/AX window IDs but disappear from
> `AXWindows`.** The difficulty is distinguishing that handover from the other legitimate reasons a real
> window is absent."

同一评论给出否证：*"Focus changes between real windows can satisfy the replacement predicate."*

作者 @jeajar 正式承认（[issuecomment-5518271591](https://github.com/nikitabobko/AeroSpace/pull/2225#issuecomment-5518271591)）：

> "You're right that it's real … **But the real fix needs a new signal (`AXTabGroup`) that we don't read
> anywhere yet, not a small tweak — that's its own PR, not a follow-up to this one.**"

> **对 Spool 的定位**：AeroSpace 社区在 2026-09 才得出「需要 `AXTabGroup` 这类**组成员**信号，
> 负向判据（缺席）不够」的结论，而 **Spool 已经在读 tabgroup 对象了**。
> 差别在于：他们的模型假设 tab 组**持续存在**（只在成员间交接），
> **完全没有触及「组对象被销毁重造」这条路径** —— 而那是 Spool 的死结。

### 2.6 一个被推翻的社区前提

评论 [#23](https://github.com/nikitabobko/AeroSpace/issues/68#issuecomment-2566172759) 称
「项目原则是避免私有 API，所以不会接受 AltTab 方案」。**这不成立**：AeroSpace 的窗口主键
`windowId` 直接来自私有符号 `_AXUIElementGetWindow`
（[`Sources/PrivateApi/include/private.h`](https://github.com/nikitabobko/AeroSpace/blob/main/Sources/PrivateApi/include/private.h)），
且维护者从未回应过这条推断。**不要把它当既成约束自我设限。**

---

## 3. AltTab —— 最完整的实现，但它不是窗口管理器

`lwouis/alt-tab-macos`。实现集中在
[`src/switcher/state/TabGroupResolver.swift`](https://github.com/lwouis/alt-tab-macos/blob/master/src/switcher/state/TabGroupResolver.swift)（+ 638 行规格文档）。

### 3.1 它的核心概念 `TabGroupToken`

```swift
/// The identity of one native tab GROUP, as the OS itself models it: the `AXUIElementID` of the window's
/// `AXTabGroup` element. Every window of a group hands out the SAME element while it is the selected tab, so
/// two windows reporting the same token are in the same group by construction — no titles, no geometry, no
/// arrival-time pairing.
typealias TabGroupToken = UInt64
```

**这与 Spool 的 `retained_anchor = CFHash(AXTabGroup)` 是同一机制**（两家独立发现）。

### 3.2 ★ 但它明确记下了这个机制的致命边界

`recordToken` 的文档注释（`TrackedWindowState.swift:267`）：

> "Not a group id: **the OS replaces the element on "Merge All Windows" and on every fullscreen
> transition**, so this is a token that windows agree on **for as long as it lives**, and a new one simply
> starts a new agreement."

**这正是操作者遇到的「收起→重建后哈希永不回来」**，AltTab 用一句话概括为：
**它不是持久键，而是一份会重新缔结的「协议」。**

AltTab 能容忍这件事，因为它是**切换器**：只需要回答「此刻如何分组」，
下一次枚举错乱就自愈。Spool 需要的是**跨时间保持身份**，两者对同一 API 的可靠性要求完全不同。

### 3.3 AltTab 作者本人的表态

在 AeroSpace#68（[issuecomment-2565903828](https://github.com/nikitabobko/AeroSpace/issues/68#issuecomment-2565903828)）：

> "AltTab's author here. I was actually hoping someone else would try and find a good solution for this
> issue. **There is no perfect to do it since we lack the public APIs.** Feel free to copy AltTab's
> implementation. That being said, please understand that it's not perfect."

### 3.4 ★ 它有一个 Spool 完全没有的机制：CGS 交接边 1325/1326

`TabGroupResolver` 的 `replacedByWid` / `replacedWid` 字段注释：

> "**The handover edge** … A window taking another's place on a Space is the only shape a tab switch has at
> the WindowServer: **1326 for the tab going off, 1325 for the tab coming on, same Space, a beat apart.**
> Nothing in the delivery path orders those two, so each half is remembered per Space and pairs with
> whichever arrives second."

判定「一次 join 是 tab 切换还是把 tab 拖出来」用的就是这条边：

> "a join that **REPLACED** someone is a switch (decided from the pair alone, no frame, no waiting),
> and a join that replaced **nobody** is a drag-out."

其 SkyLight 封装处还记录了交付的**唯一开关**：

> "The one switch that gates delivery is the per-window opt-in (`SLSRequestNotificationsForWindows`) —
> register notify procs + opt windows in, and the WindowServer pushes events."

### 3.5 ★ issue #1540：作者穷举 API 后的结论

[alt-tab-macos#1540](https://github.com/lwouis/alt-tab-macos/issues/1540)（"Better tabs detection"，
2022-05 由作者开，标签含 `need breakthrough`）。作者逐项排查：

- AX 拿不到 tab 的子窗口：
  > "we can't use the Accessibility API to simply ask the tab-group for its children.
  > **The API simply doesn't return children windows.**"
  > —— [issuecomment-1116218909](https://github.com/lwouis/alt-tab-macos/issues/1540#issuecomment-1116218909)
- AX 属性穷举：
  > "I tried `kAXIdentifierAttribute`, `kAXWindowAttribute`, `kAXWindowsAttribute`,
  > `kAXMainWindowAttribute`, `kAXFocusedWindowAttribute`, `kAXEnabledAttribute`, `kAXContentsAttribute`,
  > `kAXTabsAttribute`, but **nothing is helpful here**."
- **2026-03-01 的补刀**（issue 已关闭仍追加）：
  > "For posterity, I looked into old APIs to check if we could detect tabs with them.
  > **Still not possible today.**"
  > —— [issuecomment-3980956937](https://github.com/lwouis/alt-tab-macos/issues/1540#issuecomment-3980956937)
  > （实测 `SLSCopyAssociatedWindows` / `SLSWindowQueryWindows` / `SLSCopyWindowGroup` 对 2 个 Finder tab 全部返回无用值）

> ⚠️ **对 Spool 的一条重要修正**：AltTab 早于 2022 就测过 **`CGSCopyWindowsWithOptionsAndTags`
> 不列出 tabbed 窗口**（AeroSpace#68 评论 #23 声称 AltTab 靠它识别 tab，与作者本人的排查表不符）。
> 也就是说：**「用 CGS 窗口列表枚举出隐藏 tab」这条路是走不通的**，
> 隐藏 tab 只能靠**它自己被加入/移出 Space 的事件**（1325/1326）或 remote-token 主动枚举来发现。

---

## 4. yabai —— 作者本人深挖后放弃

`asmvik/yabai`。issue [#68](https://github.com/asmvik/yabai/issues/68) 有 **77 条评论**，
且**绝大多数是作者 @asmvik 本人的实测**（2019 年）。这是全生态最坦率的一手记录。

### 4.1 作者的关键实测结论（原句）

- 查了 AX 之后抱希望：
  *"I spent a bit of time looking into this, and we can actually query information about the tabs using the
  accessibility API. That seems a lot better to me than having to try and differentiate based on which order
  we receive notifications in."*
- 随即自我推翻：
  *"**The accessibility API is not reliable.** All it really gives us is the fact that a tabgroup has been
  created, and the number of tabs. However, if you go from a non-tabbed window to a window with 3 or more tabs
  (spamming new tab hotkey). **The creation of all but the last tab will not report as part of a tabgroup**,
  as the tabgroup have yet to be created."*
- 核心困难（回应「建个 window id → tab group 的缓存不就行了？」）：
  *"I have not managed to do this no, as **no API return the id of windows that are the inactive windows in a
  tab group**. When trying to get the elements in a tab group, they all return the window id of the active
  window as well. **I also tried to cache the AXUIElementRef itself, and use the appropriate function to
  compare them, but that also did not work.**"*
- 最终结论（2019-09-09）：
  *"**Every single API that macOS exposes (both public and private) stop reporting the window id of windows
  that are not the active tab**, which is why yabai currently assumes that the window no longer exists, and
  releases said region."*
- 态度（2019-06-30）：
  *"**Implementing a partially working, but flawed solution, would be worse than ignoring it completely in my
  opinion.**"*

### 4.2 值得注意的一条协作观察

@dominiklohmann（COLLABORATOR）：

> "It really seems like a **position based workaround** is the only option: By default, macOS will never spawn
> a new window with the same coordinates as an existing window of the same application, **except for when it's
> a tab**."

—— 与 Spool 已有的「几何聚类」方向一致，但注意 Spool 实测过：**同一实例的多个 tab surface 帧位完全相同**，
所以几何**无法**区分，这条「同坐标 ⇒ 必是 tab」的推理在 Spool 场景下信息量不足。

### 4.3 ★★ 作者终局判定（2019-09-09）

@asmvik（owner，[issuecomment-529333100](https://github.com/asmvik/yabai/issues/68#issuecomment-529333100)）：

> "I have spent probably **more than 40+ hours** messing around experimenting and looking for robust ways to
> fully support this throughout the features that yabai make available, and my conclusion is that **it is
> simply not possible** (at the level of quality I'd expect it to have).
>
> I also never use this feature, and macOS is not my primary OS anymore."

AltTab 作者在同一线程的共鸣（2020-05-06，
[issuecomment-624485938](https://github.com/asmvik/yabai/issues/68#issuecomment-624485938)）：

> "I have invested I think roughly 20 hours into this rabbit hole, and **there just ain't no clear approach to
> deal with these damn tabs.**"

### 4.4 ★★★ 2026 年社区 POC：与 Spool 缺口完全一致

**这是本次调研最有行动价值的一条。** 用户 @jpatrolla 在 2026-08 做出**可运行的 POC**
（分支 [`fix/native-tabs`](https://github.com/jpatrolla/yabai/tree/fix/native-tabs)，**未合并**，
约 290 行代码 / 337 行含注释）。

#### (a) 他明确指出「单靠 AX 做不到」，驱动信号是 1325/1326 + 815

自述（[issuecomment-5441378165](https://github.com/asmvik/yabai/issues/68#issuecomment-5441378165)）：

> "Finder works now — **it never posts `AXFocusedTabChanged`**, which is why the last attempt couldn't touch
> it. So I'll concede the main point: **this isn't doable with AX alone. It's driven by 1325/1326 plus 815**,
> with `AXFocusedTabChanged` used only for focus fidelity and to name the successor when a tab close races the
> space pair."

#### (b) 隐藏 tab 的本质 —— 直接解释 Spool 判据失灵的原因

提交信息（`5ddaea7d`）：

> "feat(space): return the windows that are on no space for an empty space list —
> **A hidden native tab is on no space at all**, so every per-space query misses it."

#### (c) 它的架构是**三层分离**，而非「统一窗口身份」

| 提交 | 机制 |
| --- | --- |
| `2be01416` | 新增 `WINDOW_TAB_MEMBER` —— *"Marks a tracked window that is currently a hidden native tab, so **it is known to its group without owning a node**"* |
| `d0ba32f2` | *"swap the BSP node to the incoming tab on a tab switch … **the node is re-pointed at the tab coming forward** instead of a second node being opened"* |
| `c5626bec` | `view_swap_node_window` —— *"Point an existing BSP node at a different window **without tearing the node down**, so a tab switch keeps the tree shape it already had"* |
| `a6177de7` | 启动时枚举已有隐藏 tab（用与 Spool 相同的 remote-token 手法） |

> **对 Spool 的直接含义**：这是**唯一一个已被实测验证的、面向窗口管理器的**原生 tab 架构。
> 核心洞察是 **「组成员资格」与「布局槽位」必须分开**：
> 隐藏 tab 只被标记为成员（`WINDOW_TAB_MEMBER`）而**不拥有布局节点**；
> 切换时把**已有节点**重新指向新 wid，从而保持树形。
> Spool 目前把「surface 身份 = 被管理窗口 = 布局槽位」压成一层 —— 这正是列跳的根因。
> 它用的**正是 Spool 缺的那半个信号（1325）**，外加 815。

#### (d) 作者对该 POC 的评估（2026-08-21）

@asmvik（[issuecomment-5375858010](https://github.com/asmvik/yabai/issues/68#issuecomment-5375858010)）：

> "Doesn't work with Finder at all for some reason. It does work for Terminal and Safari in most cases, but
> breaks when using the menu action `Merge all windows`… Good catch on the `AXFocusedTabChanged` event.
> **Seems to be a usable idea to build on, but the implementation is not robust yet.**"

以及（[issuecomment-5353504415](https://github.com/asmvik/yabai/issues/68#issuecomment-5353504415)）：

> "the way state is currently tracked and abstracted is **at odds with what the correct solution should look
> like**, when these new constraints are added. Even if it is doable, it is not a good long-term idea to keep
> building this on top of the existing structure."

---

## 5. Rectangle —— 结构上不存在此问题

`rxhanson/Rectangle`。**无状态快捷键执行器**：每次动作即取即用当前窗口
（`AccessibilityElement.getFrontWindowElement()`），**全仓库没有 `AXObserver`**，
不维护窗口集合，因此不存在跨事件的身份问题。

唯一的 `AXTabGroup` 代码是一处双击标题栏的命中测试
（[`TitleBarManager.swift:61`](https://github.com/rxhanson/Rectangle/blob/main/Rectangle/TitleBarManager.swift#L61)），
与身份无关。

附带一个与 Spool 同族的技巧：它的 window id fallback 用 **`CFHash` 派生**一个假 id 做 bookkeeping
（[`AccessibilityElement.swift:301-330`](https://github.com/rxhanson/Rectangle/blob/main/Rectangle/AccessibilityElement.swift#L301-L330)）：

> "CFHash is constant for the same window across fetches and unaffected by moves/resizes."

但**用途只是短时记住几何**（`restoreRects` 等字典键），不是需要跨 tab 存活的注册表主键。

### 5.1 Loop 与 Ice —— 不面临此问题

- **Loop**（`MrKai77/Loop`）：窗口缩放/摆放器，**无持久布局**，身份 = `CGWindowID`
  （`let cgWindowID: CGWindowID`，`Equatable` 即比较该字段）。全树搜
  `AXTabGroup` / `tabCount` / `kTabsAttribute` **零命中**（命中的 `Tab` 只是设置界面页签）。
  其 issue #1135 "Tabbed Mode" 是请求**自建** tab 容器，与 macOS 原生 tab 无关。
- **Ice**（`jordanbaird/Ice`）：**菜单栏管理器，不是窗口管理器**（README 首句：
  *"Ice is a powerful menu bar management tool."*）。其唯一的 `windowID: CGWindowID`
  仅用于判断「某窗口是否菜单栏项」（`isMenuBarItem: layer == kCGStatusWindowLevel`）。

二者都不维护跨时间的窗口集合，因此**结构上不存在** Spool 这类缺陷 —— 它们既不是正例也不是反例。

---

## 6. ★ 最重要的发现：业界收敛出的三层分离

把五家的做法放在一起，**架构形状是收敛的**，而且恰好说明 Spool 的缺陷出在哪一层：

| 层 | 含义 | 谁在维护 | Spool 现状 |
| --- | --- | --- | --- |
| **surface 身份** | `CGWindowID`，每个 tab 一个，OS 事实，**会变** | 所有家都用它 | 有 |
| **组成员资格** | 「这个 wid 是某个 tab 组的成员」 | AltTab `TabGroupToken`+成员表；yabai POC `WINDOW_TAB_MEMBER`；AeroSpace #2225 墓碑 | 用 `retained_anchor` 兼任 |
| **布局槽位身份** | 布局树里那个**稳定的格子** | Amethyst `replace`；yabai POC `view_swap_node_window` | **与 surface 身份压成一层** |

**关键共识（横跨 yabai POC、Amethyst、AltTab 三家独立得出）：**

> 没有任何一家让「窗口身份」跨 tab 存活。
> 它们延续的是**布局槽位**：切 tab 时把**已有节点/槽位重新指向新 wid**
> （Amethyst `previousWindowNode.windowID = window.id()`；
> yabai POC `view_swap_node_window`），
> 同时把**隐藏 tab 标记为组成员而不给它节点**（yabai POC `WINDOW_TAB_MEMBER` 的注释：
> *"it is known to its group **without owning a node**"*）。

**Spool 把这三层压成了一层** —— 每个 tab 都被当作独立的被管理窗口，各占一列。
这就是「切 tab 跳列」的结构性根因，与锚点是否存活是两个层次的问题。

---

## 7. 横向对照

| 维度 | Amethyst | AeroSpace | AltTab | yabai | yabai POC (2026) | Spool（现状） |
| --- | --- | --- | --- | --- | --- | --- |
| 类型 | WM | WM | 切换器 | WM | WM | WM |
| 读 `AXTabGroup` | **否**（零使用） | 否（社区正要求加） | **是**（Token） | 试过，放弃 | 否 | **是**（`retained_anchor`） |
| 主键 | `(pid, CGWindowID)` | `CGWindowID` | `CGWindowID` | `CGWindowID` | `CGWindowID` + `WINDOW_TAB_MEMBER` | 实体 + 锚点 |
| 跨 tab 保**窗口身份** | 否 | 未实现 | 否 | 否 | **否**（保的是 node） | **目标即此（可能是错的目标）** |
| 保布局槽位 | 是（`replace`） | — | 不适用 | — | **是**（`view_swap_node_window`） | 否 |
| 依赖锚点存活 | **否** | — | 是（可自愈） | — | **否** | **是（当前死结）** |
| 用 CGS 1325/1326 | 否（用 AX 通知） | 否 | **是**（对） | **2026 POC 用** | **是** | **仅 1326（缺 1325）** |
| 误判处置 | 接受（#1360） | `singleOrNil` 放弃 | 下一轮自愈 | 直接不支持 | 节点接管 + 放弃 | — |

---

## 8. 对 Spool 的可借鉴点（按优先级）

1. **★★★ 架构方向已有实测验证的先例：把「组成员资格」与「布局槽位」从窗口身份里拆出来。**
   yabai 2026 POC（290 行，作者评价 *"a usable idea to build on"*）证明这条路可行：
   隐藏 tab 只标记成员资格（`WINDOW_TAB_MEMBER`）**不占节点**；切换时**复用已有节点**指向新 wid。
   这比「让实体身份跨 tab 存活」（Spool 当前目标）更贴近业界共识，也绕开了锚点必须存活的死结。

2. **★ Spool 的 CGS 注册存在缺口：注册了 1326，没有注册 1325。**
   `src/platform/notify.rs` 的 `NotifyHandler::start()` 只注册
   `SpaceCreated / SpaceCurrentChanged / SpaceDestroyed / SpaceWindowDestroyed(1326)`
   （macOS ≥15 再加 `WindowClosed`）。枚举里 `SpaceWindowCreated = 1325` **已定义但从未注册**，
   落入「未知事件」分支。
   **两份独立的一手来源指出这一对事件就是 tab 切换的信号：**
   - AltTab：*"1326 for the tab going off, 1325 for the tab coming on, same Space, a beat apart"*；
   - yabai 2026 POC：*"It's driven by **1325/1326 plus 815**"*。

   > ⚠️ 注：Spool 已正确地把 1326 标注为「窗口离开 Space，需确认」，**不是**误当销毁
   > （`src/events.rs:28-30`）。缺口是**缺 1325 这一半**，无法配对成「交接边」。

3. **Amethyst 有一条锚点无关的判据可作补充**：`didLeaveScreen || cgID == kCGNullWindowID`
   （+ 同 app + 0.1s 无 focus 变化）。**不读取也不需要 `AXTabGroup` 存活。**

4. **AeroSpace #2206 的「歧义即放弃」值得照抄**：`staleWindows.singleOrNil()`，
   **无法唯一确定就 `return nil`**（退回普通新窗口流程），并有测试
   `testReplacementDoesNotGuessWhenStaleWindowsAreAmbiguous`。这比「猜一个锚点」保守。

5. **不要走「删旧 id / 只迁移布局偏好」这条路线。** AeroSpace 维护者拒收 #1915 的理由
   （*"different tabs are **still considered different windows**"*）适用于 Rift
   那种「换 id 保槽位**但不标记成员**」的半成品 —— 但它**不**否定「保槽位」本身
   （yabai POC 保槽位就是对的）；差别的关键在**是否同时维护组成员资格**。

6. **单一负向判据必然误伤 —— 已被独立复现三次**：
   AeroSpace #1940（「不在屏上」无法区分非活动 Space / 最小化 / 全屏）、
   #2225 Case 1（「不在 AXWindows」无法区分 tab 交接与窗口去了别的 Space）、
   yabai 2019（「不在屏上」无法区分解绑与整组移动）。
   Spool 的「锚点消失」属同一类，应假定同样会误伤。

7. **不要指望用 CGS 窗口列表枚举隐藏 tab。** AltTab 作者 2022 实测
   `CGSCopyWindowsWithOptionsAndTags` **不列出 tabbed 窗口**；隐藏 tab
   只能靠**它自己的 1325/1326 事件**或 remote-token 主动枚举发现。

8. **误判必须显式设计处置路径。** Amethyst #1360「Always treat quick swapped windows as tabs」
   是 false positive 的实证；且 Amethyst 在**同一个 Ghostty 场景**上仍有开放缺陷（#1875/#1871）。

9. **`closedWindowsCache`（AeroSpace）不可挪用**，且它在「ID 变化」路径上同样失效：
   其匹配条件是 `windowId ∈ 快照集合`（裸 `UInt32` 相等，无任何兜底），
   且在任何布局变更时被整体清空。它是「锁屏防护」的整世界快照，语义与墓碑相反。

---

## 9. 未验证 / 无法证实

1. **本文件所有外部结论均来自 pinned 源码与 issue/PR/release 原文的静态阅读**，
   未安装、未编译、未运行任何被调研工具，**没有在本机复现任何行为**。
2. **Spool 自己的 1325/1326 运行时行为未被本次调查独立验证。** 我写了一个独立的 SkyLight
   notify-proc 探针（注册 1325/1326/804/808/1322/1401/1404 + `SLSRequestNotificationsForWindows` 逐窗 opt-in，
   注册全部返回 status=0），但在本机**收到零事件**，包括「关闭窗口」这类应有 804 的操作。
   推测是独立进程未经 AX 信任 / 连接不投递，**探针失败，不作为证据**。
   因此「1325 未被注册」是**源码事实**（grep 确认），而「补上 1325 能修复列跳」是**推断**。
3. **Amethyst 的 `swapInTab` 能否处理 Spool 的具体路径（收起→重建）未验证。** 其判据不依赖 tabgroup，
   理论上不受影响，但作者自称结果 *"could be performance dependent"*，我无法证实。
4. **AeroSpace PR #2206 / #2225 均未合并**（截至 2026-09-03，带 `not-actionable` 标签），
   是否会合并或是否被维护者以其他方式吸收**无法预测**；所有「有效」说法均为作者自述，未复现。
5. **Rectangle 的「全仓库仅一处 `isTabGroup`」是抽样结论**，非全量证明
   （`WindowCalculation/` 下 100+ 纯几何文件为抽样扫描）。
6. **Amethyst 是否在别处（私有分支/未合并 PR）用过 `AXTabGroup`** —— 只搜了 `development` 当前 HEAD。
7. **Trello 卡片（`trello.com/c/T1frhWfG/281`）未读**（需登录，非公开一手来源）。
8. 本文件未覆盖：Loop、Ice、FlashSpace 等轻量工具（AeroSpace#68 中有人称 FlashSpace
   *"doesn't have this problem at all as it doesn't resize the windows"* —— **无证据，未能确认**）。

---

## 10. 一手来源

**Amethyst**
- issue #633（关，`completed`）：https://github.com/ianyh/Amethyst/issues/633
- 关键实测评论：https://github.com/ianyh/Amethyst/issues/633#issuecomment-469109795
- 「技术上就是猜」：https://github.com/ianyh/Amethyst/issues/633#issuecomment-471531571
- `swapInTab`：https://github.com/ianyh/Amethyst/blob/development/Amethyst/Managers/WindowManager.swift#L556
- `replace(window:withWindow:)`：https://github.com/ianyh/Amethyst/blob/development/Amethyst/Managers/Windows.swift#L111
- 主键 `AXWindowID`：https://github.com/ianyh/Amethyst/blob/development/Amethyst/Model/Window.swift#L154
- PR #806（首次修）：https://github.com/ianyh/Amethyst/pull/806
- PR #1360（误判实证）：https://github.com/ianyh/Amethyst/pull/1360
- PR #1831（2026 大修）：https://github.com/ianyh/Amethyst/pull/1831
- v0.24.2：https://github.com/ianyh/Amethyst/releases/tag/v0.24.2
- related issues：#1613 · #1821 · #1832 · #1614

**AeroSpace**
- issue #68（1.0-blocker，锁帖）：https://github.com/nikitabobko/AeroSpace/issues/68
- 「可能可解」：https://github.com/nikitabobko/AeroSpace/issues/68#issuecomment-3007146421
- README:95：https://github.com/nikitabobko/AeroSpace/blob/main/README.md#L95
- PR #2225（墓碑，open）：https://github.com/nikitabobko/AeroSpace/pull/2225
- PR #2206（歧义即放弃，open）：https://github.com/nikitabobko/AeroSpace/pull/2206
- PR #1915（被拒）：https://github.com/nikitabobko/AeroSpace/pull/1915
- PR #1940（被拒）：https://github.com/nikitabobko/AeroSpace/pull/1940
- 私有符号：https://github.com/nikitabobko/AeroSpace/blob/main/Sources/PrivateApi/include/private.h

**AltTab**
- `TabGroupResolver`：https://github.com/lwouis/alt-tab-macos/blob/master/src/switcher/state/TabGroupResolver.swift
- 规格文档：https://github.com/lwouis/alt-tab-macos/blob/master/src/switcher/state/TabGroupResolverSpecs.md
- `TrackedWindowState`（`TabGroupToken`）：https://github.com/lwouis/alt-tab-macos/blob/master/src/switcher/state/TrackedWindowState.swift
- `WindowEventReducer`（交接边）：https://github.com/lwouis/alt-tab-macos/blob/master/src/switcher/state/WindowEventReducer.swift
- SkyLight 封装（opt-in 与事件 id）：https://github.com/lwouis/alt-tab-macos/blob/master/src/macos/api-wrappers/SkyLight.framework.swift
- 作者表态：https://github.com/nikitabobko/AeroSpace/issues/68#issuecomment-2565903828

**yabai**
- issue #68（77 条，作者本人实测）：https://github.com/asmvik/yabai/issues/68
- 作者终局判定（40+ 小时，「不可能」）：https://github.com/asmvik/yabai/issues/68#issuecomment-529333100
- ★ 2026 POC 自述（1325/1326+815）：https://github.com/asmvik/yabai/issues/68#issuecomment-5441378165
- POC 分支（未合并）：https://github.com/jpatrolla/yabai/tree/fix/native-tabs
- 作者评 POC（"usable idea to build on"）：https://github.com/asmvik/yabai/issues/68#issuecomment-5375858010
- 作者论现有架构不适合：https://github.com/asmvik/yabai/issues/68#issuecomment-5353504415
- AltTab 作者共鸣：https://github.com/asmvik/yabai/issues/68#issuecomment-624485938
- chunkwm #80（前身撞同一问题）：https://github.com/koekeishiya/chunkwm/issues/80#issuecomment-309263422

**AltTab issue #1540**
- 主 issue：https://github.com/lwouis/alt-tab-macos/issues/1540
- AX 不返回子窗口：https://github.com/lwouis/alt-tab-macos/issues/1540#issuecomment-1116218909
- CGS 能力对比表：https://github.com/lwouis/alt-tab-macos/issues/1540#issuecomment-1138579049
- 2026 复查「仍然不可能」：https://github.com/lwouis/alt-tab-macos/issues/1540#issuecomment-3980956937

**Rectangle**
- `AccessibilityElement.swift`（CFHash 派生 id）：https://github.com/rxhanson/Rectangle/blob/main/Rectangle/AccessibilityElement.swift
- `TitleBarManager.swift`（唯一 `isTabGroup` 使用点）：https://github.com/rxhanson/Rectangle/blob/main/Rectangle/TitleBarManager.swift

**本仓相关**
- [window-identity-2026-09-16.md](window-identity-2026-09-16.md) —— §6.4 已记录「收起→重开 = 新对象」；§6.8 F1–F8
- [window-identity-yabai-rift-paper-2026-09-18.md](window-identity-yabai-rift-paper-2026-09-18.md) —— yabai / Rift / paper.spoon 对照
- [anchor-lineage-2026-09-19.md](anchor-lineage-2026-09-19.md) —— 本仓此前的三层设计草案
- `src/platform/notify.rs` —— CGS 注册表（缺 1325）
- `src/events.rs:24-38` —— `DestroySource`，已正确标注 1326 的语义
