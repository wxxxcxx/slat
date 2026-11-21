# Spool Window Chain 与 Slot Profile 布局规格

> **Status:** `ready-for-agent`

> 决策来源：ADR-0017「Window Chain 与 Slot Profile 拥有平铺布局真值」。

## 问题陈述

Spool 当前把可编辑的 Container Tree 当作布局真值。窗口顺序、split 结构、比例和焦点都由同一棵树承载，导致关闭、恢复、交换与比例调整互相牵连：比例容易跟随内容而不是槽位移动，树操作也会暴露远超产品需要的表达力。

用户需要的是一套可预测的链式布局：窗口按顺序占槽，槽位比例稳定且跨重启保留，新窗口插到焦点之后，关闭窗口后后继内容前移并重塑，交换只换内容不改几何。与此同时，Stage Manager 这类会接管窗口可见性与几何的系统模式必须与 Spool 明确互斥，不能让两套布局器反复争夺同一批窗口。

## 解决方案

每个 Known Space 的平铺真值改为 **Window Chain + Slot Profile**。Container Tree 只作为每趟布局临时构建的 Spine Tree。窗口在第 i 个槽位按深度交替的横/竖切分占住第 i 层；第 k 层使用 profile[k]，默认 `1/φ`，剩余内容继续进入下一层。

用户通过 40 条已定稿快捷键进行焦点、交换、Space、显示器和生命周期操作；首期鼠标只保留 Split Handle 调整全链比例。高精度调整、任意插槽移动、reset 与 undoReset 通过 CLI 暴露。原生窗口 drag-to-swap 移出首期，等 CLI 的 swap/insert 稳定后按“内容换槽、几何不变”重新设计。

Stage Manager 开启时，Spool 进入全局暂停：不写窗口、不执行布局命令、不落地 reconcile，隐藏替身/把手/焦点气泡，但保留链与 profile。Stage Manager 关闭后，下一次 reconcile 自动恢复。

## 用户故事

1. 作为一个同时打开多个窗口的用户，我想要平铺窗口按确定性的链式顺序占满可用屏幕，以便每次布局结果都可预测。
2. 作为一个打开新窗口的用户，我想要新窗口插在当前焦点窗口之后，以便当前工作上下文保持连续。
3. 作为一个连续打开多个窗口的用户，我想要同一轮新窗口按首次发现顺序稳定落位，以便快照顺序不会造成随机重排。
4. 作为一个打开新窗口的用户，我想要焦点自动跟随新窗口，以便可以立即在新窗口里工作。
5. 作为一个关闭中间窗口的用户，我想要后面的窗口前移并占用释放出的槽位，以便屏幕自动收紧而不留空洞。
6. 作为一个关闭窗口后又恢复它的用户，我想要窗口回到原来的槽位，以便临时隐藏或最小化不会破坏布局记忆。
7. 作为一个恢复窗口时原槽位已不存在的用户，我想要它追加到链尾并获得焦点，以便恢复动作总有确定结果。
8. 作为一个最小化、隐藏应用或进入全屏的用户，我想要这些窗口都按离开屏幕处理，以便 Spool 不把系统不可见状态当成可写窗口。
9. 作为一个交换窗口的用户，我想要只交换两个槽位里的内容而保持几何不变，以便分割比例留在原地。
10. 作为一个高级用户，我想要通过 CLI 把窗口插入任意槽位，以便自动化脚本能精确编排链顺序。
11. 作为一个高级用户，我想要插入首位和末位是普通 insert 的特例，以便所有顺序操作共享同一语义。
12. 作为一个使用方向键的用户，我想要方向焦点只沿当前链内的几何相邻关系移动，以便焦点不会跳进浮动层或未管理窗口。
13. 作为一个使用链序导航的用户，我想要存在 prev/next 命令，以便可以按链顺序而不是屏幕方向移动焦点。
14. 作为一个想快速到链两端的用户，我想要 Home/End 把焦点移到首个或最后一个窗口，以便无需连续按键。
15. 作为一个使用浮动窗口的用户，我想要浮动层继续独立于 Window Chain，以便浮动与平铺仍是两层而不是一棵混乱的树。
16. 作为一个点击浮动窗口的用户，我想要点击能把焦点带入浮动域，以便鼠标仍可进入独立命令所示的目标域。
17. 作为一个用户，我想要只有标准、可缩放、有标题栏且不是 sheet/modal 的窗口进入 Window Chain，以便菜单、输入法和辅助浮层不会被平铺。
18. 作为一个拖动分割边界的用户，我想要拖动一个边界时后续整条链按槽位比例重新缩放，以便一次拖动就能观察到完整布局变化。
19. 作为一个把某一槽位拖到小于窗口限制的用户，我想要本次 frame 被裁剪但 profile 不变，以便最小尺寸不会永久污染我调过的比例。
20. 作为一个调乱比例的用户，我想要 reset 只重置当前 Known Space 的 profile，以便其他 Space 的布局不受影响。
21. 作为一个误触 reset 的用户，我想要一次 undoReset 恢复 reset 前的完整 profile，以便不用手工重建比例。
22. 作为一个重启 daemon 的用户，我想要 profile 自动恢复，以便我调好的槽位比例不会在重启后丢失。
23. 作为一个重启 daemon 的用户，我想要窗口顺序不被恢复，以便不会把跨重启不稳定的 WindowID 当成身份真值。
24. 作为一个管理多个 Space 的用户，我想要每个 Known Space 拥有独立 profile，以便不同 Space 可以保留不同布局。
25. 作为一个自动化脚本，我想要通过 `spool layout profile set <slot> <ratio>` 精确设置比例，以便无需鼠标即可验证和配置布局。
26. 作为一个只想日常操作的用户，我想要首期不出现 resize mode 或键盘比例微调，以便 40 条已定稿键位不被扩张。
27. 作为一个使用原生窗口拖动的用户，我想要首期不把普通拖动解释成 swap/insert，以便应用自己的拖动行为不被抢占。
28. 作为一个关注性能的用户，我想要对账只在目标 frame 与当前事实不同的时候写窗口，以便重复对账不会造成无意义的写入。
29. 作为一个手动移动窗口的用户，我想要外部移动产生脏标记并让下一趟对账收敛，以便系统事实仍能纠正错误。
30. 作为一个需要排障的用户，我想要 Manual Reconcile 继续存在但只作为运维命令，以便它可以强制收敛而不被当成日常布局动作。
31. 作为一个未来要加动画的用户，我想要布局产物包含 from/to 帧对和 TransitionPolicy，以便当前 instant 策略可以以后替换。
32. 作为一个没有开启动画的用户，我想要首期不出现布局过渡动画，以便行为稳定且写入延迟可预测。
33. 作为一个开启 Stage Manager 的用户，我想要 Spool 全局暂停写窗口、对账落地和布局命令，以便两个布局器不互相争抢。
34. 作为一个开启 Stage Manager 的用户，我想要替身、把手和焦点气泡全部隐藏，以便系统舞台上不残留过期的 Spool 视觉。
35. 作为一个开启 Stage Manager 的用户，我想要菜单栏和状态输出显示「暂停（Stage Manager）」，以便知道为什么布局没有响应。
36. 作为一个关闭 Stage Manager 的用户，我想要 Spool 自动恢复并触发下一次 reconcile，以便无需重启 daemon。
37. 作为一个在 Stage Manager 期间切换窗口的用户，我想要链和 profile 保持不变，以便恢复后仍能回到原来的布局。
38. 作为一个使用已定稿键位的用户，我想要那 40 条快捷键按新链语义工作，以便布局模型变化不会改变我熟悉的手势。
39. 作为一个旧快捷键用户，我想要 alt+p、alt+c、alt+v、alt+t 被删除，以便焦点父/子、旧浮动切换和全局 tiling 键不会与新模型混杂。
40. 作为一个只需要链式布局的用户，我想要首期不实现 Grid，以便表达力和状态空间保持可控。
41. 作为一个升级开发版的用户，我想要当前开发阶段不引入 profile schema 版本和迁移，以便实现不必背负尚未稳定的格式兼容层。
42. 作为一个关注稳定性的用户，我想要 profile 文件损坏时 daemon 仍能启动并回退到默认比例，以便布局状态不会阻止核心窗口管理运行。

## 实现决策

### 真值与模块边界

- 每个 Known Space 的平铺真值是有序 `Window Chain` 加一份 `Slot Profile`。链项至少保留 `WindowId` 与 `firstSeenSeq`；profile 按槽位保存比例，不保存窗口身份。
- `KnownSpaces` 继续作为 per-Space 状态的唯一 owner。每个 Space 持有 Window Chain、Slot Profile、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。
- Container Tree / Spine Tree 只能由 Window Chain 与 Slot Profile 在布局计算时临时构建，不能暴露可变状态入口，也不能作为跨趟次持久化对象。
- 首期不得长期保留“可编辑 Container Tree”和“Window Chain”两份真相。第 1 个实现切片必须完成唯一真值切换，旧树操作要么删除，要么改写成链行为的派生投影。
- 链项预留未来 container 扩展点，但首期不实现 Grid、任意 n 叉编辑或 container-level swap。

### 链顺序、窗口进入与离开

- 新窗口插到当前焦点窗口之后的槽位；焦点跟随新窗口。没有可用焦点的平铺窗口时，按空链初始化规则插入。
- 同一轮多个新窗口先按 `firstSeenSeq` 排序；序号相同则保持桌面快照返回顺序。排序结果是稳定顺序，不依赖哈希或集合遍历。
- 关闭、最小化、应用隐藏、进入全屏和离开当前 Space 都视为离开屏幕，移出 Window Chain；浮动窗口仍由 Floating Layer 处理。
- 离开屏幕时记住窗口在当前 Space 的最后槽位。恢复时执行 `insert(clamp(lastSlot, 0..=链长))`；位置越界则追加到链尾。恢复成功后焦点指向该窗口。
- 焦点窗口离开后，选择同一位置的后继窗口；若不存在则选择前任；平铺链为空时按现有规则回退到 Floating Layer 或 `None`。
- Swap 只交换两个槽位中的窗口内容，几何和 profile 留在槽位。方向 swap 以当前焦点所在的几何方向寻找链内相邻者；没有相邻者时返回 no-op 而不是跨链跳转。
- `insert(k)` 是底层能力；insert 首位与末位分别是 `k = 0` 与 `k = len` 的特例。插入一个已在链中的窗口时，视为移动而不复制。

### 几何

- Window Chain 有 n 个窗口时，Spine Tree 是 n 层二叉脊柱。第 i 个窗口占第 i 层的一侧，第 i+1 到 n-1 个窗口组成的子树占另一侧。
- 第 0 层使用 Horizontal split，第 1 层使用 Vertical split，之后按深度交替；单窗口铺满可用区域。
- 第 k 层主轴比例为 `profile[k]`，默认 `1/φ ≈ 0.618`；子树获得 `1 - profile[k]`。Spine Tree 的内部 ratio 权重使用 `profile[k] / (1 - profile[k])`。
- Padding、Gap、最小尺寸容差、四态渲染、替身和 offscreen parking 继续遵循现有布局事实，不得因链模型改变产品视觉规格。
- profile 中的比例是槽位事实，不因窗口数量减少而删除；新增槽位缺省补默认比例。关闭中间窗口后，占据后续槽位的内容按新槽位比例重塑。

### 焦点与浮动层

- Focus Owner 必须能稳定指向平铺 WindowID 或浮动 WindowID；临时 Spine Tree 的 NodeID 不得成为跨趟次焦点身份。
- 几何方向键在 Window Chain 内解析，不跨到浮动层，也不尝试用屏幕坐标寻找未管理窗口。
- 链序 prev/next 是独立底层命令；默认键位只暴露已定稿的 Home/End 与方向键，不新增第 41 条绑定。
- Floating Layer 语义保持不变；alt+f 切换当前窗口的平铺/浮动状态，alt+g 在平铺域与浮动域之间切换焦点。

### 平铺资格

- 只有 `AXSubrole = AXStandardWindow`、resizable、有标题栏且不是 sheet/modal 的窗口可进入 Window Chain。
- 不满足白名单的窗口保留为非管理事实，不参与插入、swap、profile 或替身渲染。
- 窗口离开资格或暂时不可读时按离开屏幕处理；不能为了维持链长度伪造槽位。

### Split Handle 与比例编辑

- 首期鼠标布局手势只保留 Split Handle 拖动。相邻边界 k 调整 `profile[k]`；拖动使用剩余可用区域中的相对位置计算比例，后续槽位自动重新布局。
- 比例不会因为窗口最小尺寸而写回。若某窗口的最小尺寸使目标 frame 无法容纳，只裁剪本次实际 frame；profile 保持用户输入值。
- 不实现第 41/42 条快捷键、resize mode、双击修饰键模式或键盘比例微调。
- CLI 提供精确比例端口：`spool layout profile set <slot> <ratio>`。ratio 必须满足 `0 < ratio < 1`；非法输入不得修改 profile。
- `spool layout reset` 重置当前 Known Space 的完整 Slot Profile 到默认填充状态。reset 前保存完整 profile 快照；`spool layout undoReset` 只能在尚未发生下一次成功 profile 修改时恢复该快照。
- undoReset 快照仅存在 daemon 内存中。任何成功的 handle 拖动、`profile set` 或再次 reset 都清除旧快照；daemon 重启也使其失效。swap、insert 和窗口成员变化不修改 profile，因此不单独清除它。

### Profile 持久化

- 第 1 个纵向切片必须同时交付 profile 持久化；只存在内存中、重启即丢的 profile 不算可验收完成。
- 持久化内容只包含 `SpaceId -> Slot Profile`，不得包含 WindowID、Window Chain 顺序、焦点、浮动层或 Layout Memory。
- 使用一个可注入路径的专用 Profile Store；生产路径与用户配置相邻，但 profile 不是 Lua 配置，也不回写 `init.lua`。
- 写入使用原子替换。启动时读取 profile；文件缺失、不可读或内容非法时使用默认 profile并产生诊断，不阻止 daemon 启动。
- 开发阶段不添加 schema version、迁移器或旧格式兼容分支。profile 格式首次实现即视为当前唯一格式。
- 成功的 profile 修改、reset 与 undoReset 都立即持久化；窗口增删、swap 和 insert 不触发 profile 写盘。

### 对账、Dirty Mark 与 Transition

- 对账先计算整条链的目标帧，再逐窗口比对；只对目标 frame 与当前事实不同的窗口执行写入，不能因为一次布局趟次而重写全部窗口。
- 脏标记由外部窗口移动、成员变化、系统事件和桌面快照事实产生，不由 Spool 自己刚执行的布局写入反向产生。
- Manual Reconcile 保留 CLI 和 `alt+r`，但降级为运维收敛入口；它不重建链、不清空 profile，也不代替日常事件路径。
- 布局产物包含每个窗口的 `(from, to)` frame pair 与 `TransitionPolicy` 接口；当前实现是 instant 策略，不添加动画。

### 命令面与键位

- Window Chain 的底层命令至少包括：按方向聚焦、链序 prev/next、首尾聚焦、swap、insert(k)、profile set/reset/undoReset。
- CLI 至少提供 `spool layout swap <direction>`、`spool layout insert <window-id> <slot>`、`spool layout profile set <slot> <ratio>`、`spool layout reset` 与 `spool layout undoReset`。swap 只交换焦点窗口与请求方向上的链内相邻内容；swap/insert 首期不设计鼠标 drop target。
- 已定稿 40 条键位保持不变：alt+h/l/k/j、alt+Home/End、alt+f、alt+g、alt+shift+h/l/k/j、alt+shift+Home/End、alt+[、alt+]、alt+shift+[、alt+shift+]、alt+1..6、alt+shift+1..6、ctrl+alt+h/l/k/j、ctrl+alt+shift+h/l/k/j、alt+r、ctrl+alt+shift+cmd+q。
- 删除 alt+p、alt+c、alt+v、alt+t。不得为新链模型恢复 focus parent/child、旧 toggleFloating 或旧方向翻转动作。
- keybinding 解析表补 `home=115`、`end=119`，以及 `[` 到 `leftbracket`、`]` 到 `rightbracket` 的别名。Home/End 的 shift 变体映射到 insert 首位/末位能力。

### 原生拖拽与首期范围

- ADR-0015 的原生窗口 drag-to-swap 移出首期。普通窗口拖动不得被 Spool 解释为 swap 或 insert，也不显示 Drop Zone。
- 首期只有 Split Handle 接受布局拖动。等 CLI 的 swap/insert 语义稳定后，再按“内容换槽、几何不变”重新设计原生 drop target。

### Stage Manager 硬互斥

- Stage Manager 被建模为与 Spool 平铺能力硬互斥的系统模式，而不是普通的窗口离开/恢复事件。
- 平台 adapter 读取 `com.apple.WindowManager` 的 `GloballyEnabled`，并订阅对应的 NSWorkspace 变化通知；domain 只接收布尔事实与变化事件，不直接读取 defaults 或 AppKit 类型。
- 开启时进入全局暂停：停止窗口写入、停止 reconcile 落地、拒绝布局类命令、取消活动 pointer gesture，并隐藏替身、Split Handle 和焦点气泡。
- 暂停期间保留 Window Chain、Slot Profile、Focus、浮动层与 Dirty Mark；用户 tiling 开关的独立意图不能被系统暂停覆盖。
- Stage Manager 关闭后，如果用户自己的 tiling 开关仍为开启，则在下一次 reconcile 自动恢复；如果用户已手动关闭 tiling，则保持关闭。
- status 输出区分用户开关与有效状态，至少包含 `tilingEnabled`、`effectiveTilingEnabled` 与 `pauseReason`（如 `stageManager`）。菜单栏状态项和菜单面板显示「暂停（Stage Manager）」；暂停期间布局菜单项禁用。
- Stage Manager 检测暂时失败时记录诊断并保持上一稳定状态，不把读取失败当作开启；下一次通知或读取成功后重新收敛。

### 实现切片

以下六片是不可交换的纵向顺序。每片必须端到端可验收，不得拆成 schema-only、domain-only、platform-only 或 daemon-only ticket。第 1 片承担唯一真值切换和 profile 持久化，是主要风险集中点。

#### 切片 1 — Window Chain、Spine Geometry 与新窗口落位

- 建立 Window Chain + Slot Profile 的唯一真值，移除可编辑 Container Tree 状态；每次布局临时构建 Spine Tree。
- 交付 `1/φ` 链式几何、新窗口插到焦点之后、多窗口 `firstSeenSeq` 排序、焦点跟随和多 Known Space 的独立 profile。
- 交付 Profile Store 的读取、原子写入、损坏回退与跨 daemon 重启恢复；不持久化链和窗口顺序。
- 验收：单/多窗口几何确定；插入与同轮排序稳定；profile 在重启后恢复；损坏 profile 不阻止启动；不存在另一条可编辑树真相。

#### 切片 2 — 离开屏幕与原槽位恢复

- 关闭、最小化、应用隐藏、全屏和离开 Space 从链中移除；恢复按原槽位或链尾规则插回。
- 焦点回退、浮动层回退和跨 Space/Display 归属与恢复必须同步保持。
- 验收：中间窗口关闭后后继前移；恢复窗口回到原槽或在越界时追加并取焦点；不可见窗口不被写入或伪造槽位。

#### 切片 3 — 焦点导航与链重排

- 交付方向焦点、链序 prev/next、首尾焦点、方向 swap、insert(k)、首位/末位特例与插入已存在窗口的移动语义。
- 接入 CLI swap/insert 和已定稿快捷键；删除 alt+p/alt+c/alt+v/alt+t 的最小版本语义。
- 验收：所有导航不越出 Window Chain；swap 内容不改几何；insert 后焦点和顺序稳定；CLI 与快捷键走同一底层能力。

#### 切片 4 — 比例编辑、reset 与 undoReset

- Split Handle 调整 profile[k]，后续链整体重塑；最小尺寸只裁剪本次 frame，不污染 profile。
- 交付 `profile set`、当前 Space 的 reset、一次性 undoReset、CLI 校验与即时持久化。
- 验收：把手拖动与 CLI 结果一致；非法 ratio 无副作用；reset 后可撤销；后续 profile 修改或重启使 undo 快照失效；不新增键盘绑定。

#### 切片 5 — 幂等 diff 与 Manual Reconcile 降级

- 对账改为逐窗口 frame diff，只写差异；外部移动产生 Dirty Mark，Spool 自身写入不反向置脏。
- Manual Reconcile 保留为 CLI/运维收敛入口，不重建链、不清 profile；交付 `(from, to)` frame pair 与 instant TransitionPolicy。
- 验收：重复对账无重复写入；只有变化窗口被写；Manual Reconcile 不改变顺序/profile；无动画。

#### 切片 6 — Stage Manager 全局暂停

- 读取 GloballyEnabled、订阅 NSWorkspace 变化、暂停写入/布局命令/reconcile、隐藏交互 UI、保留链与 profile、关闭后自动恢复。
- 交付 status 的 pause reason/effective state 与菜单栏「暂停（Stage Manager）」展示。
- 验收：开关前后无窗口写入；UI 全部隐藏；用户 tiling 意图被保留；关闭后一次 reconcile 恢复；检测失败不会永久锁死 daemon。

## 测试决策

**什么算好测试。** 测试外部可观察行为：给定链、profile、屏幕与窗口事实，得到哪些槽位、哪些 frame、哪些写入、哪些焦点和哪些状态输出。不得测试私有分支、内部中间变量或“函数被调用了几次”，除非调用次数本身就是用户可观察的重复写入契约。

### 复用的 seam

- **Window Chain 纯几何 seam**：输入链、profile、配置与可用矩形，输出每窗口目标 frame、Spine Tree 结构投影与边界 handles。覆盖 `1/φ`、方向交替、槽位比例、swap 几何不变、关闭前移、最小尺寸裁剪不写 profile。
- **KnownSpaces per-Space 行为 seam**：通过公开行为操作建立多 Space 世界，验证插入、离开、恢复、swap、profile、Focus Owner 和 Floating Layer 不串 Space。复用 ADR-0016 已有的 owner 边界，不恢复可变 Tree facade。
- **EngineHost + `spool-testkit` scripted desktop seam**：这是首选的最高行为 seam。用脚本桌面、fake writer 与 fake presenters 验证真实命令路径、reconcile diff、Dirty Mark、Stage Manager 暂停和恢复。所有切片必须有该层的端到端测试，而不是只测 domain helper。
- **Local IPC / CLI / staged App seam**：复用现有 RPC/CLI contract、`scripts/test-e2e` 与 staged Swift App。覆盖新命令、profile 持久化、status pause fields、菜单显示和 App 只通过 IPC 驱动 daemon 的边界。
- **Stage Manager platform seam**：新增或扩展现有系统观察 port，使 `GloballyEnabled` 读取与 NSWorkspace 通知可注入。生产 adapter 的 defaults/AppKit 事实只在平台 crate；deterministic tests 使用 fake，不得在 domain 直接读取 defaults。

### 定向测试

- Window Chain 几何：单窗口、2/3/5 个窗口、默认 0.618、奇数/偶数深度方向、slot profile 缺项、关闭中间窗口、swap 内容不变几何、最小尺寸只裁剪 frame。
- 链成员：焦点之后插入、同轮 firstSeenSeq 排序、同序号快照顺序、恢复到原槽、越界追加、焦点回退、离开与恢复不跨 Space。
- 命令：方向焦点、prev/next、Home/End、方向 swap、insert(0)/insert(len)/insert(k)、CLI ratio 边界、reset/undoReset 清除条件。
- 持久化：初次写入、读取、原子替换、损坏文件回退、重启恢复、链顺序不存在于持久化内容、不同 Space 隔离。
- 对账：只写差异窗口、重复趟次零写入、外部移动置脏、Spool 写入回声不置脏、Manual Reconcile 保留链/profile、instant transition 产物。
- Stage Manager：detect on/off、重复通知去重、暂停期间所有写入与布局命令被拒绝/排空、UI 隐藏、Dirty Mark 保留、恢复后一次 reconcile、用户 tiling off 不被自动打开、检测失败不锁死。
- 真实回归：Split Handle 与 focus 走既有 `RM-INPUT-001`/`RM-FOCUS-001` 或后继 case；reconcile 走 `RM-RECON-001`；多 Space/Display 走 core suite。新增 Stage Manager 的 human-required case（建议稳定 ID `RM-STAGE-001`，profile `stage_manager`）必须真实切换系统设置并验证菜单状态、暂停、恢复和链/profile 保留；profile 不可用时保持 `BLOCKED`，不得写成 PASS。

### 证据要求

- 每个切片至少有一层更高 seam 的端到端证据，不能只有 domain unit test。
- 修改平台/display/window/input/presentation 的切片必须按仓库规则运行真实机器回归；缺少所需 profile 时记录 `BLOCKED`。
- 删除或改名测试时同步更新覆盖账本，并写明可执行替代 evidence。

## 不在范围内

- 原生窗口 drag-to-swap、原生 drag-to-insert、Drop Zone 与 ADR-0015 重新设计；首期普通窗口拖动仍归应用和 macOS。
- 键盘比例微调、resize mode、双击修饰键模式及第 41/42 条快捷键。
- Grid、任意宽度 n 叉树、标签页/stacked 布局和用户手编容器结构。
- 过渡动画；只预留 `(from, to)` 对与 TransitionPolicy 接口，当前策略是 instant。
- Window Chain 顺序、焦点、WindowID 或浮动层跨 daemon 重启持久化。
- profile schema 版本与迁移。
- 与 Stage Manager 共存或让 Spool 在背景舞台中继续布局。

## 补充说明

- 旧 `.scratch/layout-core`、focus/tree 相关规格和测试若以可编辑 n 叉 Container Tree 为真相，应由这六片逐项 supersede；不要用双写或运行时 fallback 同时兼容两套模型。
- ADR-0015 在首期不删除其历史价值，但当前产品范围明确推迟原生 drag-to-swap；后续实现必须遵守新的 Window Chain 语义。
- 进程边界不变：Rust daemon 是唯一布局引擎，Swift App 只经 Local IPC 读取 status 与发送命令；Stage Manager 暂停状态也必须通过 IPC 进入 App。
- 实现前先读 `docs/agents/command-flow.md` 与 `docs/agents/feature-slices.md`；跨 crate 改动按六个切片推进，连续 review 出现新的跨模块问题类时停止打补丁并重新切片。
- 本规格只定义待实现契约，不声明任何切片已经通过 deterministic、E2E 或真实机器验收。
