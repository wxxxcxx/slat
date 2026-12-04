# 布局变更入口清单（w-research 后台 agent 产出，主线落盘）

> 2026-11-28。基线 main `23b3ba20`。agent 工具计数：ast-grep 4 轮约 13 模式、rg ~10（2 次被 rtk 截断降级 `/usr/bin/grep`）、serena 0（结构查询可答，免 LSP 启动）。

## 全局结论

- **所有真实窗口 frame 写都收敛到 `WindowWriting` port**（`crates/spool-platform/src/system_window_writer.rs:193-258`）。`place/park/place_instant/place_off_space_instant` 全部 instant；`place_animated/place_interactive_animated` 的"动画"**只是不进 `AXEnhancedUserInterface` 抑制 guard**（system_window_writer.rs:91-97, 149-162），让目标 app 自己插值——daemon 不控制时长/缓动。
- **Animated 的选择只由 `OnScreenTransitionPolicy` 决定**（`crates/spool-domain/src/layout.rs:61-88`）：`config.window_frame_animation` 开（默认开，config.rs:242，2026-11-27 由 5712bec3 落地，无 ADR）且 from/to 两端都完全在屏内。park/restore/proxy reveal 恒 instant。**〔标注 2026-12-04：proxy 恒 instant 的表述已被 ADR-0044 的 2026-12-04 Amendment（item #138b）取代——常驻 Snapshot Proxy 参与 ADR-0044 四支谓词，不再恒 instant；本文是 2026-11-28 的调研快照，保留原状。〕**
- 布局写主路径：`write_effect`（layout.rs:811-853，Animated→`writer.place_animated` :826）在 `apply_layout`/`apply_interactive_layout`（layout.rs:1392/1417）内，全部在 Engine Loop 主线程（`engine_loop.rs:148-192`）。唯一例外：graceful restore 的 `ParallelRestoreRunner`（startup.rs:120-158）克隆 port 到后台。
- 三套替身形态：① ADR-0040 拖拽替身（interaction.rs:703-1018，ManagedStandIns）；② ADR-0024/25 proxy park（standin_space.rs 销毁重建 + snapshot worker `ResizeRequest→park_interactive` standin_host.rs:309-359，ADR-0040 抑制 :322-343）；③ 替身控件 reveal（standin_controls.rs:1401）。
- Space 归属移动不走 AX frame 写：`dispatch_space_move_and_readback`（engine_host.rs:2710-2758）→ worker 子进程（window_space_worker.rs:16-31）。Space 切换走 skylight 合成手势，`System/Stretch/Instant` + `duration_ms`（config.rs:17-31、skylight.rs:324-356）——全仓唯一有 daemon 侧时长配置的动画点。

## 入口矩阵

1. **Split Handle 拖拽** — interaction.rs:184-195 begin / :508-537 drag→`engine.adjust_ratio` / :581-605 落点 `apply_interactive_layout`+withdraw:873。(a)拖拽 (b)MouseDown 即 `writer.park`(:775)，落点经 write_effect，主线程 (c)**全程替身 cover+preview**（cover_split_handle_drag_windows:715、follow_..._with_preview:824，每 tick 一个 present，零窗口写/零 AX 读）；落点 animated 按 policy (d)**是**（票 01-08 已合入；resize-parking 抑制 standin_host.rs:322）。
2. **Slot Drag 换位** — interaction.rs:321-403 arm / :491-507 hover / :546-578 release→`swap_windows`→`apply_interactive_layout`:576。(a)拖拽 (b)仅落点一次布局 (c)**拖拽期无替身跟随**（仅 hover 高亮/把手），落点 proxy 走 layout.rs:782 cover-first；animated 按 policy (d)否。
3. **键盘交换 alt+shift+h/j/k/l** — lib.rs:459-486→dispatch directionalHotkey(lib.rs:1039-1046)→engine_host.rs:1218→`EngineCommand::Swap`→`apply_current_layout`(engine_host.rs:1187-1190)→`apply_layout_for`:6097。(b)主线程 loop batch (c)proxy 时 present；animated 按 policy (d)否。
4. **Insert / alt+shift+Home/End** — lib.rs:1047-1052→`EngineCommand::Insert`→apply_current_layout(engine_host.rs:1192)。同 3。(d)否。
5. **ratio 快捷键 alt+0/=/-** — lib.rs:1056-1058→`AdjustLayoutRatio`→apply_current_layout+persist(engine_host.rs:1194-1198)。同 3。(d)否。
6. **手动 reconcile** — lib.rs:977-984→request_reconcile(reconcile.rs:861-906)→sync_windows_once(engine_host.rs:3691)→reconcile_membership:4094+apply_layout_for:3840。(b)主线程 RPC (c)apply_layout 带 standins（proxy/restore）(d)否。
7. **规则应用 / rules undo** — reconcile 内 apply_pending_rule_actions(engine_host.rs:4936-4965)→ADR-0013 commit→space move worker→follow 时 switch_display_to_space+apply_layout_for:5410；undo lib.rs:1237-1251→undo_rule_window:5782。(c)space move 无替身参与 (d)否。
8. **spool rescue** — lib.rs:985→rescue(startup.rs:69-84)→`place_instant/place_off_space_instant`(restore.rs:844-848)；display-change parked rescue reconcile.rs:924-1014（:1007-1011）。(c)**无替身无动画** (d)否。
9. **Slot Profile 切换** — lib.rs:1053-1062→apply_current_layout(engine_host.rs:1194-1198)。同 3。(d)否。
10. **显示器变化 / moveContainerToDisplay** — DisplaysChanged(reconcile.rs:470-490)→cancel 手势+rescue intent→mark_dirty→on_tick→finish_maximize_lifecycle_exits+finish_parked_rescue(reconcile.rs:714-743)→sync_windows；standin-space rebuild（standin_space.rs:145，ADR-0024+ADR-0032）。moveContainerToDisplay lib.rs:1288-1303→move_focused_container_to_resolved_space:2622→worker+commit_confirmed_container_move:5372。(c)替身走 rebuild 不是动画 (d)否。
11. **Space 切换** — lib.rs:1252→switch_space_target(engine_host.rs:2102)→switch_display_to_space（skylight 手势，config space_switch_animation+space_stretch_duration_ms，engine_host.rs:877-878, 2782-2787）→apply_layout_for:2145+retain_managed_standins。连按最新胜出 LoopBoundary（lib.rs:578-624）。SpaceChanged 事件只刷 handles/backdrop(reconcile.rs:491-516)。(d)否。
12. **Floating Move** — lib.rs:1166-1173→move_floating_by:1741；MoveWindow/ResizeWindow lib.rs:1145-1194→apply_floating_geometry:1873。写 write_floating_frame:1921-1939（**place_animated 或 place，由 window_frame_animation 开关**）+主线程 sleep 轮询 readback（await_floating_move:1959）。(c)无替身 (d)否。
13. **启动 adopt/restore** — startup.rs:14-48 rescue()+retile_and_apply():3428→sync_visible_spaces(true)；退出 graceful_restore(startup.rs:86-104) 经 ParallelRestoreRunner（后台，instant）。(d)否。
14. **新窗口出现/关闭** — Appeared fast path：on_window_fact(reconcile.rs:20,112-119)→place_appeared_window:136-265（`place_for_pid` :232/235 instant+placeholder cover :219-224+echo 抑制 :37-110+confirm :533/:583-585）；Vanished/Minimized→mark_dirty→reconcile unbind→reflow；ApplicationTerminated(reconcile.rs:442-446)。(c)Appeared 有 placeholder cover 无位移动画 (d)否。
15. **quiescent settled reconcile** — on_tick(reconcile.rs:682-744)：take_for_tick:714→maximize exits→parked rescue→snapshot gate→sync_windows→reconcile_membership+apply_layout_for→write_effect；替身维护 settle_pending_maximize_standins:693、drain_events:704→ResizeRequest→park_interactive(standin_host.rs:352，ADR-0040 抑制:322)。(d)仅 ADR-0040 抑制。

### 清单外新入口

- **Maximize**：lib.rs:1012→execute_maximize:1230→apply_maximize_layout_for:1393，per-frame maximize stand-in settle（reconcile.rs:693）。
- **Toggle tiling / ToggleFloating**：lib.rs:998/1195→engine_host.rs:1120-1165：off 时 `place_instant` 恢复 parked（:1130）+`standins.dismiss_all`；floating toggle→place_instant(:1151)+apply_reflow_layout:6019。
- **Stand-in 控件 reveal**：standin_controls.rs:1401 `place_interactive`（reveal-first）。

## 「直接写窗口、无替身、无动画」路径清单

| 路径 | 位置 | 说明 |
| --- | --- | --- |
| Floating Move/Resize | engine_host.rs:1921-1939 | `place_animated`/`place` 按 window_frame_animation；app 自插值；无替身 |
| Appeared fast path | reconcile.rs:232/235、:583-585 | instant；placeholder cover 无位移动画 |
| rescue（RPC/parked） | startup.rs:844-848、reconcile.rs:1007-1011 | instant、无替身 |
| 启动/退出 restore | startup.rs:44-47、86-104 | instant、无替身（后台线程） |
| Toggle off / ToggleFloating 恢复 | engine_host.rs:1130/1151 | instant、dismiss_all 替身 |
| Stand-in resize parking | standin_host.rs:352 | instant park（拖拽抑制 :322） |
| 控件 reveal | standin_controls.rs:1401 | instant reveal |
| Space move（归属） | engine_host.rs:2710→window_space_worker.rs:16-31 | 子进程，不写 frame |
| Space 切换 | skylight.rs:324-356 | 唯一 daemon 侧时长配置点（stretch），非窗口写 |
| 键盘/RPC/reconcile 布局写 | layout.rs:811-853 write_effect | instant 除非 window_frame_animation 开且两端在屏（layout.rs:61-88）；proxy/park 恒 instant（→ 2026-12-04 Amendment #138b：proxy 不再恒 instant，见上方标注） |

**总结**：除 Split Handle 拖拽（ADR-0040）外，所有键盘/RPC/规则/事件触发的布局变化要么一次性 instant 写、要么走 window_frame_animation 的 app 侧插值（时长/缓动不可控）；唯一 daemon 控制时长的是 Space 切换 stretch 手势。
