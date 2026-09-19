# 窗口身份：编号复用、NSWindow.windowNumber 与 CFHash(AXUIElement)

调研日期：2026-09-16。本机 macOS 26.6.2 (25G83)，单显示器，一个登录会话。
对应票：[窗口唯一标识的核实](../wayfinding/declarative-state/issues/27-window-identity-verification.md)。
探针：[scripts/probe-window-identity.m](../../scripts/probe-window-identity.m)（只创建/销毁自己的小无边框窗口，无任何写操作或跨应用操作）。

2026-09-18 的第六节另用 [examples/native_window_probe/ax_element_tree.m](../../examples/native_window_probe/ax_element_tree.m)
的 `ident` / `brute` / `survey` / `attrs` / `ancestors` 模式，以及
[ax_press.m](../../examples/native_window_probe/ax_press.m) 的 `press-element` / `select-tab`
（后者是唯一会执行 AX 动作的探针，只用于驱动 tab 选择）。

## 结论摘要

- **一手文档只保证"当前用户会话内唯一"，不说寿命与复用**（[1]、[2]、[H]）。`NSWindow.windowNumber` 的文档同样不讲复用（[3]）。
- **实机没有复现复用**：同一登录会话内 4 个进程、275 次"创建→销毁→再创建"循环、3 轮 4 窗口批量、"释放中间槽位"三种场景，编号**单调递增、无一重复**（48264…48614）。代码注释里"WindowServer 会复用整数 ID"这一断言**没有一手出处，也没有现场证据支持**；但也没有任何文档保证它不会发生。
- **`NSWindow.windowNumber` 与 `kCGWindowNumber` 在实机上是同一个数值**（全部配对样本相等），尽管 Apple 文档明确写"isn't the same as the global window number assigned by the window server"（[3]）。→ 二者不能当作两条独立证据互相佐证。
- **`CFHash(AXUIElement)` 不是对象地址，而是基于底层元素身份的取值哈希**：同一 pid 的两次 `AXUIElementCreateApplication` 是不同对象（不同指针）却 `CFEqual=1` 且 `CFHash` 相等；不同 pid 不等且哈希不同。窗口元素是否同样如此**未验证**（本机进程无辅助功能信任）。
- **本次未完成的另一半**：`AXIdentifier` 是否自动反映 `NSWindow.identifier`、同一窗口两条 AX 路径的元素是否 `CFHash` 相等、`_AXUIElementGetWindow` 是否等于该窗口的 `kCGWindowNumber`——都需要辅助功能权限，见"未验证"。

## 核实方式

运行时探针（本机、单会话、只读）加一手文档/头文件核对。探针编译与运行：

```sh
clang -fobjc-arc -O0 -Wall -framework AppKit -framework ApplicationServices \
  -o /tmp/probe-window-identity scripts/probe-window-identity.m
/tmp/probe-window-identity 100          # 第二个可选参数 prompt-trust 触发系统权限提示
```

## 一、`kCGWindowNumber` 在窗口销毁后是否被复用

### 文档

- Apple 文档（[1]，页内原文）：*"The value for this key is a `CFNumber` type … that contains the window ID. The window ID is unique within the current user session."*
- 本机 SDK `CGWindow.h`（[H]）：*"The window ID, a unique value within the user session representing the window."*
- 两处都只声明唯一性，**不声明寿命，也不声明复用行为**。

### 实机观测

| 场景 | 观测结果 |
| --- | --- |
| 同进程顺序 100 次"创建→销毁→再创建" | 100 个互不相同的编号，0 次重复；编号连续递增 48496→48595 |
| 4 窗口批量 ×3 轮（每轮全部关闭后再开下一轮） | 48596–48599 / 48600–48603 / 48604–48607：跨轮也不复用 |
| 创建 4 个后只关闭中间一个 | 被释放的 48609 未被复用；新窗口拿到 48612（下一个编号） |
| 跨进程（4 个进程依次运行） | 48264…48322 → 48323…48461 → 48462…48494 → 48496…48614：前一个进程整体退出、其窗口全部销毁后，编号仍继续递增 |

汇总：同一登录会话内 275 次同进程创建/销毁 + 12 次批量创建 + 一次释放中间槽位，**0 次复用**；本会话已观察到的编号范围是 48264…48614（连续、无空洞被重新填回）。

### 结论与后果

- **未复现不等于保证**。会话编号空间有限，WindowServer/登录重建、编号空间耗尽、更长的会话未被覆盖，而文档没有给出任何承诺。因此本次观测**不足以**把"编号在同一会话内不复用"当作事实写进证据模型。
- 因此**维持现行谨慎策略**：窗口编号仍必须由 pid/bundle（以及 AX 属性或几何）佐证才能建立候选绑定，绝不单独充当身份；跨登出/重启本来就无文档保证。
- 但代码里"`WindowServer` 会复用整数 ID"的断言属于**过度断言**：它既没有一手出处，也与本次现场观测不符。正确表述是"复用未被观测到、且无文档保证，故编号仍需佐证"。

## 二、`NSWindow.windowNumber` 与 `kCGWindowNumber` 的关系

### 文档

- `NSWindow.windowNumber`（[3]）：摘要 *"The window number of the window's window device."*；讨论 *"Each window device in an application is given a unique window number—note that this isn't the same as the global window number assigned by the window server."*，以及 *"If the window doesn't have a window device, the value of this property is equal to or less than `0`."*
- `kCGWindowNumber` 的唯一性范围是"当前用户会话"（[1]、[2]）。文档把两者描述成不同概念（应用内 window device 编号 vs window server 的全局编号）。

### 实机观测

每次只创建一个窗口，用 `CGWindowListCopyWindowInfo(kCGWindowListOptionAll)` 的集合差取出该窗口的 `kCGWindowNumber`，再与该 `NSWindow` 的 `windowNumber` 比对：

```
PAIR phase=sequential index=0 ns_windowNumber=48496 cg_windowNumber=48496
...
TARGET ns_windowNumber=48613 anonymous_ns_windowNumber=48614
```

本机 macOS 26.6.2 上，普通 AppKit 窗口的两个数值**全部相等**（120+ 样本，含设置与未设置 `identifier` 的窗口，含顺序、批量、部分关闭三种场景）。

### 结论与后果

- 文档的"不同"是概念与所有权口径（应用内唯一 vs 会话内唯一），不是数值不同；在本机实现上它们是同一个整数。
- Spool 目前不读 `NSWindow.windowNumber`（只有 overlay 用 `NSWindow`），所以现在没有"两条独立证据"的问题。记录此条是为了防止今后把二者当作互相独立的佐证。

## 三、`CFHash(AXUIElement)` 到底哈希什么

### 文档

- `AXUIElement.h`（[H]）只说 `AXUIElementRef` 是 `CFTypeRef`，可与 `CFRetain` / `CFRelease` / `CFEqual` 等 Core Foundation 多态函数一起使用；**没有一句关于 `CFHash` 语义或元素等价判定的说明**。
- Apple 文档页 `AXUIElement`（[4]）只有摘要 "A structure used to refer to an accessibility object." 与一段概述，没有等价/哈希语义。
- `kAXIdentifierAttribute`（[5]）在文档里**只有符号本身**（macOS 10.7+，无 Discussion 文本）：不说明谁提供它、是否稳定、是否唯一。头文件（[H]）也只是一行 `#define kAXIdentifierAttribute CFSTR("AXIdentifier")`，归在 "UI element identification attributes" 下。
- `NSWindow.identifier` / `NSUserInterfaceItemIdentification`（[6]）的文档说明它是**应用内**用于状态恢复的唯一标识：*"Identifiers are used during window restoration operations to uniquely identify the windows of the application."*；恢复要求"每个窗口配置唯一 identifier、frame autosave name 与 restoration class"（[7]）。这是应用自己维护的恢复标识，不是窗口服务器身份。

### 实机观测（不需要权限的那一半）

```
AX_OBJECT first=47434252224 second=47434252080 other=47434251984 system_wide=47434251408
AX_OBJECT_SAME_PID equal=1 same_hash=1 first_hash=1634788537 second_hash=1634788537
AX_OBJECT_OTHER_PID equal=0 same_hash=0
AX_OBJECT_HASH_IS_POINTER first=0 second=0 system=0
AX_OBJECT_UNTRUSTED_READ error=-25208 value=(none)
```

- 同一个 pid 的两次 `AXUIElementCreateApplication` 返回**不同对象**（指针 47434252224 vs 47434252080），但 `CFEqual=1`、`CFHash` 相等（1634788537）且哈希不等于指针 ⇒ `AXUIElement` **实现的是取值哈希**，取自底层元素身份，而不是对象地址。
- 不同 pid（`other`）⇒ `CFEqual=0`、哈希不同。
- 未受信任的进程读取自己的 `kAXWindowsAttribute` 得到 `-25208` = `kAXErrorNotImplemented`（[H] `AXError.h`），没有拿到值。

### 对 `WindowIncarnation` 的意义与仍未验证的部分

`WindowIncarnation` 是 `CFHash(element)`（`src/manager/windows.rs`）。上面这一半说明"两次拿到同一元素的包装对象会哈希相同"这件事**在应用级元素上成立**，因此"包装对象不同 ⇒ 哈希必不同"的假阴性风险比原先设想的小。但**窗口级**元素是否同样如此仍未验证：同一窗口经 `kAXWindowsAttribute`、`kAXFocusedWindowAttribute`、`AXUIElementCopyElementAtPosition` 三条路径取得的元素是否 `CFEqual`/`CFHash` 相等，需要辅助功能权限才能测。

第六节补测了这条哈希的实际形式（`base + 16 × element_id`，base 按连接分组），以及它作为多 tab 窗口标识时的稳定性。

## 四、对 Spool 证据阶梯的意义

| 证据 | 状态 | 在恢复中的用法 |
| --- | --- | --- |
| `kCGWindowNumber` | 会话内唯一（文档 [1][2]）；本会话未见复用（实机）；寿命与复用无文档 | 同一登录会话内最强的单条**提示**，但必须由 pid/bundle（必要时再叠加 AX 属性/几何）佐证；跨登出无效 |
| `pid` + `bundle_id` | 文档级事实 | 应用级连续性必要条件，不区分同一应用的多个窗口，不构成身份 |
| `AXIdentifier` | 文档只有符号（[5]）；是否由 AppKit 从 `NSWindow.identifier` 填充**未验证** | 若验证可用，才可能升为主证据，并需要"应用未提供时"的回落阶梯 |
| `NSWindow.identifier` / 应用状态恢复 | 应用自己实现的**应用内**恢复标识（[6][7]） | 只能经 `AXIdentifier` 间接观察；不是服务器身份 |
| 标题/AX role/几何 | 会变化 | 佐证，不是身份 |
| `CFHash(AXUIElement)` | 取值哈希（实机，应用级元素） | 现有 `incarnation` 用法保持；窗口级路径等价性未验证，不能假定"两条路径必然相等" |

## 五、未验证与边界

- 只在本机、单会话、单显示器、普通 AppKit 窗口上观测；未覆盖其他实现创建的窗口（SkyLight/私有层窗口、无窗口设备的窗口）、原生 tab 成员、以及编号空间耗尽或极长会话。
- 未做跨登录/重启观测；编号跨登录本就无文档保证。
- **未验证**：`AXIdentifier` 是否反映 `NSWindow.identifier`（需要给探针进程辅助功能权限后重跑 `probe-window-identity`；`--prompt-trust` 只触发系统提示，授权后需重启探针）。
- **2026-09-18 补测（第六节）**：上面原本列在"未验证"里的两项已由 token 路径验证——
  ① **不同 AX 路径的 `CFHash` 等价**：Finder 的窗口元素经 `AXWindows` 读到 hash `1668332970`，
  经 token 枚举（`element_id=42`）得到同一个值；tab group 同理（`1668333690` / `element_id=87`）。
  ② **`_AXUIElementGetWindow` 的返回值就是 `CGWindowListCopyWindowInfo` 里的窗口号**：同一组数值
  在两个来源里逐一对应（`65453`/`65454`/`65455` 等），本节全部表格都建立在这一致性上。
- 本调查不改动任何运行期行为；`incarnation` 语义若需要变，另开票。

## 六、AX 元素身份：多 tab 窗口的可用标识（2026-09-18 实测）

本节回答"多 tab 窗口到底能不能有一个稳定标识"。结论：**能，但它不是窗口号，而是应用自己那个窗口对象的 AX 元素身份**——对带 tab 的窗口就是直接 `AXTabGroup` 元素，对不带 tab 的窗口就是窗口元素本身；它可读的就是 `CFHash(element)`（即 Spool 存的 `WindowIncarnation`）。以下全部是 2026-09-18 在 macOS 26.6.2 上的实测，探针
`examples/native_window_probe/ax_element_tree.m`（`ident` / `brute` / `survey` / `attrs`）与
`ax_press.m`（`press-element`）。

### 6.1 三个候选，两个被否

| 候选 | 实测结果 |
| --- | --- |
| 窗口的某个 AX 属性携带唯一 id | **否**。`attrs` 模式枚举 Finder 窗口声明的全部属性，唯一的 id 型属性是 `AXIdentifier = FinderWindow`（所有 Finder 窗口共用的类名）；`AXTabGroup` 与 tab 元素连 `AXIdentifier` 都没有。随后对当机所有应用的 `AXWindow` 元素做了一次 `AXIdentifier` 普查：**没有任何应用提供"每窗口唯一"的 identifier** —— Finder 3 个窗口全是 `FinderWindow`、Ghostty 7 个全是 `TerminalWindowRestor…`、Chrome 7 个里只有 1 个非空（`save-panel`）、WeChat / Cursor / ChatGPT / VS Code 全为空。⇒ 有值的是**类名**，不是窗口身份 |
| 窗口服务器侧的"分组/附属"关系 | **否**：`SLSWindowIteratorGetParentID` 对 Finder 与 Ghostty 的全部 tab 表面都是 `0`；`SLSWindowIteratorCopyAttachedWindows`（声明为 `CFArrayRef`，实际返回**另一个 `SLSWindowIterator`**，私有类型 id 81）对全部 tab 表面都是**空集**。`attributes`/`tags` 只是类别/状态位（Finder 与 Ghostty 的窗口表面 tags 逐位相同） |
| **AX 元素身份** | **是**（见 6.2） |

### 6.2 实测：谁在切 tab 时保持身份

样本：Finder（pid 87963，一个窗口、3 个 tab），窗口当时位于**不可见 Space**（`AXWindows` 里没有它），因此全部元素由 token 路径（`brute`）枚举，切换由 `press-element` 完成——**整个过程不依赖窗口可见，也不需要人工操作**。

| element_id | role | 切换前 | 切换后（按下 element_id=116 那个 tab） |
| --- | --- | --- | --- |
| 42 / 43 / 44 | `AXWindow` | hash 1668332970 / …986 / …002，wid 65453 / 65454 / 65455 | **完全不变** |
| **87** | `AXTabGroup` | hash **1668333690**，**wid=65453** | hash **1668333690**，**wid=65454** |
| 115 / 116 / 117 | `AXRadioButton`（tab） | hash …138 / …154 / …170，`AXValue` 1 / – / – | hash **全不变**，wid 换成 65454，**选中值 1 从 115 移到 116** |

三条结论：

1. **一个多 tab 窗口同时存在多个 `AXWindow` 元素**（每个 tab 表面一个，wid 固定），"被公开"只是其中与当前表面一致的那一个出现在 `AXWindows` 里。所以**窗口元素的身份按表面划分**——这就是我们此前测到"公开窗口元素的 hash 随 tab 切换而变"的机制，不是元素被重建。
2. **`AXTabGroup` 是表面无关的稳定对象**：切 tab 前后同一个元素（hash 不变），只有它指向的 `AXWindow` 归属变了（65453 → 65454）。tab 元素同样稳定。
3. **不可见 Space 的窗口既可以识别也可以操作**：token 路径既能枚举出它的整棵树，也能按下它的 tab（`err=0` 且选中状态真的变了）。这是 ADR 0006 想要的"不可见 Space 也能接受编辑"在 AX 侧的直接证据（至少对 tab 选择这种应用内状态成立）。

### 6.3 `CFHash` 的机制：`hash = base + 16 × element_id`

同一次全量枚举里，把每个元素的 `hash - 16 × element_id` 算出来会发现它是个常数：

- Finder：42→…970、43→…986、44→…002、55→…178、87→…690、115→…138 全部满足，`base = 1668332298`；
- Ghostty：id 50–130 一组 `base = 1668245155`；id 657–672 另一组 `base = 1701791395`（每组内部各自成立）。

⇒ `CFHash(AXUIElement)` 不是内存地址，而是 **(连接基数, 元素编号)** 的线性编码。

- **好处**：`CFHash` 就是元素身份的**可读数值**，可以直接当身份键使用（Spool 已经在这么做），并且它能由 `(pid, element_id)` 暴力重建——`0x7fff` 全量枚举约 0.4 秒。
- **边界**：`base` **按连接分组**——同一进程可以有多组（实测 Ghostty 同一次枚举里有两组，
  用户确认当时 Ghostty 确实有两个窗口）。因此 `CFHash` 只保证"同一连接内元素↔数值一一对应"，
  **跨连接不保证不碰撞**（两组的 base 相差 16 的整数倍时，不同元素会得到相同 hash）。它是
  "会话内可用的身份键"，不是全局唯一键。
- **`base` 是"连接"级的，不是可靠的窗口键（前后两次实测互相矛盾）。**
  - Ghostty：两个 base，各自是一棵自洽的树（从各自的 `AXTabGroup` 沿 `AXParent` 上溯，父元素
    都在同一 base 内，最上层是共享的 `AXApplication` hash 1634759508），且用户确认当时
    Ghostty 正好两个窗口——符合"一个 base 一个窗口"。
  - Finder：**两个窗口（用户那个 wid 65453/65454/65455，我这轮自己开的 wid 68934/68942/68947）
    共用同一个 base 1668332298**——与"一个 base 一个窗口"矛盾。
  ⇒ 结论修正为：base 是 AX 连接级的分组，**连接与窗口不是一一对应**，所以**不能把 base 当作
  窗口键**；可用的窗口标识仍然是锚点（`AXTabGroup`）或窗口元素自身的 `CFHash`。
- **关 tab 到只剩 1 个时的实测（2026-09-18，自建样本窗口）**：

| 时刻 | 窗口元素 | 锚点 | 呈现表面 |
| --- | --- | --- | --- |
| 3 个 tab | id 170 / hash 1668335018 | id 168 / hash **1668334986** | 68947 |
| 关 1 个（剩 2） | id 160 / hash 1668334858（**换了**） | id 168 / hash **1668334986**（不变） | → 68942 |
| 关到剩 1（tab bar 收起） | id 152 / hash 1668334730（**又换了**） | **消失**（`role=?`，读它返回 invalid） | → 68934 |

  两点新事实：① **关掉的那个 tab 的表面与其 `AXWindow` 元素一起被销毁**（68942/68947 从 CG 与
  AX 两侧同时消失），而**存活下来的是另一个早就存在的 parked 表面的元素**（152）；② **锚点最后
  一次解析指向的那个元素（160/68942）正是被销毁的那个**，所以"锚点死前的最后一次解析"**不能**
  用来维持连续性。

- **但"表面的归属"有一处不吻合（未解释）**：按 base 分组后，组 A（窗口 A）有 5 个 `AXWindow`
  元素（wid 42 / 2309 / 5066 / 5083 / 42463）却只有 **4 个 tab**，组 B 是 2 个 `AXWindow` 对
  **2 个 tab**（吻合）。多出来的 wid=42 尺寸是 960x948，与组 A 其余表面（1150–1230 × 949–965）
  明显不同，且它确实还在 CG 表面列表里。可能是一个"没有 tab 的备用/预热的窗口设备"，也可能
  是关闭 tab 后未回收的元素——本次没有区分。⇒ **"一个 tab 一个表面"在组 A 上不成立**，
  用 base 分组推surface 归属时需要叠加窗口服务器存活与几何校验。

### 6.4 稳定性包封（把 6.2 与前面几轮的实测合起来）

| 操作 | 锚点（`AXTabGroup` 或窗口元素）身份 | 窗口号（表面） |
| --- | --- | --- |
| 切 tab | **不变**（6.2 实测） | 变 |
| 增 tab（2026-09-18 第二轮） | **不变** | 新表面出现 |
| 关别的 tab（同上） | **不变** | 被关的那个表面被回收 |
| 最后一个 tab 被关（tab bar 消失） | **锚点元素失效**（`-25202`）⇒ 回落到窗口元素 | — |
| **还剩 1 个 tab 时再加 tab**（tab bar 回来） | **出现全新的锚点对象**（新元素、新 hash）⇒ 无法用句柄证明"同一扇窗" | **新表面出现、旧表面保留为 parked**（实测 69057 → 69160，且旧表面没被销毁） |
| **Move Tab to New Window**（拆出 tab） | **锚点对象本身不变**（hash 相同），但**被重新挂到另一个窗口元素**下（实测父元素由 wid 69057 的元素变为 wid 69063 的元素）⇒ 跟锚点走的实体跟随"保有 tab bar 的那个窗口" | 被拆出的窗口没有锚点 |
| 窗口移到不可见 Space（第四轮 / 6.2） | **不变**（保留句柄与 token 枚举都成立） | 表面仍在，`onscreen` 丢失 |
| 全屏往返 / 窗口集重建（第三轮） | **被替换**（hash 变，指向仍属同一实体） | 新表面 |
| 应用重启（第三轮） | **失效**（`-25204`，pid 与全部 id 换新） | 全部换新 |

### 6.5 对 Spool 的含义（推断）

- 现在的 `WindowIncarnation` 取自**窗口元素**（`manager/windows.rs` 的 `ax_window_incarnation(&self.ax_element)`）⇒ 按表面划分 ⇒ 切 tab 就变。这正是"多 tab 窗口身份不稳"的直接来源。
- 若把实体的原生身份改为**锚点的身份**（有 `AXTabGroup` 时用它的 `CFHash`，没有时用窗口元素的），那么切 tab、增 tab、关别的 tab、进不可见 Space 都**不会**改变实体的原生身份；`wid` 只保留"当前呈现的是哪个表面"的语义——与 `WINDOW_POLICY.md` 三层模型（实体 / 控制目标 / 表面）正好对齐。
- 需要保留的回落与刷新：锚点失效（tab bar 消失、应用重建 chrome）时改用窗口元素并重新解析；跨重启一律视为新身份，靠既有的一对一撤回规则接续。

**建议的身份方案（可实施，待批准）**：

1. **实体原生身份 = 锚点元素的 `CFHash`**：有直接 `AXTabGroup` 时取它，没有时取窗口元素。
   这样切 tab / 增 tab / 关别的 tab / 窗口进入不可见 Space 都**不改变实体的原生身份**；
   `wid` 只表示"当前呈现的是哪个表面"。
2. **锚点生命周期**：锚点失效（`-25202`，最后一个 tab 关闭收起了 tab bar）或应用重建
   chrome（全屏往返，锚点被替换为新对象）时，**重新解析锚点并把新锚点认作同一实体**——
   这正是 `CONTEXT.md` 的 "reconciliation replaces that target on the same entity"，
   但现在这条规则只用于**控制目标**，没有用于**身份**。
3. **跨重启不接续**：`-25204` 且 pid 换新，一律按新身份处理，走既有的一对一撤回规则。
4. 与现状的差距：现在的 `WindowIncarnation` 取自**窗口元素**（`ax_window_incarnation(&self.ax_element)`），
   所以切 tab 必然换 incarnation；上面的改动把身份来源换成锚点，`WindowKey`/事件对齐等处
   在切 tab 期间不再看到"身份变化"。**风险点是 `WindowKey { id, incarnation }` 以 wid 为键**，
   切 tab 时 wid 仍会变，所以这次改动只消除"同一 wid 下的身份抖动"，不替代既有的实体重指向。

### 6.6 泛化性：`AXTabGroup` 只由"需要它的那些应用"提供（2026-09-18 实测）

对当机所有拥有窗口服务的应用做了一次 token 全量扫描（`brute`，上限 20000 个 element id，
不受 Space 可见性影响）：

| 应用 | AXWindow 元素 | **AXTabGroup** | AXRadioButton | 说明 |
| --- | --- | --- | --- | --- |
| Finder | 3 | **1** | 3 | 原生 AppKit tab |
| ghostty | 7 | **2**（两个窗口各一） | 6 | 原生 AppKit tab |
| Google Chrome | 12 | **0** | 0 | 12 个 `AXWindow` 里只有 2 个是真窗口（1920x1003），其余是它自己的弹出/子窗口（115/139/87/84 高等工具栏尺寸）；tab 在窗口内自绘。**注意 `AXWindow` 元素数 ≠ 窗口数**：Chrome 会把 layer 999 / alpha 0.00 / 368x50 的临时面板也作为 `AXWindow` 公开，`AXWindows[0]` 因而可能是它（与 Finder 的 layer-103 tooltip 同类） |

**Chrome 的补充实测（2026-09-18）**：尺寸过滤后，Chrome 每个窗口只有**一个窗口尺寸表面**
（`46791`，1920x1003；同窗口的工具栏 1920x115 `51710`、标签条 1920x47 `46794` 是**固定的
UI 分片**，不是每 tab 一个）。其真窗口的 AX 元素是 `element_id=3803` / `hash=1903220155` /
`sub=AXStandardWindow`。用户实际切了一次 Chrome tab，**watch 全程没有记录到任何表面集合变化**
（进程存活、日志无新增行）⇒ 与"tab 在窗口内自绘、表面不随 tab 变"一致。**但"窗口元素 hash 是否
不变"这一点仍待一次配对读数确认**（见"未验证"）。
| WeChat | 5 | 0 | 1 | tab 自绘 |
| CursorUIViewService | 17 | 0 | 0 | — |
| ChatGPT | 2 | 0 | 0 | — |
| Code（VS Code） | 1 | 0 | 2 | tab 自绘 |
| AlDente / Paseo | 1 | 0 | 0 | 无 tab |

⇒ **判据是完备的**：`AXTabGroup` 存在 ⟺ 应用使用原生 tab ⟺ 选中 tab 会更换窗口表面。
反过来，其它应用的 tab 在窗口内自绘、**表面不随 tab 变化**，窗口元素的身份本身就够用。

**因此多 tab 场景下的完整标识规则是**：

1. 窗口有**直接 `AXTabGroup`** → 标识 = 该元素的 `CFHash`；表面（`wid`）只是"当前呈现的哪个
   tab"，它的 `AXWindow` 属性给出当前控制目标。
2. 没有 → tab 是应用内自绘 → 标识 = **窗口元素**的 `CFHash`（表面不随 tab 变）。
3. 锚点在**最后一个 tab 被关闭**（tab bar 收起）时失效（`-25202`）→ 按 2 回落；
   应用**重建 chrome**（全屏往返、macOS 26 窗口集）时锚点被替换（hash 变）→ 按"同一实体
   更换目标"处理；**进程重启**后一律视为新身份（`-25204`）。
4. `CFHash` 只在**同一连接内**一一对应（base 按窗口分组），跨连接可能碰撞 ⇒ 它是
   **会话内身份键**，不能当全局唯一键持久化。

与 Spool 现状的差距：`WindowIncarnation` 现在取自窗口元素，所以第 1 类应用切 tab 就换
incarnation；把身份来源换成"锚点（有则 tab group，无则窗口元素）"即可消除这一抖动，而
`presentation_anchor` 已经在保存那个锚点对象。

仍未解释的一处（6.3 末尾）：窗口 A 有 5 个 `AXWindow` 元素却只有 4 个 tab（多出的 wid=42
尺寸 960x948 明显不同），"一个 tab 一个表面"在它身上不成立。

### 6.7 影响面：**不能**把 `WindowIncarnation` 改指锚点（2026-09-18 代码分析）

第六节建议"身份取锚点哈希"。落地前必须看清 `WindowIncarnation` 今天被谁按什么语义用——它现在是
**窗口元素（表面）的 `CFHash`**，而下列消费者全部按**同一个语义**使用它：

| 消费者 | 位置 | 作用 | 若改成锚点哈希 |
| --- | --- | --- | --- |
| inventory 身份集合 | 产出：`manager/app.rs:298-313`（`(wid, ax_window_incarnation(&element))`，element 是该应用公开的窗口元素）；比较：`ecs/reconcile.rs:646-660`（`WindowKey{id, incarnation}`、`inventory_buckets`）与 `record_discovered` | 判断某 wid 的候选是否"已跟踪/唯一" | **永不匹配** → 已跟踪的窗口被当成新窗口反复 spawn；`unique_identity` 判定失真 |
| AX 通知 | 产出：`manager/app.rs:588-610`（`notify_window` 把观察元素的 incarnation 放进 `WindowMinimized/Deminimized/Destroyed/TitleChanged`）；匹配：`ecs/triggers.rs:686-708`、`:1333`，实现见 `ecs/params.rs:367`（`find_incarnation`）与 `:414`（`find_parent_incarnation_any`） | 把事件对到具体实例 | **事件全部对不上** → 走到 "Duplicate event" 分支：实体不销毁、最小化/标题状态不更新 |
| 焦点观测复核 | `ecs/triggers.rs:443-444`（`observation.incarnation.is_none_or(\|i\| window.incarnation() == i)`） | 焦点复核只作用于同一实例 | 带 tab 窗口的焦点观测被丢弃 |
| 几何轮次 | `ecs/window_geometry.rs:127`、`:267`、`:541`（`PendingGeometry{window_id, incarnation}`） | 把读回结果对到发起时的实例 | 读写都用实体自己的值，自洽；但语义由"表面世代"变成"实体身份"，`wid` 变化时仍因 wid 不匹配而失效 |
| 应用级 pid 复用 | `manager/windows.rs:837`（`EnhancedUiKey::new(pid, ax_window_incarnation(&application))`） | pid 复用检测 | 不受影响（用的是**应用**元素） |

⇒ **`WindowIncarnation` 保持不动**。正确形状是**新增一个独立字段**（例如 `native_identity`）：

1. 值 = 有直接 `AXTabGroup` 时取它的 `CFHash`，否则取窗口元素的 `CFHash`（即今天的 incarnation）；
2. **只**用于实体连续性决策：`replacement_source`（`triggers.rs:1439/1450/1494`）、
   `refresh_window_representations`（`reconcile.rs:1380` 起）与诊断/观测；
3. 现有全部 `WindowIncarnation` 消费者一行不改，事件与 inventory 语义保持"表面世代"；
4. 与 dead-anchor 修复的交互：锚点失效（`-25202`）时 `native_identity` **在同一实体上就地回落**
   到窗口元素哈希；（2026-09-19 实测复核：**未按此实施**——`retained_identity` 锚点失效后返回 `None`，不回落窗口元素哈希。回落需要一个阻塞式验证读，违背“Reading it never blocks”；且死亡锚点的缓存哈希不会被任何新候选复现（§6.8 F4），回落对匹配毫无区分度；实体延续由“实体不因身份源消失而终结”（ADR 0012）承担，控制目标回落由 `represented_window_id` 承担。）
5. 收益：`replacement_source` 目前要靠"几何 + 呈现 + 所有权"推断，而实测已出现**多个表面完全同
   矩形**（64090/62245、69066/69160）。有了 `native_identity` 可以先用"锚点哈希相同"直接判定同一
   实体，几何降级为佐证——这正是"唯一标识"要解决的问题。

**已实施（2026-09-18）**：①②两条按原样落地——`WindowApi::retained_identity()`（`manager/windows.rs`，
锚点哈希，无锚点时 `None`）与 `replacement_source` 里的唯一匹配判据（`ecs/triggers.rs` 的
`retained_identity_match`）；`WindowIncarnation` 未改，全部既有消费者不动。同时修掉了
"C12"：锚点元素失效（`kAXErrorInvalidUIElement`）时作废缓存并回落到"窗口自己就是控制目标"
（`retained_chrome_is_gone` + `invalidate_retained_anchor`），只有 `kAXErrorCannotComplete`
等其它错误仍保持未解析。测试：`only_a_destroyed_retained_object_falls_back_to_the_window_itself`
与 `a_retained_chrome_identity_outranks_ambiguous_publication_evidence`（后者去掉判据即变红）。

**Chrome 的结论（A1，2026-09-18 配对读数）**：用户切换 Chrome tab 期间，watch 全程无新增行
（进程存活），且事后配对读数与切换前完全一致（`element_id=3803` / `hash=1903220155` /
`wid=46791`）。⇒ **Chrome 切 tab 既不换表面也不换窗口元素身份**，与"tab 应用内自绘、一个窗口一个
窗口尺寸表面"一致；因此第 2 条规则（无 `AXTabGroup` ⇒ 窗口元素身份即窗口身份）对 Chrome 成立。

### 6.8 真实桌面复测（2026-09-19）：Finder tab 机制、死锚实测、AXWindows 空发布

当天下午用 probe 在真实桌面（Finder/Ghostty/Terminal/Chrome 均在运行）复测。全部操作在自建的
Finder 临时窗口（指向 `/tmp`）上进行，测完按 AppleScript index+bounds 精确关闭；用户原有 Finder
窗口全程未动（wid 与 AXWindow hash 自始不变）。无窗口标题进入本文档。

- **F1 每 tab 一个表面（Finder）**：切 tab 时发布窗口元素与 wid 随选中 tab 切换（70267 ↔ 70273）；
  `AXWindows` 属性只发布当前选中 tab 的元素，另一 tab 的表面进入停放（parked，SLS 查得到、
  attributes=0x1、CG onscreen=no）。
- **F2 锚点跨切换稳定**：tab bar 出现后 tabgroup hash 在反复切 tab 中恒定（1668336186），且其
  `AXWindow` 属性随选中 tab 指向对应表面；tab 单选按钮元素每次刷新 hash 都变（保持
  base+16×element_id 结构）。⇒ 锚点是唯一跨 tab 稳定句柄；`retained_identity` 相等 → 同一实体的
  线上路径在本次测试里走通。
- **F3 表面重建**：单 tab→双 tab 窗口表面更换（70267→70273）；收起 tab bar 回到存活 tab 的表面
  （70273，同一元素）；再次开 tab 又换表面（70284）。含义：**单 tab 窗口首次开 tab 时旧侧没有锚
  点**，连续性只剩几何（本机实测外框不变，几何引导可兜底；端到端未验证）。
- **F4 死锚 -25202 实测（关键）**：用 `hold` 持住 tabgroup 句柄，tab bar 收起后再读 →
  `kAXErrorInvalidUIElement`（-25202），role 同读失败；`CFHash` 对死引用仍可计算。⇒ ①
  `retained_chrome_is_gone` 判据再次成立；② `retained_identity()` 在锚点缓存有效期内确实持续返回
  死亡对象的稳定哈希（评审发现坐实），但该哈希不会被任何新候选复现，危害界于"不会发生错误匹配"
  ；验证读（`represented_window_id`）作废缓存后身份转 `None`。
- **F5 收起→重开 = 新对象**：再次开 tab 得到新 tabgroup（hash 不同，且伴 base 漂移——§6.3 提醒
  base 是连接级变量，单样本不足以断言"必然新对象"，但表面 wid 上下文整体更换）。
- **F6 AXWindows 空发布**：Ghostty 的 `AXWindows` 属性为空数组，其 6 个表面全部为停放态
  （attributes=0x1 / onscreen=no）——**只有 remote-token 路径可达**；Terminal 处于"无窗口"空状态
  （AXWindows=0、CG 表面仅菜单栏 + 离屏小面板），三条路径（AXWindows / remote-token / children）
  全空是"没有窗口"而非不可达。⇒ "AX 列表无窗口"永远不能当"窗口不存在"（既有结论的新实例）。
- **探针/操作笔记**：① 非 key 窗口对 close 按钮的 AXPress 返回 err=0 但不生效（再次踩中）；菜单路径
  `File > Close Tab` 生效。② Finder 的 AppleScript 模型把每个 tab 当独立 window
  （`get {name,index,bounds} of every window`），可按 index+bounds 精确关窗，规避标题歧义。③
  `space_window_lists direct` 输出括号破损（`attached=[]/0]`）——探针缺陷，已修。

- **F7 Ghostty “5 vs 4”核对（2026-09-19）**：当日全量枚举（0..32767 远端令牌）得 6 个不同 wid，按
  `hash − 16×element_id` 分成两组，**base 与 9-18 完全一致**——组 A=`{42,5066,5083,42463}`
  （base 1668245155），组 B=`{65684,69455}`（base 1701791395）；组 A 世面的 close/minimize/fullscreen
  按钮与 hosting view 齐备，组 B 同。与 §6.3 对比：当日组 A 有第 5 个世面 **2309，今日已从 window
  server 释放**（SLS/CG/AX 均查无）——§6.3 那“关 tab 未回收/备用窗口”的多余世面得到实证；当日
  “5 世面 vs 4 tab”即 4 个稳定 tab 世面 + 1 个瞬态世面。另：6 个世面中只有 2 个有 role=AXWindow
  元素（wid 42、65684），另 4 个只能靠 close/minimize/fullscreen 按钮与 hosting view 触达；范围
  内无 `AXTabGroup`、`AXWindows` 为空数组——Ghostty 的窗口对本机 Spool 侧只剩远端令牌路径可见
  （停放态下无法读标题，所以当前 tab 数无法在无人操作时复核，两组 base 跨日稳定属新证据）。
- **F8 Safari 原生 tab 采样（2026-09-19，测完关闭 Safari 并恢复前台）**：Safari 窗口**有**
  `AXTabGroup` 与 `AXRadioButton/AXTabButton`，但都在窗口元素的**非直接子级**——`AXSplitGroup →
  AXTabGroup`、`AXToolbar → tab 按钮`；`direct_tab_groups`（Spool `direct_presentation_anchor`
  规则）只认直接子级，因此 Safari 在本规则下**无锚点**。加 tab 后窗口元素与世面不变（wid 70303 /
  hash 稳定、CG 单世面）⇒ Safari 属于“tab 应用内自绘、世面不随 tab 变，身份取窗口元素”分支，
  **该分支无锚点恰是正确的**（世面不逐 tab 重建，不需要锚点桥接）——直接子级规则的覆盖面边界得
  到一次真实应用确认。

**对应改动（2026-09-19）**：`space_window_lists.m`（括号/重复注释/死三元）；`windows.rs`（双重 match
合并、`retained_chrome_is_gone` 与 `direct_presentation_anchor` 注释归位、`retained_identity` 契约注释
改述）；ADR 0012、WINDOW_POLICY（锚点失效两条）、CONTEXT（Retained Window Identity 条目）、本节
第 4 条全部对齐为“身份证据缺席而非回落窗口哈希”；`ax_element_tree.m` 头注更新（不再宣称“never treats
a hash as identity”）。

## Primary Sources

- [1]: https://developer.apple.com/documentation/coregraphics/kcgwindownumber
- [2]: https://developer.apple.com/documentation/coregraphics/required-window-list-keys
- [3]: https://developer.apple.com/documentation/appkit/nswindow/windownumber
- [4]: https://developer.apple.com/documentation/applicationservices/axuielement
- [5]: https://developer.apple.com/documentation/applicationservices/kaxidentifierattribute
- [6]: https://developer.apple.com/documentation/appkit/nsuserinterfaceitemidentification/identifier
- [7]: https://developer.apple.com/documentation/appkit/restoring-your-app-s-state-with-appkit
- [H]: #sdk-header-evidence
- [P]: ../../scripts/probe-window-identity.m — 探针源码；下文引自 2026-09-16 在本机的四次运行输出（`/tmp/probe-window-identity-2026-09-16.txt` 为其中一次）

### SDK Header Evidence

Apple macOS 26.6 SDK（`MacOSX.sdk`），`xcrun --show-sdk-path` 指向的 Xcode SDK：

- `CoreGraphics.framework/Headers/CGWindow.h`：`kCGWindowNumber` 的注释（"a unique value within the user session"）。
- `AppKit.framework/Headers/NSWindow.h`：`windowNumber`、`windowNumbersWithOptions:` 声明（细节在文档页 [3]）。
- `AppKit.framework/Headers/NSUserInterfaceItemIdentification.h`：`identifier` 的协议注释（应用内唯一、供恢复使用）。
- `AppKit.framework/Headers/NSWindowRestoration.h`：按 identifier 恢复窗口的协议。
- `ApplicationServices.framework/Frameworks/HIServices.framework/Headers/AXAttributeConstants.h`：`kAXIdentifierAttribute` 定义（"UI element identification attributes"）。
- `ApplicationServices.framework/Frameworks/HIServices.framework/Headers/AXUIElement.h`：`AXUIElementRef` 是 CFTypeRef、可用 CF 多态函数；无哈希/等价语义说明。
- `ApplicationServices.framework/Frameworks/HIServices.framework/Headers/AXError.h`：错误码（`-25208` = `kAXErrorNotImplemented`、`-25211` = `kAXErrorAPIDisabled`）。
