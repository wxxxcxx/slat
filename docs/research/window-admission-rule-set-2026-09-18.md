# 窗口准入的通用规则：从实测样本合成（规则待定）

日期：2026-09-18（当日四次修订）。状态：**判据已实现，规则仍待定**。判据已在八个实测样本上验证，已经**从"应用自报的软事实"换成"窗口服务器记账的位"**（§2.5、§3.2），并且已按 §3.2 落地到代码（见下方"实现"）。剩下的待定项是这些位的跨版本稳定性与几个未覆盖场景（§6.1）。

> **实现（2026-09-18）**。落地时分成了两段，位置取决于哪一侧的事实可用：
> - **证据**（Accessibility 侧：role / subrole / chrome / 可写性）留在策略模块 `src/window_policy/`；
> - **否决**（窗口服务器侧）在漏斗 `src/ecs/triggers.rs` 的 `collect_spawn_candidates`：`Topology::window_server_windows()` 把每个 Space 的呈现列表与窗口列表并成一份事实，两者都不包含某个 surface（且它不是全屏、不是最小化）时，它就不是窗口。任一份列表读不到、或扫描未覆盖该窗口所在显示器时**不否决**（fail-open）。
> - **布局侧**同时加了一条：无系统 chrome 的窗口默认浮动（`FloatReason::NoChrome`），因为把它塞进一列才是"桌面歌词被平铺"那种观感的来源。
>
> **反例与修正（同日，实测）**。落地当天就撞到一个反例：老版本在把 Spotlight 面板当平铺窗拉尺寸的过程中，该 surface 的窗口服务器记录**变了**——`attributes` 0x0 → **0x2**、`tags` 0x2003000d0002 → **0x2003000d2022**、尺寸 640×467 → **640×56**，并**进入了 0x2 呈现列表**。也就是说窗口服务器的答案描述的是 surface 的当前状态，**我们自己的写入会移动它**：一旦误纳管并写过几何，面板会越来越像一个正常窗口。因此在漏斗里补了一条**不随我们的写入移动**的判据：应用自己声明为 `AXSystemDialog` / `AXSystemFloatingWindow` **且无任何系统 chrome** → 不纳入（真正的系统对话框带按钮，不受影响）。§3.2 的判据因此是两条并列否决，而不是一条。
>
> **已知偏差**：§3.2 的规则写的是"chrome ∨ 窗口服务器窗口"，而实现在策略层仍要求一个**正面的 AX 证据**（chrome 或可写性）。因此"无边框且不可移动不可缩放"的窗口虽然被窗口服务器算作窗口，策略层仍会排除它——要纳入需要一条用户规则。

> 修订记录（同日）：
> 1. 第一版把「Space 成员表」（`SLSCopySpacesForWindows`）记为关键事实，依据是"控制中心 `false` vs Ghostty `true`"一对样本。
> 2. 复测**推翻**了它：Spotlight 面板（显示中与隐藏的预热面板）`membership = true`。降级为记录（§2.4）。
> 3. 第三次修订换了判据：改用该 Space 的**窗口服务器窗口列表与位**（`SLSCopyWindowsWithOptionsAndTags` 的 `attributes`/`tags`），它同时覆盖无边框窗口与最小化窗口，并排除两个系统面板（§2.5、§3.2）；`subrole` 从判据降为旁证。

本文不构成契约；契约仍以 [窗口准入与平铺规则](../WINDOW_POLICY.md) 为准。

## 1. 为什么需要一套通用规则

现行准入里有多处**用某个字段代理"是不是窗口"**：`role == "AXWindow"` 门槛、四个"窗口 subrole"名单、8 个角色的黑名单、`settable` 当窗口样证据、以及只对非标准 subrole 生效的兜底路径。它们都是当年在没有反例时的近似，而现在两侧都有反例：

- **role = AXWindow 但不是窗口**：控制中心面板、Spotlight（§2）。
- **role ≠ AXWindow 但是窗口**：Emacs 30（把 frame 报成 `AXTextField`，GNU bug#77062）。
- **settable 全真但不是窗口**：Spotlight（`1 / 1`）。
- **没有任何按钮但确实是窗口**：ChatGPT 浮动窗（`layer 3`，无红绿灯）。

本文把既有研究（[窗口排除策略](window-exclusion-policy.md) 的"独立窗口 / 附属窗口 / 临时 UI / 未知"四分类、[平铺策略](window-tiling-policy.md) §7.2 的默认次序、[AX 与 CG 调用可靠性](ax-reliability-2026-09-17.md) 的三值失败语义）与本次实测合成成一套判据。

## 2. 实测样本（本机，2026-09-18 复测）

探针为一次性 C 程序，逐元素读 `role / subrole / AXParent(role, 窗口号) / 三个按钮 / settable`，并列出该 pid 在 `CGWindowListCopyWindowInfo` 里的全部窗口与 layer；Space 成员取自 `spool window inspect <wid> --source native --json` 的 `data.spaces[].membership`。

### 2.1 窗口与面板

| 样本 | 窗口号 | role / subrole | 红绿灯 | settable | parent_role | CG layer | Space 成员 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Emacs 主框（pid 5243） | ✓ 59532 | **AXTextField** / AXStandardWindow | close + minimize + fullscreen | 1 / 1 | AXApplication | 0 | **true** |
| Ghostty 窗口（pid 820） | ✓ 5066 | AXWindow / AXStandardWindow | 三个都在 | 1 / 1 | AXApplication | 0 | **true** |
| **Spotlight 面板**（pid 929，显示中） | ✓ 35 | **AXWindow** / **AXSystemDialog** | **全 NoValue** | **1 / 1** | **AXApplication** | **23** | **true** |
| Spotlight 隐藏预热面板（同上） | 37（不在 `AXWindows`） | — | — | — | — | 23 | **true** |
| **控制中心面板**（pid 834，wid 63390） | ✓ 63390 | **AXWindow** / **AXSystemDialog** | **全 NoValue** | **1 / 0** | **AXApplication** | **22** | **false** |
| **ChatGPT 浮动窗**（pid 10887） | ✓ 63327 | AXWindow / AXStandardWindow | **全 NoValue** | 1 / 0 | AXApplication | **3** | **true** |
| Finder "Downloads" 窗口（pid 836） | ✓ 62259 | AXWindow / AXStandardWindow | 未测 | 未测 | AXApplication | — | **true** |
| Finder 桌面（pid 836，同一个 `AXWindows` 里） | **✗ 0** | AXScrollArea / — | — | — | AXApplication | 0 | — |

要点：

- **两个系统面板（Spotlight、控制中心）的指纹完全相同**：`AXWindow` + `AXSystemDialog` + 无任何按钮 + 至少"可移动" + 父是应用。与真正无边框的 ChatGPT 浮动窗相比，**只有两处不同**：`subrole`（System 变体 vs 标准窗口）与 layer（22/23 vs 3）。
- **`settable` 没有区分力**：Spotlight `1/1`、控制中心 `1/0`、ChatGPT `1/0`、Emacs `1/1`——三种组合里既有无边框真窗口，也有系统面板。
- **控制中心面板的 `settable` 实测是 `1 / 0`**，与 2026-09-17 票面记的 `0 / 0` 不符。因此：**运行中的 daemon 现在没纳管它，靠的只是 `resizable = 0` 这一条**；若它像 Spotlight 那样答 `1 / 1`，现行为（可移动 ∧ 可缩放 作为窗口样证据）就会把它当窗口纳入。"面板被挡住"不是设计保证。
- **CG 列表会保留 AX 已不再枚举的 surface**：控制中心面板被关闭后 `AXWindows` 返回 0，但 CG 里 `id=63390 layer=22 alpha=1.00` 仍然在列。所以"屏幕上有面 / alpha > 0"这类 surface 证据本身很弱。
- Finder 的 `AXWindows` **同时**包含一个真窗口（Downloads）与桌面 `AXScrollArea`（无窗口号）——桌面元素不是"整个清单都异常"时才出现的特例。
- **最小化不改身份，但改呈现**（复测）：网易云主窗与 Emacs 主框最小化后**仍在 `AXWindows` 里、窗口号不变**（`AXMinimized=yes`、红绿灯仍在），但它们从**呈现列表（options `0x2`）里消失**，只出现在 `0x1/0x4/0x7` 且 `attributes = 0x0`（§2.5）。
- **应用会随状态改 subrole**：网易云**主窗口**最小化后 `AXStandardWindow → AXDialog`（同进程、同窗口号 63445，`AXMinimized=yes`、close/minimize 仍在；歌词窗 63449 一直是 `AXDialog` 且 `minimized=no`）。而 Emacs 最小化后仍是 `AXStandardWindow`。因此 subrole 连"同一窗口的不同状态"都不稳定（§5）。

### 2.2 子元素（附属结构）

| 样本 | 自身窗口号 | 父元素窗口号 | parent_role |
| --- | --- | --- | --- |
| Ghostty 的 8 个子元素（AXGroup / AXTabGroup / 三个按钮） | 5066 | **5066** | AXWindow |
| Emacs 的 4 个子元素（三个按钮 + AXStaticText） | 59532 | **59532** | **AXTextField**（父 role 被同一 bug 误报） |
| Spotlight 的 1 个子元素（AXGroup / AXHostingView） | 35 | **35** | AXWindow |
| ChatGPT 的 1 个子元素（AXGroup） | 63327 | **63327** | AXWindow |

四组样本一致：**子元素解析出的窗口号与其父窗口完全相同**。这是"附属"最可靠、也最便宜的判据（不依赖父 role 字符串，因此对 Emacs 这种父 role 被误报的应用同样有效）。

**2026-09-18 补充（反例，判据从"绝对"降为"强但非绝对"）**：Finder 窗口的全屏按钮下会间歇嵌套一个属于**另一个进程**的 `AXGroup`，其窗口号与父窗口不同，且每次出现都是新号（同一会话内先后观测到 64000 / 64021 / 64100，属 `ThemeWidgetControlViewService.xpc`，layer 0、14x14、`onscreen=no`），随后又自行消失。也就是说 AppKit 的 XPC 宿主视图（view service）会把外部进程的窗口号挂进本窗口的元素树。因此：

- 判据仍按"父元素窗口号与自身相同"取附属（本表四组样本与之后的 Finder 复核都成立）；
- 但遇到外来窗口号时**既不能据此拒绝整窗，也不能缓存或匹配该号**——它的出现与消失不由窗口语义驱动，规则建在它上面会跟着抖动。

复现：`examples/native_window_probe/ax_element_tree.m`（`window` 模式输出每个节点的窗口号与 `CFHash`），观测记录见 [native tabs 复核](native-tab-platform-observation-2026-09-11.md)。

### 2.3 layer 直方图（本机观察到的全部非 0 层）

| layer | 使用者 | 性质 |
| --- | --- | --- |
| 3、4 | ChatGPT 浮动窗（772×2067）、ChatGPT 小组件、VS Code | **app 浮动窗**（`kCGFloatingWindowLevel` = 3） |
| 8 | WPS 面板、spool 自身 overlay | **app 模态面板**（`kCGModalPanelWindowLevel` = 8） |
| 20 | 输入法候选窗、Dock | 系统 UI |
| 21、22、23 | 微信气泡、控制中心面板(22)、Spotlight(23) | 系统 UI |
| 24、25、26 | 菜单栏与状态项（Window Server、spool bar、Thaw…） | 系统 UI |
| 101、103、999 | 弹出菜单、tooltip、Chrome 的私有层 | 系统 UI |
| **2005** | 控制中心的一个 352×149 surface | 系统**私有**层 |
| 19 及以上 | — | 本机**没有**观察到合法的 app 普通窗口 |

**它不是规范**：`CGWindowLevel.h` 只定义具名层级的**用途**，并明确说"这些值可能在未来版本调整，要通过 `CGWindowLevelForKey()` 取"；唯一的"保留给 Apple"是 `kCGNumReservedWindowLevels`（int32 两端），与 19 无关。`NSWindow.level` 应用可写，所以"19 以上是系统"只是本机的观察，不是约定。

### 2.4 Space 成员表：曾经的候选关键事实，**已被推翻**

第一版依据一对样本（控制中心面板 `false` vs Ghostty 窗口 `true`）认为"该 Space 的窗口服务器成员"能把系统面板与真窗口分开。复测结果不支持：

| 窗口 | `data.spaces[0].space_id` | `membership` |
| --- | --- | --- |
| Ghostty 窗口 5066 | 1 | true |
| Emacs 主框 59532 | 1 | true |
| **Spotlight 面板 35（显示中）** | 1 | **true** |
| **Spotlight 预热面板 37（隐藏、alpha 0）** | 1 | **true** |
| ChatGPT 浮动窗 63327 | 1 | true |
| Finder "Downloads" 窗口 62259 | 1 | true |
| **控制中心面板 63390** | 1 | **false** |

结论：它**不是**"是不是普通窗口"的判据——Spotlight 的两个面板都是成员，控制中心的不是；隐藏的预热面板（alpha 0）也仍是成员，所以它也不等于"是否可见/呈现"。保留此表作为记录，并把"它到底表示什么"列入待定（§6.1）。

它误导的原因现在清楚了：`SLSCopySpacesForWindows` 回答的是"**归属关系**"（这个窗口属于哪些 Space），面板照样说自己属于这个 Space；而真正有用的那条是下一个子节里的"**该 Space 是否把它算作自己的窗口**"。

### 2.5 窗口服务器侧的窗口列表与位（**新的判据来源**）

用 [space_window_lists.m](../../examples/native_window_probe/space_window_lists.m) 直呼 `SLSCopyWindowsWithOptionsAndTags`，逐窗口读 `attributes` / `tags`（复现命令见该文件头部）：

| 窗口 | 0x0 | 0x1 | **0x2** | 0x4 | 0x7 | 在 0x7 里的 attributes | tags |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Ghostty 5066 | ✓ | ✓ | **✓** | ✓ | ✓ | — | 0x300000100482001 |
| 网易云主窗 63445（未最小化时） | ✓ | ✓ | **✓** | ✓ | ✓ | — | 0x300000100082001 |
| **网易云主窗 63445（最小化后）** | ✗ | ✓ | **✗** | ✓ | ✓ | **0x0** | 0x1300000100080001 |
| **Emacs 59532（最小化后）** | ✗ | ✓ | **✗** | ✓ | ✓ | **0x0** | 0x1300000100480001 |
| 网易云桌面歌词 63449（无边框） | ✗ | ✗ | **✓** | ✗ | ✓ | — | 0x1004c2802 |
| ChatGPT 浮动窗 63327（无边框） | ✗ | ✗ | **✓** | ✗ | ✓ | — | 0x2000000c2a02 |
| **Spotlight 面板 35** | ✗ | ✓ | **✗** | ✓ | ✓ | **0x0** | 0x2003000d0002 |
| **控制中心面板 63488（打开中）** | ✗ | ✗ | ✗ | ✗ | ✗ | 不在任何列表 | — |

读法：

- **`0x2` 列表 + `attributes & 0x2`** = "当前呈现的普通窗口"：四个真窗口（含两个**无边框**的）全在，两个系统面板全不在。
- **最小化的真窗口会掉出 `0x2`**，并在 `0x7` 里以 `attributes = 0x0` 出现——**与 Spotlight 面板在属性位上完全同形**，所以属性位单独不够。
- 区分它们的是 **`tags` 位**，而 Spool 已经在用这套判断：`src/manager.rs` 的 `found_valid_window()` 要求 `tags & 0x1`（或 `tags & 0x2 ∧ tags & 0x8000_0000`），最小化的两个真窗口满足，Spotlight 面板（tags `0x2003000d0002`）不满足，控制中心面板根本不在列表里。

因此判据是两条列表的组合，而不是单独任何一条（（§3.2）。注意**不能**直接拿 daemon 现成的 `windows_in_workspace` 当判据：它会把无边框的歌词窗与 ChatGPT 浮动窗一并排除（两者的 `tags` 不满足 `found_valid_window` 的第一支）。

## 3. 合成出的判据

### 3.1 一条总原则：每个字段只回答它自己的问题

| 事实 | 回答 | 不能回答 | 反例 |
| --- | --- | --- | --- |
| 窗口号（`_AXUIElementGetWindow`） | 有没有可管理的 surface | — | Finder 桌面、菜单、控件：无窗口号 |
| 父元素（窗口号 / role） | 是不是**顶层**元素 | 是不是系统 UI | 四组子元素：窗口号与父相同 |
| 系统 chrome（红绿灯） | 系统是否把它当窗口 | 无边框窗口 | ChatGPT 浮动窗：无按钮 |
| CG layer 带 | 窗口服务器把它放在哪个层级带 | 应用的自我声明？ | 应用可设 level（§2.3） |
| `subrole` | 窗口**种类**提示 | 是不是窗口 | Spotlight 报 `AXSystemDialog` |
| `settable` / 能力 | 能不能**摆进布局** | 是不是窗口 | 四个样本三种组合（§2.1） |
| Space **归属关系**（`SLSCopySpacesForWindows`） | 这个窗口属于哪些 Space | 是不是普通窗口 | Spotlight `true`、控制中心 `false`（§2.4） |
| **Space 的窗口列表与位**（`SLSCopyWindowsWithOptionsAndTags`） | 那个 Space 是否把它算作自己的窗口 | — | 控制中心面板不在任何列表（§2.5） |
| 用户规则 | **要不要** | 能不能（制造能力） | — |

准入 = 前两行是**必要条件**；chrome 与"Space 窗口列表"是**取或的证据**；`subrole` 只作旁证，`settable` 只在**布局决策**里用。

### 3.2 规则（四分类落地）

| 分类（既有研究的措辞） | 判据 | 处置 |
| --- | --- | --- |
| **附属窗口 / chrome** | 父元素与自身解析出**同一个窗口号**，或父 role ∈ {AXWindow, AXSheet, AXDrawer} | 排除，不建独立实体 |
| **临时 UI / 系统面板** | 无窗口号（菜单、控件、桌面 surface），或 **无系统 chrome ∧ 不是该 Space 的窗口**（既不在 `0x2` 呈现列表，也不满足 `0x7` + `found_valid_window`） | 排除 |
| **独立窗口** | 有窗口号 ∧ 顶层 ∧ 窗口样证据 | 纳入 |
| **未知** | 任一关键读失败 | **暂缓**，保留候选，有界重试 |

**窗口样证据**（按可证伪性排序，取或）：

1. 系统 chrome：`AXCloseButton` 或 `AXMinimizeButton` 存在——应用无法伪造、也无法轻易隐藏（Emacs、Ghostty 都靠它）；
2. 无 chrome 时：**该 Space 把它算作自己的窗口**——即在 `0x2` 呈现列表里且 `attributes & 0x2`，或（最小化的情况）在 `0x7` 列表里且满足 `found_valid_window(tags)`（§2.5）。

第 2 支现在是**窗口服务器记账的事实**：应用无法自报，也不受 `NSWindow.level` 影响，并且已经覆盖了无边框窗口（歌词、ChatGPT 浮动窗）与最小化窗口。Spool 侧不需要新的私有调用——`presentation_windows_in_workspace`（0x2）与 `found_valid_window` 都已存在。

**降级为旁证**：`subrole` 的 System 变体（`AXSystemDialog` / `AXSystemFloatingWindow`）在两个面板上 2/2 命中，但它是应用自填的字符串，且实测会随窗口状态变化（网易云主窗最小化后 `AXStandardWindow → AXDialog`），因此不再进入判据。CG layer 带与 Space 归属关系都已证伪（§2.3、§2.4），同样只作记录。

**用户规则**是唯一覆盖通道：`track=false` 排除；`track=true` 纳入（越过证据判断）；但规则元数据未读全时先 `Defer`。

### 3.3 样本验证

| 样本 | 决策依据 | 结果 |
| --- | --- | --- |
| Emacs 主框（含最小化后） | 证据 1（有 chrome，role 不参与），最小化时证据 2 补上 | 纳入 ✓ |
| Ghostty 窗口 | 证据 1（也是 `0x2` 呈现窗口） | 纳入 ✓ |
| 网易云主窗（未最小化 / 最小化后） | 证据 1 / 证据 2（`0x7` + tags 位） | 纳入 ✓ |
| **网易云桌面歌词**（无边框、layer 25） | 证据 2（`0x2` 呈现窗口，`attributes=0x2`） | 纳入 ✓ |
| ChatGPT 浮动窗（无边框、layer 3） | 证据 2（`0x2`） | 纳入 ✓ |
| 四组子元素（含 ChatGPT、Spotlight 的） | 附属（同窗口号） | 排除 ✓ |
| **Spotlight 面板** | 无 chrome、不在 `0x2`、`found_valid_window(tags)` 不通过 | 排除 ✓ |
| **控制中心面板** | 无 chrome、**不在任何列表** | 排除 ✓ |
| Finder 桌面 | 无窗口号 | 排除 ✓ |

十个样本全部落在期望结果上，**没有一处按应用名开特例**；判据现在是窗口服务器事实，剩下的待定项是这些位的稳定性与覆盖场景（§6.1）。

### 3.4 相对现行实现的简化空间

现行实现里可以删除或降级为"省一次读的短路"：`role == "AXWindow"` 门槛（Emacs 反例）、四个 subrole 名单、8 角色黑名单、`needs_fallback` 的两段式证据、以及把 `settable` 当窗口证据。`settable` 回到它该待的地方：布局决策（`NotMovable` / `NotResizable` → 浮动）。

## 4. 三值语义（沿用 [调用可靠性](ax-reliability-2026-09-17.md)）

- 所有判据都是三值：`Some(true)` / `Some(false)` / `None`。
- `None` 一律 `Defer`：**读不到不等于没有**。清除候选或撤销身份不得发生在未知之上。
- 只有 `Some(false)`（明确读到"没有"）才排除。

## 5. 关键发现：AX 侧无法区分，窗口服务器位可以

四个关键样本在 AX 侧几乎同构（都是 `AXWindow`、父都是应用、都没有红绿灯）：

| 样本 | subrole | layer | chrome | settable | Space 归属 | **`0x2` 列表** | `0x7` + tags 位 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Spotlight 面板（系统） | AXSystemDialog | 23 | ✗ | 1/1 | true | **✗** | ✗ |
| 控制中心面板（系统） | AXSystemDialog | 22 | ✗ | 1/0 | false | **✗** | ✗（不在列表） |
| 网易云桌面歌词（真窗口） | AXDialog | **25** | ✗ | 1/1 | true | **✓** | ✓ |
| ChatGPT 浮动窗（真窗口） | AXStandardWindow | 3 | ✗ | 1/0 | true | **✓** | ✓ |
| 最小化后的网易云主窗 / Emacs | AXDialog / AXStandardWindow | 0 | ✓（有红绿灯） | 1/1 | true | ✗（被最小化） | **✓** |

被证伪的列：

- **layer 带**不能排序系统与应用：真窗口的桌面歌词在 **25**，比两个面板（22/23）还高（§2.3）；
- **Space 归属关系**（`SLSCopySpacesForWindows`）不能分：Spotlight 面板与歌词窗都是 `true`（§2.4）；
- **`subrole`** 不能用：两个面板都报 `AXSystemDialog`，而且它会随窗口状态变化（网易云主窗最小化后 `AXStandardWindow → AXDialog`）；
- **`settable`** 不能用：三种组合里既有真窗口也有面板（§2.1）。

留下的是**窗口服务器的列表与位**（§2.5）：`0x2` 呈现列表区分"当前显示的普通窗口"，`0x7` + `found_valid_window(tags)` 补上"最小化的普通窗口"；两个面板在任何一支上都不成立。这条事实的性质也是我们要的：**应用既不能自报，也不能用 `NSWindow.level` 绕过**。

## 6. 规则待定项与测试方法

### 6.1 待定项

| # | 待定 | 影响 |
| --- | --- | --- |
| 1 | **option 位（`0x2`/`0x7`）与 `attributes`/`tags` 位跨 macOS 版本的稳定性** | 证据 2 完全依赖它；位是逆向来的（`found_valid_window` 的注释指向 yabai），不是苹果承诺 |
| 2 | `found_valid_window` 的第二支（`attributes` 0x0/0x1 + tag 位）除最小化窗口外还有谁会命中 | 若系统面板也能命中，证据 2 会在那里误收 |
| 3 | sheet 是否回答 `AXCloseButton` | 决定附属判据是否**必须**依赖窗口号（现在两者并存） |
| 4 | 全屏 Space（`kind: fullscreen`）里这两份列表的表现 | 目前只在用户 Space 上测过 |
| 5 | 是否有应用把子元素放进 `AXWindows` | 决定附属判据在清单路径的触发频率 |
| 6 | **Space 归属关系到底表示什么**（控制中心 false / Spotlight·歌词 true 的差别来源） | 现已降为记录（它不参与判据），但弄懂它能证明/否证上面的读法 |
| 7 | 窗口自己的 `0x2` 存在与 AX `AXMinimized` 是否会不一致（例如刚最小化的一瞬） | 三值语义下需要知道该信哪一个 |

### 6.2 一个仪表覆盖 1–5、7

除 3（sheet 固件）与 6（需要单独实验）外，其余待定都能从**候选级联合记录**里回答——把现在 `operation=admit` 那一行的信息扩成"判据 + 窗口服务器事实"：

```
subject=candidate wid=<窗口号> app=<bundle>|<pid> source=<inventory|discovery>
  role=<值|unreadable> subrole=<值|unreadable>
  close=<present|absent|unreadable> minimize=<present|absent|unreadable>
  movable=<t|f|?> resizable=<t|f|?>
  parent=<application|attached|other|unknown>
  member=<t|f|?>  layer=<n> alpha=<0..1> on_screen=<t|f>
  list02=<present|absent|?>                    ← 在该 Space 的 0x2 呈现列表里
  list07=<present|absent|?>  valid_window=<t|f|?>   ← 0x7 列表 + found_valid_window(tags)
  admit=<track|track_floating|ignore|defer> by=<哪一步拒绝>
```

- 记录点：`window_policy::admission_with_fallback` 的返回处一次（按 `wid` 去重）；`member`（`SLSCopySpacesForWindows`）与 `list02/list07/valid_window` 从该轮窗口服务器查询取（daemon 已经有这两份列表），`layer/alpha` 从已有的 `CGWindowListCopyWindowInfo` 结果取，都不新增调用。
- 汇总（每 5 分钟，与现有 census 同一节奏）：`结局 × 缺失判据` 计数矩阵，外加"无 chrome 且被拒"与"无 chrome 但被纳入"两张候选表。
- 判读：
  - **待定 1/2**：扫 `close=absent ∧ admit=ignore` 的行（是否误拒真窗口）与 `close=absent ∧ admit=track` 的行；再把 `attributes/tags` 与 `list02/list07/valid_window` 交叉，找"两条列表与裁决相反"的候选——那是位语义不稳的信号。
  - **待定 4**：统计全屏 Space 里 `list02/list07` 的分布（目前只在用户 Space 上测过）。
  - **待定 5**：统计 `parent=attached ∧ source=inventory` 的占比；若为 0，附属判据只在分步发现路径需要。
  - **待定 6**：把 `member` 与 `list02/list07/admit` 交叉，看归属关系是否与某一列强相关。
  - **待定 7**：比较 `AXMinimized` 与 `list02` 变化的时序（谁先翻转）。

### 6.3 待定 3 需要人工固件（探针即可，不必写代码）

固定 4–5 个系统 sheet，打开时用探针各记一次：`wid / parent_role / 三个按钮 / layer`：

1. TextEdit 未保存文档时关闭窗口的保存 sheet；
2. Finder 复制大文件时的进度 sheet；
3. System Settings 触发权限授权时的 sheet；
4. 浏览器下载确认（外部 sheet）；
5. 系统"安装新版本"类弹窗。

判读：若 sheet 回答 `AXCloseButton`，则"有 chrome ⇒ 是窗口"不足以排除它，附属判据必须依赖**窗口号**（父元素与自身窗口号是否相同），不能只依赖父 role。

### 6.4 何时可以把规则写进契约

四个条件同时满足：

1. 待定 1、2 各有结论（尤其位语义是否跨版本稳定），待定 4–7 有分布；
2. §6.3 的 sheet 固件记满；
3. §3.3 的样本落成 mock 测试固件（Emacs 主框、Spotlight、控制中心面板、ChatGPT 浮动窗、Finder 窗口与桌面、四组子元素）；
4. 明确降级路径：`subrole` 或 layer 任一被证伪时，规则退回 `chrome ∨ 用户规则`，并把系统 bundle 清单作为可选兜底（[surface admission 地图](../wayfinding/window-surface-admission/map.md) 里已记为"未实施"）。

## 7. 相关

- 契约与现状：[窗口准入与平铺规则](../WINDOW_POLICY.md)
- 四分类的来源：[窗口排除策略](window-exclusion-policy.md)、[平铺策略](window-tiling-policy.md)
- 三值与失败语义：[AX 与 CG 调用可靠性](ax-reliability-2026-09-17.md)
- 误纳管事件：[subrole 单独不构成窗口](../wayfinding/window-surface-admission/issues/01-window-chrome-evidence.md)
- 访问层目标：[窗口访问层地图](../wayfinding/window-access-layer/map.md)
- 本文用到的读探针（已入库）：[space_window_lists.m](../../examples/native_window_probe/space_window_lists.m)（某 Space 的窗口列表与位）、[ax_window_facts.m](../../examples/native_window_probe/ax_window_facts.m)（某应用的 `AXWindows` 事实与 CG 表面）
