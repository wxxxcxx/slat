# 07: 原生全屏只接管一块屏，其余屏继续平铺

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）、04（焦点显示器命令在多屏下的语义）

Requires: multi-display

**单屏可做的部分：** 用两份 fake 显示器，让 B 屏的当前 Space 是 `FullscreenApp` 种类：断言 B 屏的全屏窗口不进任何平铺树、A 屏仍照常布局、`focusDisplay` 指向 B 时只移指针、跨屏移动到 B 时被拒绝且零副作用。全部是确定性测试，单屏即可写。真机需要双屏确认全屏画面与另一块屏的平铺能同时存在。

**需要构建：** 一块屏进入原生全屏 Space 时，只有那块屏进入“不接管”状态；另一块屏的对账、布局、把手与焦点全部继续工作。全屏屏既不是跨屏移动的目标，也不是可激活的焦点目标。本票按 spec Q8/Q11 的推荐默认实现；答复改变默认时随之修订。

- [x] 全屏 Space（`SpaceType::FullscreenApp`）上的窗口被忽略，不进 Window Chain 或 Floating Layer。→ `engine_host::tests::a_fullscreen_sibling_still_tiles_the_other_display`（窗口故意不报 per-window `is_full_screen`，只靠 Space 种类排除）；纯函数 `spool_domain::display::tests::a_window_on_a_display_showing_a_fullscreen_space_is_never_adopted`
- [x] 一块屏显示全屏 Space 时，其余屏的 Visible Space 照常 adopt + reconcile + apply layout（fake 双屏断言 A 屏布局仍执行）。→ `a_fullscreen_sibling_still_tiles_the_other_display`（左屏窗口落在左屏 `visibleFrame` 内、`window_space = Some(1)`）
- [x] 不因一块屏的全屏而全局暂停引擎；暂停只来自用户开关与 Stage Manager。→ `engine_host::tests::one_display_in_fullscreen_does_not_pause_the_engine`（`pause_reason() == None`、`effective_tiling_enabled()` 为真）
- [x] `focusDisplay` 指向正在显示全屏 Space 的屏时只移指针，不把引擎当前 Space 指向该全屏 Space。→ `engine_host::tests::focus_display_on_a_fullscreen_sibling_moves_only_the_pointer`
- [x] `moveContainerToDisplay` 的目标屏正在显示全屏 Space 时返回明确拒绝（outcome 名称与 05 共用：`targetSpaceFullscreen`），Space 归属、frame、Focus Owner 零变化。→ 05 已实现并测试：`a_display_showing_a_fullscreen_space_refuses_the_move_without_side_effects`；本票复用 `ContainerMoveOutcome::TargetSpaceFullscreen` 与 `spool_domain::display::current_space_is_fullscreen`，未另造 outcome
- [x] 全屏 Space 出现/消失只改变该屏的 Space 条与 `alt+N` 解析；退出全屏后窗口按既有解绑规则重新纳管。→ `engine_host::tests::leaving_fullscreen_readopts_the_window_and_leaves_the_sibling_alone`（`alt+N` 用 `space_at_index` 断言全屏 Space 仍是 strip 的真实条目；退出后 `window_space = Some(1)`）
- [x] 新增双屏确定性测试覆盖以上六条；真机需登记一条双屏 case（建议 `RM-DISPLAY-006`，全屏与多屏共存），登记前本票不得声称真机通过。→ 新增 5 个 `engine_host` 双屏测试 + 3 个 `spool-domain` 纯函数测试（见上）；`RM-DISPLAY-006` **只写建议契约、未注册**（注册需协调者批准，见 `## Answer`）。本票**未声称**真机通过，真机项另列为未勾选。
- [ ] 真机 `RM-DISPLAY-006`（建议，待协调者登记）在双屏上 PASS：右屏原生全屏与左屏平铺同时存在，`display move right` 返回 `targetSpaceFullscreen`，`display focus right` 只移指针且两屏可见 Space 不变，退出全屏后窗口按既有规则重新纳管。`待人工验收`
- [ ] 双屏不可用时以上真机项保持未勾选，并在 `## Answer` 写明 `environment-blocked`。**本机双屏可用（`./scripts/feature-preflight --json`：`display_count: 2`，`multi_display` / `display_move_targets` 均 `PASS`，`blocked: []`），所以不是 `environment-blocked`，而是“可运行但本票按派工未运行”；真机项因此保持 `待人工验收`。**

## Answer

**结论。** 原生全屏是 per-display 的事实：只有正在显示 `SpaceType::FullscreenApp` 的那块屏退出接管（不 adopt、不布局、不发把手、不接焦点），其余屏照常对账与平铺，引擎不停摆。跨屏移动对全屏屏的拒绝直接复用票 05 已落地的 `targetSpaceFullscreen`，未另造 outcome；`focusDisplay` 建在票 04 的既有 seam 上，只在进入全屏分支时走“只移指针”路径。

**实现（两个 crate）。**

`spool-domain`（`crates/spool-domain/src/display.rs`，纯值层）：

- 新 `owned_current_space(display) -> Option<SpaceId>`：全屏 Space 或不可读当前 Space 返回 `None`，其余返回 `display.current_space`。这是“这块屏此刻是否参与平铺”的唯一入口。
- 新 `space_is_fullscreen(displays, space) -> bool`：把已有 `current_space_is_fullscreen` 的同一事实套到调用方已持有的 `SpaceId`（用于恢复路径的 active-Space reader 兜底）。没有屏显示它、或种类未知，都不算全屏。
- `visible_space_for_window` **收紧**：候选只来自“正在显示该 Space 且不是原生全屏”的屏。于是全屏 Space 上的窗口永远不会被任何 Visible Space 采纳 —— 这比依赖 per-window `is_full_screen` 更强（后者只是窗口自己的标志，全屏 Space 可能是系统移动造成的，见 space-isolation §4.3）。多候选平局时也只在非全屏屏里选活动屏。

`spool-daemon`（`crates/spool-daemon/src/engine_host.rs`）：

- `sync_visible_spaces_with_snapshot`：按显示器算 `owned_space_ids`（排除全屏屏）；`adopt_space_if_needed` 与 `apply_layout_for` 只在 Owned Space 上执行。**reconcile 仍对每个 Visible Space 执行**——这是必要的：全屏窗口的解绑/复位正是由成员对账观察到的，跳过它会让 `a_fullscreen_startup_window_retries_after_leaving_its_fullscreen_space` 这类既有行为失效。手势清理改用 Owned 集合（指针手势属于一块接管的 Space）；stand-in 可见性与 focus disjointness 检查仍用完整 Visible 集合。
- `restore_current_space_after_traversal`：**只加一处排除**——active display、pass 起点 Space、active-Space reader 三档各自回答后，只要答案是原生全屏 Space 就跳过。没有把三档并成一次集合过滤，因为那会改掉既有“live fact 优先”的平局规则（我在第一版这么做过，两个既有测试 `follow_true_switches_...`、`multi_display_sync_falls_back_to_...` 变红，已改回按档排除）。
- `focus_display_target`：目标屏全屏时走 §6.4 的专门分支——把指针移到该屏可见区中心、记 `focus_display_id`、刷新把手、不同步候选窗口、不激活、不 `ensure_space`/`switch_space`、不 `apply_layout_for`，返回 `Focused`（与 §3.4 一致）。普通路径一字未改。
- `check_and_update_focus` 的 suppressed-focus 分支：读 `focus_display_id` 所指屏的 Space 时改用 `owned_current_space`，避免“只移指针”之后下一趟对账把引擎 Space 指回全屏 Space。
- `present_visible_space_handles`：跳过全屏 Space 的把手呈现（纯呈现跳过，不改手势/stand-in 语义）。
- `window_belongs_to_visible_space` / `appeared_window_visible_space`：全屏 Space 上的窗口被排除是**设计如此**（§6.2），不再对每次全屏对账各写一条 “window on a Space that is not visible” Notice（实测每趟 3 条）。

**文档。** `GLOSSARY.md` 新增 **Owned Space（接管 Space）**：某块屏正在显示、且属于普通桌面、Spool 真正接管的那个 Space；原生全屏 Space 是 Visible 但不是 Owned。`Managed Space` 在 `Known Space` 条目里已是明确避免的同义词，故未采用。`docs/agents/command-flow.md` 新增 “Native fullscreen Space” 段，说明 reconcile / focus / move / 引擎当前 Space 四条规则。

**偏离票面处。** 两处，都是收紧或如实：

1. 票面第 5 条（`moveContainerToDisplay` 拒绝）的实现在票 05 提交 `912417f5`，本票**复用**并只补双屏对照；没有第二份 outcome 或第二个谓词。本票 branch 已 `git merge main` 拿到它。
2. 票面把 `focusDisplay` 的“目标屏不可读 → 失败”归 04；本票只加全屏分支，未改 04 的失败路径。

**未覆盖点。**

- **真机未运行。** 派工明确“不跑真机，不写 PASS”。本机双屏可用（`display_count: 2`，`multi_display` PASS），所以是“可运行但未运行”，**不是** `environment-blocked`；真机项保持未勾选。全屏画面与另一块屏平铺能否**同时**出现，只有真机能证。
- **全屏判断依赖可读的 Space 清单。** 清单不可读时 `current_space_is_fullscreen` 为 `false`（ADR-0032 张力已写在 05 的函数文档里，本票沿用）。此时全屏屏可能被当普通屏短时接管，由下一趟对账收敛。
- **两个新测试是既有行为的守卫。** `one_display_in_fullscreen_does_not_pause_the_engine` 与 `leaving_fullscreen_readopts_the_window_and_leaves_the_sibling_alone` 在去掉本票改动后仍通过——它们钉的是“全屏不该引起暂停 / 该按既有规则复位”这个契约，横切路径本来就没做错。非空泛性由其余三个测试保证（见下）。

**非空泛性（探测后已还原）。**

- 去掉 `visible_space_for_window` 的全屏排除 → `spool_domain::display::tests::a_window_on_a_display_showing_a_fullscreen_space_is_never_adopted` 变红。
- 去掉 `sync_visible_spaces_with_snapshot` 里的 `owned_space_ids` 采纳门 → `a_fullscreen_sibling_still_tiles_the_other_display` 由 `window_space = None` 变 `Some(SpaceId(2))` 而红。
- 删掉 `focus_display_target` 的全屏分支 → `focus_display_on_a_fullscreen_sibling_moves_only_the_pointer` 因引擎 Space 被指向全屏 Space 而红。
- 去掉 `restore_current_space_after_traversal` 的全屏排除 → `a_fullscreen_active_display_never_becomes_the_engine_current_space` 由 `Some(1)` 变 `Some(2)` 而红。

**`RM-DISPLAY-006` 建议契约（供协调者决定是否登记，本票未注册）。**

- 名称：`RM-DISPLAY-006`，suite `core`，execution class `desktop-disruptive`（全屏会切换真实 Space，按 `docs/agents/real-machine-regression.md` 归桌面可扰动类，需走共享测试锁）。
- 前置：双屏（缺第二屏为 `BLOCKED`，不是 `PASS`）；无外部 daemon 占用 socket。
- 步骤：左屏放一个平铺 helper；在右屏用一个 helper 窗口进入原生全屏；`spool dump --json` 确认右屏 current Space 的 `kind = fullscreen`；`spool display move right` 期望 `targetSpaceFullscreen`；`spool display focus right` 期望 `focused` 且两次快照两块屏的 `current_space` 逐项不变、引擎 `current_space` 不落在全屏 Space；退出全屏后再 `dump`，确认该窗口按既有解绑规则重新纳管。
- Pass：全屏画面与左屏平铺同时存在；移动返回 `targetSpaceFullscreen` 且零写入；焦点命令只移指针、两屏可见 Space 不变；退出全屏后窗口回到原 Space 链。
- 本票在 `dump` 里能区分全屏 Space 的 `kind` 已由票 03 提供；本票未改 dump。

**验证。** `cargo test -p spool-domain` 317 passed（基线 315，+2）；`cargo test -p spool-daemon` 559 passed（基线 554，+5）；`cargo test -p spool-cli` 57、`-p spool-testkit` 2 无变化；`cargo clippy -p spool-domain -p spool-daemon --all-targets` 无 warning；`cargo fmt --all` 已跑。按派工未跑 `./scripts/check` / `cargo test --workspace` / 真机。

**提交。** `feat(fullscreen): keep a native fullscreen Space on one display`（已 merge 到 main `0535b560` 之后 squash 为单提交；未 push；最终 SHA 见交付汇报）。
