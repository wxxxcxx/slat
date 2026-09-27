# 缺陷修复验收 — 2026-09-25

范围：实施 [整体代码审查 2026-09-25](whole-code-review-2026-09-25.md)「后续工作边界」的 4 项。
验收标准（用户 2026-09-25 确认）：mock 测试全绿 + 每项新增回归在旧代码上失败。真机验收不在本次。

基线 `72e1eb3`（`main`）。四项写入文件集合互不相交，由 4 个 OMP worker 并发实施；
本报告的证据由验收方独立复算，不转述实施方结论。

## 结果

| 项 | 优先级 | 结论 | 独立证据 |
|---|---|---|---|
| F1 退出恢复把原生快照当 padded 目标 | P1 | **修** | 回退生产修复后 2 条回归失败，缩窄复现为 `(124,94)-(616,486)` |
| F2 已终结焦点请求永久阻断自动层叠 | P2 | **修** | 回退后 1 条回归失败，raise 顺序为空 |
| S1 Lua 启动握手不可取消 | P2 | **修** | 摘掉 `claim()` 守卫后回归失败（守卫承重） |
| S2 ARCHITECTURE 陈旧持久化描述 | P3 | **修** | 残留断言清零；mermaid 用真解析器验证合法 |

## F1 · 退出恢复的坐标空间

**修法。** 退出恢复全程改在 **native** 空间决策，换算只在 `WindowApi` 的两个边界各出现一次：
`restore_frame` 写入 `set_frame(padded_frame(target, padding))`、读回立刻 `native_frame(frame, padding)`；
`restore_launch_windows` 的 `current` 改为 `native_frame(window.update_frame(), padding)`。
`fit_frame`/`nearest_viewport` 算法、退出政策、准入闸门、落盘均未动。

**顺带修好一处同源隐患。** 无快照分支此前把 padded 的 `current` 直接交给吃 native 边界的
`nearest_viewport` 与 native 的 `viewport` 比较；现在同一空间，不再有隐含错位。

**验收方复算。** 仅回退 `src/ecs/exit_restore.rs`（保留测试）后：

```text
exit_preserves_native_frame_with_nonzero_padding ... FAILED
  left:  Some(IRect { min: IVec2(124, 94), max: IVec2(616, 486) })
 right:  Some(IRect { min: IVec2(120, 90), max: IVec2(620, 490) })
exit_reports_the_native_startup_frame_in_the_padded_space ... FAILED
```

缩窄恰为 `2×padding`：`min +4/+4`、`max −4/−4`，与 [05 号票](../../wayfinding/runtime-state/issues/05-exit-restore-padding-space.md)
记载的机制一致。修复后 22 条 `exit_restore::` 用例全通过。

**边界。** padding 为 0 时两空间重合，既有用例逐字不变（`exit_` 33 条、`layout::` 103 条全通过）。

## F2 · 层叠闸门的 pending 判定

**修法。** `reconcile_tiled_stacking` 的 `snapshot.requested.is_some()` 改为既有 predicate
`snapshot.requested_entity()`（已按 `FocusRequest::pending()` 过滤）。`resolving` 闸门与终态诊断保留。
与 `src/ecs/workspace.rs:1188` 写法统一，未新增包装层。

**验收方复算的两项前提。**
1. `self.requested` 全仓只在 `admit` 赋 `Some`，**无任何清空路径**（`grep "requested = None|requested\.take()"` 无命中）
   → 旧闸门一旦有请求就永久生效，缺陷成立。
2. 合同测试覆盖全部六态：`Accepted/Blocked/Unconfirmed` → `Some(entity)`；
   `Confirmed/Yielded/Invalidated` → `None`。不是只钉 `Confirmed` 一条。

**验收方复算。** 回退 `src/ecs/focus/stacking.rs` 后 `completed_focus_does_not_disable_stacking` 失败，
`left: []` / `right: [0, 3, 2]`，且前置的 `confirmed` 断言先通过——证明请求确实走到终态后才被抑制。
既有的 `layout_reordering_updates_stacking_without_a_focus_change`（不发聚焦命令）仍通过，
说明没有为迁就新用例而放松旧的闸门语义。

**未改的一项（已审计）。** `src/ecs/focus.rs:914` 的 `requested.is_some_and(...)` 显式排除 `Confirmed`
但仍拦 `Yielded/Invalidated`，看起来是**有意的**「自动恢复不得复活已终结的激活」，与本次的
「自动层叠修复」是不同问题。不在本次范围内，留作待裁决项。

## S1 · 可取消的 Lua 启动握手

**修法。** 单 `AtomicU8` 三态握手：worker 侧 `claim()` 与启动侧 `abandon()` 都是
`compare_exchange(LOADING, …)`，**恰有一方胜出**——不存在「已放弃却又发布」的窗口。
发布副作用（`set_lua_keybinds`/`has_handlers`/`publish_config`/`ready.try_send`）全部移到 `claim()` 之下；
`load()` 里那份 `set_lua_keybinds` 删除（`reload()` 的保留，reload 只在会话运行中可达）。
`spawn` 的等待改为轮询 `ready.try_recv()`，每轮检查 `cancel.phase() == Stopping`。
`Drop` 未动，仍有界。

**验收方独立推演的两条退化路径。**
- worker 在 `load` 中 panic → `ready_tx` 随线程销毁而 drop → `try_recv` 得 `Closed` → break。
  与旧 `recv_blocking` 的错误分支同义。
- 启动侧在 `claim()` 与 `try_send` 之间放弃等待 → `ready` 的发送端满/无人接，`try_send` 失败被忽略，
  且该路径上放弃方已放弃，worker 也已把配置发布进自己的 cell——但 `spawn` 已返回，无人再读。
  无悬挂。

**Ctrl-C 与 IPC 语义对齐。** handler 现在先 `lifecycle.set(Stopping)` 再发 `Event::Exit`，
与 `spool service stop` 的 IPC 路径（同样先置 `Stopping`）一致。`Lifecycle::set` 拒绝离开 `Stopping`，
所以随后的 `set(Running)` 失效，main 的 `if lifecycle.phase() != Phase::Stopping { app.run(); }`
自然跳过事件循环、走 `Ok(0)` 有界退出——**退出路径无需改动**，已在源码核对。

**验收方复算。** 把 `if !handshake.claim() { return; }` 变异为无条件调用后：

```text
a_load_that_finishes_after_abandonment_publishes_nothing ... FAILED
panicked at src/lua/worker.rs: an abandoned load must publish no config
```

守卫承重，测试可判别。测试用 `#[cfg(test)] LuaSource::Gated`（闸门 + 源码）制造「加载不完成」，
**未**使用 `while true do end`（那会烧满一个核）；断言 `worker.built_config()` 而非全局 `LUA_KEYBINDS`，
避免并行污染。修复后 `lua::worker::` 全绿。

**残留风险（如实）。** 极端时序未穷尽；被放弃的 worker 线程在闸门释放前仍存活（由既有 `Drop`
有界宽限 + detach 兜住），这是设计选择而非泄漏——`gated` 测试里 `drop(gate)` 后线程自行退出。

## S2 · 架构文档的陈旧持久化描述

**修法（6 处）。**
1. §4 浮动几何段（600-605）：`saved as an isolated candidate with the rest of the layout intent`
   → 改为「与其余布局意图一样，只存在于运行会话，不落盘（ADR 0010）」。该段真正的现行职责
   （`derive_floating_frames` 钳位、显示器消失时保持偏移迁移、未解析≠缺席）未动。
2. §4 资源清单：删 `SpoolState`、`StatePersistence` 两条；邻近条目全部保留。
3. §5 invariant：删 `Isolated import`；§5 余 9 条。
4. §7 mermaid：删 `S[SpoolState file]`、`R(isolated candidates)` 及 import-seam/周期保存三条边；
   两节点仅由这些行声明，删后无悬空引用。
5. `Declarative focus activation` 段：去掉 `v6 layout persistence format` 措辞。
6. §2（超出原清单，同类）：`independent of persisted layout-state and public query-document versions`
   → 只留 query-document。依据：唯一存在过的布局持久化版本 `INTENT_STATE_VERSION=6` 已随 `3f6747d` 退役，
   源码中该常量已无命中。

**验收方独立核对。**
- `grep "SpoolState\|StatePersistence\|isolated candidate\|import seam\|layout-state\|v6" docs/ARCHITECTURE.md`
  仅剩 §6 的 `candidate document and no import seam`——那是「**没有**这些东西」的正确陈述。
- §7 mermaid 用真解析器（mermaid 12 + jsdom，`mermaid.parse`）验证：`PARSE OK`；
  负对照（故意写坏的块）正确返回 `PARSE FAIL`，证明该检查非空转。另有结构化边解析复核：11 条边、无悬空引用。
- `git diff --name-only` 只含 `docs/ARCHITECTURE.md`（该 worker 未碰源码）。

**未删且不应删。** `docs/adr/0010-*.md` 里对 `state.json`/`StatePersistence` 的枚举是「已退役的东西」清单，
ADR 记录的是已作出的决定，属正确内容。

## 验收方统一执行的命令

| 检查 | 结果 |
|---|---|
| `cargo fmt --all --check` | 通过 |
| `cargo test -p spool` | **1300 passed**, 0 failed, 2 ignored（基线 1294 + 新增 6） |
| `cargo test --workspace --locked` | 1300 + 24 + 6 + 98 + 4 passed, 0 failed |
| `cargo clippy -p spool --all-targets`（touch 后强制重编） | 通过，无告警 |
| `cargo clippy -p spool --no-default-features --locked -- -D warnings` | 通过 |
| 变异检验：回退 F1/F2 生产修复 | 3 条回归全部失败，失败值复现缺陷特征 |
| 变异检验：摘掉 S1 `claim()` 守卫 | 1 条回归失败 |
| 变异后工作树复原 | `diff <(git diff) /tmp/backup.patch` 为空 |

新增 6 条回归（`cargo test -- --list` 确认在册）：F1 两条、F2 两条（1 集成 + 1 合同）、S1 两条。

## 本次未覆盖

- **真机验收**：原生 z-order、真机多次重启的退出恢复、`init.lua` 阻塞时的实际进程退出。
  mock 证明不了这些，需另立桌面验收。
- **F2 的 `focus.rs:914`**：审计后判定非同类，留待裁决。
- ~~**`docs/BAR.md:172`**~~：**已清理（同日追加）**。该段落描述的是被删除的 Bar 移动/缩放
  与按 `CGDirectDisplayID` 落盘 `bar-state.json` 的功能。经查它是 `5f715d1
  "Remove the Bar move/resize handle and its persisted geometry"` 的**删除残留**：那次提交删掉了
  该 bullet 的首行（`- Hand-set geometry is saved per display in \`bar-state.json\`…`）与它上一条
  handle bullet，却把这一段的后五行留在原处，形成无 bullet 头、缩进两格、以 `state directory as`
  开头的孤儿段落。修复方式为整段删除（不是补回 bullet 头）：四句全部在描述已不存在的
  位置/尺寸持久化，现代码里 `paint/panel_rect` 把 Bar 钉死在菜单栏带上，没有可持久化的位置；
  `cargo` 全树搜索确认无 `bar-state.json` 实现。同提交对 `docs/ARCHITECTURE.md` 的删除是完整的，
  全仓库仅此一处同源残留。
  当前 handle 是**折叠控件**，其真实语义（唯一的折叠开关、一次点击、运行时状态不写盘）
  已正确记在 §Collapse（250-268 行），与本段直接矛盾，故以该处为准。
- **S1 未解释「为什么零漂移那次是竞态」**：属 05 号票的待办第 4 项，需真机重复计数。

## 后续

1. 补 F1 的真机多次启停验收（05 号票待办 5）。
2. `docs/BAR.md:172` 的 Bar 持久化几何描述顺手清理（1 行级改动）。
3. `docs/SCRIPTING.md:464` 的 `saved layout format v6` 与 `docs/CONFIGURATION.md:321` 的
   `no state file` 经核对**语义正确**（前者指脚本 state store 不涉及布局格式，后者是「没有」的否定陈述），
   保留；若统一措辞可另开文档项。
4. `focus.rs:914` 的终态闸门是否应收紧，请裁决。
