# Native Tabs: 一个标签组作为一个布局窗口

> **Historical record — superseded policy (2026-09-20).**
> [ADR 0013](../adr/0013-space-handover-only-native-identity.md) now requires
> Space handover as the only cross-surface identity evidence. Anchor identity
> and geometric/publication replacement are removed, not retained as fallback.
> Implementation/acceptance claims below describe earlier versions; consult the
> current architecture and subsequent verification rather than treating them
> as current guarantees.


调研日期：2026-09-11。本地代码基线：`9cbf7882ba0664ff6a6ec75186611f65cfcd5bf0` 加本轮开始前已有的未提交改动。Apple 部分来自官方文档与本机 macOS 26.4 SDK。下方“结论”至“验证与后续验收”保留初始调研记录，其 detector/config 描述属于修改前状态；最新实现和实机证据以本节为准。尚未部署或重启 daemon。

## 实施与实机观测更新

实现边界：布局只接收普通窗口，不再构造原生 tab 组；移除
`detect_tabbed_windows` 和 `disable_native_tabs`。旧 `Column::Tabs` /
`StackItem::Tabs` 数据及操作暂留兼容。平台层保留唯一的直接 `AXTabGroup`
对象，通过其 `AXWindow` owner 解析当前控制目标，不读取 tab 内容、顺序或
选择状态。完整应用清单确认后，原 ECS entity 更换控制目标而不增加布局列。
没有已保留 chrome 时，只有唯一新旧 publication 转换、同物理矩形、同用户
Space、旧 ID 仍属原进程且不再呈现的联合证据才允许启动阶段身份接续。
多个候选、不完整清单、关闭的旧 ID 和单纯屏外状态不能触发这种接续。

只读探针：`examples/native_window_probe/main.m`。编译和执行：

```sh
xcrun clang -fobjc-arc -Wall -Wextra -framework Cocoa -framework ApplicationServices examples/native_window_probe/main.m -o target/native-window-probe
target/native-window-probe com.apple.finder
target/native-window-probe pid:820
target/native-window-probe com.apple.finder 20
```

最后一个参数保留 AX chrome 句柄一段时间，结束后读取其 owner；用于用户手动
切换 tab 的对照。2026-09-18 复核另用
`examples/native_window_probe/ax_element_tree.m`（元素树与 `CFHash`，含跨越
变更的 `hold`、时间线 `watch` 模式）、`examples/native_window_probe/ax_window_facts.m`
（`AXWindows` 事实与 CG 表面）与 `examples/native_window_probe/ax_press.m`
（唯一会执行动作的探针：菜单、全屏、关 tab/窗口），见下文各小节。仅采集窗口/控件身份、角色、
几何和 WindowServer 元数据，不读取终端内容，不输入命令。PID 和以下 ID
只适用于本次观测。

| 实机场景 | 观测结果 |
| --- | --- |
| Finder 原有4个 tab | 只公开1个标准 AXWindow，当前 ID5944；后台 CG 身份仍存在。 |
| Finder 临时 a/b/c 窗口切换 | 当前 root6281、6300、6313 随选择变化；共享 AXTabGroup hash1701802403 不变。 |
| Finder 拆出 c | c6313 成为独立无标签栏窗口；a/b 的共享 chrome 保留在原窗口，公开窗口数增加1。 |
| Finder 保留 chrome 后 b→a | 同一个保留对象的 AXWindow owner 从6300变成6281，证明无需重读后台 root 的 children。 |
| Ghostty PID820，用户切到第二个 tab | 公开 root 从2309变成5066，共享 chrome hash1668246403 不变；仍只有1个 AXWindow、3个 tab。 |
| Ghostty PID22449 | 同时存在另一个 Ghostty 实例；root6267、chrome1668267680、3个 tab，切换期间未变化。 |

hash 仅用于诊断显示；生产代码保留 AX 对象本身，不以 hash 当持久身份。
Ghostty 界面自动操作受 Computer Use 的终端应用限制；切换由用户完成，
探针只读观察。此前“Ghostty 未运行”的结论错误，原因是仅凭单实例查找推断。

新增 `src/tests/independent_windows.rs` 覆盖启动后台对象过滤、同实体身份
接续、无创建事件切换、拆出新窗口、独立同尺寸窗口、关闭/不完整/多候选保护、
合并不重复控制目标，以及后台身份无位置写入。实机验证的是平台观测关系，
不是新 daemon 的端到端验收；部署后仍需验证新增/关闭/拆合、Bar、一列稳定性
及跨显示器/Space 行为。Ghostty 拆合尚未实机验证。

最终代码验证：`cargo test --locked --workspace --quiet -- --test-threads=1`
通过，主程序936 passed、2 ignored，其余工作区 crate 分别20、6、91 passed；
`cargo clippy --locked --all-targets -- -D warnings`、`cargo fmt -- --check`
和 `git diff --check` 通过。IPC 测试经独立授权在沙盒外执行。
临时 Finder a/b/c 窗口已关闭，原有 Finder 窗口和 Ghostty 会话未关闭。

### 保留对象的边界：切 tab、增 tab 与宿主表面（2026-09-18 复核）

2026-09-18 22:11–22:28 复测。样本：Finder pid 836，一个窗口；用户手动切换选中
tab、新增第三个 tab，探针全程只读。复现命令：

```sh
clang -fobjc-arc -Wall -Wextra -framework Cocoa -framework ApplicationServices \
  -o /tmp/ax_element_tree examples/native_window_probe/ax_element_tree.m
/tmp/ax_element_tree pid:836 0 anchor    # 与 WindowApi::represented_window_id 同一条解析
/tmp/ax_element_tree pid:836 3 window    # 首个 AXWindows 条目的子树
/tmp/ax_element_tree pid:836 1 windows   # AXWindows 逐条（含 wid=0 的桌面）
/tmp/ax_element_tree pid:836 240 hold    # 持有锚点，等公开窗口变化后再问它指向谁
/tmp/ax_element_tree com.apple.finder 900 watch  # 每次结构变化打一行，边操作边观察
clang -fobjc-arc -framework Cocoa -framework ApplicationServices \
  -o /tmp/ax_window_facts examples/native_window_probe/ax_window_facts.m
/tmp/ax_window_facts 836
```

| 时刻 | 用户操作 | 公开 wid | AXWindow hash | AXTabGroup hash | tab 数 |
| --- | --- | --- | --- | --- | --- |
| 22:11 | 选中 Downloads | 62259 | 1903127939 | 1903128067 | 2 |
| 22:12 | 切回 Movies | 62245 | 1903127763 | 1903128067 | 2 |
| 22:14 | 新增 tab “W” | 64090 | 1903129011 | 1903128067 | 3 |
| 22:22 | 切回 Movies | 62245 | 1903127763 | 1903128067 | 3 |
| 22:24 | 切到 “W” | 64115 | 1903129555 | 1903128067 | 3 |
| 22:27 | 切到 Downloads | 62259 | 1903127939 | 1903128067 | 3 |

**保留对象是 `AXTabGroup`，不是被公开的 `AXWindow` 元素。** 六次读数里
`AXTabGroup` 的 `CFHash` 恒为 1903128067，而被公开的 `AXWindow` 元素随选中表面
更换（62245 ↔ 62259 ↔ 64090 ↔ 64115），其 hash 与 wid 一一对应且可复现
（62259 两次都是 1903127939）。所以上一节“保留 chrome、解析当前控制目标”的做法
在**新增 tab** 这一更剧烈的变化下同样成立。

**跨变更的持句柄验证（同日 22:26:40–22:27:10）。** `hold` 模式在公开窗口为
`64115` 时取得 `AXTabGroup` 句柄并保留，30.4 秒后检测到公开窗口变为 `62259`，
随即用**同一个句柄**读 `AXWindow` 属性：

```
published window changed after 30400ms: 64115 -> 62259
retained anchor after:   hash=1903128067 role=AXTabGroup owner via AXWindow: err=0 wid=62259 MATCHES new published window
```

变更前取得的句柄在变更后仍解析到新的公开窗口——这是保留锚点设计的直接证据。
若句柄跨表面即失效，`represented_window_id` 就必须每次重新枚举窗口 children；
本次实测排除了这一必要。

保留/重建矩阵（22:12 → 22:14，两次读数之间只发生了一次新增 tab）：

| 元素 | 22:12（Movies, wid 62245） | 22:14（W, wid 64090） | 是否保留 |
| --- | --- | --- | --- |
| `AXTabGroup` | 1903128067 | 1903128067 | ✅ |
| `AXTab` “Movies” / “Downloads” | 1903127987 / 1903127971 | 1903127987 / 1903127971 | ✅（宽度收窄，`AXValue` 由 1/0 变 0/1） |
| `AXWindow` 元素本身 | 1903127763 | 1903129011 | ❌ |
| `AXToolbar`、三个红绿灯、侧栏与内容区子树 | 1903127843 / 1903127795 / 1903127811 / 1903127859 / 1903128531 | 1903129107 / 1903129059 / 1903129075 / 1903129123 / 1903129139 | ❌ |
| tab 内的 “Close tab” 与 “new tab” 按钮 | 1903128931 / 1903128947 / 1903128963 | 1903129491 / 1903129507 / 1903129523 / 1903129475 | ❌（每次都重建） |

因此“保留 chrome”的准确范围是 **tab group 本身及其 tab 元素**：其余窗口 chrome
（标题栏按钮、工具栏、内容区）都是按表面存在的元素，公开表面一换就重建，不存在
“整个 chrome 都保留”的更强结论。

要点：

- **切 tab 与增 tab 是两种不同的原生变化。** 切 tab 只在既有表面之间翻转发布对象
  （62245 ↔ 62259），表面集合不变；增 tab 新建表面（64090、64115），旧表面继续
  存活一段时间。
- **同一时刻可以有多个几何完全相同的表面。** 22:26:40 的清单里 `64090`(@992,38)
  与 `62245`(@992,38) 逐位相同（layer 0、alpha 1.00），只差 `onscreen`；22:28 的
  清单里这一对换成 `64115` 与 `62245`。候选数随 tab 数增长，仅凭几何或呈现无法
  唯一确定控制目标，只有保留的 `AXTabGroup` 能唯一定位——这是
  [窗口准入规则集](window-admission-rule-set-2026-09-18.md)与 `WINDOW_POLICY.md`
  里“多个直接 `AXTabGroup` 即歧义、拒绝提交”这一保护不应放宽的现场依据。
- **表面会被回收，但时点不明。** 22:26:40 同时存在 4 个窗口尺寸表面
  （64115 / 64090 / 62259 / 62245），22:28 只剩 3 个（64090 消失）。本次只采样，
  不能判定回收由哪个操作触发。**（2026-09-18 第二轮补测：触发条件是关闭 tab，
  见下文）**
- **`onscreen` 是窗口服务器的放置标志，不是几何可见性。** 本次 `onscreen=yes`
  的 64115 位于 `x=1915`（1920 宽的屏上大半在屏外），而完全落在屏内的 `62259`
  是 `no`。
- **窗口子树里会间歇出现另一进程的宿主视图。** 全屏按钮下嵌套的 `AXGroup`，其
  窗口号属于 `ThemeWidgetControlViewService.xpc`，本次先后观测到 64000 / 64021 /
  64100，每次都是新号，随后自行消失。它既不能当作“附属元素”判据的证据，也不能
  被缓存或匹配；判据修正见
  [窗口准入规则集 §2.2](window-admission-rule-set-2026-09-18.md)。

### 变化触发条件：watch 时间线（2026-09-18 第二轮）

第二轮换用 `ax_element_tree ... watch`：每 0.5 秒采样一次，只在结构发生变化时打印
一行（公开表面、当前锚点及其解析、tab 数与选中项、会话开始时取得的 HELD 锚点、
该进程的全部 CG 表面）。用户按脚本操作，不再对时。样本：Finder pid 836（3 tab，
一个窗口）与 Ghostty pid 820（4 tab）。复现命令见上文的 `/tmp/ax_element_tree
com.apple.finder 900 watch`。

已验证：

| 问题 | 观测 | 结论 |
| --- | --- | --- |
| 表面何时被回收 | 关掉一个 tab 后（T+79.3），当时的公开表面 `62259` 从 CG 列表消失，此前 parked 的 `64115`（@8）被提升为公开表面（@542\*） | **关闭 tab 会回收被取消发布的那个表面**，并让一个已有的 parked 表面接替 |
| tab 数降到 1 时锚点如何 | T+90.2：`HELD h=1903128067 err=-25202`（invalid element），同一行 `anchor (none)`，而窗口本身仍公开（`64115`） | **锚点在剩最后一个 tab 前就消失**：Finder 在只剩 1 个 tab 时收起 tab bar，`AXTabGroup` 元素被销毁。此时窗口自己就是控制目标——即准入表第三行那条路径首次得到现场证据 |
| 全屏 / 跨 Space 往返 | T+152.9：锚点 hash 由 `1903130051` 变为 `1919903683`（窗口 wid、tab 数与选中项不变）；T+235.1 又变为 `1919903795` | **锚点自身会被替换**：保留的是“当前 chrome 对象”，不是永恒句柄。实体连续性不能建在“锚点不变”上，只能建在“锚点解析出的目标属于同一实体”上 |
| 第二应用是否同样成立 | Ghostty T+320.5：会话开始前取得、已持有 320 秒的锚点 `1668246403` 在真实切 tab 后解析到新表面 `42463`（旧 `5066` park 到 @312） | `hold` 机制不限于 Finder |
| 拖动时的 AX 读取 | 两个进程的日志都出现 `AXWindows empty` 的瞬时行（拖动中），随后恢复 | **空 / 失败的 `AXWindows` 不能当缺失**，与既有 fail-open 分界一致 |
| `AXWindows` 的顺序 | 多次出现 layer 103 的小面板（`5508`）与桌面 `AXScrollArea`（wid=0）成为**第一个**条目 | **不能假定 `AXWindows[0]` 是主窗口**；探针因此改为优先选 role=`AXWindow` 的条目，Spool 侧同样只能按 role / 窗口号筛 |

仍未验证（本轮没有取得证据，不得写成契约）：

- **应用重启**：本步由用户手动执行时未做，改由探针程序化驱动补测（见下一小节）。
- **多个直接 `AXTabGroup`**：整轮 `groups=1`，没有采到真歧义样本；`Merge All Windows`
  也试过了（见下），该分支目前只有 `direct_presentation_anchor` 的单元测试覆盖。
- **同一个 tab 换上全新表面**（上一轮的 W：64090 → 64115）：本轮只观测到“关闭 tab
  时公开表面切换到另一个 parked 表面”，未观测到“同一个 tab 换新表面”，触发条件仍不明。
- **进入不可见 Space**：第三轮未做，由第四轮补测（见下）。

### 程序化驱动：重启、全屏与合并（2026-09-18 第三轮）

前两轮靠人按顺序操作，留下三个“触发归因不清”或“拿不到样本”的问题。这一轮改用
`examples/native_window_probe/ax_press.m`（同目录里唯一会执行动作的探针，子命令
`menu-items` / `menu` / `fullscreen` / `set-fullscreen` / `close-tab` / `close-window`）
自己触发变更，`watch` 只读观察。Finder 的新 pid 是 87963。

**应用重启（`killall Finder`，重启前持有的锚点 `h=1919903795`）：**

```
T+ 12.5s pid=836  | AXWindows unreadable | HELD h=1919903795 role=? err=-25204 | surfaces (empty)
T+ 13.1s pid=836  | application restarted, re-resolved | HELD err=-25204 | surfaces 65452@0 65453@0
T+ 14.5s pid=87963 | published wid=65453 h=1668332970 | groups=1 anchor h=1668333050
                   | tabs=3 sel=0 | HELD h=1919903795 role=? err=-25204 | surfaces 65452@0* 65453@29* …
```

- **跨进程一切原生身份全部更新**：pid（836 → 87963）、wid、`CFHash`、锚点、全部 CG
  表面号。Finder 只是按自己的恢复逻辑把同一扇窗（同位置、同 3 个 tab）重建出来。
- **旧锚点跨重启不可用，错误是 `-25204`（`kAXErrorCannotComplete`）**；而进程内被
  销毁（tab 数降到 1）时是 `-25202`（`kAXErrorInvalidUIElement`）。两者语义不同，
  不应合并成“锚点失效”一种判断。
- 实体延续因此只能靠启动接续路径（旧 ID 退出 + 同几何 + 同 Space + 进程存活证据），
  不能靠锚点继承。

**全屏（`ax_press ... fullscreen` 按绿灯）：**

- 进入全屏后 `published wid` 变为新表面（65459 → 65466），**`groups=0`、`anchor (none)`**：
  全屏窗口没有直接 `AXTabGroup`，此时窗口自己就是控制目标。
- 过渡期间 Finder 的 `AXWindows` 只剩桌面 `AXScrollArea`(wid=0)，三个真实窗口在 AX
  侧**完全不可见**（daemon 视角：一个 `ax_only` 加一串只有 CG 引用的 `unresolved` 表面）。
  **“AX 侧没有 `AXWindow`”不能当“窗口不存在”**，与既有的 fail-open 分界一致，也再次
  说明零窗口号的桌面元素必须排除。

**合并与拆分：**

- `Window > Merge All Windows` 把 3 个窗口合并成 1 个窗口 4 个 tab，**`groups` 仍是 1**
  ——没有构造出“一个窗口带两个直接 `AXTabGroup`”的真歧义样本。合并过程中 tab 元素被
  重建（hash 全换），tab group 对象保留。
- `Window > Move Tab to New Window` 把选中的 tab 拆成独立窗口，剩余窗口保留原 wid 与
  共享 chrome，与本文开头那行“Finder 拆出 c”的观测一致。

**由探针驱动时需要知道的边界：** `AXUIElementPerformAction` 对非 key 窗口的按钮会
返回成功但不产生效果（实测 `close-tab` 报 `err=0` 而 tab 数不变），菜单项则有效。
需要窗口级动作时先让窗口成为 key（或改用菜单项），否则会得到“成功但无效”的假证据。

### 不可见 Space 下的锚点与表面（2026-09-18 第四轮）

用户一次 Space 切换（`Ctrl+→` 进入不可见 Space，停约 20 秒，`Ctrl+←` 返回），两个
`watch` 同时观察：Finder（pid 87963，持有切换前取得的活锚点 `h=1668333690`）与
Chrome（pid 91292，其窗口全部位于不可见 Space）。

| 时刻 | Finder 的读数 |
| --- | --- |
| T+ 0.1s | `published wid=65453`、锚点 `1668333690 → 65453`、`tabs=3`、`65453@542*` |
| T+31.6s | 表面开始滑动（`65452@-658*`、`65453@-116*`）——切换动画 |
| **T+32.1s** | **`published wid=0`（只剩桌面元素）、`groups=0`、`anchor (none)`**；`HELD h=1668333690 role=AXTabGroup wid=65453`；`65453` 仍在 surfaces 列表里，但**不带 `*`** |
| T+54.3s | 同上（表面回滑） |
| T+54.8s | 恢复 `published wid=65453`、锚点解析、`tabs=3` |

- **窗口进入不可见 Space 后，它从该应用的 `AXWindows` 里消失**，只剩零窗口号的桌面
  `AXScrollArea`（因此“清单非空”同样不能当“窗口在”）。
- **保留的锚点在整个不可见期间仍然解析到同一个 wid**：控制目标解析不依赖 Space 可见性，
  `represented_window_id` 在窗口不可见时照样工作。ADR 0006 想要的“不可见 Space 也能接受
  desired-layout 编辑”在解析这一环已经成立。
- **CG 表面在不可见期间继续存在**，只是 `onscreen` 标志为 false。“表面存在”与“被呈现”
  是两件事，与本文前面几轮的结论一致。

Chrome 的读数指向同一个方向，但不干净：它全部窗口位于不可见 Space 时 `AXWindows` 计数
为 0（连桌面元素都没有），用户访问并返回后它公开了一个**新 id** 的窗口（65752）。期间
macOS 26 的窗口集重排同时发生，两次读数不能直接对比，因此只记为方向性证据。

**本轮暴露的新开放问题：窗口集（window sets）。** 这次访问后 Space 列表从 3 个变成 4 个
（新增 680）。macOS 26 的窗口集（Window 菜单里的 `Full Screen Tile` /
`Remove Window from Set` / `Arrange in Front`）会创建与回收 Space 与窗口 id，而且全屏集
里的窗口不出现在应用的 `AXWindows` 里（第三轮按绿灯进入全屏后也是这个现象）。窗口集 ↔
Space ↔ AX 公开这三者的关系尚未研究；在它清楚之前，**“AX 清单为空”不能当作窗口不存在
的证据**。

## 结论

### 后续 Finder 闪缩回归（2026-09-11）

18:05:11的新录屏和用户复测进一步排除了tab作为必要条件：两个普通
Finder窗口互相切换也有激活状态闪动。此前只保留native身份切换缓存的
修正不足以解决这一通用问题。自动tiled stacking原先每次确认焦点改变
都对整条strip执行AXRaise，包括不重叠、无需重排的前一个Finder窗口。

本轮将自动请求限定为显示器范围内确实相交的观测矩形，保持原有远到近
顺序；仅在确实抬升背景重叠窗口时最后抬升焦点窗口。互不重叠时不执行
AXRaise。显式抬升整层仍保留完整顺序。已知几何动作未完成时推迟自动
修正；滚动前后观测到不同的真实遮挡关系仍可分别修正，不保证全程只有
一次请求。新增无tab双窗口连续往返的零raise回归，并保留边缘遮挡、
Mission Control、其他Space与显式抬升覆盖。尚未用最终构建实机复测，
重叠窗口必须调用AXRaise时是否仍有应用级激活副作用属于剩余风险。

随后用户提供17:58:23的2.68秒录屏：两个独立Finder窗口中，一个带tab，
另一个不带tab；外框基本稳定，切换tab时标题栏和红绿灯激活状态短暂变化。
这与持续尺寸抖动是不同的可见现象。回归测试确认，native root更换期间的
短暂Untracked焦点会清空tiled stacking缓存，重新确认同一布局entity后
仍raise整个strip，其中包括另一个独立Finder窗口。`raise_without_focus`
底层实际调用AXRaise，不能仅凭方法名假定应用不会改变主窗口状态。

修正仅在未识别焦点的PID及window ID与原布局窗口保留的native owner相符
时保留层级请求缓存；不提前宣称焦点已确认，也不对其他独立窗口的切换
应用这个例外。连续四次tab身份往返的回归断言同一entity及零raise请求。
这是代码反馈路径的验证，红绿灯的修复后实机表现仍待重启最终构建复测。

**2026-09-11 晚补充：**上段的“应用级激活副作用”已由实测确认，且直接
排序路线被排除。对后台应用窗口执行 `AXRaise` 时前台应用不变，但目标
应用自身的 `AXFocusedWindow` 与 `AXMainWindow` 会被改写；`SLSOrderWindow`
在普通进程里对第三方窗口返回 `1000`、对自有窗口的 `above/below` 是返回
`0` 的静默 no-op，只有 Dock scripting addition（需部分关闭 SIP）才可用。
完整证据与结论见 [sls-order-window-research.md](sls-order-window-research.md)。

据此，`window_order_in_session` 不再只是查询接口：`TiledStacking::raise_strip`
在自动修正前读取已呈现窗口的 `WindowServer` 前后顺序，顺序与计划一致时
整轮跳过 `AXRaise`（顺序不可用或不完整时回退到抬升），显式整层抬升不受
影响。原来的 `window_order_in_session` 只有 trait、mock 与回归测试，没有
消费者，回归因此是红的；消费者补齐后该回归通过。

**实机复测（2026-09-11 22:40，macOS 26.6.2）：**重启到含该检查的构建后，
在两个 Finder 窗口之间往返切换 15 次，日志中每次只出现
`tiled_stacking_already_correct`，`tiled_stacking_requested_bottom_to_top`
与 `tiled_stacking_completed`（含 `raise_us`）均为 0 次；用户确认红绿灯
闪烁与 border 卡顿消失。对照此前同一操作的诊断日志（一次整层 raise
`raise_us=35600`，紧接着 20.3ms 焦点查询），可见闪烁来自那次多余的
`AXRaise`，而不是 tab 身份本身。

仍有一个独立于排序的残留观测：首次切到 Finder 时出现一次冷启动 AX 查询
`focused_window_query pid=836 query_us=55940`，同一查询随后只要 46µs。它
位于焦点解析路径，本次未造成可见闪烁；若它与 border 动画重叠仍可能产生
一次卡顿，属单独的性能问题，未在本次改动范围内。

用户运行新版后，Finder 仍重复占列并在后台闪缩。只读 AX 快照只有一个
标准窗口，daemon 查询却同时包含5944和5465。Finder 的 AXWindows 还返回
无 WindowServer ID 的桌面 AXScrollArea；此前该元素使整个 inventory
长期 `complete=false`，阻止身份接续和后台对象退出布局。这是先前 mock
未覆盖的真实输入形状，现通过 role 分类排除明确的非窗口，真正的窗口 ID
或 role 读取错误仍使清单不完整。

使用 `spool subscribe --raw --json` 采集约7.744秒得到347条事件：

- 5944和5465各23条 `window_destroyed`，来源均为 SpaceNotification；
  WindowServer 探针仍能看到这些对象，不能当作实际关闭。
- Finder 46条 AccessibilityUiElement 焦点复核及46条应用局部焦点解析。
- ChatGPT 47条 StateSync 焦点解析，公开焦点在43与空值间重复变化。
- Chrome 23条 AccessibilityWindow 复核与23条应用 reconciliation。

原始带采集时间的 JSONL 位于本机临时路径
`/private/tmp/spool-finder-flicker-20260911.jsonl`。这些是订阅诊断事件，
不是几何写入日志。PID29569的stdout/stderr指向 `/dev/ttys001`，未保存
当前运行日志；旧 launchd 服务日志不属于该进程，未作为因果证据使用。

复现测试另外确认两处反馈环缺口：后台 AX focus revalidation 会使全局
焦点失效；tiled stacking 会 raise 已指向另一个控制目标的旧 native root。
前者现只接受前台应用复核，后者现只 raise 当前有效控制目标。两个回归
均先失败后修复。此链路与订阅循环吻合，但完整的实机写入因果链及修复后
事件频率仍需重启到最终构建、保存当前日志并重新采样，不能以 mock 通过
代替闪缩实机验收。

用户随后澄清的目标是：**Spool 只识别和管理独立窗口的外框，不管理原生 tab 的数量、顺序、选中状态或内部排布。** 这不是要求 Spool 建立一个自己的 tab 组管理器。下文对当前 `Column::Tabs` 的分析是现状说明，不是最终设计要求。

**可以，而且布局上应该把一个 native tab group 当作一个普通窗口单元：三个 tab 只占一列。** 需要区分系统窗口身份与布局位置：AppKit 的 tab 成员是多个 `NSWindow` 对象，但这不要求 Spool 为每个成员分配一个布局位置，也不保证外部客户端在每种状态下都能枚举到相同的 AX/CG 身份。[3], [H], [S1]

当前 Spool 已有 `Column::Tabs` 和 `StackItem::Tabs`。`convert_to_tabs()` 会删除 follower 原有的布局项，将成员合并到 leader 的位置；焦点确认后把选中的 tab 放到组首。因此主要问题是**可靠地发现和维护分组，而不是布局结构不能表达一组一列**。[S1], [S3]

这不能通过开启 `disable_native_tabs` 解决。该配置默认是 `false`，设为 `true` 会跳过自动合组，保留独立列。[S6]

## 当前识别链路

1. 应用 AX inventory 或窗口创建事件提供窗口候选，`spawn_window_trigger()` 按窗口身份创建独立 ECS entity。这是跟踪身份，不是最终物理窗口分组。[S4]
2. `detect_tabbed_windows()` 只为 `Added<Window>` 建立检测任务。它从当时的 **active layout strip** 收集同应用候选，保存扣除 Spool padding 后的观测矩形快照；候选列表在此次任务内不刷新。[S2]
3. 检测每 50 ms 重试，最长约 1 秒。新成员必须在当前 active strip 且出现在 onscreen 列表；旧候选必须不在 onscreen 列表，但其 ID 和 PID 仍在整个会话的窗口清单中。[S2], [S5]
4. 同应用、同 strip、尺寸误差不超过 1，且位置误差不超过 1 时合组；位置不匹配时，还允许尺寸匹配、旧矩形越过 active display 边界的候选。这是几何和可见性启发式，没有读取系统提供的 native-tab group ID。[S2]
5. 合组成功调用 `convert_to_tabs()`；没有成功时，普通 placement 路径仍可给各身份分配独立列。[S1], [S2], [S4]

`Update` 的相关顺序是 defaults、defaults frame commit、tab detection、普通 placement。因此“系统刚发现三个身份”和“布局最后只保留一个位置”是不同阶段，不能把创建 ECS entity 本身理解为必然多占一列。[S7]

## 已有改动与剩余缺口

工作区在本轮开始前已经包含以下修复：保存几何候选快照、处理 padding 差异、等待 WindowServer 可见性延迟，以及普通布局/动画/漂移纠正不再分别写入 inactive tab 的几何。现有写入保护针对已识别的 tiled tab group；defaults 与跨显示器 transfer 有独立路径，不能扩大为“所有操作永远只写一个 ID”。这些是既有改动，不是本次调研实现。[S2], [S8]

以下是从代码控制流确认的覆盖边界，**不是对用户当前三列现象的实机归因**：

| 场景 | 当前边界 | 影响 |
| --- | --- | --- |
| 启动时批量发现已存在的 tab | 若捕获候选时布局中还没有这些成员，快照候选为空；重试不重建候选。 | 存在无法补成一组的路径。 |
| 多显示器或非当前 Space | 候选和待识别成员限于 active strip，兜底几何使用 active display。 | 并不覆盖所有已知 Space 或所有可见显示器。 |
| 旧窗口合并为 tab，或把 tab 拖出 | 检测入口只由新增 ECS `Window` 触发；没有在这个 detector 内持续校验既有组成员关系。 | OS 若保留既有身份，这些变化本身不会重启检测；拆组也需要额外观测。 |
| 观测延迟超过 1 秒或暂时查询失败 | 任务到期后删除，未看到持续重试或全量分组重建入口。 | 已分配的独立列可能保留。 |
| 普通窗口恰好同应用、同尺寸、旧窗口不在 onscreen | 即使验证 ID 仍存活，也只是排除了关闭的一种情况。 | 仍缺少确定的 tab 关系，不能无条件依赖矩形合组。 |

以上入口、时间限制和过滤条件见 [S2]；普通 placement 与启动顺序见 [S4], [S7]。没有检查当前安装的 daemon 是否由这份工作区构建，也没有检查用户实际配置。

## 建议的行为契约

这是按用户澄清调整后的建议，不是已完成的功能。**布局和操作层可以不理解 tab；发现和平台适配层仍必须区分独立窗口与不应单独平铺的系统对象。** 简单删除 detector、随后将全部 AX 对象各自入列，并不能达到这个目标。[S2], [S4]

- **一个独立窗口一个位置。** 布局只管理外框、滚动位置、窗口间导航，不消费 tab 数量或内部结构。
- **内部变化不改变布局。** 应用切换、增删或排列 tab 不应触发 Spool 插列。若系统随之更换可操作对象，平台层需要维护同一个布局窗口的控制目标连续性，而不是向布局报告新的独立窗口。
- **不要求完整枚举后台 tab。** 发现层可以保留为身份连续性和生命周期确认所必需的元数据，但不把后台对象作为独立布局项；tab 切换、内容和排序仍由应用负责。
- **只响应独立窗口的增减。** 拖出 tab 后确实出现新的独立窗口，才新增位置；合并后不再存在多个独立窗口，才回收多余位置。这是窗口生命周期的观测，不是替应用执行合并或拆分。
- **不把 onscreen 当作是否参与布局的总开关。** 滚出屏幕、其他 Space、最小化和真正的 inactive tab 必须区分；查询失败保留不确定性，不等同于关闭。[S5], [9], [10], [11]

更符合这一目标的架构是 `AX / WindowServer 对象 -> 独立窗口识别与控制目标解析 -> 普通布局窗口`，而不是让布局层理解 tab 成员并调度它们。当前 `Column::Tabs` 可以解释现状，也可能用于迁移兼容，但不是用户要求保留的最终抽象。要先验证独立窗口识别和身份连续性，再决定如何移除布局中的 tab 专用语义，不能把删除 detector 本身当作修复。

AX tab controls 或其他 backend 证据可以作为发现层的待验证补充，但下面的公共 API 调研没有发现能直接返回所有应用“独立可管理窗口”的通用接口，也没有找到完整的跨进程 native-tab group 查询契约。因此可以确定管理边界，却不能承诺仅靠现有 AX 枚举、一个 onscreen 过滤条件或完全不处理系统身份差异就能可靠实现。

Bar 是另一个展示边界：当前按组占一个横向位置，但仍可绘制多个叠放的成员图标。按澄清后的边界，它也应消费同一个普通窗口投影，而不是把后台 tab 展示为独立窗口。这不是当前三列问题的根因。[S9]

## 验证与后续验收

本轮执行并通过：

- `cargo test --locked tabs:: -- --test-threads=1`：12 passed，928 filtered out。
- `cargo fmt -- --check`。
- `cargo check --locked`。
- `cargo clippy --locked --all-targets -- -D warnings`。

现有测试覆盖新 tab 合为同列、padding 差异、可见性延迟、关闭后保留列、inactive tab 几何保护，以及三成员组只通过 selected member 隐藏/恢复。**这不是全量测试，也不是对真实 AppKit 行为的验证。**[S10]

修复识别覆盖后，至少需要以下回归与实机验收：启动前已有三个 tab 仍只有一列；新增/切换/关闭 tab 不改变原列位置；合并既有窗口收为一列；拖出成员才增加列；第二显示器和 Space 切换后关系正确；普通同尺寸窗口、滚动屏外窗口、AX 无响应不得误并或消失。用户当前场景的具体应用、AX/CG 观测序列和运行版本仍待确认。

## Public API Evidence

The following platform research uses current Apple documentation fetched directly via its `.md` endpoints and Apple's installed macOS 26.4 SDK headers. It establishes API contracts, not observed behavior in the user's application.

## Documented AppKit Model

- **`NSWindow.tabbedWindows` (10.12+):** an array of windows displayed as tabs, but **nil when the window is not showing a tab bar**. The SDK calls it a wrapper over `tabGroup.windows` with that visibility condition. Nil is therefore not a documented test for the absence of a tab group. [1], [H]
- **`NSWindow.tabGroup` (10.13+):** the window's tab-group object; the SDK says it is created lazily on demand. **`NSWindowTabGroup.windows`** contains the member `NSWindow` objects in visual, leading-to-trailing tab order and supports KVO. The SDK describes one virtual tabbed window made from this group of windows. Group-object availability alone is not a documented multi-member test. [2], [3], [H]
- **`selectedWindow`:** the group's selected/frontmost member. Setting it changes the selected tab; assigning a nonmember raises an exception. It supports KVO. This is group-local selection, not a promise that the application or window has global keyboard focus. [4]
- **`tabbingIdentifier`:** the SDK describes matching values as allowing windows to tab together. Equality establishes eligibility, not proof of current membership; actual membership is represented by `tabGroup.windows`. [3], [H]

## Objects Versus Window IDs

**Documented:** native AppKit tab members are separate `NSWindow` objects, not merely content tabs inside one `NSWindow`. That object-level model does **not** establish one independently enumerable, persistent WindowServer ID per member in every tab state. [3], [H]

Apple documents `NSWindow.windowNumber` as a window-device number, unique within the application, explicitly distinguishing it from the server's global window number; it can be nonpositive when no window device exists. Separately, `kCGWindowNumber` identifies a server window uniquely within the current user session. These sources do not specify a tab member's server-device lifetime or ID behavior across selection, merging, and detaching. Do not turn common runtime mappings into an unconditional identity guarantee. [5], [6]

## What a Public External Client Can Observe

| Surface | Documented contract | Boundary |
| --- | --- | --- |
| AppKit tab properties | Membership, tab order, and selected member on actual AppKit objects. | These declarations are not a remote lookup protocol from another process's AX element or CG ID. [2], [3], [4], [H] |
| Application `AXWindows` | `accessibilityWindows()` returns all the application's windows; SDK definitions specify an array of accessibility UI elements and connect it to `AXWindows`. | This is an accessibility representation, not an enumeration of Objective-C objects or a native-tab membership mapping. Neither source specifies a separate top-level AX element for every inactive native tab. [7], [H] |
| `AXTabs` / `AXTabGroup` | Public accessibility vocabulary exists for tab controls; `accessibilityTabs()` returns a tab view's tab accessibility elements. | Generic tab UI is not a documented `NSWindowTabGroup` identity, membership, or member-to-CG-ID bridge. [8], [H] |
| `CGWindowListCopyWindowInfo` | Dictionaries describing server windows in the current user session. `.optionAll` includes on- and offscreen windows; `.optionOnScreenOnly` returns onscreen windows front-to-back. | Neither enumeration describes native-tab membership or selection. `.optionAll` broadens server-window coverage, not the contract to include every AppKit object. [9], [10], [11] |

AX is interprocess messaging: the public header documents unsupported attributes, missing values, invalid elements, incomplete messaging, and incomplete accessibility implementations; it also defines client trust checks. An unsuccessful read is not proof that a window or tab does not exist. The reviewed public AX declarations provide a PID lookup but no general AX-window-to-`CGWindowID` conversion or native-tab-group query. This last statement is a **bounded API-surface finding**, not a claim that app-specific or private mechanisms are impossible. [H]

CG dictionaries have required identity, owner PID, bounds, layer, and other fields; window name and onscreen status are optional keys. The documented key lists have no native-tab group ID, member array, or selected-tab field. A CG entry is consequently not synonymous with a manageable document window. The listing can return an empty array for no matches, or null outside a GUI session/without WindowServer. [9], [12], [13]

## Inference and Unverified Behavior

**Conclusion from the reviewed contracts:** public AX plus CGWindowList does not establish reliable, application-independent enumeration and grouping of all native tabs. Accessible tab controls may support app-specific observation, but complete membership, selection, and ID continuity require additional evidence; the AppKit in-process model alone cannot supply it. [2], [3], [4], [7], [8], [H]

Matching owner, frame, size, titles, or an onscreen/offscreen transition is **heuristic evidence**, not a documented native-tab relationship. Nor does disappearance from one list establish destruction. The exact inactive-member entries/IDs, startup snapshots, merge/detach transitions, and Space/display coverage remain **unverified here**. No claim of a fix or live acceptance is made. [5], [9], [10], [11], [12], [13]

## Primary Sources

[1]: https://developer.apple.com/documentation/appkit/nswindow/tabbedwindows.md
[2]: https://developer.apple.com/documentation/appkit/nswindow/tabgroup.md
[3]: https://developer.apple.com/documentation/appkit/nswindowtabgroup/windows.md
[4]: https://developer.apple.com/documentation/appkit/nswindowtabgroup/selectedwindow.md
[5]: https://developer.apple.com/documentation/appkit/nswindow/windownumber.md
[6]: https://developer.apple.com/documentation/coregraphics/kcgwindownumber.md
[7]: https://developer.apple.com/documentation/appkit/nsaccessibilityprotocol/accessibilitywindows().md
[8]: https://developer.apple.com/documentation/appkit/nsaccessibilityprotocol/accessibilitytabs().md
[9]: https://developer.apple.com/documentation/coregraphics/cgwindowlistcopywindowinfo(_:_:).md
[10]: https://developer.apple.com/documentation/coregraphics/cgwindowlistoption/optionall.md
[11]: https://developer.apple.com/documentation/coregraphics/cgwindowlistoption/optiononscreenonly.md
[12]: https://developer.apple.com/documentation/coregraphics/required-window-list-keys.md
[13]: https://developer.apple.com/documentation/coregraphics/optional-window-list-keys.md
[H]: #sdk-header-evidence

The numbered citations link to the Apple pages fetched for this note. Header evidence supplements those pages, rather than substituting inferred runtime behavior for their contracts.

**Unavailable / unknown:** attempted standalone Apple web pages for `kAXWindowsAttribute`, `AXUIElement`, and `AXUIElementCopyAttributeValue` returned HTTP 404; their evidence here comes from installed Apple SDK headers. Whether a particular application's AX tab controls link every inactive native member to its group and CG ID remains unknown. No universal API-absence proof or runtime linkage test was attempted.

### SDK Header Evidence

Apple macOS 26.4 SDK, under `/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk/System/Library/Frameworks/`:

- `AppKit.framework/Headers/NSWindow.h`: `tabbingIdentifier`, `tabbedWindows`, `tabGroup` comments.
- `AppKit.framework/Headers/NSWindowTabGroup.h`: `windows`, `selectedWindow`, and membership operations.
- `AppKit.framework/Headers/NSAccessibilityProtocols.h` and `NSAccessibilityConstants.h`: application windows, tab-view elements, and tab-group role.
- `ApplicationServices.framework/Frameworks/HIServices.framework/Headers/AXAttributeConstants.h`: `kAXWindowsAttribute`, `kAXTabsAttribute`.
- `ApplicationServices.framework/Frameworks/HIServices.framework/Headers/AXUIElement.h`: public client API declarations, attribute reads, errors, trust, and `AXUIElementGetPid`.
- `CoreGraphics.framework/Headers/CGWindow.h`: `CGWindowID`, required/optional dictionary keys, and window-list options.

## Local Code Sources

[S1]: ../../src/ecs/layout.rs#L702
[S2]: ../../src/ecs/systems.rs#L1977
[S3]: ../../src/ecs/triggers.rs#L477
[S4]: ../../src/ecs/triggers.rs#L1498
[S5]: ../../src/manager.rs#L850
[S6]: ../CONFIGURATION.md#1-global-options-options
[S7]: ../../src/ecs.rs#L199
[S8]: ../../src/ecs/systems.rs#L1660
[S9]: ../../src/bar/layout.rs#L556
[S10]: ../../src/tests/tabs.rs#L57

Additional local evidence: application inventory in `src/manager/app.rs:267`, ordinary placement in `src/ecs/triggers.rs:1915`, inactive-tab drift protection in `src/ecs/reconcile.rs:877`, and external geometry observation in `src/ecs/window_geometry.rs:198`. Line numbers describe this reviewed working-tree snapshot and may drift with later edits.

补记（2026-09-16）：本文 §Objects Versus Window IDs 说 `NSWindow.windowNumber` 与服务端全局编号"explicitly distinguish（文档口径）"。文档口径属实，但本机实机观测显示普通 AppKit 窗口的两个数值**相等**，且同会话内没有复现编号复用；两条一手/实测结论见 [窗口身份：编号复用、NSWindow.windowNumber 与 CFHash(AXUIElement)](window-identity-2026-09-16.md)。本文其余内容未改动。
