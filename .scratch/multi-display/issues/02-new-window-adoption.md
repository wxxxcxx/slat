# 02: 新窗口在它实际归属的 Space 里被纳管

Status: resolved

Blocked by: 01（归属显示器只有一条推导规则）

Requires: none

**需要构建：** 当一个窗口由 B 屏报告、而引擎当前 Space 属于 A 屏时，窗口被纳入它 live Space 归属所指向的 Visible Space 链，而不是被插进 A 屏的链；Spool 不为了“纠正归属”移动这个窗口。平台的按屏枚举是按 CG bounds 相交过滤的，所以判定不能只用几何。本票按 spec Q3/Q13 的推荐默认实现；答复改变默认时随之修订。

- [x] 纳管判据是 live `spaces_of_window` 与各屏当前 Visible Space 的交集，不是 `bounds ∩ display.frame`。
- [x] 用两份 fake 显示器与两串 Space，构造“引擎当前在 A 屏 Space、新窗口 live 归属 B 屏 Space”的一趟对账；断言窗口进入 B 屏 Visible Space 的链，A 屏链不变。
- [x] 构造 bounds 同时与两块屏相交的窗口；断言它只进入一个 Visible Space 的链，不出现双链成员。
- [x] 构造 live Space 归属为空（不可见 Space）的窗口；断言不纳管、不写几何，并留下诊断。
- [x] 构造 live Space 归属不可读的窗口；断言只用几何提示纳管，且诊断标明这是回退（ADR-0032：不可读不是“不存在”）。
- [x] 断言首次纳管不写窗口位置（记录型 writer 零几何写入）。
- [x] 布局按窗口归属屏的 `visibleFrame` 计算，而不是引擎当前 Space 的屏。
- [x] 同一窗口的归属在两趟对账之间不变时，链位置稳定，不被两块屏来回搬。

## Answer

**判定规则（纯值）。** `crates/spool-domain/src/display.rs`：

```rust
pub fn visible_space_for_window(displays: &[DisplayInfo], window_spaces: &[SpaceId]) -> Option<SpaceId>;
pub fn geometry_hint_display(displays: &[DisplayInfo], bounds: Option<Rect>) -> Option<&DisplayInfo>;
```

`visible_space_for_window` 把窗口的 live Space 清单与“某块屏当前显示”的集合求交：空 → `None`（不可见 Space，不纳管）；恰好一个 → 它；多于一个（Space 过渡会同时报源与目标）→ 正在显示其中之一的**活动**屏的 Space，其余按归属屏 `DisplayId` 稳定排序，保证两趟对账给出同一个答案。`geometry_hint_display` 只在归属不可读时用，取与窗口 bounds 相交面积最大的屏，面积相同按 `DisplayId` 破平，所以回退也不会在两块屏之间抖动。两者都只吃 domain 值，不含 `CGRect`/`CGDirectDisplayID`。

**纳管路径（`spool-daemon`）。** 平台 `windows(..., Some(display))` 是按 CG bounds 相交枚举（`system_desktop.rs` 的 `rects_intersect`），所以它只当候选集：

- `current_managed_live_windows(space, display, inventory)` 逐窗口调用 `window_belongs_to_visible_space`：`Ok(Some(spaces))` 必须恰好归属 `space` 才进入本 Visible Space 的链；交集为空 → 不纳管并记 `"window on a Space that is not visible"`（Notice，带 `window`/`spaces` 字段）；`Ok(None)`/`Err` → 几何回退，只有 `geometry_hint_display` 指向本屏才纳管，并记 `"window Space membership unreadable"`（Notice，带 `fallback = display geometry` 与失败原因）。
- `sync_visible_spaces_with_snapshot` 用**同一次** `displays()` 读数同时算出 Visible Space 与判定用的 inventory，`adopt_space_if_needed`/`reconcile_membership` 都接收它。命令路径（`switch_space`、`moveContainerToDisplay --follow`）在平台切换后 inventory 还停在旧 Space，改用 `inventory_after_space_activation` 把刚建立的那一对 pin 住。
- `reconcile_membership` 里“已在本链但 live 归属指向别处”的窗口，目标 Space 由 `visible_space_for_window` 决定（不再 `spaces.first()`，过渡期首个可能是源 Space），插入用的 bounds 换成 `owner_display(inventory, target)` 的 `visible_frame`；全局 initialized-Space 补插同样只插进归属的那个 Visible Space，bounds 同样按归属屏取。
- Spool 不搬窗口：纳管只写布局记忆，几何写入仍由布局趟完成；若窗口已在归属屏的布局目标上，`LayoutWindowStatus::Skipped(AlreadyAtTarget)` 使它零写入。

**双 fake 显示器测试（`engine_host/tests.rs`，都用 `ignore_space_filter_for_display_enumeration` 模拟真实的按几何枚举）。**

| 场景 | 测试 | 断言 |
| --- | --- | --- |
| A 屏 Space 在跑、新窗口归属 B 屏 Space | `a_new_window_joins_the_visible_space_its_live_membership_names` | `window_space(new) == 2`，A 链仍只有原窗口，新窗口按右屏 `visibleFrame` 落位 |
| bounds 同交两块屏 | `a_cross_display_window_joins_only_one_visible_space_chain` | 只进 Space 2，Space 1 树为空 |
| live 归属为空（不可见 Space） | `a_window_on_an_invisible_space_is_not_adopted_and_is_diagnosed` | 不纳管、帧不变、`writes == 0`、有 `"window on a Space that is not visible"` |
| live 归属不可读 | `an_unreadable_membership_falls_back_to_geometry_and_says_so` | 按右屏几何纳管进 Space 2，诊断 `fallback = display geometry` |
| 首次纳管零几何写入 + 归属屏可见框 | `first_adoption_writes_no_geometry_and_uses_the_owner_display_frame` | `writes == 0`，帧保持右屏布局目标 |
| 两趟对账间归属不变 | `a_stable_owner_keeps_its_chain_and_geometry_across_passes` | 仍 Space 2、A 链为空、两次 `request_reconcile` 零新写入 |

domain 层另有 `visible_space_for_window_*`（唯一交集 / 无可见交集 / 活动屏优先 / `DisplayId` 稳定破平）与 `geometry_hint_*`（最大重叠 / 相同重叠破平 / 无 bounds / 不相交）共 5 个测试。

**单屏行为逐项不变。** 既有测试没有一条被改写或删除：`cargo test --workspace` 全绿（`spool-domain` 261、`spool-daemon` 429，其余 crate 同前），新增测试只增加声明；`./scripts/check` 的 test-ledger 校验通过。单屏下 `visible_space_for_window` 的候选集至多一个、`geometry_hint_display` 只有一块屏，因此每条路径都退化成原来的“唯一显示器”行为。

**验证。** `cargo test --workspace`、`swift test --package-path .`（15 tests / 3 suites）、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全通过。`./scripts/test-system` 首次失败是环境原因（机器上主仓库的 Spool daemon 接管了 probe 的 fixture 窗口，helper 启动时已被停到屏外角落 1919,1048）；经协调者授权临时 quit 主仓 daemon 后重跑，`system_probe=passed`、`system probe cleanup: no orphaned daemons, helpers, or temporary bundles`，随后已把主仓 daemon 原样起回（Managed 4 / Focus #74 / Space #1 与原来一致）。

**未验证。** 本机只有单屏，双屏下的真实落点、跨屏边界窗口的 bounds 报告与 Space 过渡期的多报形状仍需双屏真机（spec `RM-DISPLAY-*`），这里只给确定性结论。

**提交。** 实现与上面这份 Answer 在同一个提交：`fix: adopt new windows into their live Space's Visible Space`。
