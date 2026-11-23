# 替身出现在错误 Space 的诊断

> 只做诊断，没有修改任何 runtime 代码，也没有提交。
> 结论按可能性排序；每条都给出可在当前代码上复核的行号与测试覆盖。

## 结论摘要

替身的 Space 归属**不是 engine 决定的，也不是 `collectionBehavior` 单独决定的**，而是由一次没有 Space 参数的 `present()` 的**第一帧上屏时机**决定的：

- `StandInPresenter::present(stand_in, rect, content)` 没有 `SpaceId`，也没有 `DisplayId`（`crates/spool-domain/src/standin.rs:24-29`）；
- 平台层为每个 `WindowId` 惰性创建一个 borderless `NSWindow`，设置 level/shadow/behavior 后调用 `orderFrontRegardless()`（`crates/spool-platform/src/system_standin.rs:160-215,240,275`）；
- 窗口的 collectionBehavior 是 `Transient | IgnoresCycle`，不含 `CanJoinAllSpaces`，且**契约上要求不含 `Managed`**（`crates/spool-platform/src/presentation.rs:48-59`；真机断言见 `crates/spool-platform/src/bin/spool-system-probe.rs:1572-1581` 与 `docs/agents/real-machine-regression.md:219`）。

因此“绑定到创建时的 Space”在当前实现里等价于**“绑定到第一次 `orderFrontRegardless()` 时 WindowServer 认为前台的那个 Space/显示器”**。正常运行路径下这个时机是对的；出错只可能来自两类情况：

1. `present()` 在“目标 Space 不是前台”的执行上下文里发生；
2. 替身窗口在 `present()` 之前被复用/抬升，而它最初的首帧已经落在了错误 Space。

最可疑的两个具体调用者：

- **`exit_maximize_in_all_spaces()`**：它对**后台 Space** 也调用 `apply_layout_in_space(...)`（`crates/spool-daemon/src/engine_host.rs:704-712`），并把该 Space 的 `SnapshotProxy` 效果交给共享的 `SystemStandInPresenter`；后台 Space 找不到 owner display 时会回退到当前 active display（`engine_host.rs:662-671`）。这是“后台 Space 的替身第一次落在前台 Space / 主屏”的完整代码路径。
- **事件路径的 `SpaceChanged`**：它只 mark dirty（`crates/spool-daemon/src/engine_host/reconcile.rs:63-66`），真正的 `engine.switch_space` 要等下一次 tick 的 `adopt_space_if_needed`（`engine_host.rs:1954-1972`）。中间这段时间 engine 的 current Space 与前台不同步，任何额外触发的 layout 都会把替身首帧放错。

复用路径（`ManagedStandIns` 只更新 rect/content，见 `crates/spool-daemon/src/standin_host.rs:106-122`）是**放大器**，不是根因：在“没有绑定 API”的前提下，复用本来就不该具备“重新绑定 Space”的能力。

---

## 1. 替身窗口的 Space 归属是怎么决定的

### 1.1 engine 不传 Space，平台层也没有“绑定到指定 Space”的调用

| 层 | 事实 | 位置 |
| --- | --- | --- |
| domain trait | `present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent)`；`StandIn = WindowId`；参数里没有 Space/Display | `crates/spool-domain/src/standin.rs:1,24-29` |
| platform presenter | 每个 `WindowId` 惰性创建一个 borderless `NSWindow`，设置 `level/shadow/collectionBehavior` 后 `orderFrontRegardless()` | `crates/spool-platform/src/system_standin.rs:160-215,240,275` |
| 每次 present | 即使窗口已存在，也重新 `setFrame_display` 并再次 `orderFrontRegardless()` | `crates/spool-platform/src/system_standin.rs:238-275` |
| 缓存 key | `BTreeMap<WindowId, StandInWindow>`，没有 Space/Display 维度 | `crates/spool-platform/src/system_standin.rs:64-68` |
| daemon 缓存 | `presented_rects` / `snapshot_targets` / `last_screenshots` 全部只按 `WindowId` 索引 | `crates/spool-daemon/src/standin_host.rs:66-70` |

也就是说：**创建时并没有“绑定 Space”这个动作**。唯一产生绑定的是 AppKit/WindowServer 的默认归属规则：

- 不含 `CanJoinAllSpaces` ⇒ 窗口只能属于一个 Space；
- 不含 `Managed` ⇒ 不由 Spool 的 Space 状态“管理”迁移，只在首次上屏时被加进当时的前台 Space；
- 之后跨 Space 由 WindowServer 按 Space 隐藏/显示（历史 ticket 11 的真机验收确认过这一点，`.scratch/standin-spaces/issues/11-preserve-stand-ins-across-space-switches.md:44-58`）。

所以对问题 1 的准确回答是：

- **是“创建时绑定的 Space”** —— 但严格说是“创建后第一次上屏时前台的那个 Space”；
- **不跟随原窗口** —— 代码里没有“把替身放到原窗口的 Space”的实现；
- **`collectionBehavior` 只决定“是否允许 all-Spaces、是否 transient”**，它不编码目标 Space，也不负责把窗口纠正到目标 Space。

### 1.2 为什么要求“非 Managed”（这曾是正确的修复）

历史上确实出现过“替身跑到别的 Space”，根因和现在相反：当时替身缺少 `.transient`，被 macOS 当作普通 managed 窗口，**归属随创建时的活动 Space，并且在另一个 Space 上 `orderFront` 时会被 macOS 搬过去**（`.scratch/standin-spaces/issues/01-standin-hidden-from-mission-control.md:30,57,110`）。

修复后行为变成 `Transient | IgnoresCycle`（`crates/spool-domain/src/presentation.rs:59-68`），真机契约明确要求 `managed=false`（`spool-system-probe.rs:1572-1581`，`RM-CAPTURE-001`）。因此：

- **不要再往 `Managed` 方向改**，那会回到 ticket 01 的错误；
- 现状的正确性完全依赖于“第一次 `orderFrontRegardless()` 时前台是正确的 Space”。

### 1.3 正常切换路径为什么是对的

同步命令路径会**先等 WindowServer 确认目标 Space 已经是 current，再跑 layout**：

- `skylight::switch_space` 轮询 `SLSCopyManagedDisplaySpaces` 直到目标 display 的 `current_space == space`，最长 2 秒（`crates/spool-platform/src/skylight.rs:225-243`）；
- 只有 `Switched | Noop` 才继续 `ensure_space` / `switch_space` / `apply_layout_for` / `retain_managed_standins`（`crates/spool-daemon/src/engine_host.rs:1139-1150`）；
- `engine.switch_space` 只改 engine 的 current Space（`crates/spool-domain/src/known_spaces.rs:582-599`）。

因此 `switch_space_target` 这条路径上，`present()` 一定发生在目标 Space 已经前台之后。**这也是目前唯一被确定覆盖到的 Space 归属路径。**

---

## 2. 什么情况下会出现在错误的 Space

### 假设 A（最可能）：后台 Space 的 Maximize 退出在“前台上下文”里跑 layout

这是代码里最直接、且完全没有 Space 校验的一条路径：

1. `exit_maximize_in_all_spaces()` 遍历**所有** `maximizing_spaces()`，对每个 Space 调用 `exit_maximize_in_space(space)`（`engine_host.rs:650-657`；`maximizing_spaces` 见 `crates/spool-domain/src/known_spaces.rs:838-843`）；
2. `exit_maximize_in_space` 选 display 的顺序是：先找 `current_space == space` 的 display，**找不到就回退到 `is_active` 或第一个 display**（`engine_host.rs:662-671`）。后台 Space 必然找不到 owner，所以回退到当前前台 display；
3. 然后它无条件调用 `self.engine.apply_layout_in_space(space, display.visible_frame, ...)`（`engine_host.rs:704-712`），把**后台 Space** 的 `SnapshotProxy/IconProxy` 交给同一个 `SystemStandInPresenter`；
4. `LayoutEffect::SnapshotProxy` / `IconProxy` 在 `prepare_effect()` 里直接 `standins.present(...)`（`crates/spool-domain/src/layout.rs:489-515`；`IconProxy` 509-512 同理）。如果该窗口的替身**尚未创建过**，这一次 `present()` 就是在“当前前台 Space（不是该窗口所属 Space）”上执行首帧 `orderFrontRegardless()`。

触发条件（都是日常操作）：

1. 在 Space 1 对某窗口按 Alt+Enter 进入 Maximize（后台邻居被 park，目标或同伴可能变 proxy）；
2. 不按 Alt+Enter 退出，直接切到 Space 2；
3. 在 Space 2 做以下任一操作：
   - 切换平铺开关 `EngineCommand::Toggle`（`engine_host.rs:314-319`）；
   - 屏幕参数/拓扑变化（`DisplaysChanged` ⇒ 下一次 reconcile 的 `finish_maximize_lifecycle_exits`，`crates/spool-daemon/src/engine_host/reconcile.rs:228-236`）；
   - Stage Manager 打开（也会先 `exit_maximize_in_all_spaces`，`reconcile.rs:78-88`；注意它随后还会 `standins.dismiss_all()`，会掩盖现场，见下文）。
4. 此时 Space 1 的 Maximize 目标/同伴**第一次进入 proxy**，替身就创建在 Space 2 上。

为什么它比“切换竞态”更可信：这条路径**没有任何 Space 校验**，而 `switch_space_target` 是同步等 SLS 的；代码注释也明说 “lifecycle exits may target a display that just disappeared”（`engine_host.rs:660-661`）。

**测试缺口**：所有 Maximize 测试（如 `tests.rs:1205` 起）都是单 Space、单 display；没有“Space A maximize + 在 Space B 退出”的用例，也没有任何测试在**后台 Space** 上断言替身 membership。

### 假设 B（次可能）：`SpaceChanged` 事件路径存在“engine 与前台不同步”的窗口

- `SystemEvent::SpaceChanged` 在 `on_system_event` 里只做 `cancel_pointer_interactions_outside_visible_spaces()`，然后 `mark_dirty(SpaceChanged)`（`crates/spool-daemon/src/engine_host/reconcile.rs:63-66`）；
- 真正的切换在**下一次 tick** 的 `sync_visible_spaces` → `adopt_space_if_needed()` 里才调 `engine.switch_space`（`engine_host.rs:1850-1852,1954-1972`）；
- 这期间 engine 的 `current_space` 仍是旧值，但前台已变了。任何额外触发的 `present()` / `apply_layout`（快捷键、IPC 命令、Snapshot Ready、`drain_events`）都会落到旧 Space 的判断上。

另有一条独立的“陈旧快照”风险：

- 窗口快照只在 `switch_space` / `move_windows_to_space` 时被 invalidate（`crates/spool-platform/src/system_desktop.rs:419-436`），**`SpaceChanged` 事件不会 invalidate snapshot**；
- `WindowSnapshot::prepare()` 只在 “有新请求且未被消费” 时复用快照（`crates/spool-platform/src/window_snapshot.rs:113-127`），不会因为 SpaceChanged 自动刷新；
- 所以事件 tick 的 `visible_spaces` / `reconcile_membership` 可能在短窗口内读到切换前的 `is_on_screen` 真值。

现有测试 `space_switch_keeps_offscreen_inactive_space_standins...`（`tests.rs:5723-5907`）是**先手工同步改好 `world.space` 和 `is_on_screen`** 再触发事件，不覆盖这段中间态。

### 假设 C（重要，尤其多显示器）：owner display 选择 + Space 去重，把替身放到另一块屏的 Space

这里有两个叠加点。

**C.1 后台 Space 用当前主屏的 visible_frame 布局**

`exit_maximize_in_space` 在后台 Space 找不到 owner 时回退到 `is_active` display（`engine_host.rs:662-671`），然后用那个 display 的 `visible_frame` 计算后台 Space 的每个 slot（`engine_host.rs:704-712`）。替身的 frame 会因此落在**主屏坐标**上。macOS 按窗口 frame 归属到“该屏当前 Space”，于是这个替身出现在主屏的 Space，而不是后台 Space 所属的副屏 Space。这与假设 A 是同一个机制的两面。

**C.2 `is_active` 其实是 `is_main`**

平台层把 `DisplayInfo.is_active` 赋值为 `screen.is_main`（`crates/spool-platform/src/system_desktop.rs:344-356`），也就是**主显示器**，不是“当前有键盘焦点的显示器”：

- `visible_spaces()` 对每个 display 的 current Space 取 `presentation_owner_display(displays, space)`（`engine_host.rs:1892-1910`；实现见 `crates/spool-domain/src/navigation.rs:131-143`）；
- 它优先 `is_active && current_space == space`，否则第一个 `current_space == space` 的 display；
- 然后 `BTreeMap::insert(space, owner)` **按 Space 去重**：若两个 display 当前恰好同一个 Space，只保留一个 display。该 Space 的 layout 与替身 frame 就绑定到这个 display 的 visible_frame。

因此“多显示器下替身出现在另一块屏的 Space”**不是 presenter 主动选屏**，而是 layout 用了错误的 display bounds，或者 ownership 判定选择了错误的那块屏。

现有测试只覆盖“split handle 只发布 owner display”（commit `9157ee10`），**没有同 Space 多 display、也没有后台 Space 在副屏的替身断言**。

### 假设 D（放大器）：替身复用时没有重新绑定到当前 Space

`ManagedStandIns::present()` 对已存在的窗口只更新 rect/content/`last_screenshots`（`standin_host.rs:106-122`），不会重建 `NSWindow`。这是 ticket 11 的有意设计（跨 Space 保留替身、切回立即显示上一帧）。

它本身不是 bug，**前提是首帧归属一直正确**。一旦首帧落错：

1. 之后切回原 Space，`apply_layout` 再次 `present()`；
2. 走复用分支，`orderFrontRegardless()` 把一个**已绑定错误 Space** 的窗口重新抬到前面；
3. 窗口不会迁移，只会按它原有的 Space 归属隐藏/显示；
4. `retain_managed_standins()` 只按 `tiling_window_ids()` 保留/销毁（`engine_host.rs:2727-2733`；集合来自 `known_spaces.rs:747-753`，**跨 Space 合并**），完全不区分 Space；
5. 没有任何代码调用 `spaces_of_window(standin)` 做自检。

所以“复用没有重新绑定”会**让错位长期存在**，但它不是独立根因。

### 假设 E（低可能）：原窗口本身在 Space 2

代码里**没有**“替身继承原窗口 Space”的实现：engine 按 `KnownSpaceState` 的 chain/floating 投影，`window_space()` 查的是 engine 表，不是实时窗口成员。因此“原窗口在 Space 2”本身不会把替身送过去。真正相关的是：

- `reconcile_membership` 发现窗口实时 `spaces_of_window` 不再包含 current Space，就 `standins.dismiss(window_id)` + `remove_windows_from_space`（`engine_host.rs:2113-2128`）。这是“移走后销毁”，不是“移走后重建”；
- 真机 probe 的断言只校验“当前 active Space”，不校验“后台 Space 的替身”（`spool-system-probe.rs:1585-1598`）。

### 其他值得注意的两点

- **Stage Manager 分支会掩盖证据**：`on_stage_manager_observation` 先 `exit_maximize_in_all_spaces()`，随后 `standins.dismiss_all()`（`reconcile.rs:78-88`）。即使前一步把替身建到了 Space 2，后一步也会立刻销毁，用户可能只看到一闪。
- **`reveal_real` 是独立疑点**：`ManagedStandIns::reveal_real` 调 `writer.raise(real_window)`（`standin_host.rs:157-161`；底层 AX raise 见 `crates/spool-platform/src/system_window_writer.rs:107-113`）。它针对真实窗口，不是替身；但在 Maximize 切换的时序里会改变前台/焦点事实，建议作为独立 ticket 复核，不要混入本次结论。

---

## 3. 证据汇总

### 3.1 当前代码事实（可直接复核）

| 事实 | 位置 |
| --- | --- |
| `present()` 无 Space/Display 参数 | `crates/spool-domain/src/standin.rs:24-29` |
| 首帧 `orderFrontRegardless()` 决定归属 | `crates/spool-platform/src/system_standin.rs:275` |
| behavior = `Transient \| IgnoresCycle`，无 `Managed`/`AllSpaces` | `crates/spool-platform/src/presentation.rs:48-59`；`crates/spool-domain/src/presentation.rs:59-68` |
| behavior 位组合的单测 | `crates/spool-platform/src/system_standin.rs:346-353` |
| 真机契约要求 `managed=false` | `crates/spool-platform/src/bin/spool-system-probe.rs:1572-1581`；`docs/agents/real-machine-regression.md:219` |
| `switch_space` 同步等 SLS 确认 | `crates/spool-platform/src/skylight.rs:225-243` |
| 命令路径先切再 layout | `crates/spool-daemon/src/engine_host.rs:1139-1150` |
| 事件路径只 mark dirty，tick 才 adopt | `crates/spool-daemon/src/engine_host/reconcile.rs:63-66`；`engine_host.rs:1954-1972` |
| 后台 Space 也跑 layout | `crates/spool-daemon/src/engine_host.rs:650-657,704-712` |
| 后台 Space 找不到 owner 时回退 active/first display | `engine_host.rs:662-671`；`crates/spool-platform/src/system_desktop.rs:344-356` |
| `is_active` == `is_main` | `crates/spool-platform/src/system_desktop.rs:355` |
| 替身复用不重建 window | `crates/spool-daemon/src/standin_host.rs:106-122` |
| retain 只按 window id，不查 Space | `engine_host.rs:2727-2733`；`known_spaces.rs:747-753` |
| 每次 present 都重新 order front | `crates/spool-platform/src/system_standin.rs:238-275` |
| `reveal_real` = AX raise 真实窗口 | `crates/spool-daemon/src/standin_host.rs:157-161` |
| SpaceChanged 不 invalidate snapshot | `crates/spool-platform/src/system_desktop.rs:419-436`；`window_snapshot.rs:113-127` |
| Stage Manager 退出后 dismiss_all | `crates/spool-daemon/src/engine_host/reconcile.rs:78-88` |
| 历史根因（缺 `.transient` ⇒ 按 managed 归属） | `.scratch/standin-spaces/issues/01-standin-hidden-from-mission-control.md:30,57,110` |

### 3.2 现有测试覆盖情况

**已覆盖的**：

- `standin_collection_behavior_binds_to_single_space_without_all_spaces`（`crates/spool-platform/src/system_standin.rs:346-353`）：只断言位组合，不断言 Space 归属。
- `tests.rs:5675-5721`：A→B→A 只断言事件序列 `present:1/present:2`，**fake presenter 没有 Space 概念**。
- `tests.rs:5723-5907`：验证“切走不 dismiss”；但测试里**先手工同步改好** `world.space` / `is_on_screen` 再触发事件，不覆盖真实切换窗口。
- 真机 probe `probe_capture_and_standin`（`spool-system-probe.rs:1489-1652`）：读替身 `spaces_of_window` 并断言属于 active Space，但只在**单 Space**、且是 helper 窗口。

**没覆盖的（直接对应假设）**：

- 没有“Space A maximize → 切 B → 在 B 退出 maximize / 切平铺 / 开 Stage Manager”的跨 Space 用例；
- 没有任何 fake/engine 断言“present 的 Space 等于该窗口所属 Known Space”（`EngineStandIns` 接口本身不暴露 Space）；
- 没有多显示器 + 同 Space / 后台 Space 在副屏的替身 placement 测试；
- 没有“`present()` 之后校验 `spaces_of_window(standin)`”的 deterministic 测试（只有单 Space 真机 probe 有）。

### 3.3 能不能用日志确认

**默认不能，直接确认替身 Space 需要临时观测。** 现有日志只有：

- `report_state_transition("space changed", "space", ...)`：只在 `adopt_space_if_needed` 里 engine 真正 follow 时打（`engine_host.rs:1963-1966`）；
- `report_state_transition("engine loop reconcile", "reasons", ...)`：打 DirtyReason 列表（`crates/spool-daemon/src/engine_host/reconcile.rs:120-133`）；
- `present` / `dismiss` / `retain_managed_standins` **全部静默**，不打印 window id 和 Space；
- 真机 probe 的 `standin_window=... spaces:[...]` 行（`spool-system-probe.rs:1599-1608`）只在 `./scripts/test-system` 里出现，且只有单 Space。

因此日志能回答：

- “Space 什么时候变过”（`space changed`）；
- “什么时候跑了 reconcile、由什么原因”（`engine loop reconcile reasons`）；
- 但不能回答“某个替身窗口的 window number 属于哪个 Space”。

可用的替代观测：

1. `spool tree`（`RPCMethod::Tree`，`crates/spool-daemon/src/lib.rs:968`）：每个 initialized Space 的 tree/floating/current 标记（`engine_host.rs:1576-1608`），能确认“替身对应的 window 在引擎表里属于哪个 Space”；
2. `spool status`：显示器、visible/full frame、managed Space、当前 Space；
3. `log show --predicate 'subsystem == "com.spool"'`：看 `space changed` 与 reconcile 的时序（只能间接推断，不显示具体 Space）；
4. 如果要直接读替身的 Space：复用 probe 的 `spaces_of_window(window_number)` 能力（`spool-system-probe.rs:1585`），或临时在 `present()` 后打一条日志（属于改代码，本次不做）。

---

## 4. 建议修法（只描述，不实现）

按“根因优先、风险最小”排序。**都需要单独切 ticket，不在本次实现。**

### 4.1 禁止“非当前 Space”的 layout 产生 `present()`（成本最低、直接命中假设 A）

给 `prepare_effect` 增加一个“目标 Space 是否可见”的判定：只有当目标 Space 是 visible/current 时才 `present()`；后台 Space 只做 memory 记账（`record_applied`），等该 Space 真正成为 visible 后由正常的 visible layout 再 present。

- 对应点：`crates/spool-domain/src/layout.rs:489-515`（`prepare_effect`）+ `crates/spool-daemon/src/engine_host.rs:704-712`（后台 Space 的 `apply_layout_in_space`）。
- 注意 `LayoutEffect::PlaceRealWindow` 的 `finish_effect` 会 `dismiss`（`layout.rs:520-527`），后台 Space 同样不该在这里 dismiss/重建。

### 4.2 把“Space 归属”变成 `present()` 的一等输入（根因层）

`StandInPresenter::present` 增加 `space: SpaceId`（或 `StandInTarget { space, display }`），平台层：

- 创建后立即用 `spaces_of_window(window_number)` 自检，若不属于传入 Space，就 `orderOut` 后重建；
- 复用分支在 Space 变化时**必须重建或显式重新绑定**（不允许静默复用）；
- 不引入 `Managed`（会回退到 ticket 01 的错误），除非先在真机上证明它不会让替身跨 Space 迁移。

代价：domain trait 与所有 fake presenter、probe、Swift 侧 DTO 都要跟着改。

### 4.3 `visible_spaces()` 不要按 Space 去重丢 display；owner 用“焦点显示器”

- 同 Space 多 display 时保留所有 owner display，layout 用“主 owner + 各屏 union”，不要 `BTreeMap` 直接覆盖（`engine_host.rs:1894-1902`）；
- `is_active` 应该表达“当前焦点/鼠标所在屏”，而不是 `is_main`（`system_desktop.rs:355`）；或至少让 `target_display()` 优先 `focus_display_id`（`engine_host.rs:1913-1935` 现在没有用它）。

### 4.4 事件路径补一个“Space 代际”（Space epoch）

`on_system_event(SpaceChanged)` 记一个 `space_epoch`；所有 `present()` / 非交互 layout 携带用于计算它的 epoch；tick 发现 epoch 落后就丢弃该结果并重算。这能堵住假设 B 的中间态（可参考现有 `set_visible_windows` 的 generation 机制，`standin_host.rs:249-281`）。

### 4.5 观测补齐（不改行为）

- `present()` 成功创建后打一条 Notice：`standin window #N space:? display:?`（`com.spool` / `desktop`）；
- `retain_managed_standins()` 打 `keep` / `drop` 清单；
- `exit_maximize_in_space` 打 `space`、`display`、`current` 字段。

### 4.6 测试补齐

- daemon fake presenter 增加 `space: Option<SpaceId>` 维度（`EngineStandIns` 目前只有 `WindowId`），让 `present(space)` 可断言；
- 新增 deterministic 用例：Space A maximize → 切 B → B 上 Toggle/StageManager/DisplaysChanged → 断言 Space A 的替身不会在 B 的 presenter 上 present；
- 新增真机 case（`待人工验收`）：双 Space + 双显示器，验证后台 Space 替身不出现在前台 Space，以及 owner display 的 frame 不跨屏。

---

## 5. 复现步骤（用户可照做）

### 5.1 最小复现（对应假设 A，最可能）

1. 打开两个 Space：Space 1、Space 2（用 Ctrl+←/→ 切到空桌面，三指/四指上滑后点右上角 “+” 新建）。
2. 在 Space 1 打开 Chrome，至少开**两个**窗口（`Cmd+N`）。
3. 在 Space 1 让一个窗口满足“替身条件”：Spool 的代理/替身通常出现在窗口被约束、尺寸超出容器或窗口需要被 park 时。最简单的办法是：
   - 用 Spool 平铺两个 Chrome 窗口，然后把其中一个窗口的最小尺寸拖大（或选择一个有较大最小尺寸的窗口，如 Finder 的列表窗口），使容器装不下；
   - 或把窗口拖到副屏边缘再触发平铺。
4. 选中其中一个 Chrome 窗口，按 `Alt+Enter`（Spool 的 Maximize）进入最大化；确认 Space 1 里有替身/被 park 的窗口。
5. **不要按 Alt+Enter 退出**，直接切到 Space 2。
6. 在 Space 2 任选一个触发“全局退出 Maximize”的操作：
   - 切换 Spool 平铺开关（默认快捷键见配置，菜单里也有 toggle tiling）；
   - 或打开 Stage Manager（控制中心 → Stage Manager）——注意这一路径会立刻 `dismiss_all()`，可能只看到一闪；
   - 或插拔外接显示器 / 改分辨率（触发 `DisplaysChanged`）。
7. 观察 Space 2 是否出现 Chrome 的替身（小卡片/截图/图标），而 Space 1 原位置变空或替身消失。

判定：如果替身在 Space 2 出现，同时 `spool tree` 显示该 window 仍在 Space 1 的 tree 里（`current:false`），就是假设 A 的实锤。

### 5.2 备选复现（对应假设 B，事件路径竞态）

1. 同样两 Space、两 Chrome 窗口，先在 Space 1 让一个窗口进入替身状态；
2. 用 **Ctrl+←/→**（系统手势，不是 Spool 快捷键）快速来回切 Space，切过去后立刻切回；
3. 观察替身是否偶尔“闪”到刚切过去的 Space，或切回后留在错误 Space。

### 5.3 多显示器复现（对应假设 C）

1. 接副屏，主屏 Space 1、副屏 Space 2；两边各放一个 Chrome 窗口，并让其中一个进入替身；
2. 确认 `spool status` 里被标为 active 的 display 是哪块（当前代码会是主屏）；
3. 在副屏的 Space 2 上触发 5.1 第 6 步，观察替身是否出现在**主屏**而不是副屏。

### 5.4 现场取证

```shell
spool status > /tmp/standin-status.json
spool tree > /tmp/standin-tree.json
log show --last 10m --predicate 'subsystem == "com.spool"' > /tmp/standin-daemon.log
```

如愿意跑真机 probe（会短暂占用桌面，需人工确认）：

```shell
./scripts/test-system
```

---

## 6. 尚未确认、需要真机才能定论的点

1. **非当前 Space 上 `present()` 首帧的实际归属。** 在 `Transient`（非 Managed）下，AppKit 把窗口归到当前前台 Space，还是创建/最后所属的 Space？deterministic fake 无法证明，必须真机 `spaces_of_window`。
2. **复用窗口在另一个 Space 前台时 `orderFrontRegardless()` 是否会迁移归属。** 历史 ticket 01 只在“非 transient/managed”条件下观察到会被搬走；`Transient` 下的行为未验证。
3. **`exit_maximize_in_all_spaces` 是否真的会命中“尚未 present 过的替身”。** 如果该 Space 的 proxy 此前已在可见期间创建过，那就只会复用，不会落错；所以这条假设的触发率取决于“Maximize 期间是否有新窗口进入 proxy”。
4. **多显示器 Space 归属规则。** macOS 在 “Displays have separate Spaces” 下按窗口 frame 归属到该屏的当前 Space；需要在该配置下验证（Spool 的 `visible_spaces` 去重逻辑在双屏同 Space 时会丢信息）。

在这三点确认前，**不建议直接改 `collectionBehavior` 或 `exit_maximize_in_all_spaces`**：前者可能把“错 Space”变成“所有 Space 可见”（违反 `RM-CAPTURE-001` 的 `managed=false`），后者可能引入新的 parked 窗口搁置问题。正确顺序是：先加观测（4.5）→ 真机确认 (1)/(2) → 再决定走 4.1 还是 4.2。
