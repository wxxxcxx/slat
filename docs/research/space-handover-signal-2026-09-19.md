# 实测：1325/1326 交接边作为 native tab 身份判据

> **Historical record — superseded policy (2026-09-20).**
> [ADR 0013](../adr/0013-space-handover-only-native-identity.md) now requires
> Space handover as the only cross-surface identity evidence. Anchor identity
> and geometric/publication replacement are removed, not retained as fallback.
> Implementation/acceptance claims below describe earlier versions; consult the
> current architecture and subsequent verification rather than treating them
> as current guarantees.


测量日期：2026-09-19。构建：`f657562` + 临时插桩（注册 1325 + WARN 级日志）。
环境：macOS 26.6.2，Ghostty，一次性实例（pid 41809，绝未触碰操作者终端 pid 820）。

## 背景

Spool 的布局槽位绑在 `CGWindowID`（surface 身份）上。macOS 对每个 native tab 发布独立
surface，切 tab 即换编号，于是每次 tab 变化都插一个新列。

既有判据是「记住 `AXTabGroup` 对象的 `CFHash`」。AltTab 的规格文档否证了这条路：

> the element is REPLACED by Merge All Windows and by every fullscreen transition —
> so it is a token windows agree on **while it lives, never a durable id**

本测量要回答：**1325/1326 是否提供了一条可用的替代信号**，尤其能否覆盖
「收起→重建」这条锚点永久失效的路径。

## 插桩

`src/platform/notify.rs`（临时，未提交）：

1. `NotifyHandler::start()` 的注册表加入 `KnownCGSEvent::SpaceWindowCreated`（1325）。
   此前 1325 **已定义但从未注册**，落入「未知事件」分支；1326 早已注册。
2. 在 1325 与 1326 两个分支各加一条 `warn!` 级日志（`WARN` 无需改 `RUST_LOG` 即可见，
   基线日志级别为 INFO）。

1325 此前无显式分支，落入 catch-all；插桩时把它移出 catch-all。
两个事件的载荷布局一致且可解析：`len=12` = `[u64 space_id][i32 window_id]`
（`WorkspaceId = u64`，`WinID = i32`，见 `src/platform.rs:46,70`）。

## 实测结果

### 1. 切 tab（2 个 tab，`select-tab` 往返）

AX 侧同步观测：wid `71813 → 71807 → 71813`，**tabgroup `CFHash` 保持 `1668287344` 不变**
（印证：切 tab 时锚点稳定 —— 这是现有实现能工作的那一半）。

daemon 侧事件：

| 切换 | join(1325) | leave(1326) | Δt |
| --- | --- | --- | --- |
| 71813 → 71807 | `71807` @ .348574 | `71813` @ .348615 | **41 μs** |
| 71807 → 71813 | `71813` @ .514858 | `71807` @ .514897 | **39 μs** |

两次均**同一 Space（space=1），成对，间隔约 40 微秒**。

### 2. ★ 收起 → 重建（锚点永久失效的那条路径）

**收起**（`cmd+w`，2 tab → 1 tab）：
```
13:44:04.576336  join(1325)   window_id=71807
13:44:04.576372  leave(1326)  window_id=71813
```

**重建**（`cmd+t`，1 tab → 2 tab）：
```
13:44:07.354690  join(1325)   window_id=71942   ← 全新 wid
13:44:07.354736  leave(1326)  window_id=71807
```

AX 侧：重建后 tabgroup `CFHash` 变为**全新的 `1668287648`**（旧值 `1668287344` 不再出现，
与 2026-09-19 早先测量的 `1668286880→1668287344` 同一现象）。

> **这是关键**：锚点在此彻底失效，但 1325/1326 **明确点名了两侧**
> —— 71807 离开、71942 进入，同 Space，46 μs。

### 3. ★ 负面证据：真正的新窗口 = 孤立的 1325

`cmd+n`（非 tab 操作，创建独立窗口）：
```
13:44:31.541981  join(1325)   window_id=71946
```
**只有一个 join，没有任何配对的 leave。**

应用启动时同理：13:42:47 连续 3 个 join（71935、71934×2，其中 71934 同时加入
space=576 与 space=1），**0 个 leave**。

## 结论

**判别式（已实测支持）：**

$$\text{同 Space 内、时间紧邻、同一应用的 } \text{join}(1325) + \text{leave}(1326) \;\Rightarrow\; \text{交接：进入者顶替离开者的槽位}$$

| 观测 | 含义 | 布局动作 |
| --- | --- | --- |
| 配对的 join + leave | 进入者顶替离开者 | **复用槽位**（不新增列） |
| 孤立的 join | 真正的新窗口 | 新增槽位 |
| 孤立的 leave | 窗口离开 Space（迁 Space/最小化/关闭） | 不新增 |

这与两份独立一手来源一致：

- AltTab：*"1326 for the tab going off, 1325 for the tab coming on, same Space, a beat apart"*，
  以及 *"a join that REPLACED someone is a switch … decided from the pair alone"*
- yabai 2026 社区 POC：*"it isn't doable with AX alone. It's driven by 1325/1326 plus 815"*

## 必需的守卫（AltTab 明确记载，本次未逐一实测）

1. **同应用**。时间配对会跨应用串台；两侧 pid 都必须比对。
2. **同 Space**（本测量中两侧恒为 space=1）。
3. **不在 Space 切换期间**。AltTab 原句：*"where a switch emits joins and leaves for many
   windows at once and any pairing between them is invented"*。**已实施（2026-09-19）**，
   见下「守卫 3」。仍**未实机实测**（会产生一次 Space 切换）。
4. **时间窗**。AltTab 用 `recentPairingWindow = 0.5s`。本测量实测 Δt ≈ 40 μs，余量充足。
   已实施：`HANDOVER_PAIRING_WINDOW = 50ms`。
5. **投递顺序不固定**。AltTab 原句：*"Nothing in the delivery path orders those two"*。
   本次 4 次样本均为 join 在前，**但不得依赖此顺序**，须按 Space 记住先到的一半。

## 守卫 3：Space 切换期间不配对（已实施）

> **边界已迁移（2026-09-20）**：配对不再发生在 `src/platform/notify.rs` 的回调里，
> 而是在 `src/ecs/handover.rs` 的 ECS intake 中（回调只发出带原始时间戳的
> `Event::SpaceHandoverHalf` 与 `Event::SpaceTransitionObserved`）。原因见
> [native-tab-space-pairing-fix-2026-09-20.md](../../reviews/native-tab-space-pairing-fix-2026-09-20.md)：
> 回调无法知道 Spool 追踪哪些窗口，因而会把一次 join 消耗在辅助表面上。
> 下文描述的 `HandoverPairing` 结构已删除；其**语义**（50ms 配对窗、200ms 变更沉降、
> 同极性拒绝、先去的一半等待伙伴）在 ECS intake 中原样保留。

**原实施**：`src/platform/notify.rs`，`HandoverPairing`。

配对状态从「一个待配对的半片」改为「待配对半片 + 该 Space 是否刚发生变更」。两道防线：

1. **前导信号**：`SpaceCurrentChanged`(1329) 到达即 `settle()` —— 丢弃在飞半片，并在
   `SPACE_SWITCH_SETTLING = 200ms` 内拒绝配对。1329 已在注册表内，此前只是近乎空转。
   时长的取舍：远高于真实交接的 39–46μs，低于操作者切完 Space 再切 tab 的间隔。
   **代价是非对称的** —— 最坏情况是漏掉一次交接（退化为今日行为），绝不可能是臆造一次。
2. **同极性后手**：第二片与在飞半片**极性相同**时，说明该 Space 正在批量生产 join/leave，
   而非一次替换 —— 两片都丢弃并 `settle()`。这条**不依赖 1329 是否投递**，
   对应上文「1325 的注册此前缺失……应确认它在所有支持的事件组合下都可用」的未验证项。

**验证**：`platform::notify` 新增 7 条单测；对两道防线各做一次变异（分别置为 `false`），
各自**恰好**让对应测试转红，证明二者独立承载该不变量。

## 已完成：`RetainedAnchor` 粘滞 bug

**实施**：`src/manager/windows.rs`

`RetainedAnchor` 原本只有 `Unenumerated / Retained / Absent` 三态，而 `Absent` 是**终态**
（`retained_anchor()` 对它直接返回，永不重新枚举），`invalidate_retained_anchor()` 又**只写
`Unenumerated`**（2026-09-19 前唯一的行为）。于是窗口一旦走到 `Absent` —— 收起成 1 个 tab、
tab bar 消失时就会走到 —— `retained_identity()` 就**永远**返回 `None`，即使 tab bar 回来。
这让 ADR 0012 的 "if the anchor reappears, the same entity switches back to it"
**结构性不可达**。

**改动**：新增 `Lost` 态（对象曾存在、被销毁、可能收到**另一个**对象）。

- `should_enumerate()` 只在 `Unenumerated | Lost` 为真 ⇒ `Absent` 仍然不会重复付同步 AX 读。
- `without_anchor(readable)`：只有 `readable && Lost` 保持 `Lost`。**读失败**（如 Telegram 12.8
  恒失败 `AXChildren`）一律降为 `Absent`，避免每次 commit 重付一次失败的同步读。
- `invalidate_retained_anchor()` 改存 `Lost`（而非 `Unenumerated`）。
- 解析的判定与写入在**同一把锁**内完成，避免并发解析被覆盖（`force_read` 只读一次）。

测试：`a_destroyed_retained_object_keeps_asking_for_its_replacement`
（覆盖 `Lost`/`Absent`/`Unenumerated` × `readable` 两个维度）。

**它修好了什么**：让「锚点重新出现」在缓存层可达 —— `represented_window_id()`（校验路径）
下次会重新枚举并采纳新对象。

**它没有修好什么（必须明说）**：**缺陷仍在。** 实测（一次性 Ghostty，操作者手势
「收起→再加 tab」）：

```
wid 72165 → 72160 → 72170     tabgroup hash 1668297638 → (消失) → 1668297942
列数 10 → 11，72165 / 72160 / 72170 各占一列
```

原因：`replacement_source` 的锚点匹配**只在候选自己持有锚点时**才走
（`candidate.retained_identity()` 是**新 surface** 的锚点）。新 surface 在重建后持有的是**全新**
的 `AXTabGroup` 哈希（本例 `1668297942`），而 `eligible` 里的旧实体持有的是**已被清空**的锚点。
两侧哈希从来对不上 —— 不是缓存新鲜度问题，是**对象换了**。

验收门禁 `a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column` **仍然 FAIL**（`61v0` vs `60v0`），
且它走 mock，不经 `RetainedAnchor`，因此**本改动对它不可达** —— 门禁保持在 `#[ignore]`。

这条修的修复价值独立成立（它让 ADR 0012 的那半条不再被自己封死，且移除了一层会掩盖交接边
效果的干扰），但**它不是本缺陷的解**。

---

## 已实施：Space 交接边（第 3 步）

**平台层**（`src/platform/notify.rs`）：

- 注册 `SpaceWindowCreated`（1325）—— 此前**已定义但从未注册**，1326 单边无法配对。
- `record_handover_half()` 按 Space 记住先到的一半，`HANDOVER_PAIRING_WINDOW = 50ms`
  内、不同窗口、一 join 一 leave 即成对，发出 `Event::SpaceHandover { left, joined, space_id }`。

**ECS 层**（`src/ecs/triggers.rs`）：

- `space_handover_trigger` → `rebind_across_space_handover()`：把 successor 的 surface
  移到**原实体**上，并 retire/destroy successor 自己的实体。
- `resolve_deferred_handovers`：处理「1325/1326 先到、AX 后到」的反向顺序。
  `WindowStateSync::defer_space_handover` / `take_pending_handover`，TTL 2s。
- `Event::SpaceHandover` 在 `lua/convert.rs` 与 `commands/query.rs` 均声明为
  **不可 marshall** —— 脚本与原始事件流只看到「一个窗口」，看不到 surface。

### ★ 关键发现：到达顺序与直觉相反

实测（Ghostty，2026-09-19）：

```
14:37:57.128  AX 报告新 surface（spawn candidate）
14:37:57.170  1325/1326 成对到达（42ms 之后）
```

**AX 先于 WindowServer**，所以 successor 在交接边被识别前**已经**被当作独立窗口接纳。
因此本机制**不能阻止接纳，而是撤销它** —— 这正是「透明」的实现方式：
上层已经建好的实体**保留身份与列位**，只把 surface 换过去。

另一次实测出现**反向**顺序（`untracked side left=73043 joined=72797`），
故两条路径都必须有。

### 实测验收

一次性 Ghostty，操作者手势「收起成 1 个 tab → 再加 tab」，连续 4 轮：

```
基线 columns=9
轮次1: 收起后=9 重建后=9
轮次2: 收起后=9 重建后=9
轮次3: 收起后=9 重建后=9
轮次4: 收起后=9 重建后=9
```

修复前同一手势稳定 +1 列（9→10）。

### 反证（falsification）

把 `rebind_across_space_handover` 调用改为 `if false`，门禁测试回到原始失败：

```
left: 61v0 / right: 60v0
```

⇒ 交接边**确实承载**修复，不是别的路径顺带修好的。

### 顺带修复（第 1 步）

`is_presenting()` / `presents_surface()` 收回了 `represented_window_id` 在
`systems.rs`、`focus/stacking.rs` 三处的判据泄漏；`reattach` 的完整下沉见
[tab-transparency-design-2026-09-19.md](tab-transparency-design-2026-09-19.md)（第 2 步仍待做）。

---

## 未验证 / 无法证实

- **Space 切换时的误配对**（守卫 3）未实测。
- 只测了 Ghostty。Finder / Terminal / Safari 等未测。
- 1325 的注册此前缺失，**本测量是 Spool 首次观察到 1325 投递**；
  生产启用前应确认它在所有支持的事件组合下都可用。
- 本次 1325 插桩**未提交**，测量后已还原。
- `RetainedAnchor` 改动的**实机效果未单独验证**：它单独存在时缺陷仍在，
  无法从运行中分离出「锚点是否重新枚举」。证据仅到单元测试层面。
- **Space 切换期间的误配对未实测**（守卫 3）。这是最主要的残留风险，
  本次未敢实测（会扰乱操作者的 Space 布局）。当前守卫只有「同应用 + 50ms 窗内 + 不同窗口」，
  **缺 AltTab 明确警告的那条**：*「a switch emits joins and leaves for many windows at once
  and any pairing between them is invented」*。
- 交接边的实测**只覆盖 Ghostty**。Finder / Terminal / Safari 未测，
  尤其 Finder「每个 tab 一个全新 wid」的形态未验证。
- **`resolve_deferred_handovers` 的反向顺序路径**在实机中出现过
  （`untracked side left=73043 joined=72797`），但未单独构造复现，只观察到它不再导致加列。
- 第 2 步（`reattach()` 完整下沉、删 `bootstrap_replacement`）**未实施**；
  `replacement_source` 的旧路径仍在，交接边是在其**之前**新增了一条更早的判据。
