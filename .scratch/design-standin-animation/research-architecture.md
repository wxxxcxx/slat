# 架构调研：替身呈现的既有 seam 与统一层的落点

> w-research 主线产出（2026-11-28）。基线 `wxxxcxx/design-standin-animation` = main `23b3ba20`。
> 配套文件：`research-entry-points.md`（布局变更入口清单，后台 agent 产出）。

## 1. 已存在的 seam（file:line）

| Seam | 位置 | 事实 |
| --- | --- | --- |
| 布局 diff | `crates/spool-domain/src/layout.rs:1471` `preview_interactive_layout`；entry 结构 `:1440-1453` | 纯遍历：per-window `effect`（LayoutEffect）+ `transition`（FrameTransition from→to）+ `changed`（`previous != Some(effect)`，`:1519`）+ `had_previous`。不写窗口、不读 live facts、不碰 memory（ADR-0014 §4） |
| 两 sink 模式 | `layout.rs:1540-1547` `apply_interactive_preview` | 同一份 diff：落地 sink 走 `WindowWriting`，拖拽预览 sink 走 `StandInPresenter`（ADR-0040） |
| 布局写入 | `layout.rs:708-743` `write_effect` | settled 路径把 `LayoutEffect::PlaceRealWindow` / `ParkedRealWindow` / `SnapshotProxy` 写成 `writer.place` / `writer.park` |
| 帧写入协议 | `crates/spool-platform/src/system_window_writer.rs:284-302` | size→position→size AX 写，包 `with_enhanced_ui_disabled`；place 中位 161–275 µs |
| 替身呈现 | `crates/spool-domain/src/standin.rs:54` `StandInPresenter` | `present(stand_in, rect, content)`（一次调用移动+缩放）、`dismiss`、`settle(landing)`、`reveal_real`、`register_snapshot`、`proxy_inventory`（resident vs shown，ADR-0038 §5） |
| 替身落位语义 | `standin.rs` `StandInLanding`（Hide/KeepShown） | ADR-0021 先覆盖后撤离的 port 表达 |
| TransitionPolicy | `layout.rs:15-47` | `TransitionKind` 只有 `Instant`；`OnScreenTransitionPolicy` 按记忆端点判定动画意图（票 08 借它消除原生动画） |
| 常驻替身库存 | daemon `ManagedStandIns` + `retain_managed_standins`（engine_host.rs:1154 等多处） | ADR-0024/0025/0038：替身常驻、截图统一、错位销毁重建 |
| 拖拽覆盖 | `crates/spool-daemon/src/engine_host/interaction.rs:715-780` `cover_split_handle_drag_windows` | MouseDown：级联集合 present（Snapshot(None) 毛玻璃兜底）→ 每 cover 一次 `writer.park` 离屏停放（票 07）；逐 tick 零写、MouseUp 两段式落地（票 08） |
| 交互提交 | `interaction.rs:838` + `layout.rs:1259-1374` | `apply_interactive_layout_with_policy` = preview + landing，零 live 读 |
| 引擎节拍 | `crates/spool-daemon/src/engine_loop.rs` | AppKit 主线程 loopHz（默认 60，1–120）；输入批 → LoopBoundary → scheduler.take_for_tick → reconcile/presentation |
| 离屏几何 | `layout.rs:225-250` `calculate_offscreen_rect` | 票 07/08 共用停放锚点 |

## 2. 缺口（统一层要补的）

1. **settled 路径无 diff sink**：`apply_layout`（`write_effect`）直接写真实窗口，没有「changed 集合 → 替身呈现」的第二 sink；布局跳变无过渡。
2. **无时间维度**：preview 是事件驱动的单帧快照；离散命令（热键 swap、profile 切换、reconcile）没有 tween 时间线，替身层没有「从旧 frame 到新 frame 播 N ms」的能力。
3. **三套替身形态未统一**：拖拽覆盖（interaction.rs，Mouse 生命周期）、ManagedStandIns proxy（常驻，ADR-0024）、票 07 的「覆盖+停放」混合形态——库存与生命周期各自管理，但底层都是同一个 `StandInPresenter`。
4. **中断语义分散**：#115 的 latest-wins 在 Space 切换（override slot）；拖拽取消在 interaction.rs；动画层需要 per-window retarget 语义。

## 3. #109 吸收论证

`.scratch/window-move-animation/research.md` 一手证据链：
- Spool 从不对外部窗口补间（全源码排除：无逐帧写、无 CGEvent 拖拽、无私有 SLS/CGS 移动、无外部窗口 Core Animation）；可见「动画」全部来自应用侧 enhanced-UI 响应或应用自身动画。
- 「屏内保留动画」的唯一实现路径是**放开 enhanced-UI guard**（`system_window_writer.rs:135,189`），让接收方应用自己播放——异步、不受控、逐应用不一致，且会回归历史 bug（`.scratch/split-handle-bounds/issues/06`：guard 缺失 → 恢复时滑动/拉伸）。
- 统一层给出替代：**真实窗口永远 instant（enhanced-UI guard 不动），动画全部由 Spool 自有替身窗口承载**（进程内 `setFrame`，同步、确定、逐帧可控）。替身先动（或替身覆盖下真实窗口一次落位），观感平滑且无外部依赖。
- 结论：#109 的「屏外瞬时」腿已被票 07/08 实现；「屏内动画」腿被本系统吸收（替身承载），`TransitionPolicy` / `WindowWriting` seam 不需要 Animated kind。#109 不再独立成立。

## 4. 统一层草案（供 spec 展开）

- **diff 产出**：`preview_interactive_layout` 泛化为所有布局写入的前置步骤（settled 路径同样先 preview 再 write_effect）——domain 已有全部输入，无新几何计算（ADR-0040 的「无第二套几何」原则延续）。
- **动画执行**：daemon 层 presentation scheduler。active timeline = per-window {from, to, start, duration, easing}；引擎 loop 每个 tick（既有 60Hz）推进 timelines 并 `present`。不新增线程/定时器；不占用 ADR-0014 的事件路径（动画是 LoopBoundary 后的呈现工作）。
- **两种驱动模式统一**：跟手（指针事件时间是钟，1:1，无 tween）与命令过渡（配置时长缓动 tween）共享同一 preview→presenter sink；差别只在「谁来提供下一帧 rect」。
- **动画期真实窗口**：沿用票 07 语义——cover 后一次 `park` 离屏，动画播完两段式落位（票 08 原语）。替身 rect 动画期间离屏停放是唯一安全形态（cover 一离开原 rect 原窗口就露出）。
- **中断 = retarget**：新 diff 到达时，窗口的 active timeline 以当前动画帧为 from、新目标为 to 重算剩余时长（或固定 retarget 时长）；真实窗口写入永远以最新 diff 的终值为准（ADR-0032 newer facts win 的动画层表达）。
- **失败可见**：票 04 语义原样延续——落位写被拒 → 替身保留 → reconcile 收敛；动画本身（进程内 present）无跨进程失败面。

## 5. 工具计数

- ast-grep 1（writer.place/park 调用点结构查询）
- serena 0（本轮无需符号级引用/改名）
- rg：符号带行号定位（纯文本检索，ast-grep 对「带行号找 API 名」无增益）
- 后台 Explore agent 1（入口清单）
