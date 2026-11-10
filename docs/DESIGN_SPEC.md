# Spool 架构与交互设计规范（Swift + i3wm 重构版）

本文档完整落地了 Spool 重构的核心设计思想、几何与布局规则、超限代理窗口机制、交互细节以及潜在的边界情况思考。

---

## 一、 核心设计理念

1. **容器几何绝对独立（Container-First Geometry）**：
   容器树（Container Tree）的空间划分完全由树结构和比例权重（Ratio）决定，**绝不因为某个应用窗口的最小/最大尺寸限制而扭曲或撑破整个网格**。
2. **优雅的超限降级（Graceful Overflow Proxy）**：
   当容器尺寸小于窗口硬性最小尺寸时，将真实窗口移至屏幕边缘外停放，并在原容器位置生成**等比例模糊截图代理窗口**（或极小尺寸下的**纯图标毛玻璃代理窗口**）。
3. **结构化树导航与气泡式半透明包裹高亮（Tree Navigation & Focus Bubble Backdrop）**：
   摒弃贴在窗口上的传统细线边框，也**不是发散模糊的阴影/光晕**；而是利用容器周围的 `Gap` 空间，在聚焦容器的正下方垫入一个**带有清晰明显外边缘的气泡式半透明高亮底板（Bubble）**，像一个半透明气泡壳一样将窗口包裹在中央，并支持沿着 i3 容器树进行方向导航和父/子层级聚焦。
4. **受控的鼠标交互（Controlled Mouse Interaction）**：
   禁止用户直接拉拽窗口边缘破坏平铺尺寸；提供 `Gap` 悬浮分割把手调节相邻区域比例，并支持拖拽窗口标题栏交换两个容器的位置。

---

## 二、 布局与视觉配置项（Configuration）

| 配置项 | 类型 / 选项 | 默认值建议 | 说明 |
| :--- | :--- | :--- | :--- |
| **`padding`** | `top, bottom, left, right` | `12px` | 屏幕四周边距（在 macOS 原生菜单栏与 Dock 可用区域 `visibleFrame` 基础上向内收缩的距离）。 |
| **`gap`** | `Double` | `12px` | 相邻两个容器之间的间距，同时作为分割把手（Split Handle）的鼠标悬浮热区与聚焦气泡底板的展示区。 |
| **`backdropSpread`** | `Double` | `gap / 2` (`6px`) | 聚焦容器底部的半透明气泡高亮向四周 `Gap` 外扩的包裹宽度。 |
| **`offscreenCorner`** | `.bottomLeft`<br>`.bottomRight`<br>`.left`<br>`.right` | `.bottomRight` | 当窗口无法被容器完整容纳时，真实窗口被移出屏幕外停放的方位（保留 macOS 强制要求的 `1px` 屏幕内锚点）。 |
| **`iconOnlyThreshold`** | `Size(width, height)` | `200 x 150` | **极小容器免截图阈值**：当容器宽或高低于此值时，不再执行同比例缩放和截图，直接显示毛玻璃背景 + 居中应用图标。 |
| **`snapshotRefreshIntervalMs`** | `Int` (毫秒) | `500ms` (可调) | **离屏窗口后台巡检与截图刷新周期**：独立后台截图线程定期同步离屏窗口比例并刷新截图（保证离屏窗口内容变化、以及容器尺寸变化后自动更新画面）。 |
| **`minContainerSize`** | `Size(width, height)` | `80 x 80` | 拖拽分割把手时允许压缩到的绝对最小容器尺寸（任何轴低于此值就不再继续缩小）。 |
| **`windowCornerRadius`** | `Double` | `10px` | 托管窗口与聚焦气泡底板的圆角半径。 |
| **`focusWrapping`** | `"off"`<br>`"on"`<br>`"force"`<br>`"workspace"`（也接受 i3 的 `"no"`/`"yes"`） | `"off"` | 方向聚焦到达边界后的回环策略。注意：i3 上游默认是 `on`，Spool 有意改为 `off`（到边即停），理由见下文「配置文件」小节与 `docs/I3_FOCUS_DIRECTION_LOGIC.md` §9。 |

### 配置文件（`~/.config/spool/init.lua`）

> **2026-11-10 变更**：配置文件已从 JSON 改为 **Lua 脚本**。
> 完整设计见 **[`LUA_CONFIG_DESIGN.md`](./LUA_CONFIG_DESIGN.md)**，本节只保留结论。

配置文件路径：**`~/.config/spool/init.lua`**。文件不存在时，daemon 会把随工程提供的内置默认
（`Sources/SpoolKit/Resources/default.lua`）复制过去，然后加载它。

上表所有字段都直接写成 Lua 全局变量，名字与 `LayoutConfig` 的属性名一致：

```lua
padding = { top = 12, bottom = 12, left = 12, right = 12 }
gap = 12
offscreenCorner = "bottomRight"
iconOnlyThreshold = { width = 200, height = 150 }
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"

keys = {
  { chord = "cmd+alt+r", action = "retile" },
  { chord = "cmd+alt+h", action = "focusLeft" },
  -- ...
}
```

- **每个字段都可省略**：省略的字段取内置默认值。
- **未知字段被忽略**，方便新版本配置文件配上旧二进制时仍能启动。
- **非法值整份回退**：任一处出错（语法、运行时、超时、字段类型不符、`keys` 里的 chord 或 action
  非法、重复 chord）都会让 `stderr` 打印一行带 `config.lua:<行号>` 的错误，然后用**全部内置默认值**继续启动。
- **`keys` 是快捷键的全部来源**：`LayoutConfig.default` 的 `keyBindings` 是**空列表**，
  12 条默认只存在于 `default.lua` 这一处文件里。用户写 `keys = {}` 表示「不要任何快捷键」，
  配置写坏时也不会被意外恢复快捷键。
- **沙箱**：配置求值时 `coroutine` / `pcall` / `xpcall` / `error` 都不可用，
  且设有 instruction 与墙钟双预算 —— 写 `while true do end` 会在毫秒级中止并回退默认。
- 加载只发生一次（`Sources/spool/Server.swift`、`Sources/SpoolApp/AppDelegate.swift`）；
  **没有热重载**，改完配置需要重启。

**命令行**：`spool config path` / `check` / `reset` / `show` 四个子命令（详见 `LUA_CONFIG_DESIGN.md` §6）。

---

## 三、 容器与窗口的四态渲染机制

假设容器树为某个叶节点计算出的目标矩形为 `containerRect` $(X_c, Y_c, W_c, H_c)$，对应窗口的尺寸限制为 `minWidth`, `minHeight`, `maxWidth`, `maxHeight`：

```mermaid
flowchart TD
    Start["容器分配区域 containerRect (Wc, Hc)"] --> CheckMin{"Wc < minWidth 或\nHc < minHeight ?"}
    
    CheckMin -->|"否 (容器足够放下窗口)"| CheckMax{"Wc > maxWidth 或\nHc > maxHeight ?"}
    
    CheckMax -->|"否"| State1["状态 1: 完美平铺 (Normal)\n真实窗口完全填满 containerRect"]
    CheckMax -->|"是 (如系统设置宽上限 740)"| State2["状态 2: 受限居中 (Centered)\n真实窗口取 min(Wc, maxW) x min(Hc, maxH)\n在 containerRect 正中央对齐显示"]
    
    CheckMin -->|"是 (容器装不下真实窗口)"| ParkReal["主线程: 立即将真实窗口移至屏幕外角落 (offscreenCorner)\n代理窗口直接渲染当前可用状态 (无截图时显示毛玻璃 + 图标)"]
    
    ParkReal --> CheckThreshold{"Wc < iconOnlyThreshold.w 或\nHc < iconOnlyThreshold.h ?"}
    
    CheckThreshold -->|"是 (极小容器)"| State4["状态 4: 纯图标代理 (Icon-Only Proxy)\n仅显示毛玻璃底板 + 居中应用图标\n(从后台截图工作队列中挂起)"]
    CheckThreshold -->|"否 (常规超限容器)"| State3["状态 3: 模糊截图代理 (Blur Snapshot Proxy)\n交由【独立后台截图线程】持续同步比例、Resize 并更新截图\n代理窗口有新图即换，拖动时只管拉伸当前图"]
```

### 关键架构：UI 拖动线程与独立后台截图线程彻底解耦（Producer-Consumer）

为了做到**“拖动的时候只管拖动，同时离屏窗口的画面还能持续动态更新”**，将代理窗口系统拆分为完全解耦的两个线程职责：

```mermaid
sequenceDiagram
    participant UI as 主线程 (布局与交互 @MainActor)
    participant Proxy as 代理窗口视图 (ProxyWindowView)
    participant Worker as 独立后台线程 (OffscreenSnapshotWorker)
    participant RealWin as 离屏真实窗口 (AX + SkyLight)

    Note over UI,Proxy: 1. 初入超限或拖动把手调整大小 (120fps)
    UI->>Proxy: 直接更新代理窗口 Frame (Wc, Hc)
    Note right of Proxy: 若尚无截图 -> 显示毛玻璃 + 居中图标<br/>若已有截图 -> 默认 Fit，尺寸变化时直接实时拉伸 (Stretch)<br/>主线程只管丝滑拖动，绝不操心截图！

    Note over Worker,RealWin: 2. 独立后台线程持续巡检与更新 (按优先级 + 周期轮询)
    loop 后台持续运行 (优先处理比例变化的窗口 + 定期刷新画面内容)
        Worker->>UI: 读取代理容器当前目标宽高比 Rc = Wc / Hc
        alt 离屏窗口当前比例 != Rc
            Worker->>RealWin: 按新比例执行同比例 Resize(W_cap, H_cap)
        end
        Worker->>RealWin: captureScreenshot() 截取最新窗口画面
        Worker->>Proxy: 推送新截图 (切换替换旧图，恢复清晰 Fit 比例)
    end
```

1. **主线程 / UI 交互层（只管布局与拖动）**：
   - 当容器装不下真实窗口时，主线程第一时间将真实窗口移至屏幕外（`offscreenCorner`），并显示代理窗口。
   - **无截图时**：显示**毛玻璃底板 + 居中应用图标**。
   - **有截图时**：默认以 `Fit` 模式展示底层模糊截图 + 居中应用图标；当用户**拖动 Gap 把手改变容器尺寸**时，主线程**只管更新代理窗口的 Frame**，视图层自动将手头现有的截图随窗口拉伸（`Stretch`），完全不管何时 Resize 原窗口或何时截图。
2. **独立后台截图与同步线程（`OffscreenSnapshotWorker`）**：
   - 专门的一条后台工作线程（或独立 Serial DispatchQueue / Custom Actor），负责管理所有处于状态 3（尺寸 $\ge \text{iconOnlyThreshold}$）的离屏真实窗口：
   - **职责 A：比例同步（Aspect-Ratio Sync）**
     监测到某个代理容器的最新宽高比 $R_c = W_c / H_c$ 与离屏窗口当前比例不一致时，优先计算最佳截图尺寸 $(W_{\text{cap}}, H_{\text{cap}})$：
     $$W_{\text{cap}} = \max(\text{minWidth}, \text{minHeight} \times R_c), \quad H_{\text{cap}} = \max(\text{minHeight}, \text{minWidth} / R_c)$$
     并对离屏窗口执行 `resize(W_cap, H_cap)` 后立即截图。
   - **职责 B：画面内容持续更新（Live Content Refresh）**
     即便容器尺寸没有变化，离屏窗口内部的内容也可能在动态变化（例如终端正在编译输出、网页加载完成、日志滚动等）。后台线程会按周期（`snapshotRefreshIntervalMs`）持续为离屏窗口重新截图。
   - **无缝推送切换**：后台线程每完成一张新截图，就将其推送给对应的代理窗口；代理窗口收到新截图后立即**无缝替换掉旧截图**（若刚才因拖动处于拉伸状态，新截图因为匹配了最新比例，切换后自然恢复清晰的 `Fit` 状态）。

---

## 四、 导航与交互规范

### 1. 容器树结构化导航（Tree Navigation）
- **导航粒度**：焦点始终绑定在容器树的**容器节点（Container Node）**上——既可以是包含单个窗口的**叶容器（Leaf Container）**，也可以是包含多个子窗口的**父容器（Split Container）**。
- **支持的操作与快捷键映射**：
  - **Vim 风格 HJKL 方向聚焦（`focus left / right / up / down`）**：
    - 快捷键映射：`⌥⌘H`（左）、`⌥⌘L`（右）、`⌥⌘K`（上）、`⌥⌘J`（下）。
    - **i3wm 树遍历算法（Tree Walking & Bubbling）**：基于当前容器树层级结构向上爬升遍历（完全不看坐标几何）。在首个朝向匹配（水平对应 left/right，垂直对应 up/down）且子容器数 > 1 的父级层级上，按 `children` 数组顺序选取前一个（BEFORE）或后一个（AFTER）兄弟节点；若当前分支无直系兄弟则沿树向上冒泡。
    - **四档 `focus_wrapping` 回环策略（`off` / `on` / `force` / `workspace`）**：
      - `off`（默认，可通过 `~/.config/spool/config.json` 的 `focusWrapping` 修改）：边界不回环，焦点保持在当前窗口。i3 上游的编译默认值是 `on`，Spool 有意改为 `off`——到边再按一次就「跳回另一端」不符合直觉；
      - `on`：到达当前层级边缘后记录最低层回环候选（`first_wrap`），冒泡至顶层后回环至该候选；
      - `force`：强制焦点绝不脱离当前父容器，在当前层级直接首尾回环（跨父容器需显式调用 `focusParent`）；
      - `workspace`：单屏等价于 `on`，回环至 `first_wrap`。
    - **焦点栈下沉与无首叶预解析（Focus Stack Descent & No Pre-resolution）**：方向聚焦起点直接为当前聚焦容器（若焦点停留在 Split 容器，直接作为父容器的子节点参与兄弟查找，严禁预解析为首个叶子）。查找到目标容器后，若目标为 Split 容器，沿其 `focus_head` 焦点栈（MRU 历史）下沉至最活跃叶子容器，保证方向按键永远不会停留在 Split 容器上。
    - **与 i3 上游算法差异**：方向聚焦算法已全面对齐 i3wm 单屏树遍历语义；逐条对照与多显示器/浮动特化说明见 [`I3_FOCUS_DIRECTION_LOGIC.md`](./I3_FOCUS_DIRECTION_LOGIC.md) 第 9 节。
  - **手动焦点锁定保护期（Manual Focus Grace Period / Race Condition Lock）**：
    - 在用户通过快捷键（`⌥⌘H/J/K/L/P/C`）或鼠标点击手动转移焦点后的 **600ms 内**，系统进入手动焦点保护期。在此期间，阻止后台高频轮询（0.3s）因 macOS 进程异步切换延迟而把焦点误判回退（Jumping Back）至旧窗口。当操作系统焦点真正同步到目标窗口，或超过 600ms 后，自动恢复双向状态同步。
  - **聚焦父容器（`focus parent`，`⌥⌘P`）**：焦点从当前叶容器上移一层到其父容器（例如包含两个子窗口的容器）。此时底部的气泡高亮底板将**以整个父容器为边界，把里面的两个（或多个）子窗口连同它们之间的内部 `Gap` 一起包裹在同一个大气泡里**，方便对整组容器进行批量移动、交换或改向。
  - **聚焦子容器（`focus child`，`⌥⌘C`）**：从父容器下沉回到具体的子容器，气泡高亮底板随之收缩回单个子容器背后。

### 2. 气泡式半透明磨砂高亮底板（Focus Bubble Backdrop）
- **核心视觉效果（像一个包裹容器的气泡）**：
  - **边缘（Outer Rim）**：**一根极细的清晰亮边框（Hairline Border，如 `1px` / `0.5pt~1pt` 的高对比度半透明亮线）**，勾勒出气泡干净利落的外轮廓（绝不是发散模糊的阴影）。
  - **中间区域（Interior Mask）**：**一层亮的、半透明磨砂质感的遮罩（Bright Frosted Glass，基于 `NSVisualEffectView` + 半透明亮色叠加层）**。
- **空间与层级（垫在容器与窗口的正后方）**：
  - **分层架构与绝对层叠隔离（Four-Tier Layer Architecture）**：作为一个忽略鼠标事件（`ignoresMouseEvents = true`）的无标题栏背景窗口，`FocusBackdropWindow` 的窗口层级被系统底层固定为 **Layer -1（`NSWindow.Level.normal - 1`）**。在 macOS 窗口服务器层级架构中：
    - **Layer 3**：悬浮交互层（Gap 悬浮分割把手 `SplitHandleOverlay`、拖拽交换预览 `DragToSwapOverlay`）
    - **Layer 0**：内容窗口层（所有平铺应用窗口、以及 State 3/4 的超限代理窗口 `OverflowProxyWindow`）
    - **Layer -1**：聚焦气泡底板层（`FocusBackdropWindow`）
    - **Layer -2147483623**：macOS 桌面壁纸与桌面图标层
    该设计从底层彻底杜绝了同层级窗口排序交替带来的穿透风险。无论当前聚焦的是单窗口、离屏截图代理窗口、还是包含多个子窗口的复杂父分割容器，所有应用窗口均绝对位于气泡底板上方，气泡底板绝不可能遮盖任何窗口自身的内容。
  - **即时焦点感知与转移（Real-time Focus Detection & Transfer）**：监听 `NSWorkspace.didActivateApplicationNotification` 与系统全局鼠标左键点击 `NSEvent.addGlobalMonitorForEvents`，在用户点击激活任何窗口或切换 App 时，50ms 内即刻完成 Backdrop 气泡转移。
  - **单窗口 vs 多窗口容器包裹表现**：
    - **聚焦单窗口叶容器时**：气泡底板垫在该窗口后面，向外扩出 `backdropSpread`（默认 `Gap / 2`），在窗口四周露出半圈亮色磨砂包边与极细外框。
    - **聚焦多窗口父容器时（如包含 A、B 两个窗口的容器）**：气泡底板取该父容器的**整体外框矩形**向外扩出 `backdropSpread`，同时垫在窗口 A 和窗口 B 的后面，**把两个窗口完整包裹在同一个磨砂气泡内**（此时 A 与 B 之间的内部 `Gap` 缝隙也会透出底下的这层亮色磨砂遮罩，视觉上极其直观地将两个窗口凝聚为一个整体）。
  - **同心圆角（Concentric Corner Radius）**：外框圆角半径设为 `windowCornerRadius + backdropSpread`，保证气泡外边缘与内部窗口圆角的弧度平行等宽。
- **隐藏 Backdrop 的免除规则（Backdrop Suppression Rules）**：
  - **全屏 Space（macOS Native Fullscreen Space）**：当当前工作区处于 macOS 原生独占全屏 Space 时，禁止渲染 Backdrop。
  - **全屏窗口（Fullscreen Window）**：当当前激活窗口处于全屏状态（`AXFullScreen == true`）或窗口尺寸已占满整个工作区时，禁止渲染 Backdrop。
  - **单窗口桌面（Single Window Desktop）**：当桌面上只有一个平铺窗口（`tree.allWindowIDs.count <= 1`）时，自动隐藏 Backdrop，保持桌面视觉纯净。
  - **截图/超限代理窗口（OverflowProxyWindow）层叠规则**：当聚焦容器处于 State 3（模糊截图代理）或 State 4（图标代理）时，屏幕上的实际可见窗口为 Spool 进程内的 `OverflowProxyWindow`（真实窗口已被停放到离屏）。Backdrop 必须以 `order(.below, relativeTo: proxy.windowNumber)` 及 WindowServer SLS 原语精准置于该代理窗口正后方，严禁调用 `orderFront` 覆盖代理窗口，保证截图内容与居中图标清晰展现。
  - **父容器聚焦锁定规则（Parent Container Focus Preservation）**：当用户通过 `focusParent`（`⌥⌘P`）选中父分割容器时，macOS 系统底层的键盘焦点仍停留在该父容器内部的活动子窗口上。后台周期巡检（`syncTimer`）在检测到系统聚焦窗口属于当前父容器内部（`currentFocusedNode.contains(windowID: focused.id)`）时，必须**锁定并保持父容器的整体聚焦状态**，严禁将焦点自动降级倒退回子窗口，避免 Backdrop 闪跳。仅当用户显式点击具体窗口容器、按 `focusChild`（`⌥⌘C`）、或切换至父容器外部窗口时才转移焦点。

### 3. Gap 悬浮分割把手（Hover Split Handle）
- **热区**：每两个相邻子容器之间的 `Gap` 狭长矩形区域。
- **视觉状态**：
  - **默认**：完全隐藏（透明），不干扰桌面视觉。
  - **鼠标移入（Hover）**：淡入显示一个居中的药丸形指示条（水平分割时为竖条，垂直分割时为横条），鼠标光标切换为双向调节箭头。
  - **按住拖拽（Drag）**：实时更新两侧子容器在父容器中的权重比例（Ratio），并实时重新布局。若某侧容器缩小到低于窗口最小限制，自动切换为代理窗口；拉大后自动恢复。

### 4. 禁止手动拉边框 & 拖拽标题栏交换位置
- **锁死窗口手动 Resize**：
  - 当监听到非 Spool 发起的 `kAXWindowResizedNotification` 时，立即将窗口尺寸还原为容器规定的尺寸。
- **拖拽窗口标题栏交换位置（Drag to Swap）**：
  - 当检测到用户按住窗口标题栏拖动（鼠标左键 Drag + `kAXWindowMovedNotification`）时：
  - 实时检测鼠标光标所在的容器区域，并在目标容器背后显示半透明磨砂气泡预览框（Drop Target）。
  - 松开鼠标左键时：在容器树中交换源容器与目标容器的节点，并将两个窗口各自对齐到新容器的坐标。

### 5. 外力移出槽位的窗口必须被拉回（Restore on Drift）
- **规则**：受管平铺窗口若被外力（用户拖动标题栏、系统弹窗挪位、App 自行移动）移出容器矩形，必须在后续 0.3s 巡检中自动拉回容器的几何位置。
- **实现**：`syncWindows()` 无论 `reconcileMembership()` 是否报告成员变化，都要执行布局应用（`SyncTick.run`）。`LayoutApplier.needsApply` 会向 Accessibility 读取 `liveFrame`，仅当真实窗口偏移超过 `frameTolerance`（1.0 pt）时才写 `AXPosition`/`AXSize`，因此未移动的窗口不产生任何写入。
- **浮动窗口不受影响**：浮动窗口不在 `ContainerTree` 内，`allLeaves()` 不会产出它们，布局应用不会触碰。
- **测试**：`Tests/SpoolKitTests/SyncTickTests.swift`（巡检步骤与拉回判定）、`Tests/SpoolKitTests/OverlayPlacementTests.swift`（不动的浮层不重绘）。

---

## 五、 核心工程细节与边界规范（已确认定稿）

### 1. 独立后台截图线程与代理窗口状态流转
通过将**前台 UI 布局线程**与**后台离屏窗口管理线程（`OffscreenSnapshotWorker`）**分离，代理窗口的生命周期极其纯粹：
1. **初次变成代理窗口（先盖后移机制 Cover First, Then Move）**：
   - **先盖（Cover First）**：主线程在触碰超限阈值时，**先在原容器位置生成并置顶显示代理窗口（`OverflowProxyWindow`）**，将其完美覆盖在真实窗口正上方（避免真实窗口移出时裸露在桌面上）。
   - **后移（Then Move）**：在代理窗口的完全遮挡之下，主线程再将真实窗口移至屏幕外边缘保留 1px 锚点。此时代理窗口先呈现**纯净毛玻璃 + 居中应用图标**。
   - **异步带入截图**：后台线程检测到新注册的离屏代理窗口后，完成首次同比例 Resize 与截图并推送过来，代理窗口平滑无缝带入背景图（默认 `Fit`）。
   - > [!NOTE] 待优化路线（Future Exploration: 无动画瞬间位移方案）
     > 当前 macOS 辅助功能 API（`kAXPositionAttribute`）在跨大范围移动窗口时，部分 AppKit/Cocoa 应用会在其主线程自行触发平滑滑翔动画（向角落飞出）。当前通过“先盖后移”消除了裸露穿帮，但后续仍需深入探索系统底层直接瞬移窗口的无动画方案（例如深入研究 SkyLight 事务批处理 `SLSTransaction`、底层 SLS Window 坐标直接修改或利用私有 CGS 属性禁用目标窗口动画），实现完全不带系统动画的绝对 0 延迟离屏瞬移。
2. **拖动把手调整大小时（主线程只管拖动）**：主线程在拖动过程中只负责修改代理窗口 Frame，视图层直接把当前持有的截图随窗口**实时拉伸（`Stretch`）**；与此同时，后台截图线程在巡检中发现该容器的宽高比发生了变化，自动在后台对离屏原窗口执行新比例 Resize 并重新截图，新截图一旦出炉推送到主线程，立即切换为新截图并恢复 `Fit` 贴合。
3. **静止状态下的画面活体刷新**：即使没有拖动，后台截图线程也会定期刷新离屏窗口的最新画面，确保后台编译、播放或日志滚动的窗口缩略背景始终是鲜活的。
4. **缩小到 `iconOnlyThreshold` 以下**：主线程隐藏截图层（仅显示毛玻璃 + 居中应用图标），并将该窗口在后台截图线程中标记为跳过巡检，节省 CPU/GPU 资源。

### 2. 代理窗口（离屏窗口）的主动获取焦点机制（Offscreen Window Focus Activation）
- 用户通过点击代理窗口（`OverflowProxyWindow`）或通过 HJKL 方向快捷键将焦点移动到代理容器时，**主动赋予其底层真实窗口系统级焦点**：
  - 调用 `app.activate(options: [.activateIgnoringOtherApps])` 唤醒拥有该离屏窗口的应用。
  - 下发 `kAXMainAttribute` 与 `kAXFocusedAttribute`，确保真实窗口与应用获得键盘输入焦点，同时在屏幕上的代理容器周围完整渲染气泡底板与高亮边框，满足用户需要操控或切换离屏任务的需求。

### 3. 启动时现存窗口排列策略（按活跃顺序 Z-Order 螺旋二分）与新窗口插入
- **应用启动时的现存窗口排列（Active Z-Order Spiral / Dwindle）**：
  - `SpoolKit.visibleWindows()` 天然按 macOS 窗口栈从前到后（**最活跃窗口在最前**）的顺序列出当前屏幕上的所有可平铺窗口 $[W_1, W_2, W_3, \dots, W_n]$。
  - 启动构建初始容器树时，直接按该**活跃顺序**依次将窗口推入树中，并遵循**“长边自动二分（Auto-Split on Longer Edge）”**规则：
    - 当仅有 $W_1$ 时：$W_1$ 占满全屏。
    - 每次插入下一个窗口 $W_k$ 时，针对前一个插入的节点区域 $(W_c, H_c)$ 判断：若 $W_c \ge H_c$ 则分裂为**左右平分（Horizontal Split）**，若 $H_c > W_c$ 则分裂为**上下平分（Vertical Split）**：
      - **2 个窗口**：左 $W_1$（50%）、右 $W_2$（50%）。
      - **3 个窗口**：左 $W_1$（50%），右半屏上下平分为右上 $W_2$（25%）、右下 $W_3$（25%）。
      - **4 个窗口**：右下角继续平分为 $W_3$ 与 $W_4$……以此类推（越活跃的窗口分配到的面积越大；若排在后面的小容器低于窗口 `minSize`，自动平滑降级为代理窗口）。
  - **初始焦点归属**：启动布局完成后，容器树初始焦点默认停留在 **$W_1$（启动前最顶层的活跃窗口）** 上，并在其背后垫入气泡式磨砂高亮底板。
- **运行中打开新窗口（局部二分，严禁整屏摊平）**：新窗口（或退出全屏恢复的窗口）加入时，严格执行**局部二分（Local Binary Split）**。系统基于当前聚焦的目标容器尺寸，沿其长边执行 50/50 二分（宽 $\ge$ 高时水平左右二分，高 $>$ 宽时垂直上下二分），**仅切分目标容器自身，严格保持屏幕上所有其他兄弟容器的几何尺寸与权重比例不变**，彻底杜绝多窗口等分摊平为一列列细竖条的劣化现象。
- **关闭窗口**：剩余兄弟容器自动按比例填满释放出的空间；若某个原本处于“代理状态”的兄弟窗口因此分到了足够大的空间（$\ge \text{minSize}$），自动销毁代理窗口并将真实窗口从屏幕外移回恢复显示。
- **代理窗口主动拖拽**：代理窗口与真实窗口一样支持鼠标按住拖动到其他容器上进行位置交换；若交换到了一个足够大的容器中，立即恢复为真实窗口。

### 4. 容器最小物理尺寸底线（Minimum Container Size）
- 为每个平铺容器设定物理尺寸底线（默认 `80 x 80` px，刚好容纳居中应用图标与圆角呼吸空间），拖动 Gap 把手时不允许将容器压缩至低于该底线。

### 5. 退出恢复与异常启动召回（Crash / Quit Safety）
- **退出恢复（Graceful Restore）**：当 `spool` 正常退出（收到 `SIGINT` / `SIGTERM`）时，自动遍历所有处于离屏停放状态的窗口，将它们全部移回屏幕可视区域内。
- **启动自动召回（Orphan Rescue）**：`spool` 启动扫描时，若发现有窗口坐标停留在屏幕外边缘（上次异常中止遗留），自动将其召回屏幕内并纳入容器树管理。

### 6. 多显示器与原生全屏/小弹窗过滤
- **多 Space 独立容器树隔离（Multi-Space Isolation & Space Preservation）**：通过 SkyLight 私有原语 `SLSGetActiveSpace` 结合 `NSWorkspace.activeSpaceDidChangeNotification` 监听工作区切换。每个 Space 拥有独立的 `ContainerTree` 状态存储。在切换 Space 时，隐藏上一个 Space 的底板气泡（`backdropWindow.hide()`）；而代理窗口则依靠 WindowServer 空间隔离自然留在原 Space，无需且严禁调用 `orderOut` 隐藏；当用户切回原 Space 时，完整保留原 Space 容器树的已有布局结构。后台周期巡检（`syncWindows`）通过比对全系统现存窗口集合（`SpoolKit.windows(filter: .all)`），严格区分“窗口已彻底关闭”与“窗口仅位于非活动 Space”；严禁将切走 Space 的窗口误判为销毁，彻底杜绝切回 Space 后窗口被重新打碎并横向平铺为一列列竖条的问题。
- **跨 Space 窗口双向迁移与容器节点收缩（Bidirectional Cross-Space Migration & Node Pruning）**：
  - **移入吸纳（Intake）**：当用户将外部 Space 的窗口拖入当前活动 Space 时，`syncWindows()` 会在当前 Space 立即感知到该窗口。系统自动将其从原所属的 `otherTree` 中安全摘除，并自动吸纳插入到当前 Space 容器树（`tree.insert`）中参与自动平铺。
  - **移出收缩（Departure）**：当用户将当前 Space 的窗口拖出至其他 Space 时，由于该窗口在全系统并未关闭，传统的 `allOpenIDs` 差集无法感知其离去。Spool 借助 SkyLight 私有原语 `SLSCopySpacesForWindows`（0.05ms 极速查询）精确定位窗口实际所处 Space。一旦检测到某窗口已不属于 `currentSpaceID`，立即将其从当前容器树中移除（`tree.remove(windowID: id)`）并销毁代理，原容器节点随之彻底消失，周围同级兄弟窗口顺滑扩展填补空缺；同时自动将其纳管到目标 Space 的容器树中。
- **代理窗口的单 Space 空间亲和性（Proxy Window Single-Space Affinity）**：针对 State 3（快照代理 Snapshot Proxy）与 State 4（图标代理 Icon-Only Proxy）下生成的代理窗口（`OverflowProxyWindow`），其 `NSWindow.collectionBehavior` 严格配置为 `[.ignoresCycle]`，彻底移除 `.canJoinAllSpaces` 与 `.transient`。这一设计确保代理窗口在 macOS WindowServer 层面天然具备普通应用窗口的单 Space 空间亲和性。当用户在虚拟桌面间滑动切换时，代理窗口伴随原 Space 整体自然平滑移出视野，绝不会在新 Space 上悬挂或闪现穿帮；同时避免通过 `⌘\`` 遍历窗口时误切至代理窗口。
- **自动浮动白名单**：保存文件对话框（Sheet/Dialog）、Spotlight、`isResizable == false` 的固定小窗（如“关于本机”）默认不进入平铺容器树，保持在屏幕上层居中浮动。
- **原生全屏解绑与复位（macOS Native Fullscreen Dynamic Binding）**：
  - **全屏进入（Unbind on Fullscreen）**：当窗口进入 macOS 原生全屏（`window.isFullScreen == true` 或被系统移入独立的 Fullscreen Space）时，`isManagedWindow` 自动将其排除，`syncWindows()` 立即将其从原平铺树中解绑移除（`tree.remove`）并触发重排。原平铺位置立即收缩消失，剩余窗口平滑扩展填满空缺，绝不在原桌面上留下空白洞。
  - **全屏退出（Re-bind on Exit Fullscreen）**：当窗口退出全屏返回普通 Space 时，`window.isFullScreen` 恢复为 `false`，`isManagedWindow` 重新认可该窗口，`syncWindows()` 自动作为新增窗口将其吸纳插入到当前 Space 容器树中恢复平铺。

### 7. 窗口设置三段式安全定位算法（3-Step Frame Settling Algorithm）
- **边界截断规避与 Electron 渲染适配**：
  - 在 macOS 辅助功能（Accessibility）中，若窗口原先位于屏幕偏右或偏下侧，直接调用 `resize` 扩展尺寸会被 WindowServer 的显示边界强制截断（Clamp），导致窗口无法填满容器（例如 Orca 宽度卡死在 751px 无法扩展至目标 717px 或全宽）。
  - **三段式定位流程**：
    1. **第一步（Pre-position Move）**：先将窗口 Origin 移动到目标容器的左上角，为后续窗口向右下方扩展尺寸预留出充足的屏幕物理空间；
    2. **第二步（Resize）**：下发容器计算的目标宽高尺寸；
    3. **第三步（Post-settle Move）**：再次移动窗口 Origin 锁定最终精确坐标，防止某些 AppKit 应用在尺寸缩放后偏移锚点；
    4. **第四步（Settled Verification）**：比对窗口实际尺寸，若因 Electron/Chromium 应用存在异步布局延迟而与容器规格存在微小偏差（>2px），自动进行一次追加校准，确保 100% 严丝合缝填满容器。

### 8. 系统级全局快捷键拦截与事件消费规范（Global Hotkey & CGEventTap）
- **底层拦截与系统冲突消费**：
  - 基于 macOS 底层 `CGEventTap`（`kCGSessionEventTap`）搭配本地事件监视器，摆脱菜单栏应用在失去前台焦点时快捷键失效的系统限制。
  - **按键冲突消费（Event Suppression）**：当捕获到匹配的快捷键时，事件回调直接返回 `nil`，吞噬该按键事件，防止触发 macOS 系统快捷键冲突（例如避免 `⌥⌘H` 触发系统的“隐藏其他应用”）：
    - **`⌥⌘R`**：重新平铺当前桌面（Retile Desktop - Active Z-Order Dwindle）
    - **`⌥⌘H`**：向左选择窗口（Focus Left，支持边界循环回环）
    - **`⌥⌘L`**：向右选择窗口（Focus Right，支持边界循环回环）
    - **`⌥⌘K`**：向上选择窗口（Focus Up，支持边界循环回环）
    - **`⌥⌘J`**：向下选择窗口（Focus Down，支持边界循环回环）
    - **`⌥⌘P`**：向上聚焦父级 Split 容器（Focus Parent）
    - **`⌥⌘C`**：向下聚焦子级 Leaf 容器（Focus Child）
    - **`⌥⌘T`**：开启 / 暂停平铺窗口管理（Toggle Tiling）
    - **`⌥⌘Q`**：安全退出并优雅复原所有离屏窗口（Graceful Restore & Quit）

