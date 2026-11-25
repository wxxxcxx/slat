# 窗口快照感知 Space 作用域规格

> **Status:** `ready-for-human`——设计草案。推荐方案、边界与接口形状已定，§7 的开放项待 owner 拍板；本文件不含产品代码。
> **来源：** 2026-11-25 对空 `AXWindows` 的诊断（`.scratch/ax-api-survey/axwindows-empty-diagnosis.md`，commit `ca361e3f`）与对快照/对账代码的复核。
> **相关：** ADR-0032（新事实优先、失败向前）、ADR-0034（本规格的决策记录）、ADR-0016（Known Spaces）、ADR-0011（Session Window Set 轮询）。

## 0. 结论

`AXWindows` 是「**当前显示中的 Space 上、WindowServer 报告 on-screen** 的窗口」这个子集，不是应用窗口全集。`ca361e3f` 已经把「空枚举」与「没有窗口」在**单个应用**这一层分开（枚举缺口诊断、单窗回退、observer 重注册），但快照本身还没有回答三个问题：

1. 一代快照里的 AX 事实，作用域是什么？
2. 一代没有枚举到的窗口，事实算什么——旧的、坏的，还是不存在？
3. 哪些消费者可以把旧事实当现状用？

本规格的答案是 **方案 B（保留上次事实并标注代次）**，并用 A 的一个免费副产品做预过滤、把 C 限定为「on-screen 但未枚举」这一转场类别的有界回退：

- **一代快照仍然是 session-wide 的**：窗口存在性、CG bounds、on-screen 都来自 WindowServer，每代新鲜；窗口属于哪个 Space 仍是阅读时的 live fact，不进快照；
- **AX 事实的作用域是「本代各活动显示器的 Displayed Space Set 的并集」**（下称「显示中的 Space」），只能覆盖这些 Space 上 on-screen 的窗口；
- 枚举不到的窗口**保留上次事实并记下读取代次**，绝不写入默认值；
- **inventory 来源的字段每代刷新，AX 来源的字段可以保留**——两者不共用同一个「年龄」；
- 只有 **current** 事实能进入 `live_window` 与布局判定；retained 事实只进入诊断/展示投影；
- 只有 **读成功的 CG inventory 里的缺席**能删除保留事实；AX 空数组、AX 错误、Space 读失败都不能；
- **不按 Space 切分快照**。Space 维度属于 `KnownSpaces`（ADR-0016）与即时的 `spaces_of_window`，不属于事实缓存。

一句话：**快照的 Space 语义是「本代能枚举什么就刷新什么」，其余是带代次的保留事实；不假装 session-wide，也不假装 stale 等于 current。**

## 1. 事实与现状

### 1.1 三层独立来源

| 来源 | 回答什么 | 作用域 | 每代成本（本机实测） |
| --- | --- | --- | --- |
| CG `CGWindowListCopyWindowInfo(OptionAll)` | 窗口存在、pid、layer、bounds、`kCGWindowIsOnscreen` | **session-wide**，跨所有 Space | ~4.9 ms / 次（2026-11-13，315 个窗口） |
| AX `AXWindows` | 可枚举的窗口元素 | **显示中的 Space** 上 on-screen 的子集 | 75 µs 中位；空读 133–212 µs（2026-11-25） |
| AX 单窗口属性（`read_facts`） | 标题、subrole、frame、可移动/缩放、最小化 | 只对已枚举的元素 | 187 µs 中位 / 窗口 |
| AX 整代（12 个在屏 pid、25 个窗口） | 上面两项之和 | — | 22.7 ms 中位 / 33.2 ms p95（2026-11-25 survey） |
| SkyLight `SLSCopySpacesForWindows` / `SLSCopyManagedDisplaySpaces` | 窗口属于哪些 Space、每块显示器显示哪个 Space | 即时代（live fact） | 单次查询，数十 µs 量级 |

关键推论：

- **窗口存在性从不需要 AX。** `capture()` 的 inventory 来自 `cg::enumerate_all()`（`window_snapshot.rs:616`），AX 只做 enrichment。
- **当前 Space 之外的 AX 事实读不到，不是不存在。** `AXFocusedWindow` / `AXMainWindow` 仍能命名单个窗口并读出完整 facts（诊断 §4.2 已实测），但每个应用至多一个。
- **每趟 reconcile 都会消费并重新生成一代快照**（`reconcile.rs:196–214` 的 `prepare` / `commit`），所以「一代」是事件驱动的，不是固定节拍。

### 1.2 `ca361e3f` 之后已经成立的部分

- `AXWindows` 返回空、而 WindowServer 仍报告该应用拥有真实窗口时，记一条 per-app 的 `WindowEnumerationGap { pid, real_windows }`（`window_snapshot.rs:44–49`、`:720`），并每代每应用报一条 `desktop` 诊断（`system_desktop.rs:41–79`）。
- `locate_window` 在枚举为空时退到 `AXFocusedWindow` → `AXMainWindow`，且只接受 `_AXUIElementGetWindow` 与目标 id 相等的候选（`accessibility.rs:138–234`）。
- `SpaceChanged` 时对已跟踪应用重注册窗口通知（`reconcile.rs` 的 `SpaceChanged` 分支、`system_observation.rs` 的 `Reregister`），重复事件合并。
- 空枚举仍然**不**写 `errors_by_pid`，所以 ADR-0032 的「读不到不是不存在」与批级失败策略不变。

### 1.3 仍然存在的语义缺口

1. **保留事实没有年龄，也没有作用域。** `SnapshotCacheState.recent_window_facts`（`window_snapshot.rs:173`）只在**这一代读到 facts** 时写入（`:300–332`），读不到就静默沿用。`RecentWindowSnapshot`（`ports.rs:25–33`）无法说明自己是哪一代、在哪个 Space 集合下读的，与 ADR-0032 要求的「来源 + 取得时刻」不相符。
2. **保留投影里的 inventory 字段是旧的。** `RecentWindowSnapshot.is_on_screen` 来自读到 facts 那一代的 `Window`。窗口切到别的 Space 后，CG 已经把它标为 `is_on_screen=false`，但保留投影仍是 `true`；`dump` 的 `onscreen`（`engine_host.rs:2352–2360`）因此可能与事实相反。诊断 §3.2 已经记录了这个现象：Space #1 活动时，dump 里 Space #3987 的 3 个 Ghostty 窗口显示 `onscreen=true`，而同一时刻 `AXWindows` 是空的；诊断明确说「那是上次 Space 活动时读到的保留事实」。`DumpWindow.onscreen` 的注释（`protocol.rs:289–292`）与 `f2ae09a7` 的提交说明把它归因于「`kCGWindowIsOnscreen` 不是 Space 作用域的」，但同一份诊断的受控回路（17 个 pid、12 次采样）显示 CG 的 on-screen 与「活动 Space 上的 on-screen」一致；真正的原因是保留投影没有刷新。这个区分很重要：它把问题从「CG 不可信」改成了「快照可以修」。
3. **保留表从不修剪。** 窗口销毁后 `recent_window_facts` 仍留着它；WindowID 被系统复用时会继承前一个窗口的标题与 frame。
4. **缺口只覆盖 `enumerated == 0`。** 若一个应用枚举到 1 个窗口、另有 1 个在别的显示中的 Space 上没被枚举，`enumerated > 0`，缺口不记，那个窗口的缺失是静默的。多显示器下 `AXWindows` 是否只覆盖「焦点显示器」的 Space，本机单屏无法验证。
5. **缺口诊断按「每代每应用」发 `Notice`。** 代数由事件驱动（激活、启动、退出、隐藏、Space 变化、写入失效），长期停在一个 Space 上时，每个非当前 Space 的应用都会反复产生同一行日志。
6. **转场代的 facts 缺失。** CG 已把回归 Space 的窗口标为 on-screen、`AXWindows` 还没恢复的那一代，窗口没有 facts；链内窗口由 ADR-0032 保住，但**首次见到**的窗口会被延迟分类（`known_spaces.rs:1154–1180`），要等下一代。

### 1.4 已经安全、不需要跟着改的行为

- **布局只写 on-screen 窗口。** `LiveWindow::is_layout_writable()`（`window.rs:60`）要求 `is_on_screen`；非显示中 Space 的窗口在 CG 里 `is_on_screen=false`，不会进入 `display_live_windows`（`engine_host.rs:2546–2611`）或任何布局写入。
- **成员对账不依赖 AX 活状态。** 存在性用 CG inventory，Space 归属用即时的 `spaces_of_window`（`engine_host.rs:2911–3030`）。
- **observer 已经会在 Space 变化后重注册**（`ca361e3f`），本规格不改它。
- **`window_rects` / `window_hit_test_order` 完全走 CG**（`system_desktop.rs:280–317`），与快照代次无关。

## 2. 候选策略与逐个评估

### A. 快照按 Space 分组：只在某 Space 激活时枚举它的应用

**机制。** 把单一快照换成 `SpaceID → SpaceSnapshot`，每个 Space 只在成为 Visible Space 时刷新；读取方带 Space 键。

**代价。**

- 系统调用不比 B 少：AX 本来就读不到非显示中 Space 的窗口，按 Space 分组不会多出任何事实。要建 `window → Space` 归属还得加读：`SLSCopyManagedDisplaySpaces` 一次，加上每 Space 的窗口列表（或每窗口一次 `SLSCopySpacesForWindows`）。
- 归因本身是一个**可失败的 live fact**。Space 读失败时，这个窗口该放哪个桶？放到「未知 Space」桶意味着接口多一个分支；丢掉它则违反 ADR-0032。
- 读取方大多只有 `WindowId`：`live_window`、`live_windows`、`dump`、`snapshot_worker`、status 都不带 Space；要么给它们加 Space 参数，要么再查一次归属。
- 共享缓存是引擎、替身 presenter、snapshot worker 三方共用的单例，按 Space 分组后每一方都要自己选桶，且每桶各有一套 invalidation epoch。

**facts 新鲜度。** 与 B 相同——非显示中 Space 的事实仍然读不到。A 只是把「哪一代读的」升级成「哪个 Space 的哪一代」，而「哪个 Space」是一个需要额外读取、且可能在转场时读错的归因。

**对 `locate_window` / 布局 / 替身的影响。** `locate_window` 不经过快照；布局只在显示中 Space 工作；替身按 Space 常驻但截图只需要窗口 id。三者都不需要 A，却都要为 A 改签名或加回退。

**失败行为。** Space 归因读不到时必须退回「不知道属于哪个桶」，这正好是 A 想消除的模糊性，只是从 facts 层挪到了 Space 层。

**结论：否决。** A 增加的是组织方式，不是事实；真正有用的那一小块（对结构上不可能枚举的应用不付 AX 往返）可以在 B 里用 CG 的 `is_on_screen` 免费做到。

### B. 非当前 Space 的应用保留上次 facts 并标 stale

**机制。** 保持单一 session-wide 代；每代：

- inventory（CG）照旧刷新，窗口的存在/不存在、bounds、on-screen 是当世代事实；
- 对每个在显示中 Space 上 on-screen 的应用读 `AXWindows` 与 facts；
- 枚举不到/读失败的窗口**保留**上次 facts，记录它由哪一代读取；
- 只有 CG inventory 证明窗口不存在时才删除保留项。

**代价。** 不增加系统调用（0 次 AX、0 次 CG）；只增加每代一次的内存簿记。若想让诊断说出「这些事实是在哪组显示中 Space 下读的」，可选加一次 `SLSCopyManagedDisplaySpaces`（数十 µs），但本规格**不要求**它——见 §3.1 规则 7。

**facts 新鲜度。** 明确：current 就是本代读的；retained 带读取代次。不会再有「看起来像现状的旧值」。代价是保留事实的年龄可能任意大（一个应用在别的 Space 停留多久，facts 就保留多久）——这是真实的系统限制，不是本方案制造的。

**对 `locate_window` / 布局 / 替身的影响。**

- `locate_window`：不变。它已经走单窗回退。
- 布局：不变。`live_window` 继续只暴露 current facts；retained 不进入布局判定，因此 ADR-0032 的分类与写入门槛不动。
- 替身截图：不变。替身只服务显示中 Space；`snapshot_worker::refresh_target` 用 `live.frame`，缺失时走已有的 snapshot 几何回退。**不要把 retained frame 合进 `live_window`**，否则会用旧 frame 去 resize 真实窗口。
- `dump` / `status`：这是主要受益者。`title`/`minimized` 可以显示为 `retained@N`；`is_on_screen` 改成每代从 inventory 刷新，不再说谎。

**失败行为。** 空枚举、AX 错误、Space 读失败都只让「这一代没有新事实」，不删除、不覆盖、不降级为默认值。唯一删除依据是 session-wide CG inventory 的缺席。

**与 ADR-0032 的相容性。** 完全相容，且补上了它缺的那一半：ADR-0032 要求保留事实能说出**来源与取得时刻**；B 给每条保留事实加上读取代次。B **不是**「读不到就冻结、什么都不做」（ADR-0032 明确只部分采纳）：每个新代都会重新尝试，Space 变化、reconcile、事件都会推进代次，所以有明确的解冻入口。

**结论：推荐作为核心。**

### C. 按需局部读：只对布局/对账真正需要的窗口做单窗回退

**机制。** 在需要某个窗口 facts 的那一刻，用 `AXFocusedWindow` → `AXMainWindow`（identity 校验）读一个窗口，而不是等整代枚举。

**代价。**

- 每次 1–2 个属性读 + 一次 `read_facts`（~0.2 ms）。
- 如果把它放进**每一代**的 `capture`，会给所有非显示中 Space 的应用重新加上成本——而这正是我们想省的。
- 若做成一个独立的端口方法（如 `live_window_fresh`），调用方要记得选它，接口会变成「同一事实的两个读取入口」，违背 ADR-0032 的排序纪律。

**facts 新鲜度。** 对被读的那个窗口最好（操作时刻的 live fact）；但每个应用**至多一个**窗口，不能替代枚举。

**真正的适用面。** 只有一类：**应用在显示中 Space 上已有 on-screen 窗口，但这一代 `AXWindows` 仍为空**（Space 转场、AX 尚未恢复）。此时对「on-screen 且被 focused/main 命名」的那一个窗口做回退，可以把首见窗口的延迟分类从两代缩到一代。稳定状态下（应用没有任何 on-screen 窗口）不触发，成本为 0。

**对 `locate_window` / 布局 / 替身的影响。** `locate_window` 已用同一套 helper（`accessibility.rs:185–234`），不新增第二份实现；布局与替身只在这一代多一个窗口的 facts，没有语义变化；非显示中 Space 完全不受影响。

**失败行为。** 回退失败不写任何东西，retained 保持；候选只有在 `_AXUIElementGetWindow` 等于目标、且该 id 在本代 inventory 里 on-screen 时才接受。读失败不是「窗口没有」。

**结论：不作为核心；作为有界后续（限定在「on-screen 但未枚举」类、每 pid 每代至多一个窗口）。**

### D. 保持现状

**代价。** 系统调用与 B 相同（~22.7 ms AX + ~4.9 ms CG / 代，后台线程）。**新鲜度不可知**：`dump` 继续把旧标题/旧 on-screen 当现状；保留表继续不修剪；转场代没有恢复机制。`ca361e3f` 已经解决了「看起来像没有窗口」的诊断问题，但没解决「看起来像现状」的数据问题。

**结论：否决作为答案。** 现状是基线，不是语义。

### 汇总表

| 维度 | A 按 Space 分组 | B 保留 + 代次（推荐） | C 按需局部读 | D 现状 |
| --- | --- | --- | --- | --- |
| 每代新增系统调用 | +1 至 +2 次 Space 查询/窗口列表 | 0（可选 +1 次 managed spaces） | 转场类 +2 属性读 +1 facts | 0 |
| 能否让非显示 Space 的事实变新 | 不能 | 不能（但能说清旧到哪一代） | 一个窗口可以 | 不能，且说不出 |
| facts 新鲜度可见性 | 有（按 Space） | 有（按代次） | 有（单窗 live） | 无 |
| `locate_window` | 无关 | 不变 | 复用同一 helper | 不变 |
| 布局对账 | 不改就不需要 | 不变（current-only） | 转场首见窗口早一代可分类 | 转场延迟分类 |
| 替身截图 | 需要选桶 | 不变（不合并 retained frame） | 转场少一次几何回退 | 不变 |
| 失败行为 | Space 归因失败 → 未知桶 | 读不到只影响本代，不删不覆盖 | 失败 → retained 保持 | 静默沿用 |
| 结论 | 否决 | **推荐核心** | 有界后续 | 否决 |

## 3. 推荐方案与边界

### 3.1 语义合同

1. **inventory 是 session-wide 的。** 窗口存在性只由 CG `OptionAll` 回答；AX 永远不回答「窗口还在不在」。
2. **AX facts 的作用域是本代的 Displayed Space Set 并集。** 一代只能刷新这些 Space 上 on-screen 的窗口；其余窗口的 facts 不属于这一代。多显示器下这个并集是否等于 `AXWindows` 的实际过滤范围仍未验证（§6）。
3. **未枚举 ≠ 没有。** 保留上次 facts 并记下读取代次；不写入默认值，不把空读当失败，不把失败当缺失。
4. **字段按来源分开。** `RecentWindowSnapshot` 里 pid / app_name / `is_on_screen` / `is_hidden` 每代从 inventory 与 AppKit 刷新；title / frame / `is_minimized` 是 AX 事实，可以是 retained。CG bounds 本来就只存在 `Window` 里，不进这个投影。**`is_on_screen` 永远不 retained。**
5. **current 与 retained 不混用。** `live_window` / `live_windows` / `windows` 只暴露 current facts；retained 只通过 `recent_window_snapshot` / `latest_window_fact` 与诊断投影暴露。消费者若要用 retained 做判断，必须显式声明并接受 ADR-0032 的新鲜度排序。
6. **只有 inventory 读成功且证明缺席时才删事实。** AX 空、AX 错误、Space 读失败、权限缺失、inventory 读不到都不删保留项；`capture()` 整代失败时账本不动。
7. **不建 `window → Space` 归因缓存。** 窗口属于哪个 Space 是阅读时的 live fact（`spaces_of_window`），不是快照事实。快照只回答「这一代枚举到了没有」，不回答「这个窗口在哪个 Space」。
8. **每代每应用至多一次 `AXWindows`。** 预过滤只在一个结构上不可能有结果时跳过：该 pid 在本代 inventory 里**没有任何 on-screen 窗口**。此时 `AXWindows` 必然是空集，跳过不改变任何下游行为（这些窗口本来就不是 layout-writable）。**只有该 pid 仍拥有真实窗口（normal layer、≥50×50）时才记 `NoOnScreenWindow` 缺口**；菜单栏型 agent 没有窗口，跳过而不产生诊断。

### 3.2 什么时候退回保守行为

| 情形 | 行为 |
| --- | --- |
| CG inventory 读失败 | 整代 `capture_error`；不发布事实、不修剪账本；下代重试。 |
| Accessibility 权限缺失 | 同上；`AccessibilityDenied` 保持原语义。 |
| `AXWindows` 读错误 / 单窗 facts 读错误 | 该应用/窗口记错误，账本保持上一代；不产生 retained→current 的升级。 |
| 应用在显示中 Space 上有 on-screen 窗口，但枚举为空 | 记缺口；本代 retained；可选 C 只补 focused/main 一个窗口。 |
| 应用没有任何 on-screen 窗口 | 若它仍拥有真实窗口，记缺口（原因：不在显示中的 Space/最小化/隐藏不可区分）；跳过 `AXWindows`；账本保持。预过滤依赖 CG `is_on_screen` 的可靠性，见 §6；未验证前它只应是可独立回退的优化，不是正确性前提。 |
| Space 归因读不到（`spaces_of_window` / `managed_display_spaces`） | 快照本身不读 Space，所以账本与年龄不受影响；需要 Space 的读者保持既有保守行为——membership 读不到不改成员、不删槽位，`dump.visible` 记 `unknown` 并写诊断，绝不因为「读不到」把窗口判成「不在任何 Space」。 |
| Space 转场（CG 已 on-screen、AX 未恢复） | 不修剪、不把本代 skip 当永久；下一代重新按 inventory 判定；C 可有界补一个窗口。 |
| 多显示器 | `AXWindows` 的真实过滤范围未验证（见 §6）。**不做 per-Space 归因**；某窗口缺 facts 时标 retained/缺口，不猜 Space。 |
| 窗口在显示中 Space 但最小化/隐藏 | 保留 facts；布局已被 `is_on_screen` 拦住；恢复后的下一代重读。 |
| WindowID 被复用 | 账本在 inventory 缺席时删除；同一代内若 pid 变了，按 pid 识别为复用并删除；**同一 pid 内**的 id 复用仍不可区分（已知限制，记录不解决）。 |

### 3.3 诊断降噪（推荐，待 owner 定）

缺口仍然要记，因为它解释了「为什么这些 facts 是 retained」。但建议把「每代每应用一条 `Notice`」改成：

- 每代一条汇总（`count` + `pids`），级别 `Info`；或
- 仅当该应用拥有 Managed Window 时逐应用 `Notice`，其余 `Debug`。

理由：代数由事件驱动，长期停留在一个 Space 上会把同一现象重复成日志噪声；而缺口的价值在第一次出现和状态变化时，不在每一代。

## 4. 接口形态（签名级草案，不实现）

### 4.1 领域值类型

```rust
/// 一条窗口 AX 事实由哪一代快照读取。
///
/// 代次 = 快照发布的单调序号（现有 `WindowSnapshot::request_id`）。
/// `Current` 表示本代重读；`Retained` 表示本代枚举不到，沿用旧代。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFactAge {
    Current { generation: u64 },
    Retained { generation: u64 },
}

/// 上次发布的窗口事实。
///
/// 前四个字段来自当前 inventory / AppKit，每代刷新；后三个是 AX 事实，
/// 可能是 retained，由 `facts_age` 说明年龄。
#[derive(Debug, Clone, PartialEq)]
pub struct RecentWindowSnapshot {
    pub pid: ProcessId,
    pub app_name: Option<String>,
    pub is_on_screen: bool,
    pub is_hidden: bool,
    pub title: Option<String>,
    pub frame: Option<Rect>,
    pub is_minimized: bool,
    pub facts_age: WindowFactAge,
}
```

字段顺序与分组就是接口文档的一部分：**日期只覆盖 AX 事实**。

### 4.2 `spool-platform::window_snapshot` 内部

```rust
struct RetainedWindowFacts {
    facts: AXWindowFacts,
    read_generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumerationGapReason {
    /// 该应用在本代 inventory 里没有任何 on-screen 窗口。
    NoOnScreenWindow,
    /// 有 on-screen 窗口，但 `AXWindows` 成功返回空数组。
    EmptyOnScreenEnumeration,
    /// 枚举到一部分，但少于本代 on-screen 的真实窗口数（多显示器/静默遗漏）。
    PartialEnumeration,
}

pub(crate) struct WindowEnumerationGap {
    pub(crate) pid: ProcessId,
    pub(crate) real_windows: usize,
    pub(crate) on_screen_windows: usize,
    pub(crate) enumerated_windows: usize,
    pub(crate) reason: EnumerationGapReason,
}
// `PartialEnumeration` 只是诊断信号，不改变任何状态：`AXWindows` 可能包含
// 非真实窗口（例如 Notification Center 的 4 个面板、layer-0 记录为 0），
// 计数比较是「少于」的启发式，不是身份对照。不得据此删事实或猜 Space。

pub(crate) struct WindowSnapshot {
    // ...现有字段不变...
    /// 本代读到的 facts；只有 current。
    pub(crate) facts_by_window: HashMap<WindowId, AXWindowFacts>,
    /// inventory 里每个窗口的 facts 年龄；current / retained。
    pub(crate) facts_age_by_window: HashMap<WindowId, WindowFactAge>,
    pub(crate) enumeration_gaps: Vec<WindowEnumerationGap>,
}

struct SnapshotCacheState {
    // ...现有字段不变...
    /// 唯一账本：按 WindowId 保存 AX 事实与读取代次。
    recent_window_facts: HashMap<WindowId, RetainedWindowFacts>,
}
```

**`publish()` 的规则（签名不变）：**

```rust
fn publish(&mut self, request: RefreshRequest, snapshot: WindowSnapshot) -> bool
```

1. 旧代（`request.invalidation_epoch < self.latest_invalidation`）直接拒绝，账本不动。
2. 整代失败（`snapshot.capture_error.is_some()`，例如 AX 权限缺失或 CG inventory 读失败）：发布失败快照供 `current()` 返回错误，但**账本、年龄表与修剪全部不动**——空 inventory 不等于「所有窗口都不存在」。
3. 对 inventory 里的每个窗口：
   - 本代有 facts → 覆盖账本，`read_generation = request.id`，`facts_age = Current`；
   - 本代无 facts、账本有、且账本条目的 pid 与本代 inventory 同一 WindowId 的 pid 相同 → 保持账本，`facts_age = Retained { read_generation }`；
   - 本代无 facts、账本条目的 pid 不同 → 视为 WindowID 复用，删除该条目（不继承旧标题/frame）；
   - 本代无 facts 且账本无 → `facts_age` 不出现（dump 仍显示无事实）。
4. 对不在 inventory 里的 WindowId → 从账本删除（窗口不存在于整个会话）。这一条只在 inventory 读成功（规则 2 不成立）时执行。
5. `RecentWindowSnapshot` 用 `snapshot.windows_by_id` 的当前 `is_on_screen` / `app_name` 与当前 `hidden_by_pid` 组装，AX 字段取账本。
6. `facts_age_by_window` 由 `publish()` 在一次原子步骤里建好：`capture()` 不知道代次，也不填它；`publish()` 对每个 inventory 窗口判定 `facts_by_window` 命中 → `Current { request.id }`，否则查账本 → `Retained { read_generation }`，再写回 `snapshot` 后 `Arc::new`。这样年龄与这一代的事实一起发布，读取方不会看到「新快照 + 旧年龄表」。

**`capture()` 的预过滤（签名不变）：**

```rust
// 在 for pid in pids 里，读完 hidden 之后：
if !has_on_screen_window(&windows_by_pid, pid) {
    let real = real_window_counts.get(&pid).copied().unwrap_or(0);
    // 菜单栏型 agent 没有真实窗口：跳过，但不算缺口。
    if real > 0 {
        enumeration_gaps.push(WindowEnumerationGap {
            reason: NoOnScreenWindow,
            real_windows: real,
            on_screen_windows: 0,
            enumerated_windows: 0,
            ..
        });
    }
    continue; // 不调用 accessibility::window_elements
}
let elements = accessibility::window_elements(pid)?;
```

判据只用本代 CG inventory 的 `is_on_screen`，不额外读 Space。

**可选 C（后续票，签名不变）：**

```rust
// window_elements 为空、缺口为 EmptyOnScreenEnumeration、且该 pid 本代有
// on-screen 真实窗口时：
if let Some((window_id, element)) = accessibility::on_screen_focused_or_main(pid) {
    if windows_by_id.get(&window_id).is_some_and(|w| w.is_on_screen) {
        if let Ok(facts) = accessibility::read_facts(&element) {
            facts_by_window.insert(window_id, facts);
        }
    }
}
```

`on_screen_focused_or_main` 是 `single_window_fallback` 的「不指定目标 id」变体，复用 `first_matching_candidate` 与 `_AXUIElementGetWindow` 校验；仍然每个 pid 至多一个窗口。

### 4.3 端口 seam：不变，收紧语义

`WindowReading`（`ports.rs:190–277`）的签名**一个都不改**：

- `windows` / `window_rects` / `window_hit_test_order`：不变。
- `live_window` / `live_windows`：不变，doc comment 明确「只返回 current facts；retained 不出现」。
- `recent_window_snapshot`：返回值多一个 `facts_age` 字段。
- `latest_window_fact`：不变，明确它是 retained fact。
- `prepare_window_snapshot` / `ensure_window_snapshot` / `commit_window_snapshot`：不变。确定性测试的主 seam 不受影响。

**为什么不加 `window_fact_age(window_id)`。** 第二次查询可能落在另一代，接口会自己和自己矛盾；年龄必须与值同体。也不加 `live_window_with_facts_age`：那会让调用方在「旧值但带标签」与「新值」之间做选择，而现有消费者没有一个需要 retained 的 AX 事实。

**`SystemDesktop` 内部要改什么（公开签名不变）。**

- `WindowReading::recent_window_snapshot` 的返回值多一个 `facts_age` 字段，其余方法体只改取值来源：`live_window` / `live_windows` 仍读 `facts_by_window`，`recent_window_snapshot` 读账本。
- `EnumerationGapReporter` 的文案与字段改用 `EnumerationGapReason` / 计数；报告时机仍由 `request_id` 代次约束。
- `WindowSnapshotCache` 的 `prepare` / `ensure_ready` / `commit` / `invalidate` 签名与语义不变；账本只在 `publish` 里更新，因此被拒绝的旧代不会污染年龄或修剪。

**测试影响。** 守护进程与 testkit 的 fake 只需补一个 `RecentWindowSnapshot` 字面量字段（`engine_host/tests.rs:417` 一处；`spool-testkit` 不构造它）；平台内部有三处 `window_snapshot::WindowSnapshot` 测试字面量与两处 `WindowEnumerationGap` 字面量。全部落在 `#[cfg(test)]` 内，按仓库契约不构成 runtime change，也不改变任何确定性测试的语义。新增的平台内部纯函数（`enumeration_gap`、`facts_age`、`has_on_screen_window`）可以直接单测，不需要真实 AX。

### 4.4 IPC / CLI

`DumpWindow`（`protocol.rs:275–302`）新增一个可选字段：

```rust
/// AX 事实的代次；`None` 表示没有 AX 事实可展示。
pub facts_age: Option<DumpFactAge>,

#[derive(Serialize, ...)]
pub struct DumpFactAge {
    pub generation: u64,
    pub retained: bool,
}
```

- 只影响 Rust CLI（`crates/spool-cli/src/dump.rs`），没有 Swift 消费者。
- 打印建议：retained 的标题后缀 `~`，详细信息里显示 `facts@N`；`onscreen` 用当前 inventory 值。
- `DumpWindow.onscreen` 的注释（`protocol.rs:289–292`）要改：它现在描述的「其它 Space 的窗口仍可能是 `onscreen=yes`」是保留投影造成的，不是 CG 的语义；刷新后该组合会显著减少。`visible` 的三态逻辑不变。
- 现有 JSON 消费者按可选字段处理，不破坏 schema。

### 4.5 确定性测试清单

1. 显示中 Space 的窗口在本代 → `Current`；非显示中 Space 的窗口 → `Retained@上一代`。
2. retained 投影的 `is_on_screen` 跟随当前 inventory 翻转，不跟随 retained。
3. 窗口从 inventory 消失 → 账本删除；同 id 的新窗口不继承旧事实（pid 变了时同一代也能识别）。
4. AX 读错误 / 空枚举不覆盖账本；`facts_age` 保持 retained。
5. 旧代 publish 被拒绝（invalidation epoch 落后）→ 账本、代次、修剪都不变。
6. 整代失败（CG / AX 权限）→ `current()` 返回错误，账本与保留事实完全不修剪；恢复后的第一代仍能给出 `Retained@旧代`。
7. 预过滤：pid 全部 off-screen → 不调用 `window_elements`；任一 on-screen → 照常调用（用可注入的枚举计数或纯函数单测）。
8. 缺口原因：`NoOnScreenWindow` / `EmptyOnScreenEnumeration` / `PartialEnumeration` 三态各自成立。
9. （C，若实现）on-screen + 空枚举 → 至多尝试一个候选且 identity 匹配；off-screen → 不尝试。
10. `dump` 的 `onscreen` 与 `facts_age` 在「窗口切到别的 Space」后仍一致（保留标题，刷新 on-screen）。

## 5. 每代系统调用账（推荐方案）

| 项 | 现状 | B | B + 预过滤 | B + 预过滤 + C |
| --- | --- | --- | --- | --- |
| CG OptionAll | 1 次 | 1 | 1 | 1 |
| `AXWindows` | 每个 inventory pid 1 次 | 同 | 只有有 on-screen 窗口的 pid | 同 |
| `AXHidden` | 每个 pid 1 次（保留，用于隐藏态） | 同 | 同 | 同 |
| 每窗口 facts | 显示中 Space 的窗口 × ~10 属性 | 同 | 同 | 同 + 转场类 1 个窗口 |
| Space 查询 | 快照不读 | 0（不建归因） | 0 | 0 |
| 每代 AX 整代实测 | 22.7 ms 中位 / 33.2 p95 | 不变 | 少掉「结构上必空」的应用读（每个 ~75–200 µs，含长尾） | +~0.2 ms，仅转场代 |

在 CG on-screen 可信的前提下，预过滤不改变正确性：它跳过的窗口在 CG 里是 off-screen，本来就不是 layout-writable，也不在任何布局写入的目标集合里；最坏情况只是少了一次对「必然为空」的枚举的确认。这条前提本身要先过 §6 的真机对照，所以 §8 把它排成可独立回退的一步。

## 6. 真机与未验证事实

- **多显示器下 `AXWindows` 的过滤范围未验证。** 诊断只在单显示器上钉死了「跟随活动 Space」。若 macOS 27 只枚举焦点显示器的 Space，那么「显示中的 Space 集合」是并集的说法就不成立，另一块显示器的可见 Space 每代都会报缺口/retained。本规格的合同在这种情况下仍然安全（不猜 Space、不删事实），但会产生持续的缺口噪声，并可能让那块屏的首见窗口延迟分类。**需要一条双屏真机 case**：两块显示器各显示不同 Space，应用在两边各有一个窗口，断言：不出现永久缺口、不把非焦点屏的窗口标成 `Current`。
- **CG `kCGWindowIsOnscreen` 的可信度有一次相反记录。** `.scratch/standin-spaces/issues/10-restore-misses-tiled-windows.md:324` 记录过 CLI 进程下 `OptionAll` 一开始只报 2/60 个 `onscreen=true`、激活几个应用后变成 6/60，并因此认为该标志不可靠。本次诊断的受控回路则显示它与 `AXWindows` 的枚举范围一致。两者的差别可能在进程权限、采样时刻与「窗口是否被激活过」，本机没有钉死。**预过滤因此必须先在真机上验证**：对每次被跳过的 pid，记录「若调用 `AXWindows` 是否会非空」的对照（临时诊断或 probe），跨几次 Space 切换比较；出现一次反例就不启用预过滤，只保留 B 的语义。`is_on_screen` 作为 `dump.onscreen` 的刷新源也要带着这条 caveat 读：它至少不比 `visible` 已经在用的 live 值更旧。
- **最小化/隐藏是否同样被 `AXWindows` 排除**：诊断只有相关证据，没有受控实验。本规格不依赖它——这些窗口在 CG 里就是 off-screen，布局门本来就不写它们。
- **`AXMinSize`/`AXMaxSize` 在本机永远 `-25205`**（survey 结论 3），是既有的每窗口浪费；不属于本规格，但 C 落地时应顺手确认 `read_facts` 是否已按「探测一次即记住不支持」处理。
- **系统版本**：27.0.1（26A434），单屏。升级后重跑诊断 §5 的回路。

## 7. 待 owner 拍板

1. **推荐方案是否采纳为方向**：B（保留 + 代次）+ 预过滤为核心，C 作为有界后续。若 owner 更希望一次到位把 age 折进 `LiveWindow`（更深的值类型，但约 19 处构造点与所有 `live.title`/`live.is_minimized` 访问要改），本规格的语义合同不变，只把 §4.1 的字段位置换掉。
2. **retained 事实的可见范围与寿命**：只进 `recent_window_snapshot` / `dump` / 诊断（本规格推荐），还是允许布局侧在「current 缺失」时显式读取 retained（会让 ADR-0032 的排序进入每个调用点）；以及是否要给 retained 设一个最大年龄（例如跨 N 次 Space 激活后降级为「没有事实」）——本规格推荐不设上限、只标注代次，因为代次已经足够让消费者判断。
3. **缺口诊断的级别**：逐应用 `Notice`（现状）vs 每代汇总 `Info` + 可选逐应用 `Debug`（§3.3 推荐后者）。
4. **C 是否与本规格同批实现**：它只影响转场代的首见窗口分类，不实现也不会产生错误，只是多等一代。
5. **双屏探针是否作为实现前置**：若 owner 认为多显示器风险不可接受，先补真机 case 再改代码；否则按「合同安全、噪声待观察」推进。

## 8. 实现顺序建议（供后续拆票，不是 ticket）

1. **账本与投影**（纯 B）：`WindowFactAge` + `facts_age`、账本代次、inventory 字段刷新、修剪、失败代保护，以及 §4.5 的 1–6。用户可见结果：`dump` 的 `onscreen`/`title` 不再把旧值当现状，窗口 id 复用不再继承旧事实。
2. **缺口原因与降噪**：`EnumerationGapReason`、计数、每代汇总（§3.3）、§4.5 的 8。
3. **预过滤**：先做 §6 的真机对照，通过后启用；用户可见结果：Space 切换/对账延迟不因注定为空的 AX 往返变差。它必须能单独回退。
4. **可选 C**：转场代的首见窗口早一代分类；不影响错误率，只影响一次切换后的收敛速度。

按 `docs/agents/feature-slices.md`，真正拆票时每张仍要是用户可见的纵向切片；上面只是实现依赖顺序，不是 ticket 边界。

## 9. 不在范围

- 改布局、Write Protocol、对账顺序、焦点采纳或 Scheduler 语义。
- 为每个 Space 预建快照或预建 Known Space。
- 用未文档化 API 替代 `AXWindows`（`_AXUIElementCopyWindowList` 在 macOS 27 不存在；`AXUIElementCopyElementAtPosition` 只适合最后兜底）。
- Electron 的 `AXManualAccessibility`（对别的进程写入，不属于快照的隐式副作用）。
- 全局时间戳/统一时钟；代次仍以快照发布序号为准（ADR-0032 已否决全局时钟）。
- observer 重注册（`ca361e3f` 已完成）。
- 替身截图的 Space 归属与重建（ADR-0024/0028 不变）。

## 10. 实现状态（ADR-0034 落地）

按 §8 的顺序 1、2 已实现，3 实现但默认关闭，4（可选 C）未实现。

- **账本与投影**：`RecentWindowSnapshot.facts_age: WindowFactAge`；`SnapshotCacheState.retained_window_facts` 是唯一账本（`pid` + `AXWindowFacts` + `read_generation`），只在被接受的代上更新；`WindowSnapshot.facts_age_by_window` 由 `publish()` 与事实一起原子发布。`is_on_screen` / `is_hidden` / `pid` / `app_name` 每代从 inventory 与 AppKit 刷新，`title` / `frame` / `is_minimized` 可 retained。整代 `capture_error` 不修剪账本；成功 inventory 的缺席才删除；同一 WindowID 换了 pid 按复用删除。
- **布局边界**：`live_window` / `live_windows` / `windows` 只读 `facts_by_window`（current）；retained 只出现在 `recent_window_snapshot`、`latest_window_fact` 与 `dump`。
- **缺口与降噪**：`EnumerationGapReason` 三态（`NoOnScreenWindow` / `EmptyOnScreenEnumeration` / `PartialEnumeration`）；诊断改为每代一条汇总 `Notice`（`count` + `pids`）+ 每应用一条 `Debug`。**owner 复核项**：§3.3 的另一半「只对拥有 Managed Window 的应用发 `Notice`」需要引擎把纳管集合传给 reporter，本次未做；若 owner 要逐应用 `Notice`，改 reporter 的级别与筛选即可，语义不变。
- **AX 预过滤**：`SKIP_OFFSCREEN_AX_ENUMERATION = false`。启用条件即 §6：先做跨 Space / 双屏真机对照，确认 CG `kCGWindowIsOnscreen` 与 `AXWindows` 范围一致且无反例；它可单独回退，不影响账本语义。
- **多显示器**：仍未验证（§6）。合同在不验证时也安全：不猜 Space、不删事实、非焦点屏窗口标 retained；表现是持续缺口与一次切换后的延迟分类。
