# 全屏 Overlay 合成研究：把 backdrop 与把手画到每 Space 两层全屏窗口

> **Status:** `research`（只研究，不改 `crates/` 生产代码）
> **日期:** 2026-11-24
> **分支:** `wxxxcxx/overlay-research`（main 的 worktree）
> **原型:** `/tmp/spool-overlay-probe/`，一次性代码，未提交
> **方法:** `w-research`（问题拆解 → primary source → 最小实验 → 结论/备选）；穿透点击用 `w-prototype` 写一次性 AppKit 验证程序；模块边界用 `w-codebase-design` 的深模块/seam 判据复核

## 0. 证据等级

本文每条判断都标了来源：

| 标记 | 含义 |
| --- | --- |
| `[V]` | 本机一次性原型验证（macOS 27 / Darwin 27.0.0，命令与原始输出见 §13.1） |
| `[D]` | Apple 公开文档、SDK 头文件或公开 API 契约 |
| `[R]` | 本仓库代码/文档，附 `file:line` |
| `[U]` | 推测或尚未验证；§12 集中列出 |

> 真机 probe 没有跑：owner 的 daemon 正在运行，且任务明确要求不跑真机 probe。所有窗口实验都是临时进程里的独立窗口，未写入 Spool 状态、未切换 Space、未移动真实指针、未点击。

---

## 1. 结论先行

### 1.1 推荐方案

**推荐做成「每 Space 两层全屏 overlay」，但分两阶段落地：**

1. **阶段 1（推荐先做）——上层全屏 overlay。**
   每个 Space 一个 `Floating` 层的全屏非激活 `NSPanel`，承载：
   - 所有 Split Handle 的 pill；
   - Slot Drag Handle 的 pill；
   - Slot Drag 的源/目标/悬停轮廓（今天的 `SlotDragFeedbackWindow`）；
   - 将来的最大化边框（backdrop-states 的 `maximized` 面）。

   这一层的 **输入形状（input shape）** 设为「所有可交互把手矩形的并集」；形状之外的所有像素对 WindowServer 透明，点击直接落到下面的真实窗口。焦点底板保持现状（每 Space 一个小窗口），不做合并。

2. **阶段 2（等 backdrop-states 落地再做）——下层全屏 overlay。**
   每个 Space 一个 `BelowNormal(1)` 的全屏窗口，承载 backdrop 状态面（focus / splitResize / 将来合并进来的拖动状态）。它解决的不是今天的窗口数（今天焦点底板只有 1 个/ Space），而是 ADR-0029 即将引入的「每个 `(Space, key)` 一个窗口」——不合并的话，一个 Space 最多会有「平铺窗口数 + 1」个底板窗口。

**最终形态：每 Space 恰好 2 个 overlay 窗口（下层 + 上层），每层 1 个全屏 surface。**

### 1.2 为什么必须至少两层

三条硬约束的 z-order 互斥：

- 焦点底板在真实窗口**之下**：`BelowNormal(1)`（`crates/spool-domain/src/presentation.rs:92`，ADR-0029）。
- Slot Drag 把手与源/目标轮廓在真实窗口**之上**：`Floating`（`crates/spool-domain/src/presentation.rs:125,152,184`）。
- 最大化边框必须在最大化窗口**之上**：`Floating`（ADR-0029 §「为什么最大化是唯一例外」；`.scratch/backdrop-states/spec.md` §3）。

一个 AppKit 窗口只有一个 level，所以「一个窗口画全部」在 level 上不可行。两层是下界，不是设计偏好。

### 1.3 为什么现在可行、以及代价

- 成败关键是「同一窗口内按区域穿透点击」。macOS 27 上存在私有 API `SLSSetWindowEventShape` / `CGSSetWindowEventShape`，可以给**自己的 AppKit 窗口**设置一个「只在这些区域接收事件」的输入形状；[V] 本机实验证明它在 `NSWindow` 和 `NSPanel` 上按预期工作，形状之外 WindowServer 命中测试直接跳过该窗口。
- 代价是接受一个**私有、无文档、被反向头文件标为 DEPRECATED** 的 SkyLight 写入。仓库已经有 SkyLight 私有读取和 `SLSManagedDisplaySetCurrentSpace` 写入（`crates/spool-platform/src/skylight.rs:11-32,225-249`），并且 `docs/reference/macos-window-management-api-capabilities.md:160` 已经记录过 `SLSSetWindowShape` 一类符号；这不是从零引入一条私有依赖，但确实扩大了写入面。
- 最大的非显而易见代价是**显存**：每 Space 每层一个全屏 surface。以 1470×956@2x 估算，单层约 21 MiB；6K 屏单层约 78 MiB。必须由 owner 决定是否接受（§11）。

### 1.4 不推荐的做法

- **单窗口画全部**：level 不允许（§1.2）。
- **`NSView.hitTest` 返回 nil 实现穿透**：不行；[V] 证明 WindowServer 仍然把该窗口当作鼠标命中目标，点击会被窗口吃掉，不会落到下面的 app。
- **动态切换 `ignoresMouseEvents`**：公共 API，但它是**整窗**属性，不是按区域；用全局 pointer 事件决定何时开/关存在决策延迟与竞态，且窗口处于「接收」状态时，空白区域的点击会被吃掉。只适合作为私有 API 被否决时的降级方案，不适合作为主方案。
- **一个 `CanJoinAllSpaces` 全局窗口**：ADR-0028 已明确否决；跨 Space 会显示错误内容，且与 per-Space Known Space 状态冲突。
- **`CGEventTap` 消费并重投鼠标事件**：技术上可做，但要改仓库「pointer 只观察、不消费/不重放」的不变量（`crates/spool-domain/src/pointer.rs:1-6`），给每次点击增加 tap 延迟，还要处理递归与 tap 被系统禁用；风险显著高于私有 input shape。

### 1.5 最保守的替代

如果 owner 不接受私有 API：**保留现状，只做窗口池化**——把 Slot Drag 反馈窗口按 Space 常驻复用，不再每次拖动创建/销毁。这能吃掉拖动路径最痛的那部分 churn（今天每次拖动会创建/销毁最多 L 个**窗口大小**的 NSWindow），但拿不到「所有把手一个窗口」的视觉/层级统一，也拿不到把手窗口数量的下降。详见 §10。

---

## 2. 问题拆解

owner 的原始问题可以拆成六个可独立回答的子问题：

1. **穿透点击**：一个全屏窗口如何只在不规则把手区域接收点击，其余区域真正透传？
2. **Space/屏幕绑定**：每 Space 一套还是每屏一套？多显示器、Space 切换、Stage Manager 下如何显隐？
3. **绘制一致性**：一个窗口内多个 CALayer 矩形 vs 每窗口一个 NSWindow；圆角、阴影、透明度、Retina、五种 backdrop 状态如何映射？
4. **窗口数量与生命周期收益**：今天每个 Space / 每个焦点窗口到底创建多少 overlay 窗口？合并能省多少？对 churn 与延迟的影响？
5. **迁移成本与风险**：改哪些模块？能否分阶段？如何回滚？
6. **替代方案**：只合并同层同类 overlay（所有 split handle 合一、所有拖动轮廓合一）是否够？

下面按这个顺序回答。

---

## 3. 穿透点击可行性矩阵

### 3.1 判定标准

一个方案要算「可行」，必须同时满足：

- **形状内**：点击落在把手上时，事件进入 Spool 的 overlay 窗口，能开始 Split Handle 拖动 / Slot Drag；
- **形状外**：点击落在屏幕其他任何地方时，事件**不进入** overlay，而是落到下面的 app（包括文本选择、窗口拖动、按钮点击）；
- **拖拽期间**：从把手开始的 mouse-down 之后，overlay 能持续收到 drag/up，即使指针移出把手区域；
- **无竞态**：不存在「指针刚移出把手、点击已经被 overlay 吃掉」的窗口期。

### 3.2 矩阵

| # | 方案 | 可行 | 代价 | 风险 | 证据 |
| --- | --- | --- | --- | --- | --- |
| 1 | **私有 `SLSSetWindowEventShape` + 任意矩形并集** | **是** | 一个私有 SkyLight 写入；形状每次布局/拖动更新约 12–19 µs | 私有 API 未来被移除/语义变化；需要能力探测与降级策略 | `[V]` 本机验证；`[R]` 仓库已有 SkyLight 私有层 |
| 2 | `NSWindow.ignoresMouseEvents = true`（整窗） | 是，但整窗 | 无法在同一窗口里保留可交互把手 | 只能用于纯绘制窗口（下层底板），不能用于上层 | `[D]` Apple 文档；`[V]` 控制实验 |
| 3 | 动态切换 `ignoresMouseEvents`（按全局 pointer 位置） | 技术上可做 | 整窗属性；每次指针移动都要判断/切换 | **竞态**：切换落地前到达的点击会被吃掉或穿透；指针 warp/启动时指针已在把手上等场景状态可能过期；形状外点击在「接收」状态下被吞 | `[D]` 属性是整窗；`[R]` 全局 monitor 只观察；`[U]` 未做点击注入实验 |
| 4 | `NSView.hitTest` 返回 nil | **否** | — | 窗口仍被 WindowServer 命中，点击被窗口吃掉，不会落到下面 app | `[V]` 直接实验；`[D]` `hitTest` 只决定窗口内哪个 view 收事件 |
| 5 | 私有 `CGSSetWindowEventMask` / `CGSSetMouseEventEnableFlags` | 是，但整窗 | 与 `ignoresMouseEvents` 等价，不按区域 | 不能同时「把手可点 + 其余穿透」 | `[V]` dlsym 存在；`[D]/[R]` 语义为整窗 |
| 6 | `CGEventTap` 消费 + `CGEventPost` 重投 | 可能 | 每次点击都过 tap；要区分「重投事件」避免递归；重投事件的目标窗口语义不保证 | 高：改 pointer 不变量、延迟、tap 被系统禁用、Secure Input/权限边界 | `[R]` 现有 tap 只订阅 KeyDown（`hotkeys.rs:217`）；`[D]` tap 可修改/消费事件；`[U]` 未验证重定向 |
| 7 | 混合：全屏绘制窗口（`ignoresMouseEvents=true`）+ 把手处的小输入窗口 | 是 | 窗口数不降反升（绘制 1 + 输入 N）；输入窗口仍有 churn | 低/中；但收益只剩「绘制统一」，不解决窗口数 | `[R]` 现状 + 一层绘制窗口即可推导 |
| 8 | 现状：每个把手一个窗口 | 是 | 窗口数最多；拖动反馈每次创建/销毁 | 低（已上线），但 churn/延迟问题存在 | `[R]` §5 |

### 3.3 关键机制：`SLSSetWindowEventShape`

**符号存在性（macOS 27）[V]**

```
$ dlsym(SkyLight, "SLSSetWindowEventShape")   -> FOUND
$ dlsym(SkyLight, "CGSSetWindowEventShape")   -> FOUND (同一地址)
$ dlsym(SkyLight, "CGSSetWindowEventMask")    -> FOUND
$ dlsym(SkyLight, "CGSSetMouseEventEnableFlags") -> FOUND
$ dlsym(SkyLight, "CGSNewRegionWithRect")     -> FOUND
$ dlsym(SkyLight, "CGSUnionRegionWithRect")   -> FOUND
$ dlsym(SkyLight, "CGSPointInRegion")         -> FOUND
```

`dyld_info -exports SkyLight` 还能看到整族 region API（`CGSUnionRegion`、`CGSDiffRegion`、`CGSXorRegion`、`CGSOffsetRegion`、`CGSGetRegionBounds`、`CGSRegionIsEmpty`、`CGSPointInRegion`…），以及一组更新式的结构化区域 API（`SLSAddTrackingRegion`、`SLSAddDragRegionInWindow`、`SLSTransactionSetWindowDragRegion`…）。本次只用了最小的一组。

**语义 [V]**

以下全部在 `/tmp/spool-overlay-probe/` 的一次性程序里验证，窗口是 AppKit `NSWindow` / 非激活 `NSPanel`：

1. **接受 AppKit 窗口**：对 `window.windowNumber` 调用 `SLSSetWindowEventShape(conn, wid, region)` 返回 `CGError 0`，窗口不需要是 SLS 自建窗口，也不需要特殊 entitlement（原型是未签名命令行程序）。
2. **空形状 = 整窗穿透**：空 region 时，窗口覆盖区域内的 `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)` 返回下面的窗口，而不是 overlay。
3. **部分形状 = 部分命中**：`(0,0,40,40)` 的形状只在窗口左上 40×40 命中，其余区域穿透；`(0,0,100,300)` 只在左侧 100pt 命中。
4. **任意矩形并集**：用 `CGSNewRegionWithRect` 建第一个 rect，再用 `CGSUnionRegionWithRect` 逐个并入，得到的 region 在 `CGSPointInRegion` 与窗口命中测试上都与并集一致；不相交、重叠、16 个 8×64 把手矩形都验证过。
   - **实现注意**：不要用 `CGSNewRegionWithRectList` 做任意矩形并集。[V] 在本机的窗口命中测试里，2 个不相交的 40×40、3 个小矩形等输入表现不符合并集预期；它只在「全宽 band」形式的输入上符合预期。可用的组合是 `CGSNewRegionWithRect` + `CGSUnionRegionWithRect`（已用上面的用例验证），不要用 `...RectList` 走捷径。
5. **坐标系 = 窗口局部、左上原点、points、y 向下**：`(0,0,40,40)` 命中窗口顶部 40pt，而不是底部；x 从窗口左边算起。这一点与 engine 的 `Rect`（全局、左上原点、y 向下）只差一个 `display.frame.origin` 平移，**不需要 y 翻转**。
6. **可以在 orderFront 之前设置**：窗口尚未上屏时设置空形状，`orderFrontRegardless()` 之后形状仍然生效，第一帧就不会吃掉点击。
7. **持久性**：`setFrame:display:YES`、`setContentView:`、内容 layer 变化、`orderOut`/`orderFront` 之后形状仍在；resize 不会重新缩放形状，它保持左上锚定，因此尺寸变化后需要重算。
8. **region 生命周期**：`SLSSetWindowEventShape` 返回后可以立即 `CFRelease` 该 region，形状仍然生效——WindowServer 已经复制/持有它。实现不需要长期持有 region。
9. **成本**：`build union + setEventShape + release` 在 1 / 2 / 4 / 8 / 16 个矩形下平均约 **11.5 / 13.1 / 11.5 / 15.3 / 19.2 µs**（500 次平均，含 region 构建与释放）。即使每次拖动 tick 重算，也远低于 1 ms。

**外部佐证**

- 反向头文件把 `CGSSetWindowEventShape` 注释为「Sets the shape over which the window can capture events in its frame rectangle」：`NUIKit/CGSInternal/CGSWindow.h`；同一头文件把 `SLSSetWindowEventShape` 的三参形式列在 `SnappyBorders/Sources/CSkyLight/include/CSkyLight.h`，并在 `Maravetech/agent-courier/overlay/CAWindowBridge.m` 里以 `setEventShape(connection, window.windowID, eventShape)` 实际调用（空 region 实现 click-through）。
- `gardesk/ers/src/skylight.rs` 的注释直接写明：「Hit-test/input shape. An empty region passes all mouse events through… `setIgnoresMouseEvents(true)` at the SLS layer.」
- Apple 自家二进制也导入该符号：`blacktop/ipsw-diffs` 的 macOS 27.0 vs 27.2 diff 里，`SystemBannerUI` 导入 `_CGSSetWindowEventShape`；`hack-different/symbol-server` 里 `Zoom` 也导入它。这说明它不是完全死掉的遗留符号，但**不构成 Apple 的兼容承诺**。

**风险与未知**

- `[U]` 真实 Space 切换（macOS 把窗口 orderOut/orderFront）后形状是否保留。我们验证了手动 `orderOut`/`orderFront` 保留，因此**很可能**保留；但由于没有切换 Space，仍需真机确认（§12）。
- `[U]` 显示器拓扑变化、backing scale 变化、full-screen 转换、Mission Control 进出是否重置形状。实现应在每次可见 Space 的布局 pass 重算形状，把这类风险收敛为「最多一帧穿透」（而不是「吃掉点击」）。
- `[U]` 该符号在未来 macOS 被移除或语义变化。仓库的私有路径政策（`.scratch/private-windowserver-fast-path/spec.md`）要求能力探测、readback 与降级；本方案应沿用同一套：启动/首次使用时探测符号，并用公开的 `NSWindow.windowNumber(at:)` 做一次「空形状确实穿透」的功能自检；失败则不启用全屏 overlay。

### 3.4 为什么 `NSView.hitTest` 不行（直接实验）

```
$ /tmp/spool-overlay-probe/hitnil
hitTest->nil, ignoresMouseEvents=NO : window=184867 hit=184867 STILL_TARGETED
hitTest->nil, ignoresMouseEvents=YES: window=184867 hit=179858 passthrough
```

结论：

- `hitTest` 只决定「事件已经到达这个窗口之后，哪个 view 收它」；它不改变 WindowServer 的窗口级命中测试。返回 nil 只会让窗口内部没人处理，点击仍然被该窗口消费，**不会转发给下面的 app**。`[V]`
- Apple 文档对 `NSView.hitTest(_:)` 的说明是「used primarily by an NSWindow object to determine which view should receive a mouse-down event」；[D] 而 `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)` 的文档明确说它「uses the same rules as mouse-down hit-testing」，并且「windows with transparency at the given point, and windows that ignore mouse events, will not be returned」。[D] 这两条合起来就是上面的实验结论。
- 因此「用一个全屏窗口 + 一个 hitTest 返回 nil 的 view」不会得到穿透，只会得到一个吃掉全屏点击的窗口。**否决。**

### 3.5 为什么动态 `ignoresMouseEvents` 不适合做主方案

- `ignoresMouseEvents` 是**整窗**属性：窗口要么全接收，要么全穿透，没有「只在这些矩形接收」。`[D]`
- 要用它做全屏 overlay，只能根据全局 pointer 位置动态切换：
  - 指针进入把手 → `false`；
  - 指针离开把手 → `true`。
- 问题在于**决策发生在事件之后**：全局 monitor 是观察者，拿到 mouseMoved 时事件已经被 WindowServer 派发；从「物理指针离开把手」到「属性切换在 WindowServer 生效」之间存在窗口期。在这个窗口期里到达的 mouseDown 会被仍处于「接收」状态的 overlay 吃掉；反之，如果指针 warp 到把手上而没有 mouseMoved，第一次点击会穿透，把手点不动。`[D]` + `[R]`（`system_event_sources.rs:94-153` 的 global monitor 是 observe-only；`pointer.rs:1-6` 明确「never consumes, rewrites, or replays」）。
- 还有 cursor/tracking 的副作用：`ignoresMouseEvents=true` 时窗口收不到 mouseEntered/mouseMoved，`NSTrackingArea` 的 cursor 逻辑不会工作；仓库已经用全局 pointer 驱动 cursor（`interaction.rs:542-560`），所以 cursor 本身不是阻塞点，但这再次说明「动态切换」是在跟 AppKit 的事件模型对抗。
- **结论**：可以作为私有 API 被否决后的降级方案（接受偶发点击穿透/误吃），不作为主方案。

### 3.6 `CGEventTap` 备选

- 仓库已经有一个 **consuming** 的 session tap，但只订阅 `KeyDown`：`crates/spool-platform/src/hotkeys.rs:217`（`1_u64 << CGEventType::KeyDown.0`）。把它扩展到鼠标事件在技术上可行：tap 回调可以返回 `NULL` 消费事件，也可以修改事件后返回。`[D]`
- 但要做到「把手区域给 Spool、其余给下面的 app」，需要在 tap 里判断位置，并对把手点击做某种重定向。可行路径是：消费原始事件 → 自己向 overlay 投递一个合成事件。代价：
  - 每次点击都过 tap，增加全局输入延迟；
  - 合成事件会再次经过 tap，需要递归保护；
  - 合成事件的目标窗口/坐标语义不等于原始事件；
  - 需要改 `pointer.rs` 的 observe-only 不变量；
  - tap 可能被系统因超时禁用（仓库已有 `TapDisabledByTimeout` 恢复逻辑，`hotkeys.rs:327-336`）。
- **结论**：理论可行，工程风险与延迟都高于 `SLSSetWindowEventShape`；只在私有 API 被完全排除、且 owner 接受输入路径大改时再考虑。

---

## 4. 两层窗口架构草图

### 4.1 层级与 Space 绑定

```
每个 Known Space（owner display）
├── Layer B：Backdrop Overlay（阶段 2）
│   ├── NSWindow, borderless, level = BelowNormal(1)
│   ├── frame = display.frame（全屏）
│   ├── ignoresMouseEvents = true（纯绘制，永不吃事件）
│   ├── collectionBehavior = Transient | IgnoresCycle（canJoinAllSpaces = false）
│   └── 内容：一个 layer-backed content view
│       ├── focus 面：NSVisualEffectView(HUDWindow, BehindWindow) at bubble rect
│       ├── splitResize 面：CALayer border/background at parent container rect
│       └── 其他 BelowNormal 状态面（若 owner 决定拖动状态也走下层）
│
└── Layer T：Interaction Overlay（阶段 1）
    ├── NSPanel, borderless | NonactivatingPanel, level = Floating
    ├── frame = display.frame（全屏）
    ├── ignoresMouseEvents = false
    ├── collectionBehavior = Transient | IgnoresCycle（canJoinAllSpaces = false）
    ├── input shape = union(所有可交互把手矩形)   ← 私有 SLSSetWindowEventShape
    └── 内容：一个 layer-backed content view
        ├── Split Handle pills（CALayer，每个可调边界一个）
        ├── Slot Drag Handle pill（CALayer）
        ├── Slot Drag source/target/active 轮廓（CALayer，非交互）
        └── maximized 边框（CALayer，非交互，贴 visible_frame 边缘）
```

要点：

- **两层都按 Space 常驻**，不按屏。Space 的显隐交给 macOS 的 collection affinity，沿用 ADR-0028 的模型。
- **input shape 只包含可交互把手**，不包含拖动反馈轮廓、最大化边框、底板——这些是纯绘制，必须穿透。
- **下层永远 `ignoresMouseEvents=true`**，不需要 input shape；它只负责画。
- **上层 frame 用 `display.frame` 而不是 `visible_frame`**：最大化边框贴在 `visible_frame` 边缘，窗口如果正好等于 `visible_frame` 会把边框裁掉一半；用 `display.frame` 让边框完整。
- **坐标系**：engine rect 是全局左上原点；event shape 是窗口局部左上原点；CALayer frame 在 AppKit 里默认是左下原点。实现应有一个纯函数 `window_local_rect(engine_rect, display_frame)` 供二者共用，并明确 event shape 用左上、layer 用左下（或在 flipped content view 里统一）。这是最容易出 bug 的一处，必须有单元测试（1x/2x、主屏/副屏、menu bar offset）。
- **窗口 first-order 的 Space 绑定**：沿用 `.scratch/standin-space/spec.md:9` 的结论——窗口第一次 `orderFrontRegardless()` 上屏的 Space 决定归属。因此只允许在「该 Space 是 Visible Space」的路径里创建/首次 order；`present_current_interaction` 这类可能在 Space 切换窗口期执行的路径不得为一个后台 Space 创建窗口。[R] `engine_host.rs:2787-2810` 目前就是按 visible 集合创建、按 Known 集合退休。
- **菜单栏/Dock 不受影响**：上层是 `Floating`（level 3），菜单栏、Dock、通知横幅都在更高 level；全屏尺寸不会遮住它们。`[D]`（NSWindow level 的既有语义）+ `[R]`（今天 `Floating` 把手已经如此）。
- **安全不变量**：input shape 必须**永远等于当前可交互把手矩形的并集**，不能大于它。每次改变 placement 的呈现 pass 必须同时更新 shape；没有把手时设为空 region。绝不能出现「shape 还停留在上一次布局的大矩形」的状态，否则空白区域会吃掉点击。这是本方案最重要的正确性约束，应该写成平台层的一个断言/测试：shape 的每个 rect 都必须来自同一次 layout 的 `handle_rect`。

### 4.2 五种 backdrop 状态如何映射到两层

沿用 ADR-0029 的状态集合与优先级：

```
dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus
```

| 状态 | 今天的层 | 推荐层 | 矩形 | 说明 |
| --- | --- | --- | --- | --- |
| `focus` | BelowNormal(1) | **B（下层）** | 叶容器矩形 | 保留 HudWindow 材质；阶段 1 继续用现在的小窗口 |
| `dragSource` | Floating | **T（上层）** | 窗口可用区（今天）/ 容器矩形（ADR-0029 合并后） | 硬约束要求「在真实窗口之上」 |
| `dragTarget` / `dragTargetActive` | Floating | **T（上层）** | 同上 | 同上 |
| `splitResize` | 无 | **B 或 T** | Split 父容器矩形 | ADR-0029 把它归入 backdrop；若画在 padding 带，B 层即可；若要与把手同层，T 层 |
| `maximized` | 无 | **T（上层）** | `display.visible_frame` | 必须在最大化窗口之上；纯边框、非交互 |

> **一个需要 owner 确认的张力**：ADR-0029 把拖动源/目标合并进 backdrop（几何改成容器矩形），但本任务的硬约束说拖动轮廓必须在 `Floating`。两者可以同时成立——「合并进 backdrop」指的是**几何/颜色/状态模型**合并，不必把层从 Floating 改到 BelowNormal。本文按硬约束把拖动轮廓留在 T 层。若 owner 决定把它们移到 B 层的 padding 带，T 层就只剩把手 + 最大化边框，架构不变。

### 4.3 生命周期

沿用 ADR-0028 与现有 `InteractionPresenting` 生命周期：

| 事件 | 今天 | 合并后 |
| --- | --- | --- |
| Space 第一次可见 | 创建 backdrop 窗口、slot handle 窗口、按边界创建 split handle 窗口 | 创建 B/T 两个全屏窗口（按需），一次性 |
| 布局变化（split/close/resize） | 增删 split handle **窗口** | 只增删 CALayer |
| 拖动开始/移动/结束 | 创建/移动/销毁 L 个反馈窗口 | 只更新 CALayer |
| 切换 Space | macOS 隐藏/显示；不 orderOut | 同左（full-screen surface 可能被 WindowServer 回收，见 §12） |
| Space 不再 Known / daemon 停止 | `retain_split_handle_spaces(空)` 销毁 | 同样按 Known Space 集合退休 |
| tiling off / Stage Manager pause | `retain_split_handle_spaces(空)` + `present(None,None)` | 清空 layer + input shape 置空；是否 orderOut 由 owner 决定 |

关键：**不要因为「没有把手」就销毁全屏窗口**。没有把手时把 input shape 设为空 region、清空 layers 即可；窗口保持 resident，避免回到 ADR-0028 要消除的重建空白期。

### 4.4 与 Stand-In 的共存

- Stand-in 是 `Normal` 层的独立 `NSWindow`，每被代理的真实窗口一个（`system_standin.rs:162,275-349`）。它不属于本次合并范围。
- T 层是 `Floating`，在 stand-in 之上；input shape 不包含 stand-in 矩形，所以点击会穿过 T 层落到 stand-in。这与今天的层级一致。
- B 层是 `BelowNormal`，在 stand-in 之下；stand-in 不透明时自然遮住底板。与今天一致。
- 唯一需要检查的是：把手矩形与 stand-in 矩形重叠时，T 层会赢（因为 input shape 包含把手）。把手是直接操纵控件，优先于 stand-in 是正确语义。

### 4.5 模块边界与 seam（`w-codebase-design` 复核）

**结论：seam 已经存在，不需要新 port。**

- `InteractionPresenting`（`crates/spool-domain/src/overlay.rs:32-61`）已经是一个**深模块**：接口只有 5 个方法（更新 slot handle、按 Space 更新 split handles、呈现 feedback、按 Known Space 退休、设 cursor），背后藏着全部 AppKit 窗口/层级/生命周期。把「N 个窗口」换成「1 个窗口 + N 个 layer」是**实现替换**，daemon 的调用点与 domain 完全不变。这正是 `w-codebase-design` 说的「接口即测试面」：确定性测试仍然穿过同一个接口。
- 新的全屏窗口/region/坐标转换应该是 `spool-platform` 内部的 **internal seam**，不是 trait：
  - 只有一个 adapter（真实 AppKit/SkyLight），没有第二个实现，按「一个 adapter 意味着假想的 seam」原则，不要引入 trait；
  - 纯函数 `window_local_rect` / `input_shape_rects` 可以直接单元测试；
  - 私有 SkyLight 调用只能出现在 `spool-platform`（`scripts/check-workspace` 会拒绝 `spool-platform` 之外的 Apple token 与 `unsafe`，见 `scripts/check-workspace:368-375`）。
- 视觉常量继续由 `spool-domain::presentation` 拥有；`spool-platform` 只做映射。`scripts/check-workspace:383-392` 会拒绝 `controlAccentColor`/`whiteColor`/`NSVisualEffectMaterial::` 等 token 出现在 `presentation.rs` 之外，所以新 overlay 代码必须继续从 `presentation::color()`/`material()` 取值。
- 如果要新增模块文件（例如 `crates/spool-platform/src/overlay_window.rs`），其中的 item 应保持 `pub(crate)`；带 `pub` item 的新文件需要同时加入 `scripts/check-workspace` 的 `PUBLIC_FILE_ALLOWLIST`（`scripts/check-workspace:120-131`）。AGENTS.md 要求「改动边界时必须在同一提交同步 guard」。
- 诊断接口 `InteractionWindowAttributes`（`system_interaction.rs:116-137`）今天描述的是「每个把手一个窗口」。合并后它必须改成「每 Space 一个窗口 + N 个 layer + input shape 矩形」；这是**接口变化**，会影响 system probe 与测试账本（§9）。

---

## 5. 当前 overlay 窗口清单与数量

### 5.1 清单

| Overlay | 类 / level | 生命周期 | 每 Space 数量 | 代码 |
| --- | --- | --- | --- | --- |
| Focus Backdrop | `NSWindow`, `BelowNormal(1)`, `ignoresMouseEvents=true` | 按 Space 常驻；pause 时全部 orderOut | **1** | `focus_backdrop.rs:19,89-94,98-144,168-184` |
| Slot Drag Handle | `NSPanel`, `Floating`, `NonactivatingPanel`, `acceptsFirstMouse=true` | 按 Space 常驻；无焦点时 orderOut 但不销毁 | **1** | `system_interaction.rs:181,263-266,516-558` |
| Split Handle | `NSPanel`, `Floating`, `NonactivatingPanel` | 按 `(Space, split_id, left_child_index)` 常驻；边界消失时销毁 | **L−1**（L = 平铺叶窗口数） | `system_interaction.rs:177,329-332,380-390,443-496`；边界数见 `overlay.rs:131`（每个 split 节点 `k−1`，整棵树合计 `L−1`） |
| Slot Drag Feedback | `NSWindow`, `Floating`, `ignoresMouseEvents=true` | **每次拖动**懒创建，拖动结束 destroy | **L**（源 1 + 目标 L−1） | `system_interaction.rs:182,279-298,569-615`；`slot_drag.rs:71-87,156-178` |
| Maximized 边框 | 今天不存在 | — | 1（backdrop-states 新增） | ADR-0029 |
| Stand-In | `NSWindow`, `Normal` | 每个被代理窗口一个；destroy/rebuild | 每 Space 不固定（被 park/隐藏的窗口数） | `system_standin.rs:162,275-349` |

### 5.2 数量公式

设一个 Space 有 **L** 个平铺叶窗口（且该 Space 已访问、有过焦点），下面是上界：

- **今天**：`1`（backdrop）+ `1`（slot handle）+ `(L−1)`（split handles）= **L + 1 个常驻窗口**；
  拖动时额外 **L 个瞬态反馈窗口**（每次拖动创建/销毁）。
- **阶段 1 后**：`1`（backdrop，保持现状）+ `1`（T 层全屏）= **2 个常驻窗口**；拖动瞬态 **0**。
- **阶段 2 后**：`2` 个常驻窗口（B/T 各一）；拖动瞬态 **0**；并且 B 层可以承载 backdrop-states 的 `L+1` 个面而不增加窗口数。

跨 **K** 个已访问 Known Space（ADR-0028 会为每个访问过的 Space 保留把手窗口）：

- 今天：最多 `K × (L + 1)` 个常驻窗口；
- 合并后：`2K` 个常驻窗口。

> 「每个焦点窗口多少个 overlay」的准确回答：**overlay 不按焦点窗口创建**。焦点窗口只决定 backdrop 的矩形和 slot handle 的位置；split handle 按边界创建，slot handle/backdrop 按 Space 创建，stand-in 按被代理窗口创建。因此焦点切换不产生窗口 churn。

### 5.3 示例

| 场景 | 今天常驻 | 今天拖动瞬态 | 阶段 1 | 阶段 2 |
| --- | --- | --- | --- | --- |
| 1 Space × 4 窗口 | 5 | 4 | 2 | 2 |
| 1 Space × 8 窗口 | 9 | 8 | 2 | 2 |
| 5 Space × 4 窗口（都访问过） | 25 | 4 | 10 | 10 |
| Stage Manager / tiling off | 0 可见（把手退休；backdrop 窗口对象可能保留但 orderOut） | 0 | 0 可见 | 0 可见 |

---

## 6. 绘制一致性

### 6.1 CALayer 多矩形 vs 每窗口一个 NSWindow

一个 layer-backed content view 里放多个 `CALayer` 完全能表达今天的视觉：

| 视觉 | 今天的实现 | 合并后 |
| --- | --- | --- |
| Split Handle pill | `CALayer` + `backgroundColor` + `cornerRadius`（`system_interaction.rs:465-475`） | 同一个 layer，改 frame |
| Slot Drag Handle pill | `CALayer` + `backgroundColor` + `cornerRadius`（`:528-538`） | 同一个 layer，改 frame |
| 拖动源/目标轮廓 | `NSView` layer + `borderWidth`/`borderColor`/`cornerRadius`（`:604-612`） | 同一个 layer，改 frame/颜色 |
| Focus Backdrop | `NSVisualEffectView` + layer `borderWidth`/`borderColor`/`cornerRadius`（`focus_backdrop.rs:120-137,155-157`） | 下层窗口里的一个 `NSVisualEffectView` 子 view（阶段 2） |
| 最大化边框 | 无 | 一个 `CALayer`，`borderWidth`/`borderColor`，无填充 |

### 6.2 圆角、阴影、透明度、Retina

- **圆角**：`CALayer.cornerRadius` 是分辨率无关的，Retina 下由窗口的 layer 自动按 backing scale 渲染；不需要手动乘 scale。今天的 pill 已经是这么做。
- **阴影**：今天所有 overlay 都 `hasShadow=false`（`system_interaction.rs:682-683,704`；`focus_backdrop.rs:112`）。合并后保持无窗口阴影；如果将来需要阴影，用 `CALayer.shadow*` 而不是窗口阴影，避免全屏窗口的阴影扩散到整个屏幕。
- **透明度**：layer 的 `backgroundColor`/`borderColor` 自带 alpha，与今天 `colorWithAlphaComponent` 等价（`presentation.rs:30-36` + 各 spec 的 alpha）。
- **Retina**：plain `CALayer` 的 background/border/corner 是矢量渲染，自动适配 1x/2x；如果使用 `CAShapeLayer` 画轮廓，必须显式设置 `contentsScale = window.backingScaleFactor`，否则 2x 下会模糊。**推荐继续用 plain CALayer 的 border/corner，不用 CAShapeLayer。**
- **多显示器不同 scale**：layer 属于窗口，窗口在某个 display 上，scale 由该窗口的 backing 决定；`window_local_rect` 用 points，event shape 也用 points（[V]），所以跨屏只需换 `display.frame`，不需要按 scale 改坐标。

### 6.3 五种状态的同层多色

- 每种状态一个 layer（或每面一个 layer），颜色来自 `presentation` spec；同层多色没有冲突。
- 状态优先级由 domain 决定（ADR-0029），所以同一 `(Space, key)` 在任意时刻最多一个面，不会出现「同一圈 padding 带叠两色」。
- 背景与边框可以是同一个 layer 的 `backgroundColor` + `borderColor`；也可以拆成两个 layer（背景在下、边框在上），但没必要。
- **材质**是唯一不能纯 layer 化的东西：`NSVisualEffectView` 是 view，不是 layer。阶段 2 的 B 层需要为每个需要材质的面放一个 `NSVisualEffectView` 子 view；在 ADR-0029 的优先级下，同一 Space 同时最多一个 focus 材质面，所以最多一个 effect view。**这一点必须用一次性原型验证**（全屏透明窗口里放一个小 `NSVisualEffectView`，确认它只模糊自己的 frame，不会模糊全屏，也不会因为窗口是 BelowNormal 而采样错层）。见 §12。

### 6.4 绘制与输入的坐标统一

- Event shape：窗口局部、**左上原点、y 向下、points**（[V]）。
- AppKit layer frame：默认左下原点、points。
- 建议：
  - 用一个纯函数 `window_local_rect(engine_rect, display_frame)` 产出左上原点的局部矩形，event shape 直接用它；
  - layer frame 用同一个左上矩形再做一次 `y_appkit = window_height - y - height`；
  - 或者把 content view 设为 `isFlipped = true` 并确认 layer 的 `isGeometryFlipped` 与之一致，让两者共用左上坐标。**这条需要实现时用原型确认**，不要假设 AppKit 会自动翻转 sublayer。
- 测试面：纯函数单元测试 + 一次 system probe 用 `NSWindow.windowNumber(at:)` 验证「把手矩形命中 overlay、矩形外命中下面的窗口」。

---

## 7. 每 Space 一套 vs 每屏一套

### 7.1 结论

**按 Space，不按屏。** 两层窗口都以 Space 为键常驻，frame 取该 Space 的 owner display 的 `display.frame`。

理由：

- 每个 Space 有独立的 Window Chain / Slot Profile / Focus Owner（ADR-0016、GLOSSARY「Known Space」）。一个屏上不同 Space 的把手/底板内容不同；`CanJoinAllSpaces` 的全局窗口会在切换时显示上一 Space 的内容，正是 ADR-0028 否决的行为。
- macOS 已经按 collection affinity 管理 Space 显隐；`can_join_all_spaces=false` + `Transient` 是现有把手窗口的契约（ADR-0028）。
- `visible_spaces()` 已经按 display 的 `current_space` + `presentation_owner_display` 产出 `(Space, DisplayInfo)`（`engine_host.rs:2285-2304`）；每 Space 一个 owner display 与现有几何规则一致。

### 7.2 多显示器

- 每块显示器有自己的 current Space；每 Space 一个 overlay，落在它的 owner display 上。
- 同一 Space 出现在多块屏（镜像/特殊配置）时，现有代码已经只认一个 owner display（`presentation_owner_display`），所以 overlay 也只会在一块屏上；与今天的 split handle/backdrop 行为一致，不是本次引入的限制。
- 跨屏迁移：如果 Space 的 owner display 变化，overlay 需要 `setFrame` 到新 display 并重算 event shape。今天把手窗口也是每次布局按 `display.visible_frame` 重算，所以逻辑同构；但全屏窗口多了一步「移动 + resize + 重算 shape」，需要显式覆盖。

### 7.3 Space 切换

- 两层窗口都是 `Transient` + `IgnoresCycle` + 非 `CanJoinAllSpaces`：macOS 在切换 Space 时隐藏/显示，daemon 不 `orderOut`（ADR-0028）。
- **风险**：真实 Space 切换后 event shape 是否保留未验证（§12）。我们验证了手动 `orderOut`/`orderFront`、resize、contentView/layer 变化都不会重置 shape，因此**没有观察到重置**；但 Space 切换由 macOS 执行，不能据此保证。如果 shape 真的被重置，窗口默认行为是「没有 input shape = 整窗接收」，也就是**吃点击**，这是危险方向。因此实现必须：(a) 在该 Space 每次变为可见时（`SpaceChanged` 后的第一趟）立即重算 shape；(b) 把「Space 切换后把手仍可点、非把手仍穿透」列为必须的真机 case（`RM-INPUT-003`），不能只靠推理。
- 切回已访问 Space 时，窗口仍然 resident，macOS 直接显示；不需要等 reconcile 重建。这是阶段 1 相对今天的直接收益（今天 split handle 窗口虽然按 Space 常驻，但每次拓扑变化仍会增删窗口）。

### 7.4 Stage Manager

- Spool 在 Stage Manager 开启时**全局暂停**：`set_stage_manager_enabled` 设置 `PauseReason::StageManager`（`crates/spool-domain/src/engine.rs:185-194`），`effective_tiling_enabled()` 变 false（`:177-179`）。
- 暂停路径会 `retain_split_handle_spaces(空)`、`backdrop.present(None,None)`（`engine_host.rs:450-456,2830-2836`），即所有 overlay 退休/隐藏。
- 因此**不需要为 Stage Manager 设计特殊的 overlay 绑定**；需要验证的是「暂停时全屏 overlay 确实不出现、不残留在 stage strip / Mission Control」。这是真机项（§12）。
- 如果将来 Spool 要在 Stage Manager 下继续显示 overlay，再单独设计；不在本方案范围。

### 7.5 原生全屏 app

- `Transient` 窗口在 full-screen Space 下隐藏（Apple 文档：「floats in Spaces and hides in Mission Control」）。[D]
- 焦点底板今天还有一层 coverage 检查：如果焦点窗口是 full-screen 或铺满 `visible_frame`，隐藏底板（`engine_host.rs:3105-3127`）。合并后的 B 层应保留同样的「Covered → 不输出该面」规则；T 层在全屏 Space 下本来就被 macOS 隐藏。
- 最大化是例外：`maximized` 面就是要在铺满屏幕的窗口之上画边框（ADR-0029）。

---

## 8. 收益：窗口数量、churn、延迟

### 8.1 窗口数量

见 §5.2。核心数字：**每 Space 从 `L+1` 个常驻窗口降到 `2` 个；每次拖动从 `L` 个瞬态窗口降到 `0`。**

### 8.2 churn

今天的 churn 点：

1. **拓扑变化**：split/close 导致边界增删 → `handles.remove(&key)`（`system_interaction.rs:380-390`）销毁窗口；新边界 → `SplitHandleWindow::new`（`:332,443-496`）创建窗口。
2. **每次拖动**：`present_slot_drag_feedback` 在 feedback 为空时 `self.slot_drag_feedback.clear()`（`:279-283`），直接 drop 所有反馈窗口；下一次拖动 `while len < feedback.len()` 重新创建（`:285-298`）。
3. **每次拖动反馈的窗口是 slot 大小**：`present` 把窗口 frame 设为 `feedback.rect`（`:600-603`），而 `feedback.rect` 是窗口可用区（`slot_drag.rs:76-80,156-178`），不是小 pill。也就是说每次拖动会创建/销毁 **L 个窗口大小的 NSWindow surface**，不只是 L 个对象。
4. **窗口创建成本**：本机一次性基准（不 orderFront）显示 `NSWindow + content view + tracking area + pill layer` 约 **2.17 ms/个**，而单独一个 `CALayer` 约 **1.7 µs/个**（约 1260× 便宜）。[V] 详见 §13.1。
   - L=8 时，一次拓扑变化/一次拖动首帧可能带来 ~17 ms 的主线程窗口创建，加上 surface 分配与销毁；这与你说的「销毁重建/延迟」方向一致。
   - 合并后同样的工作变成 ~14 µs 的 layer 增删。

> 注意：2.17 ms 是**不 orderFront** 的创建成本；真正上屏还要加 WindowServer 往返。所以真实差距只会更大，不会更小。

### 8.3 延迟

- 拖动路径：今天每次 feedback 变化都复用已有窗口（`present` 只 setFrame），所以拖动中的逐帧延迟主要不是窗口创建；首帧/结束的创建销毁才是痛点。合并后首帧/结束都只剩 layer 更新。
- Event shape 更新：每次布局/拖动 tick 最多 ~19 µs（16 个矩形）[V]，相对于 60–120 Hz 的 tick 可以忽略；而且拖动期间鼠标已被 overlay 捕获，shape 可以延迟到拖动结束再更新。
- Space 切换：resident 窗口由 macOS 直接显示，没有重建；这是 ADR-0028 已经拿到的收益，合并后保留。

### 8.4 内存（代价）

- 全屏 surface 的理论大小 = `width_px × height_px × 4 bytes`：
  - 1470×956 @2x ≈ 21.4 MiB / 层 / Space；
  - 3008×1692 @2x（6K）≈ 77.7 MiB / 层 / Space。
- 阶段 1 只增加 T 层：K 个已访问 Space × 1 个全屏 surface。K=5、1470×956@2x ≈ 107 MiB。
- 阶段 2 再增加 B 层；但 B 层替代的是今天已经存在的 backdrop 小窗口（bubble 大小，例如 900×700@2x ≈ 9.6 MiB）以及 ADR-0029 将来会创建的多个面窗口。净增取决于 backdrop-states 的面数。
- 今天的反馈窗口也是 slot 大小（理论 ≈ 9.6 MiB/个；实际 surface 分配需实测），拖动时最多 L 个同时存在；合并后这部分峰值消失。所以**峰值内存不一定变差，常驻内存会变差**。
- `[U]` WindowServer 可能对隐藏 Space 的 surface 做回收/压缩；需要用 `footprint` / `vmmap` / WindowServer 内存实测。见 §12。
- 如果 owner 不能接受常驻全屏 surface：可以只为「当前可见 Space」保留 T 层，离开时 `orderOut` 并在回来时重建（~2 ms + surface 分配）。这违背 ADR-0028 的「不重建」目标，但能省内存；是 owner 的权衡（§11）。

---

## 9. 迁移成本、分阶段与回滚

### 9.1 要改的模块

| 模块 | 改动 | 风险 |
| --- | --- | --- |
| `crates/spool-platform/src/system_interaction.rs` | 用「每 Space 一个 T 层窗口 + layer 注册表」替换 `SplitHandleWindow`/`SlotDragHandleWindow`/`SlotDragFeedbackWindow`；`InteractionPresenting` 实现保持不变 | 中；文件大、测试/probe 依赖窗口属性 |
| 新 `crates/spool-platform/src/overlay_window.rs`（或并入 `system_interaction.rs`） | 全屏 panel 工厂、layer host、`window_local_rect`、input shape 构建、SkyLight 调用封装 | 中；必须保持 `pub(crate)` 或同步 guard |
| `crates/spool-platform/src/skylight.rs` | 增加 `SLSSetWindowEventShape` / `CGSNewRegionWithRect` / `CGSUnionRegionWithRect` / `CGSReleaseRegion` 的 dlsym 与 C ABI 封装；能力探测 | 中；私有 ABI、CF 生命周期 |
| `crates/spool-platform/src/presentation.rs` | 不需要新视觉常量；继续做 spec → AppKit 映射 | 低 |
| `crates/spool-domain/src/presentation.rs` | 阶段 1 不需要改。阶段 2 按 backdrop-states 增加每状态的 background/border spec | 低/中 |
| `crates/spool-daemon/src/engine_host.rs` | 阶段 1 调用点不变（`InteractionPresenting` 签名不变）。阶段 2 `present_focus_backdrop` → `present_backdrop`（backdrop-states） | 低 |
| `crates/spool-platform/src/bin/spool_system_probe/interaction.rs` | 重写窗口契约 probe：从「每 handle 一个窗口」改为「每 Space 一个窗口 + input shape + layer 数」；用 `NSWindow.windowNumber(at:)` 做穿透 readback | 中；真机 probe |
| `crates/spool-daemon/src/engine_host/tests.rs` / domain tests | 阶段 1 基本不变；窗口属性相关断言需要改 | 低/中 |
| `.scratch/rust-core-rewrite/test-ledger.toml` | `overlayplacementtests-1` 的 replacement 明确包含 `system_interaction.rs` 与 system probe；重写测试时必须同一提交更新账本 | 流程要求 |
| `scripts/check-workspace` | 若新增带 `pub` item 的模块，加入 `PUBLIC_FILE_ALLOWLIST`；Apple token/unsafe 仍在 `spool-platform` 内，无需改 | 流程要求 |

### 9.2 分阶段

**Phase 0 — 能力探测与一次性验证（不动产品行为）**

- 在 `spool-platform` 内加一个不导出的能力探测：dlsym 四个符号；创建一个小的**不透明**测试窗口（例如 8×8；透明窗口会被 `windowNumber(at:)` 的透明规则跳过，造成假阳性），先用 `NSWindow.windowNumber(at:)` 确认它本来是命中目标，再设置空 shape 并确认它变成穿透，然后销毁。
- 失败则 `Unsupported`，不启用全屏 overlay。
- 产物：一个确定性测试（符号存在性）+ 一个 system probe case（真实穿透）。
- 这一步可以独立提交、独立回滚。

**Phase 1 — T 层合并（推荐先做）**

- 新增每 Space 的 T 层全屏 panel + layer host。
- 把 split handle pills、slot handle pill、slot drag feedback、maximized 边框（如果 backdrop-states 已就绪）迁进去。
- `InteractionPresenting` 不变；daemon 不变。
- 保留 focus backdrop 现状。
- 收益：`L+1 → 2` 常驻窗口；拖动瞬态 `L → 0`；拓扑变化/拖动不再创建 NSWindow。
- 回滚：`crates/spool-daemon/src/lib.rs:191` 的 `SystemInteraction::new` 换回旧 presenter（保留旧实现一个版本），或直接 revert 该提交。这是一个**组合根**替换，不是运行时 fallback。

**Phase 2 — B 层合并（等 backdrop-states）**

- 把 `FocusBackdropPresenting` 演进成 `BackdropPresenting`（ADR-0029 已定），平台侧用每 Space 一个 B 层全屏窗口承载所有 BelowNormal 面。
- 这一步的收益不是今天的窗口数，而是避免 backdrop-states 的「每面一个窗口」。它与 Phase 1 独立，可以晚做。
- 回滚：同样在组合根替换 presenter。

**Phase 3 — 可选：最大化边框 / 拖动状态统一**

- 如果 Phase 1 还没做 maximized，phase 3 把它加到 T 层。
- 如果 owner 决定把拖动轮廓移到 B 层的 padding 带，phase 3 调整层归属；否则保持 T 层。

### 9.3 回滚策略

- 每个 phase 是独立提交，组合根（`lib.rs`）做 presenter 选择；回滚 = revert 提交或换回旧 presenter。
- **不要**做运行时 A/B fallback（例如「私有 API 失败就自动退回每窗口模型」）作为长期形态：它会同时维护两套呈现实现，违背 AGENTS.md 对 runtime fallback 的厌恶。能力探测失败应该在启动时**一次性**决定用哪套 presenter（或直接不启用 overlay），而不是每次布局切换。
- 私有 API 缺失时的产品行为需要 owner 决定：是「没有 overlay」（fail closed）还是「退回每窗口把手」（保留功能）。前者简单，后者要维护第二套实现。见 §11。

---

## 10. 替代方案

### 10.1 只合并同层同类 overlay

| 方案 | 收益 | 风险 | 评价 |
| --- | --- | --- | --- |
| 只合并所有 Split Handle | 每 Space `L−1 → 1` 窗口；仍需一个可交互窗口（input shape）覆盖所有把手 | 与完整 T 层相同的私有 API 依赖；slot handle/feedback 仍然 churn | 收益接近 T 层，但少了 slot handle + feedback 的合并；不如直接做 T 层 |
| 只合并所有拖动反馈 | 每次拖动 `L → 0` 窗口；反馈是纯绘制，可以用 `ignoresMouseEvents=true`，**不需要私有 API** | 只解决拖动 churn；split handle 窗口数不变 | **低风险、可先做**；但它不是 owner 提案的形态 |
| 只合并 backdrop | 今天只有 1 个 backdrop/ Space，收益为 0；要等 backdrop-states 才有意义 | 多区域 vibrancy 未验证 | 应等 backdrop-states |
| 反馈窗口池化（不合并） | 消除每次拖动的创建/销毁；公共 API；改动小 | 不减少常驻窗口数；不统一绘制 | **最保守的 fallback**，适合 owner 拒绝私有 API 时 |

### 10.2 为什么不用「一个 `CanJoinAllSpaces` 全局窗口 + 切 Space 换内容」

- ADR-0028 已否决：跨 Space 显示错误内容；切换瞬间会看到上一个 Space 的把手。
- 即使 event shape 正确，内容仍是错的。
- 唯一优势是每屏只 1 个全屏 surface；可以用「只为可见 Space 保留窗口」部分替代，不需要放弃 per-Space 语义。

### 10.3 为什么不用「把 stand-in 也合并进全屏窗口」

- Stand-in 需要点击激活真实窗口，且每个带一张截图；合并进 T 层意味着 T 层的 input shape 要包含所有 stand-in 矩形，且截图作为 layer 内容。
- 这会把「overlay 呈现」和「stand-in 内容/截图刷新」两个生命周期耦合在一起；stand-in 的 Space 错位问题（`.scratch/standin-space/spec.md`）已经够复杂。
- 不作为本方案的一部分；如果将来要做，是独立的「stand-in 合成」项目。

---

## 11. 需要 owner 拍板的点

1. **是否接受私有 API `SLSSetWindowEventShape` + `CGSNewRegionWithRect` / `CGSUnionRegionWithRect`？**
   - 这是单窗口/双层全屏方案的唯一使能点；没有它，只能做「整窗穿透」（不能有把手）或「动态 ignoresMouseEvents」（有竞态）或「混合小输入窗口」（窗口数不降）。
   - 本机 macOS 27 验证可用，且不需要额外 entitlement；但无兼容承诺。
   - 如果拒绝：推荐走 §10.1 的「反馈窗口池化」作为低风险改进，或接受混合方案的低收益。

2. **是否接受每 Space 每层一个全屏 surface 的常驻内存？**
   - 1470×956@2x ≈ 21 MiB/层/Space；6K ≈ 78 MiB/层/Space。
   - 如果拒绝：T 层可以只为可见 Space 保留（离开时 orderOut），用切换时的重建换内存；这会部分退回 ADR-0028 想消除的空白期。

3. **阶段顺序**：是否同意「先 T 层（把手 + 反馈 + 最大化边框），后 B 层（backdrop-states 底板面）」？
   - 推荐同意；T 层吃掉绝大部分 churn/延迟收益，B 层由 backdrop-states 驱动。

4. **拖动源/目标轮廓的层归属**：
   - 本任务硬约束说必须在 `Floating`（T 层）。
   - ADR-0029 把它们合并进 backdrop（几何改为容器矩形）。
   - 两者可以并存：合并几何/颜色/状态模型，但层留在 T。是否确认这个解释？

5. **没有把手/暂停时，T 层是「清空 layer + 空 shape 但保持 resident」还是「orderOut」？**
   - 推荐 resident（避免重建空白期，符合 ADR-0028）。
   - 代价是空 shape 的全屏窗口仍然占一个 surface。

6. **私有 API 不可用时的产品行为**：fail closed（没有 overlay）还是退回每窗口把手（维护第二套实现）？
   - 推荐 fail closed + 诊断；不要长期的运行时双实现。

7. **是否接受新增真机 case**（建议编号，最终以 `docs/agents/real-machine-regression.md` 为准）：
   - `RM-INPUT-003`（desktop-disruptive）：真实点击把手 vs 点击穿透；拖动期间事件不落到下面的 app。
   - `RM-VISUAL-006`（human-required）：全屏 overlay 在 Mission Control / Stage Manager 暂停 / 原生全屏 / 多显示器 / 不同 Retina scale 下的可见性与视觉。
   - `RM-PERF-004`（desktop-disruptive）：拖动首帧/拓扑变化的窗口 churn 与主线程停顿对比（可选）。

8. **是否接受 `InteractionWindowAttributes` / system probe 契约重写**（每 handle 一个窗口 → 每 Space 一个窗口 + input shape）？
   - 这是可测试性的代价；不重写 probe 就无法在真机上证明穿透行为。

---

## 12. 仍然不确定 / 需要 spike 或真机的点

按优先级排序：

1. **真实 Space 切换后 event shape 是否保留**（`[U]`，高优先级）。
   - 已验证手动 `orderOut`/`orderFront`、resize、contentView/layer 变化都保留 shape；Space 切换由 macOS 执行，很可能同样保留，但未实测。
   - **失败方向是危险的**：如果 macOS 重置了 shape，窗口会回到「整窗接收」，在下一趟重算之前吃掉全屏点击。因此必须在 Space 激活后的第一趟立即重算，并把这条列为必须的真机 case。
   - 需要：`RM-INPUT-003` 或一次性真机 spike。

2. **全屏透明窗口在 Mission Control / Stage Manager / 原生全屏下的行为**（`[U]`，高优先级）。
   - `Transient` 文档说「hides in Mission Control」，但全屏尺寸是否改变 WindowServer 的处理未知。
   - 需要：`RM-VISUAL-006`。

3. **全屏 surface 的真实内存与隐藏 Space 的回收行为**（`[U]`，高优先级）。
   - 理论值见 §8.4；需要用 `footprint`/`vmmap`/WindowServer 内存实测。
   - 决定 owner 是否接受常驻模型。

4. **全屏透明窗口 + 多个 `NSVisualEffectView` 子 view 的 vibrancy**（`[U]`，阶段 2 前必须验证）。
   - 确认只模糊各自的 frame，不模糊全屏；确认 `BehindWindow` 在 `BelowNormal` 层采样正确。
   - 需要：一次性原型 + 人眼观察。

5. **全屏非激活 `NSPanel` 的 key/focus 行为**（`[U]`，中优先级）。
   - 点击把手后，下面的 app 是否失去 key？现有小 panel 已有同样问题，但全屏尺寸可能改变 AppKit 的判定。
   - 需要：`RM-FOCUS-001` 扩展或真机观察。

6. **cursor / tracking 与 input shape 的交互**（`[U]`，中优先级）。
   - 形状外收不到 mouseMoved，但全局 pointer 路径仍在设 cursor（`interaction.rs:542-560`）。
   - 需要：真机确认 resize/open-hand cursor 在把手边缘正确切换。

7. **多显示器 / 不同 scale / 显示器拓扑变化**（`[U]`，中优先级）。
   - 坐标系是 points + display origin 平移；理论上正确，但需要 1x/2x 混合环境验证。
   - 需要：`RM-DISPLAY-005` 扩展。

8. **私有 API 的未来兼容性**（`[U]`，长期）。
   - 无法验证；只能能力探测 + fail closed + 诊断。

9. **`CGEventTap` 重定向的可行性**（`[U]`，低优先级，除非私有 API 被否决）。
   - 未做实验；不建议。

10. **event shape 是否影响绘制**（`[U]`，低优先级）。
    - API 名与 `SLSSetWindowShape`（绘制形状）分离，强烈暗示不影响绘制；未做截图像素验证。若担心，可在 prototype 里用 `screencapture` 验证，但需要 Screen Recording 权限。

---

## 13. 证据附录

### 13.1 本机原型与原始输出

原型目录：`/tmp/spool-overlay-probe/`（一次性，未提交）。所有程序都是命令行 AppKit 程序，创建临时窗口后立即 `orderOut`，不写 Spool 状态。

**没有做的事**：没有切换 Space、没有移动真实指针、没有 post 任何鼠标事件、没有点击任何 app。命中测试统一使用公开的 `+[NSWindow windowNumberAtPoint:belowWindowWithWindowNumber:]`——Apple 文档明确说它「uses the same rules as mouse-down hit-testing」，并且会跳过 transparent / `ignoresMouseEvents` 的窗口。因此它是「WindowServer 会把这次 mouse-down 派给哪个窗口」的公开代理，而不是我们自己发明的判据。真实的「点击进入 app 后发生什么」仍需真机验证（§12）。

**A. 符号存在性**

```text
$ ./probe
FOUND SLSMainConnectionID
FOUND SLSSetWindowShape / CGSSetWindowShape
FOUND SLSSetWindowEventShape / CGSSetWindowEventShape
FOUND SLSSetWindowEventMask / CGSSetWindowEventMask
FOUND SLSSetWindowTags / SLSClearWindowTags
FOUND SLSSetWindowOpacity / SLSSetWindowAlpha / SLSSetWindowLevel
FOUND CGSNewRegionWithRect / CGRegionCreateEmptyRegion / CGRegionCreateWithRect
FOUND SLSNewWindowWithOpaqueShapeAndContext / SLSWindowSetShadowProperties
FOUND SLSOrderWindow / SLSReleaseWindow
FOUND CGSSetWindowBackgroundBlurRadius / SLSSetWindowListAlpha
...
FOUND CGSSetMouseEventEnableFlags / SLSSetMouseEventEnableFlags
FOUND CGSNewRegionWithRectList
FOUND CGSNewEmptyRegion / CGSPointInRegion / CGSGetRegionBounds / CGSRegionIsEmpty
FOUND CGSUnionRegion / CGSUnionRegionWithRect
```

`dyld_info -exports SkyLight` 还列出 `CGSUnionRegion`、`CGSDiffRegion`、`CGSXorRegion`、`CGSOffsetRegion`、`CGSCopyRegion`、`CGSRegionEnumerator`、`SLSAddTrackingRegion`、`SLSAddDragRegionInWindow`、`SLSTransactionSetWindowDragRegion` 等。

**B. 输入形状语义（窗口局部、左上原点、points）**

```text
$ ./bitmap
wid=184881
window 184881 layer=3 owner=bitmap bounds={X=400,Y=156,W=400,H=400} onscreen=1
window 179858 layer=0 owner=Orca   bounds={X=0,Y=33,W=1470,H=923} onscreen=1

== shape 40x40 at (0,0), window 400x400 at (400,400)
y=380 ##..................
y=360 ....................
...
y=  0 ....................

== shape 200x200 at (0,0)
y=380 ##########..........
...
y=220 ##########..........
y=200 ....................
...
y=  0 ....................
```

→ 形状在窗口**顶部**、左对齐；y 向下。`179858` 是下面的大窗口（Orca），形状外命中它会得到 passthrough。

**C. 任意矩形并集**

```text
$ ./final   （只摘录 setEventShape 之后的 probe）
single 8x64    region=IN  window=HIT  OK
single 8x64    region=out window=pass OK
single 40x40   region=IN  window=HIT  OK
single 40x40   region=out window=pass OK
two 40x40      region=IN  window=HIT  OK
two 40x40      region=IN  window=HIT  OK
two 40x40      region=out window=pass OK
overlap 120    region=IN  window=HIT  OK
overlap 120    region=IN  window=HIT  OK
overlap 120    region=IN  window=HIT  OK
overlap 120    region=out window=pass OK
4 handles      region=IN  window=HIT  OK
4 handles      region=IN  window=HIT  OK
4 handles      region=IN  window=HIT  OK
4 handles      region=IN  window=HIT  OK
4 handles      region=out window=pass OK
```

**D. 持久性**

```text
$ ./persist
200x200, shape 100x100 top-left              (50,50)=HIT (300,150)=pass
after resize to 400x400 (shape not rescaled) (50,50)=HIT (300,150)=pass
after orderOut/orderFront                    (50,50)=HIT (300,150)=pass
```

**E. 成本**

```text
$ ./cost
apply(release-after-set)=0
after releasing region: (50,50)=HIT (150,150)=pass
n=1  build+set+release avg= 13.7 us
n=2  build+set+release avg= 13.1 us
n=4  build+set+release avg= 11.5 us
n=8  build+set+release avg= 15.3 us
n=16 build+set+release avg= 19.2 us
final (50,50)=HIT (150,150)=pass
```

**F. `hitTest` nil 不穿透**

```text
$ ./hitnil
hitTest->nil, ignoresMouseEvents=NO : window=184867 hit=184867 STILL_TARGETED
hitTest->nil, ignoresMouseEvents=YES: window=184867 hit=179858 passthrough
```

**G. 窗口 vs layer 创建成本**

```text
$ ./churn
NSWindow+view+tracking+pill: 2.174 ms each
CALayer alone:               0.0017 ms each (1261.6x cheaper)
```

**H. 非激活 NSPanel 也支持 input shape**

```text
$ ./panel
NSPanel wid=184869 nonactivating=1  left-shape(x<100): in(350,450)=HIT  out(450,450)=pass
```

### 13.2 仓库代码位置索引

| 事实 | 位置 |
| --- | --- |
| Focus Backdrop 视觉 spec（HudWindow、BelowNormal(1)、白 1pt） | `crates/spool-domain/src/presentation.rs:75-102` |
| Slot Drag Handle spec（Floating） | `crates/spool-domain/src/presentation.rs:104-133` |
| Slot Drag 源/目标 spec（Floating、3/2/4pt） | `crates/spool-domain/src/presentation.rs:135-193` |
| `InteractionPresentationSpec` | `crates/spool-domain/src/presentation.rs:195-228` |
| Focus Backdrop 几何（bubble = 容器矩形、圆角 = window + padding） | `crates/spool-domain/src/focus.rs:128-160` |
| `FocusBackdropPresenting` port | `crates/spool-domain/src/focus.rs:184-187` |
| `InteractionPresenting` port | `crates/spool-domain/src/overlay.rs:32-61` |
| Split Handle placement（每个 sibling 边界一个） | `crates/spool-domain/src/overlay.rs:90-199` |
| Split Handle drag 状态 | `crates/spool-domain/src/overlay.rs:210-291` |
| Slot Drag feedback（源 + 所有目标） | `crates/spool-domain/src/slot_drag.rs:71-87,156-178` |
| Focus Backdrop 每 Space 一个窗口 | `crates/spool-platform/src/focus_backdrop.rs:19,89-94,98-144` |
| Split Handle 每 handle 一个窗口 | `crates/spool-platform/src/system_interaction.rs:177,329-332,443-496` |
| Slot Drag Handle 每 Space 一个窗口 | `crates/spool-platform/src/system_interaction.rs:181,263-266,516-558` |
| Slot Drag Feedback 每次拖动创建/销毁 | `crates/spool-platform/src/system_interaction.rs:182,279-298,569-615` |
| 非激活 panel / 无阴影 / clear 背景 | `crates/spool-platform/src/system_interaction.rs:666-708` |
| `acceptsFirstMouse` / cursor tracking | `crates/spool-platform/src/system_interaction.rs:29-113,658-664` |
| Stand-In 每窗口一个 NSWindow | `crates/spool-platform/src/system_standin.rs:158-163,275-349` |
| SkyLight 私有符号加载 | `crates/spool-platform/src/skylight.rs:11-32,169-223` |
| 指针事件只观察、不消费/不重放 | `crates/spool-domain/src/pointer.rs:1-6` |
| 全局/本地 pointer monitor | `crates/spool-platform/src/system_event_sources.rs:94-153` |
| 现有 consuming tap 只订阅 KeyDown | `crates/spool-platform/src/hotkeys.rs:204-256`（mask 在 `:217`） |
| 可见 Space 的把手创建 + Known Space 退休 | `crates/spool-daemon/src/engine_host.rs:2787-2810` |
| 焦点底板 present / coverage 规则 | `crates/spool-daemon/src/engine_host.rs:3065-3132` |
| 暂停/Stage Manager 清理 overlay | `crates/spool-daemon/src/engine_host.rs:450-456,2830-2836` |
| Stage Manager 全局暂停 | `crates/spool-domain/src/engine.rs:177-194` |
| `visible_spaces` + owner display | `crates/spool-daemon/src/engine_host.rs:2285-2304` |
| presenter 组合根 | `crates/spool-daemon/src/lib.rs:180-208`（`SystemInteraction::new` 在 `:191`） |
| system probe 的 per-window 契约 | `crates/spool-platform/src/bin/spool_system_probe/interaction.rs:816-916` |
| 窗口属性诊断结构 | `crates/spool-platform/src/system_interaction.rs:116-137` |
| ADR-0028 常驻把手 + macOS 管显隐 | `docs/adr/0028-handle-windows-stay-resident-and-macos-owns-space-visibility.md` |
| ADR-0029 backdrop 状态指示器 | `docs/adr/0029-backdrop-is-a-state-indicator.md`（在 `wxxxcxx/backdrop-states` worktree） |
| backdrop-states spec | `/Users/W/.orca/workspaces/spool/backdrop-states/.scratch/backdrop-states/spec.md` |
| 私有 API 能力清单（含 SLSSetWindowShape） | `docs/reference/macos-window-management-api-capabilities.md:160` |
| 私有路径政策（探测/readback/降级） | `.scratch/private-windowserver-fast-path/spec.md` |
| 窗口 first-order 决定 Space 归属 | `.scratch/standin-space/spec.md:9` |
| guard：Apple token/unsafe 隔离 | `scripts/check-workspace:368-375` |
| guard：视觉 token 只能在 domain presentation | `scripts/check-workspace:383-392` |
| guard：新 public 模块需 allowlist | `scripts/check-workspace:120-131,377-381` |
| 测试账本 `overlayplacementtests-1` | `.scratch/rust-core-rewrite/test-ledger.toml:356-363` |

### 13.3 外部来源

- Apple `NSWindow.ignoresMouseEvents`：<https://developer.apple.com/documentation/appkit/nswindow/ignoresmouseevents> —「transparent to mouse events」。
- Apple `NSView.hitTest(_:)`：<https://developer.apple.com/documentation/appkit/nsview/hittest(_:)> —「used primarily by an NSWindow object to determine which view should receive a mouse-down event」。
- Apple `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)`：<https://developer.apple.com/documentation/appkit/nswindow/windownumber(at:belowwindowwithwindownumber:)> —「uses the same rules as mouse-down hit-testing… windows with transparency at the given point, and windows that ignore mouse events, will not be returned」。
- Apple `NSWindow.CollectionBehavior.transient`：<https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct/transient> —「floats in Spaces and hides in Mission Control」。
- Apple `NSWindow.CollectionBehavior.canJoinAllSpaces`：<https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct/canjoinallspaces> —「The window can appear in all spaces」。
- Apple `NSTrackingArea`：<https://developer.apple.com/documentation/appkit/nstrackingarea> —tracking area 是 view 的矩形区域，接收 mouse-tracking / cursor-update。
- Apple `CGEvent.tapCreate`：<https://developer.apple.com/documentation/coregraphics/cgevent/tapcreate(tap:place:options:eventsofinterest:callback:userinfo:)> —tap 可 passive 或 active filter；mask 中不允许的事件会被清掉。
- CGSInternal 反向头文件：<https://github.com/NUIKit/CGSInternal>（`CGSWindow.h`、`CGSRegion.h`）。
- SnappyBorders `CSkyLight.h`：<https://github.com/vas11111/SnappyBorders/blob/main/Sources/CSkyLight/include/CSkyLight.h>。
- agent-courier `CAWindowBridge.m`（空 event shape 做 click-through）：<https://github.com/Maravetech/agent-courier/blob/main/overlay/CAWindowBridge.m>。
- gardesk/ers `skylight.rs`（SLS event shape 注释）：<https://github.com/gardesk/ers/blob/main/src/skylight.rs>。
- yabai 私有 API 使用（`SLSSetWindowShape` 等）：<https://github.com/asmvik/yabai/blob/master/src/misc/extern.h>。
- macOS 27 符号 diff（`SystemBannerUI` 导入 `_CGSSetWindowEventShape`）：<https://github.com/blacktop/ipsw-diffs>。

---

## 14. 一句话总结

owner 的直觉是对的：**把所有 backdrop 和把手画到全屏窗口上确实更好**，但必须是「每 Space 两层」而不是「一个窗口」，并且上层必须依赖 `SLSSetWindowEventShape` 这个私有输入形状才能真正做到「把手可点、其余穿透」。建议先把上层（把手 + slot handle + 拖动反馈 + 最大化边框）合并，保留焦点底板现状；等 backdrop-states 落地时再把下层底板面合并。这样能以最小风险拿到窗口数、churn 与拖动首帧延迟的收益，同时为 ADR-0029 的「每面一个窗口」问题提前给出解。
