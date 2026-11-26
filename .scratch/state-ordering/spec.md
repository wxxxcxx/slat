# 状态一致性：新事实优先、结果不回退、失败向前

> **Status:** `needs-info`（V3 已裁决，同日复议修订为按期望 frame 比对并实现于 `e7cf2e43`；其余[开放裁决](#开放裁决与已裁决记录)待 owner 逐条拍板）
> **来源：** owner 原则「操作尊重现有真实状态，每次操作，不回退结果，失败交由下次用户或程序下次处理」；
> 已修复的样例 `637437f6`；对焦点/Space、布局写入、最大化、替身、overlay/backdrop 的后台路径审计。
> **决策记录：** [ADR-0032](../../docs/adr/0032-newer-facts-win-and-operations-are-not-rolled-back.md)
> **审计：** [audit.md](./audit.md)

## 原则

Spool 的后台 pass 不得让旧事实压过新事实，不得撤销已经生效的用户操作结果，失败时必须留下诊断与
下一次处理入口。三条约束的可检验表述见 ADR-0032。

## 术语

- **Live Fact（实时事实）**——操作或事件发生那一刻同步读到的事实：`focused_window_now`、
  `spaces_of_window`、WindowServer bounds（`window_rects`）、`displays`。读失败 = 事实缺失，
  不等于"没有变化"。
- **Retained Fact（保留事实）**——后台维护的最后已知事实：`recent_focused_window`、
  `latest_window_fact`、`LayoutMemory`（effect / limits）、`SpaceAffinity` 的绑定状态、
  `maximize_exits` / `pending_maximize_standin_dismiss` 这类待办意图、每个 Space 的
  `focus_owner`。
- **Freshness（新鲜度）**——允许覆盖的依据 = **来源** + **取得时刻**。已有先例：窗口过滤时
  CG bounds 优先于 AX frame（`crates/spool-domain/src/window.rs:379`）。快照代次
  （`invalidation_epoch`）与替身 generation 已经是两种可用的"时刻"。

覆盖点必须能回答两个问题，否则不许覆盖：

1. 我读到的是 Live 还是 Retained？
2. 如果是 Retained，我凭什么说它不比用户刚才那次操作旧？

## 判定清单

评审任何后台路径（reconcile、重建、纠偏、重试、呈现）时逐条问：

1. 这个读是 Live 还是 Retained？调用点能否指出它的来源与代次？
2. 写出前是否读过实时事实？写出后是否有验证？验证失败会不会留下重试意图，而不是被静默丢弃？
3. 这个 pass 会不会改变用户刚完成的操作结果（命令、手势、控制按钮、被采纳的实时事实）？如果会，
   它依据的是不是一条**更新的真实事实**？
4. 读失败 / 写被拒 / 被应用夹取 / 平台拒绝，是否都有诊断？是否都有下一次处理入口？有没有被当成
   "已到位"或"已完成"计数？
5. 派生状态（Focus Owner、`current_space`、rect、snapshot target、能力缓存）是否只在有事实依据时
   改变？pass 中途退出时会不会留下没有事实依据的残值？
6. 同一个事实有多个写入者时，有没有来源 + 序列/代次？较旧的一方会不会后写？
7. 用户的显式操作结果是否在任何自动路径里被回滚？回滚前拿到了比操作更新的真实事实吗？
8. 测试是否覆盖"更新事实到达"的**时序**，而不只是两种终态？

## 边界：第 3 条的反例（允许的"向前"）

- 窗口关闭 / 从 Space 移走 → 对账把它从 Window Chain 移除。
- 显示器变化 → 用新的 `visibleFrame` 重建布局（ADR-0023：不跨拓扑续命旧 frame）。
- Space 切换 → `current_space` 跟随可见事实更新。
- 用户再次执行 Manual Reconcile / 再次按 Maximize / 再次按控制按钮 → 新的用户动作重新处理。
- 焦点事实读不到 → 保留上一个 Focus Owner、报一次诊断、做有界重试（`engine_host.rs:3363`）。

**灰区**（需 owner 裁决，见下）：`restore_follow_source`
（`crates/spool-daemon/src/engine_host.rs:1921`）在一次 follow 失败后把视口切回源 Space。撤销的是
"跟随"这个动作，不是移动结果，但用户看到的是视口被搬回去。

## 范围

- 焦点与 Space：`check_and_update_focus`、`adopt_focus_fact`（live 与 retained 两条入口）、
  `SpaceAffinity`、`current_space` 更新、`focus_display_id` / `suppressed_system_focus`。
- 布局与写入：`LayoutPass`、`apply_interactive_layout`、`LayoutMemory`、`LayoutFactsUnreadable`、
  Manual Reconcile 的 `Retrying` 与计数、frame 读回与重试。
- 最大化：进入 / 退出 / park 恢复、`maximize_exits`、`pending_maximize_standin_dismiss`。
- 替身：重建、矩形两级收敛、abandon、截图刷新、stand-in Space 对账。
- overlay / backdrop：`SpaceAffinity` 的绑定与重建、隐藏/退休、输入形状更新。
- 探针（`SPOOL_SYSTEM_PROBE_*`、`SPOOL_E2E_*`、`SPOOL_DEBUG_POINTER`）：**只记录，不修**，
  见 audit 的「探针」一节。

**非目标**：不改变 ADR-0008 的只读事实 port 边界；不在本切片引入全局时钟；不重写 Manual
Reconcile 的语义；不为"失败"新增用户可见 UI。

## 与既有 ADR 的关系

- **ADR-0006 修订五/七**假设"应用拒绝的写入会继续产生 dirty fact，因此每个后续 settled pass
  都会再试"。该假设与 ADR-0014 §4 的回声抑制直接冲突：抑制掉的正是这些 fact。
  audit 的 V3 记录了这个洞。owner 先裁决维持现状、不补延迟验证；同日读过
  `.scratch/wm-research/window-management-comparison.md` §3.2 后复议推翻，改为按期望 frame
  比对并实现于 `e7cf2e43`（见
  [ADR-0014 §4](../../docs/adr/0014-event-paths-must-not-observe-themselves-or-block-input.md)
  「修订一」）。
- **ADR-0014 §4** 接受"最终一致性由无关事件 / Session Window Set Observer / Manual Reconcile
  保证"。Session Window Set Observer 只比较 `(窗口, is_on_screen)`（`engine_host.rs:3576`），
  不覆盖 move / resize，因此它不能兜住被夹取的 frame。
- **ADR-0023** 定义了 Maximize 的生命周期退出（含显示器拓扑变化），但没有说明这条意图能存活多久；
  audit V1 正是"意图跨过了整个空闲期"。
- **ADR-0024** 的"错 Space 就销毁重建"是约束 1 的正例：不把旧绑定当作仍然有效。
- **ADR-0010** 的 Manual Reconcile 是约束 3 的显式用户入口。

## 开放裁决与已裁决记录

每条都写成"现状 / 为什么有争议 / 需要 owner 选什么"。裁决后在原编号上更新结论并拆票；已裁决
条目保留编号，避免既有引用失效。

1. **回声抑制（audit V3）。已裁决，2026-11-25；同日复议修订为按期望 frame 比对。** 现状：
   写入后 100ms 内的同窗口几何事实曾按窗口与事实类型直接吸收，不置脏、不验证。争议：ADR-0014
   §4 明确接受这个代价换输入延迟，但 ADR-0006 修订五依赖这些事实触发重试；应用夹取写入因此可能
   停在错位 frame，直到无关事件或 Manual Reconcile。
   **原裁决（2026-11-25，已被取代）：** 维持现状，不补延迟验证（原选项 B 不做）。理由是应用没
   照办时用户看得见窗口没动、可以再操作，下一次用户操作或后续对账会带来新事实并纠正。
   **修订（2026-11-25，实现 `e7cf2e43`）：** owner 读过
   `.scratch/wm-research/window-management-comparison.md` §3.2 后推翻原裁决，改为抑制窗内按
   WindowServer frame 与写入期望 frame 比对（原点 1pt、尺寸 2pt）：一致才吸收；不一致丢弃该轮、
   置脏并报 `Notice`；期望缺失或读不到保守吸收并标出证据状态。详见
   [ADR-0014 §4](../../docs/adr/0014-event-paths-must-not-observe-themselves-or-block-input.md)
   「修订一」。
2. **实时焦点读失败时，Maximize 是否可以用旧快照作为目标（audit V11）。**
   `system_focused_managed_window`（`engine_host.rs:1348`）在 live 读失败时回退到最近发布的
   generation，再回退到引擎 Focus Owner。选项：A) 保持"宁可作用在旧焦点上也别无反应"；
   B) 严格按约束 3——拒绝本次按键并报诊断，等下一次用户动作。
3. **Maximize 退出是否可以继续用 `LayoutMemory::known_limits`（audit V12）。**
   退出不阻塞是 ADR-0023 的目标；但 `known_limits` 可能比窗口当前约束旧。选项：A) 保持现状，
   依赖 CG bounds 读回自愈；B) 退出前做一次 cheap bounds 读，发现不符就只置脏不落写。
4. **`focused_window()` 返回 `Ok(None)`（没有应用持有焦点）时，Focus Owner 是否要清空
   （audit V13）。** 现状保留旧 owner 并只刷新 backdrop。选项：A) 保留（现行为）；
   B) 清成 `FocusOwner::None` 并让 backdrop 跟随真实的"桌面焦点"。
5. **`restore_follow_source` 是否算自动回滚（灰区）。** 选项：A) 保留（跟随失败回到源 Space 是
   对用户视口的恢复）；B) 不再切回，只报 `MovedFollowFailed`。
6. **`maximize_exits` 意图的生存期（audit V1）。** 修复方向已明确（按触发时刻的 Space 集合限定），
   但需要确认：显示器变化时**没有**正在 Maximize 的 Space，是否还要记住这次变化？

## 票

按机制拆，一票一个 worker，见 [`issues/`](./issues/)：

- [01](./issues/01-maximize-lifecycle-exit-scope.md)：生命周期退出只作用于触发时刻已存在的 Maximize。
- [02](./issues/02-focus-adoption-after-membership-change.md)：成员变化后仍要采纳实时焦点。
- [03](./issues/03-retained-focus-ordering.md)：两个 live focus reader 之间要有代次排序。
- [04](./issues/04-standin-resize-deferral.md)：宽限期跳过的 resize 不得上报成功。
- [05](./issues/05-standin-rebuild-snapshot-target.md)：重建替身时重算截图目标。
- [06](./issues/06-reconcile-completion-accounting.md)：失败趟不得计入完成数。
- [07](./issues/07-current-space-restore-residue.md)：多屏对账结束后不得留下遍历残值。
