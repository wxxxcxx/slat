# 窗口垂直移出屏幕的真机限制与 parking 替代方案

日期：2026-10-25<br>
结论状态：**PASS（仅限 macOS 27.0.1（26A434）上的当前 AX geometry write path 与滚动语义）；正常 Spool frame commit 受限（BLOCKED，不是 layout failure）**

## 结论先行

1. **macOS 不允许普通窗口只留一个顶部 sliver。** 对本轮 200pt 高的标准窗口，`y=-157` 和额外压力测试 `y=-996` 都被 WindowServer 钳制到同一顶部位置：Spool observed `y=30`，原生 CG/WindowServer bounds `y=34`。实际负坐标最小值为 `0`，本轮没有观察到任何 `y<0` 的 realized frame。
2. **多个逻辑上完全滚出的顶部窗口会叠在同一位置。** offset 1000 时，Probe 10..6 的五项 logical desired y 全是 `-157`；五项 realized 都是 `(x=260, y=30, w=528, h=200)`，完整重叠。它们不是 5pt sliver，而是完整窗口仍可见。
3. **底部行为不同，但也不能完全离开屏幕。** offset 0 时 Probe 5..1 的 desired y 都是 `947`，WindowServer realized y 都是 `920`；按 usable frame 底边 `952` 计算只剩 `32pt`（AX frame；Spool 逻辑坐标可见 `36pt`），且五项完全重叠。
4. **这是 presentation/realization 限制，不是 layout failure。** 布局仍保留 `content_height=2000`、10 个 `effective height=200`、`scroll_offset_y` 和焦点连续性；失败的是把“完全在上方”表达为负 y 的 native effect。
5. **推荐：为完全越过 viewport 顶部或底部的 stack item 增加可确认的 presentation-only `VerticalParked { edge: Top | Bottom }` 状态，而不是只处理顶部。** 窗口级 order-out 目前没有可确认的公开 AX 路径；若要采用，必须先取得可观测确认。窗口级 minimize fallback 可作为另一条实现路径，但必须与窗口已有的 native minimized 状态分开记录和恢复。fullscreen 不属于该方案，按 ADR 0016 排除。不应继续把负 y 当作可实现的 sliver。

## 环境与方法

- main HEAD：`78bbeb3`；live daemon：PID `9940`，未重启，任务结束时仍为同一 PID。
- 实测环境：macOS 27.0.1 (26A434)。
- Display：id 1，bounds `1470x956`，usable frame `(x=4,y=38,w=1462,h=914)`；见 [display](evidence/stack-vertical-offscreen-clamping-2026-10-25/26-display-inspect-during-probe.json)。
- 临时 AppKit 应用：10 个标准、可缩放、带标题栏的 `NSWindow`，超过“至少 5 个”的要求。每窗 `contentMinSize=(400,100)`、`contentMaxSize=(600,700)`。源码保留在 [probe.m](evidence/stack-vertical-offscreen-clamping-2026-10-25/probe.m) 与 [Info.plist](evidence/stack-vertical-offscreen-clamping-2026-10-25/Info.plist)。
- 单列 stack 顺序为 Probe 10（顶）到 Probe 1（底）；每项 effective height `200`，所以 `content_height=2000`。选择 10 项而不是 5 项，是因为 5 项只能形成很小的 overflow，无法同时展示多个顶部 item 的完整 clamp/重叠行为。
- Option+wheel 使用真实 `CGEventCreateScrollWheelEvent`，源保留在 [option_scroll.m](evidence/stack-vertical-offscreen-clamping-2026-10-25/option_scroll.m)。显式 reveal 只记录了真实 `Option+R` key event 的发送与之后的状态快照，源保留在 [key_alt_r.m](evidence/stack-vertical-offscreen-clamping-2026-10-25/key_alt_r.m)；没有捕获 Spool 对命令的受理或执行 receipt。
- 坐标均为 `global_y_down`。Spool 的 window geometry 与 CGWindow/WindowServer 的 shadow-inset rectangle 相差 4pt：Spool observed `y=30` 对应原生 CG bounds `y=34`。本文矩阵使用 Spool observed/presented 坐标；需要原始 CG 时引用 SIP probe 输出。

本文的 OS/clamp 结论只覆盖 macOS 27.0.1（26A434）以及当时运行的当前 AX geometry write path，包括临时 AX harness 按该路径规则执行的写入。它不证明所有 native API、所有 Spool 路径或所有 macOS 版本具有相同行为。

### 重要测试限制：正常 Spool commit 被 native constraint seam 挡住

本轮新启动的 probe windows 被 Spool 识别为 `AXWindow/AXStandardWindow`，但 live daemon 对它们的 native size range 读回是 unknown/unusable。结果是：

- stack 的 `width_projection` 为 `{"blocked":"UnsupportedConstraint"}`；
- probe windows 的 `state.blockers.commit_suspended=true`；
- `window inspect` 的 `realization` 是 `null`，即没有进入 confirmed/blocked realization attempt；
- `window.desired/presented` 保留的是入列前的旧位置，不能冒充本轮 stack projection。

因此本轮分两层取证：

1. Spool 的 layout intent、content height、effective height、scroll offset、focus inheritance 观测，以及 Option+R 输入尝试后的状态快照均来自真实 CLI；但 Option+R 没有受理/执行 receipt，不能据此证明 explicit reveal 成功。
2. 为了测量“如果把这些 layout intent 写到 native frame，WindowServer 会怎样”，临时 AX harness 按当前 `projected_window_frame` 规则写入 padding-corrected projected frame；观察值仍来自 `spool window inspect` 和原生 CG。harness 源见 [ax_apply.m](evidence/stack-vertical-offscreen-clamping-2026-10-25/ax_apply.m)。

这**不能**被表述成 Spool 已端到端完成这些 frame writes。它证明的是 WindowServer 的几何边界，并明确暴露了正常 commit 的独立 blocker。以下数值矩阵把所有 `presented` 旧值、`realization=null` 原样保留。结构化汇总见 [summary](evidence/stack-vertical-offscreen-clamping-2026-10-25/90-summary-mounted-intent-vs-realized.json) 与 [TSV](evidence/stack-vertical-offscreen-clamping-2026-10-25/91-desired-observed-matrix.tsv)。

## 数值矩阵

| 阶段 | content_height | viewport（usable frame height） | scroll_offset_y | 每项 effective height |
| --- | ---: | ---: | ---: | --- |
| 顶部起点 | 2000 | 914 | 0 | 10 × 200 |
| wheel 向上滚出 | 2000 | 914 | 1000（实测饱和） | 10 × 200 |
| wheel 回滚稳定点 | 2000 | 914 | 86 | 10 × 200 |
| Option+R 尝试后（受理/执行 NOT PROVEN） | 2000 | 914 | 86 | 10 × 200 |

所有项的 logical projected width/height 都是 `528x200`，x 都是 `260`。`presented` 在所有阶段都没有被本轮布局提交更新，故它是同一组 stale 值 `150,200,250,300,350,400,450,500,550,600`（Probe 10..1）。`realization` 全部为 `null`。

### A. offset=0，回到顶部

Layout：[30-layout-zero-returned.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/30-layout-zero-returned.json)；window 原始 JSON：[32-zero-window-28669.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/32-zero-window-28669.json) 等连续文件。

| 顶→底 | window | logical desired y | Spool observed y | presented y（stale） | focus |
| --- | --- | ---: | ---: | ---: | --- |
| 1 | Probe 10 | 38 | 38 | 150 | yes |
| 2 | Probe 9 | 238 | 238 | 200 | no |
| 3 | Probe 8 | 438 | 438 | 250 | no |
| 4 | Probe 7 | 638 | 638 | 300 | no |
| 5 | Probe 6 | 838 | 838 | 350 | no |
| 6 | Probe 5 | 947 | **920** | 400 | no |
| 7 | Probe 4 | 947 | **920** | 450 | no |
| 8 | Probe 3 | 947 | **920** | 500 | no |
| 9 | Probe 2 | 947 | **920** | 550 | no |
| 10 | Probe 1 | 947 | **920** | 600 | no |

`947` 是当前 `projected_window_frame` 对完全位于底部之外的 item 使用的 `viewport.max.y - sliver_height = 952 - 5`。WindowServer 不保持这个“只剩 5pt”的几何，而是把窗口上沿钳制在 `920`，留下标题栏级可见区域；五项叠置。

### B. offset=1000（实测滚动饱和值），向上滚出

Layout：[20-layout-max-offset.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/20-layout-max-offset.json)；window 原始 JSON：[22-max-window-28669.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/22-max-window-28669.json) 等连续文件。

| 顶→底 | window | logical desired y | Spool observed y | presented y（stale） | focus |
| --- | --- | ---: | ---: | ---: | --- |
| 1 | Probe 10 | -157 | **30** | 150 | no |
| 2 | Probe 9 | -157 | **30** | 200 | no |
| 3 | Probe 8 | -157 | **30** | 250 | no |
| 4 | Probe 7 | -157 | **30** | 300 | no |
| 5 | Probe 6 | -157 | **30** | 350 | no |
| 6 | Probe 5 | 38 | 38 | 400 | **yes** |
| 7 | Probe 4 | 238 | 238 | 450 | no |
| 8 | Probe 3 | 438 | 438 | 500 | no |
| 9 | Probe 2 | 638 | 638 | 550 | no |
| 10 | Probe 1 | 838 | 838 | 600 | no |

`-157 = viewport.min.y(38) - effective height(200) + sliver(5)`。五项在 Spool logical space 中已经完全位于 viewport 上方，但 WindowServer 把所有项放在同一 `y=30`。原生 CG evidence 显示五项同为 `(x=264,y=34,w=520,h=192)`：[24-sip-private-windows-max.txt](evidence/stack-vertical-offscreen-clamping-2026-10-25/24-sip-private-windows-max.txt)。

额外压力测试直接把 Probe 10 的 AX position 设为 `y=-996`，读回仍是 `(264,34)`；Spool 读回 `y=30`：[23-top-negative-stress.txt](evidence/stack-vertical-offscreen-clamping-2026-10-25/23-top-negative-stress.txt) 与 [window](evidence/stack-vertical-offscreen-clamping-2026-10-25/23-top-negative-stress-window.json)。所以“最大负 y”不是一个小负数；普通窗口的 realized y 下限是顶部菜单栏下方的 `30`（Spool 坐标；CG `34`）。

`scroll_offset_y` 在真实 Option+wheel 下于 `1000` 饱和；继续发送多次 `-200`/`-1000` 事件没有改变。按 `content_height - usable_frame.height = 2000-914 = 1086` 会期望另一个上限，但本轮只报告实测 `1000`，不把 86pt 差值外推为通用规则。

### C. offset=86，显式 reveal 后

真实输入次序：offset 1000 → 向上 wheel → offset 86、focus Probe 6 → 发送 Option+R → offset 仍为 86、focus 仍为 Probe 6。没有捕获 Option+R 的受理或执行 receipt，因此这组快照不能证明 explicit reveal 被受理、执行或成功；Layout：[42-layout-after-explicit-reveal.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/42-layout-after-explicit-reveal.json)。

| 顶→底 | window | logical desired y | Spool observed y | presented y（stale） | focus |
| --- | --- | ---: | ---: | ---: | --- |
| 1 | Probe 10 | -48 | **30** | 150 | no |
| 2 | Probe 9 | 152 | 152 | 200 | no |
| 3 | Probe 8 | 352 | 352 | 250 | no |
| 4 | Probe 7 | 552 | 552 | 300 | no |
| 5 | Probe 6 | 752 | 752 | 350 | **yes** |
| 6 | Probe 5 | 947 | **920** | 400 | no |
| 7 | Probe 4 | 947 | **920** | 450 | no |
| 8 | Probe 3 | 947 | **920** | 500 | no |
| 9 | Probe 2 | 947 | **920** | 550 | no |
| 10 | Probe 1 | 947 | **920** | 600 | no |

Probe 6 的 `752..952` 完整落在 usable frame `38..952` 内，故若树在 Option+R 之前已满足 ADR 0022 的 “already fully visible -> neither axis moves” 前置条件，期望状态就是不移动。但本轮没有 receipt，不能把“没有变化”解释成受理后按该规则执行。顶部 Probe 10 虽然 logical `y=-48`，但 observed `y=30`；即使未来的 explicit reveal 被确认，logical reveal 仍不能单独消除视觉重叠。

## Focus inheritance、partial visibility 与 ADR 0022

- offset 0：focus = Probe 10（顶项）。
- 向下滚到 offset 1000：focus 自动从 Probe 10 继承到 Probe 5，即第一个仍在 logical viewport 中可见的项。五个更上方 item 已完全在 logical viewport 外：[40-session-wheel-reverse-max.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/40-session-wheel-reverse-max.json)。
- 向上滚回时，实测稳定到 offset 86，focus = Probe 6；这是“新焦点完整可见”的最小位置：[41-session-wheel-back-settled.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/41-session-wheel-back-settled.json)。
- Option+R：发送前后 offset 86、focus Probe 6 均不变；状态为 **NOT PROVEN**。没有命令受理/执行 receipt，无法区分“已受理且按 no-op 执行”“输入未送达”与“受理后未执行”。
- **partial visibility 本轮没有取得一个可独立重复的稳定样本。** 自动 reveal 在 focus 改变后把 Probe 6 放到完整可见位置，未留在部分可见点。因此这里不把旧轮结果冒充本轮观察：完整离屏后的 focus inheritance 已观察；explicit reveal 的受理/执行仍是 NOT PROVEN，partial visibility 也应由后续测试补一个可控、无自动 snap 的停留点。

在 ADR 0022 的**逻辑层**，offset 与 focus inheritance 自洽；explicit reveal 的受理/执行没有被本轮证据证明。问题在 presentation：WindowServer 不实现“完全在顶部的 item 只留 sliver”。Clamp 后的完整窗口仍实际可见，可能与 focused/visible item 重叠，因此“logical partial visibility”和“visual visibility”不再等价。clamped 窗口会参与命中测试是**未实测的设计风险**；本轮没有执行 click-through、z-order 或 hit-test 实验。

## 应与不应如何描述

- **应描述为：** 在本报告的 macOS 版本和当前 AX geometry write path 上，Spool 的 desired layout 是有效的；AX frame write/readback 被接受，但原生 resulting frame 被钳制到顶部边界，导致 native realization 与 layout intent 不同。
- **不应描述为：** stack 高度算错、viewport 算错、offset 失效、explicit reveal 已成功，或 explicit reveal 已失败。Option+R 的受理/执行没有 receipt，结论只能是 NOT PROVEN。
- **正常 commit 的 blocker 是另一件事：** 新 probe 的 native size range seam 返回 `UnsupportedConstraint`，使 Spool 没有发起这些 frame commits。该 blocker 与 WindowServer 的 y clamp 相互独立。

## 替代方案

### 方案 A（推荐）：可确认的垂直 parking，使用窗口级 native hide/minimize

将“logical frame 完全越过 viewport 顶部或底部”从几何位置改为 presentation-only 的 `VerticalParked { edge: Top | Bottom }` 状态：

- item 的 slot、height、weight、scroll offset 与 layout 内容高度不变；
- `Top` 只在 item 的 logical desired frame 完全位于 viewport 上方时进入，条件是 `frame.max_y <= viewport.min_y`；`Bottom` 只在它完全位于 viewport 下方时进入，条件是 `frame.min_y >= viewport.max_y`。现有仍保留 5pt sliver 的 projection 本身不满足这个“完全越过”条件；
- `VerticalParked` 是已确认 native presentation 后的状态，不是发送请求后的乐观标记；park/unpark attempt 必须保留 pending、confirmed 或 blocked 结果；
- 对标准窗口可探索窗口级 order-out，但目前没有可确认的公开 AX 路径，不能把它写成已可用方案；采用前必须先有可观测的确认机制；
- 若 order-out 路径不能安全确认，可采用窗口级 minimize fallback，但必须把“Spool 为垂直 parking 而最小化”与用户/App 原有的 native minimized 状态分开记录；unpark 只能恢复 Spool 自己产生的 parked 状态，不能把既有的 native minimized 窗口错误恢复；
- 不调用应用级 hide，不把一个 tap group 拆开；
- unpark 必须先有 native confirmation，再 focus/raise。
- fullscreen window 按 ADR 0016 是 window-level fact 且不属于任何 strip，因此明确排除在 vertical parking 之外，不执行 park/unpark/reveal 或 geometry write。

优点：真正保持 ADR 0022 的“内容可滚动、完全滚出的 item 不应继续占据可见表面”；不会产生五个完整窗口叠在 `y=30`。

代价：引入 native visibility transition，必须严格处理 identity、focus、Space、多显示器和多窗口 app。

设计约束：

- **native identity**：park/unpark 是同一 native window 的 presentation transition，不是销毁/重建；不能引入 AX-anchor/几何匹配 fallback（ADR 0013）。确认消失只能是 presentation，不等于 identity loss。
- **focus**：focused item 若要 park，必须按 ADR 0022 先转移到最近的 visible item；显式 focus 一个 parked item 时先 unpark、确认，再 focus/raise。不能让 focus 落到不可交互窗口。
- **Space**：parking 状态属于 Display/Space 的 presentation state，不改变 Space membership；隐藏 Space 的 layout edit 不因不可见而被迫 unpark。
- **多显示器**：每个 Display 用自己的 viewport 重算 `Top`/`Bottom` parked 集；跨 display 转移先清除旧 owner 的 parked 状态，确认新 owner 后再重建，不能双属。
- **多窗口 app / taps**：权限和 visible 状态按 native window 管理；tab group 是一个 stack item，整组原子 park/unpark，不能 hide 整个 application。
- **fullscreen**：按 ADR 0016 排除；fullscreen 不属于 strip，不能借用 vertical parking 改变其 Space 或 geometry。
- **minimize 状态**：parked-minimized 与 native minimized 必须是两个可区分的来源；用户显式恢复、App 自行最小化/恢复和 unpark 之间不能互相覆盖。
- **可观测性**：`vertical_parked.edge`、`park_attempt`、`unpark_confirmed` 应进入 inspection，而不是把 `on_screen=false`、原生 clamp 或 `minimized=true` 当成布局删除或 parking confirmation。

### 方案 B：接受顶部 deck，并把 clamp 正式建模

不再请求负 y；对完全在顶部的 items 统一投影到一个明确的 top anchor（本机为 `y=30`），用 x 方向交错、固定 titlebar sliver 或 Bar/overlay 指示表示“这些 item 已滚出”，同时保持 logical offset 和 item order。

优点：无新的 native hide/minimize 转换；native window identity 与非 minimize 生命周期最稳定；实现风险最低。

代价：必须修改 ADR 0022：顶部 item 不再真正“完全不可见”，而是形成 deck；点击/raise、z-order、辅助功能读取和无障碍导航都要避免用户点到被 deck 遮住的项。否则只是把 WindowServer 的意外重叠合理化。

### 方案 C（不推荐）：继续使用负 y

这是当前代码的隐含假设。本机已证明该假设不成立：负 y 会被改成 `30`，多项重叠，且无法用更大负值绕开。

## 推荐方案的影响与风险总结

推荐 A，但要求做成**presentation state + 可确认 native effect**，而不是在 scroll handler 里直接 minimize：

| 风险 | 要求 |
| --- | --- |
| Stale native reference / identity 混淆 | Park/unpark 只改变 presentation；不猜测新 window identity；沿用 ADR 0013 handover 规则 |
| Focus 落在不可见窗口 | 转移 focus 前后都以 confirmed visibility 为准；reveal 后先确认 unpark 再 focus |
| Space 切换导致误恢复/误隐藏 | 每个 Display/Space 独立保存 parked 集；不可见 Space 的编辑不触发 focus/switch |
| 多显示器换边 | 先撤销旧显示器的 vertical parking，再在新 viewport 重算 `Top`/`Bottom` |
| App 多窗口 / native tabs | 按 window 或整个 stack item 原子处理；禁止应用级 hide |
| order-out 无公开 AX 路径 | 不能假定请求成功；先原型验证可观测 confirmation，否则不得标记 `VerticalParked` |
| minimize fallback 混淆既有状态 | 单独记录 parked-minimized 来源；保留并尊重用户/App 原有 native minimized 状态 |
| fullscreen | 按 ADR 0016 排除，不参与 strip parking |
| 命中测试未实测 | click-through、z-order、raise 与 Accessibility 导航都只是设计风险，需后续真机验证 |
| 动画与频繁滚动 | hysteresis + gesture settle 后批量 park/unpark，避免每个 wheel tick 都过渡 |
| 失败/拒绝 | 保持 desired layout，并报告 unpark/focus blocked；不能把 failure 回写为 layout 删除 |

## PASS / FAIL

| 检查 | 结果 |
| --- | --- |
| 临时 AppKit 标准窗口、min/max、单列 stack、content > viewport | **PASS**：10 个 standard AX windows，content 2000 vs usable height 914 |
| 真实 Option+wheel 改变 column offset | **PASS**：0 → 1000；回滚到 86；后续稳定 |
| 顶部 item 完全离开屏幕 | **FAIL（OS 限制已证实）**：desired -157，observed 30，完整 200pt 可见 |
| 多个顶部 item 是否同 y 重叠 | **PASS（负面行为已证实）**：五项同为 `(260,30,528,200)`；CG 同 `(264,34,520,192)` |
| 底部 item 差异 | **PASS**：desired 947 → observed 920；五项重叠，留下约 32pt CG / 36pt Spool 逻辑高度 |
| logical focus inheritance | **PASS**：Probe 10 → Probe 5 at max；回滚后 Probe 6 |
| Option+R command acceptance/execution | **NOT PROVEN**：没有受理/执行 receipt；offset 86 和 Probe 6 不变不能证明 explicit reveal 成功 |
| partial visibility 单独复核 | **NOT OBSERVED**：本轮 auto reveal 未留下稳定 partial 点，不声称通过 |
| clamped window 的命中测试 / click-through / z-order | **NOT TESTED（设计风险）**：本轮没有做交互命中实验 |
| order-out 的公开 AX 路径 | **NOT PROVEN（设计风险）**：未找到或验证可确认的公开路径 |
| minimize fallback 与既有 native minimized 的区分 | **NOT TESTED（设计约束）**：必须作为独立来源状态设计 |
| 正常 Spool end-to-end frame realization | **BLOCKED / FAIL（测试环境）**：`UnsupportedConstraint`；`commit_suspended=true`，`realization=null` |
| 用户 layout / focus / Space 恢复 | **PASS**：语义 diff 全相等，focus 回 Orca，Space 1 |
| 临时进程与 app 清理 | **PASS**：无 probe 进程与临时目录残留 |

## 清理与恢复证明

- Probe 于 `2026-10-25T09:45:07+08:00` 终止，无进程残留：[60-probe-termination.txt](evidence/stack-vertical-offscreen-clamping-2026-10-25/60-probe-termination.txt)。
- 最终只有原来的 Orca/Telegram/Chrome 三个窗口；Space 仅 id 1（visible）与 id 400（hidden）；见 [spaces](evidence/stack-vertical-offscreen-clamping-2026-10-25/62-spaces-restored.json)、[windows](evidence/stack-vertical-offscreen-clamping-2026-10-25/65-windows-restored.json)。
- 最终 layout 恢复为三列 single：Telegram `945`、Chrome inherit→`965`、Orca `1097`，各 `height_content_height=914`：[64-layout-restored.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/64-layout-restored.json)。
- 与测试前基线逐项语义比较：`layout_equal=true`、`window_summaries_equal=true`、三窗 geometry+layout 全相等，active window 为 Orca 27273：[70-restoration-semantic-diff.json](evidence/stack-vertical-offscreen-clamping-2026-10-25/70-restoration-semantic-diff.json)。
- 临时 app/helper 目录与二进制已删除：[71-temporary-artifact-cleanup.txt](evidence/stack-vertical-offscreen-clamping-2026-10-25/71-temporary-artifact-cleanup.txt)。
- live daemon 未重启，仍为 PID 9940：[68-daemon-restored.txt](evidence/stack-vertical-offscreen-clamping-2026-10-25/68-daemon-restored.txt)。
- 本次交付仅包含本报告、对应 evidence README/summary 和 reviews index；未修改 `src`，未改 launchd，未重跑 live probe、移动窗口或重启 daemon。

## 剩余限制

- 本轮只有一块物理 Display；多显示器和负 origin 的 vertical parking 交互是设计分析，不是真机验证。
- 正常 Spool 写帧路径被新 probe 的 `UnsupportedConstraint` 挡住；结论仍足以证伪负 y sliver，但不能声称该路径已完成 confirmed realization。
- 实测 offset 饱和值 `1000` 小于简单公式给出的 `1086`，本轮没有足够证据归因；不把该差值当作产品规律。
- partial visibility 需要一个不受自动 reveal 拉回的稳定停留点，尚未独立复测。
- Option+R 的受理/执行 receipt 缺失，explicit reveal 状态只能记为 NOT PROVEN。
- 没有可确认的公开 AX order-out 路径；minimize fallback、动画、Dock 行为、多窗口 app 原子性以及 parked 与既有 native minimized 的区分仍需原型验证。
- clamped window 参与命中测试、click-through、z-order 和 Accessibility 导航只是设计风险，本轮未实测。
- 本报告只对 macOS 27.0.1（26A434）上的当前 AX geometry write path 作出实测结论；不将其外推到所有 native API 或所有系统版本。
