# 07 — 真机验收：遮挡、把手点击、maximized ring 与 Space 绑定

Status: ready-for-agent
Blocked by: 01 — 通用 Proxy；02 — Proxy 事实落点；03 — Underlay 画板；04 — maximized ring；05 — 把手输入迁入 Underlay；06 — 静止态诊断与不变式
Requires: macos-27, accessibility, input-monitoring, multi-space, visual-observation

Type: task

## 用户可见结果

三层模型在真实桌面上成立：常驻物被窗口遮挡是预期结果；可见把手能点、被遮住的把手不吃点击；最大化窗口留 ring 且边框可见；切换 Space 后 Underlay/Proxy 不重绑、不闪空白；静止态没有残留反馈或点击陷阱。

## 要做的

1. **前置**
   - 在最终代码树上先跑完整确定性套件：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
   - 按 `docs/agents/real-machine-regression.md` 确认环境 profile；外部 daemon 占用 socket 时整轮 `BLOCKED`，先 `spool quit`，跑完再把用户自己的 daemon 起回。
   - 桌面是独占资源：同一时刻只有一个 agent 做真机；所有 desktop-disruptive 入口经共享测试锁串行。
2. **自动 case**（用户显式要求真机时执行）
   - `RM-FOCUS-001`：焦点 band 的 level、collection behavior、frame、radius、border 与 presentation spec 一致；band 现在来自 Underlay 面板。
   - `RM-CAPTURE-001`：Stand-in/Proxy 生命周期、徽标与 Space membership；`dismiss` 两次仍幂等，隐藏代理不被报成在场。
   - `RM-INPUT-001`：精确热键、普通窗口原生拖动、内容拖动不进入 Slot Drag。
   - `RM-INPUT-002`：从可见 Slot Drag Handle 中心开始拖动能交换；原生拖动不产生 interactive layout 或残留 overlay。
   - `RM-SPACE-001` / `RM-SPACE-002`：Space 切换/容器移动后 Underlay 与 Proxy 的 Space 归属不被重绑；错位走销毁重建而不是搬运。
   - `RM-SPACE-003`：Space 切换动画期间代理若出现，`Shown` 为 `Normal` 层级、参与窗口遮挡，不浮到最上层。
3. **human-required 观察清单**（Agent `prepare`，人操作，Agent `verify`）
   - 遮挡：把普通窗口/浮动窗口盖在焦点 band、把手、最大化边框上，确认「被遮住」是可见结果，不是残影或错误层级。
   - 把手输入：可见把手像素可点并拖动；被窗口覆盖的把手像素不响应，点击落到窗口；屏幕其余像素穿透；hover 光标正确、不粘住；点击不抢下面应用焦点。
   - maximized：窗口四周 ring 宽度可接受，边框在窗口下方仍清晰可见；进入/退出无桌面闪烁（cover-first）；目标为 proxy 时无空白帧；全屏 Space、菜单栏自动隐藏、Stage Manager 暂停下行为符合预期。
   - Space：切走再切回，Underlay/Proxy 无重绑、无空白；代理在目标 Space 不可见时不强行显示。
   - 静止态：没有手势/动画时 Overlay 无可见反馈、不吞点击；代理只在需要时 `Shown`。
4. **证据**
   - 每个 case 的 run JSON、截图/录屏、观察结论写入 `.scratch/layer-model/` 下的 evidence 文档；`待人工验收` 项在真正执行前保持未勾选，不能写成 PASS。
   - 失败、超时或中断后仍检查 helper、临时 bundle、socket 与 lock 残留。

## 验收

Evidence: `.scratch/layer-model/evidence/real-machine-acceptance.json`

- [x] 确定性套件在最终代码树上全部通过。(`a7964174`, dirty=false: build / check / swift 15 / cargo 1326 passed 0 failed / test-fast / test-contract / test-e2e)
- [ ] `RM-FOCUS-001`、`RM-CAPTURE-001`、`RM-INPUT-001`、`RM-INPUT-002`、`RM-SPACE-001`、`RM-SPACE-002`、`RM-SPACE-003` 的结果按 evidence 契约记录；缺少 multi-space/multi-display 时按文档记 `BLOCKED`，不写成 `PASS`。
      — 已记录：FOCUS-001 PASS、CAPTURE-001 PASS、INPUT-001 PASS、SPACE-001 PASS、INPUT-002 `BLOCKED`（owner Chrome 遮挡 fixture handle）、SPACE-002 `FAIL`（daemon `switchSpace` 原生手势未落地）、SPACE-003 `BLOCKED`（拓扑不足）。因存在 `FAIL` 与非 `PASS`，本项整体未通过，保持未勾选。
- [ ] 遮挡行为符合「常驻物可被遮挡」的预期，且没有残留的不可见命中区。`待人工验收`（自动侧证据：Input-002/Perf-002/Profile-001 中覆盖窗口占据 handle 点后点击穿透到覆盖窗口；第一轮是 Google Chrome #203532，第二轮换成 Ghostty #223834 占据同一矩形 `12,43 1163x1025`，说明这是对任意普通层窗口都成立的限制，不是某一个应用的特例）
- [ ] 可见把手点击/拖动、被遮把手穿透、其余像素穿透与光标行为均通过人工观察。`待人工验收`；2026-11-27 `RM-VISUAL-002` 部分观察：光标方向两项 **FAIL**（纵向与横向 Split Handle 均未出现正确方向光标），材质/闪烁/层级一项 PASS（owner 原话「一二 失败，三成功」）。未记录实际出现的光标形状。见 `.scratch/layer-model/evidence/human-observations.json`。其余各项仍未观察，本框保持未勾选。
- [ ] maximized ring 的观感、边框可见性、cover-first、全屏 Space/菜单栏/Stage Manager 行为均通过人工观察。`待人工验收`
- [ ] Space 切换与错位重建不重绑、不闪空白。`待人工验收`；自动侧 `RM-SPACE-002` 当前为 `FAIL`，见上。
- [x] 所有未执行的真机项保持未勾选并标 `待人工验收`/`BLOCKED`；Evidence 文件属于本 feature 目录。

## 测试范围

真机命令（用户显式要求时）：

```shell
./scripts/feature-preflight --deep --json
./scripts/real-machine-regression run --dry-run --changed faac67ec
./scripts/real-machine-regression run --suite core --json
./scripts/real-machine-regression run --case RM-INPUT-002 --json
./scripts/real-machine-regression run --case RM-SPACE-003 --json
```

另加 human-required 观察流程，按 `docs/agents/real-machine-regression.md` 的 prepare/verify 契约执行。

## 真机项

本票整张都是真机验收；没有 `Requires: none` 的替代路径。缺少任一必需 profile 时保持 `BLOCKED`。

## 执行说明

从干净 worktree 与最终 runtime commit 起步；先 `./scripts/build`，用 `.build/product/spool run` 起产品（日志重定向到 `/tmp`），不要启动 `SpoolApp`。记录 commit、OS build、架构、权限、显示器与 Space 数；`desktop-disruptive` 默认允许执行，`human-required` 必须 prepare/verify 并附证据。

## Answer

真机验收在本机执行完毕，结论是 **BLOCKED / 未闭环**，不是 PASS。自动侧 21 个 case PASS、2 个 case FAIL、5 个 case BLOCKED；7 个人工观察项全部 `待人工验收`。证据：`.scratch/layer-model/evidence/real-machine-acceptance.json`。

执行环境：代码 commit `6c518a1e`（含 probe 修正 `4c5d8b3c`），macOS 27.0.1 (26A434)，arm64，2 台显示器，活动显示器 2 个普通 Space。第一轮跑在 `a7964174` 上，34 次 run 中只有 4 次 `dirty=false`——已批准的 probe 修正当时还留在工作树里。**该轮的 PASS 集合因此不可引用**，所以按干净 checkout 重跑了全部 21 个 PASS case：`6c518a1e` 上 `git status` 全程为空，21 次 run 全部记录 `dirty=false`、`commit=6c518a1e`，每个 case 的 `clean_rerun` 字段给出可引用的 run id。判据未变。未重跑的 6 个 case 及原因见 evidence 的 `worktree_state.not_rerun`；`RM-INPUT-002` / `RM-PERF-002` / `RM-PROFILE-001` 仍为 `BLOCKED`，因为 Chrome 让位后 Ghostty 占据了同一矩形 `12,43 1163x1025`，fixture 的 `(112,109)` 依旧被遮挡。

### 证据树与 main 的范围声明

证据引用的树是 `6c518a1e`，其中**产品代码停在 `a7964174`**；本票合入 main 之后、且在同一产品代码上的只有 `d317f1ae`（多屏票 04：`spool-domain/src/navigation.rs` 的焦点显示器链与 `spool-daemon/src/engine_host.rs` 的委托）。本票的验收项（层模型、遮挡、把手输入、proxy 状态、Space 绑定）与焦点显示器选择**没有交集**，因此不为此重跑 21 条真机（owner 2026-11-27 决定：记范围声明，不重跑）。真机复跑留到下一次真机档期，与 7 条人工观察一并完成。

### Findings raised outside this ticket

以下三项不在本票范围内，不改变本票结论，但必须由其他工单接手：

1. **RM-SPACE-002 — daemon 原生 Space 手势未落地**（串行 ticket 已另开）
   - 临时 daemon 的 `switchSpace` RPC 切到目标 Space 8374 返回 `outcome=failed`；engine 诊断（两次 run 完全一致，category `desktop`，level `error`）：`the native Space gesture did not land; no private current-Space write was attempted`。
   - 失败点在 `split-space-switch-target`，即**前向**切到目标 Space，早于任何 `moveContainerToSpace`。
   - 关键对照：`RM-SPACE-001` PASS，其日志显示 probe **进程内** `SystemDesktop::switch_space` 切到同一个 8374 成功（`original:1 target:8374 restored:1`）。差别在 driver，不在 Space。
   - 记录更正：先前的两种归因（"窗口移动步骤失败"、"restore 被拒"）都错了，已按 daemon 日志更正；probe 的 `space_restored=... outcome:Failed` 是后果，不是原因。
   - run：`20261127T183445-76508`、`20261127T183532-76917`（两次均 FAIL，未超过重试上限）。

2. **RM-RECON-001 — 手动对账未收敛**（需另开 ticket）
   - 两次 run 数值完全一致：`completedReconciles 2 -> 3`，live frame `367x324 at (1520,714)`，目标 `447x384 at (1460,684)`。因此**不能**按 `AGENTS.md` 的已知偶发处理。
   - 本 case 不涉及 Space 切换（`space_prepared=already space:1`），与第 1 项无关。
   - run：`20261127T184149-82598`、`20261127T184236-83273`（FAIL，附 `reconcile-failure-dump.json`）。

3. **遮挡盲区 — 已知 probe 限制，附正面证据**
   - 限制：fixture 把 Slot Drag Handle 固定放在 `display.origin + (100,100)` 的 `user_spaces[0]` 上；任何 owner 窗口只要覆盖该点，命中测试就会返回那个窗口。`canonical_user_space`（`scripts/real-machine-regression:1006` 与 `spool_system_probe/rules.rs:132`）硬编码 `user_spaces[0]`，**没有任何 flag / env / config 可以改目标 Space**，因此不可绕开。
   - 影响面：`RM-INPUT-002`、`RM-PERF-002`、`RM-PROFILE-001` 三个 case 共用 `verify_underlay_contract()`（`interaction.rs:629` / `:1946`），**一个窗口同时致盲三个 case**，本次这三个都记 BLOCKED 而非 FAIL。
   - 正面证据（本票真正想要的行为）：Chrome #203532（layer 0，`12,43 1163x1025`）覆盖 handle 点 `(112,109)`，Underlay 面板在 `BelowNormal(-1)` 正确上屏，命中测试返回覆盖窗口、点击**穿透到应用**。这正是「被遮住的把手不吃点击」。

### 立即可做的人工观察（合计 < 10 分钟）

前提：`./scripts/real-machine-regression prepare <CASE> --json` 只**生成** instructions 与 run 记录，**不搭建 fixture**；fixture 需要 agent 在场。因此下面按「一次坐下、agent 在旁边 prepare」来排。桌面现在没有 fixture，owner 单独无法完成其中任何一项的布置。

建议顺序（先做不需要改系统设置、不需拔硬件的）：

| # | Case | 耗时 | 为什么排这里 |
| --- | --- | --- | --- |
| 1 | `RM-VISUAL-002` | ~2 分钟 | 只需指针，不需要 Space 或多屏；覆盖面最广（cursor / 闪烁 / 材质） |
| 2 | `RM-VISUAL-003` | ~2 分钟 | 与 INPUT-002 同一 fixture，agent 一次布置可用两遍 |
| 3 | `RM-VISUAL-001` | ~1 分钟 | 只需按 F3 |
| 4 | `RM-DISPLAY-005` | ~3 分钟 | 已有双屏，只需观察 + 一次 agent 侧切 Space |
| 5 | `RM-VISUAL-004` | ~2 分钟 | 需要 Chrome 双窗口 |
| 6 | `RM-STAGE-001` | ~3 分钟 | 需要改 Stage Manager（系统设置），owner 手动开关 |
| 7 | `RM-DISPLAY-002` | ~1 分钟 | 需要物理拔插副屏，最后做 |

`RM-FAIL-001` 未列入：它需要逐步撤销 TCC 权限，风险与耗时都超出「一次坐下」的范围，应单独安排。

每一项的**通过**与**失败长什么样**（owner 照着看）：

- **RM-VISUAL-002**（指针 / 闪烁 / 材质）：通过＝指针经过 Split Handle 时变成对应的调整方向光标，拖动过程中窗口连续跟随、没有突然跳位或重影，松手后材质是模糊半透明的、不出现纯色块或错位。
  失败＝光标方向与分隔方向不符；窗口出现二次跳动或闪烁；出现黑色/纯色矩形、边缘错位，或某个 Overlay 盖在窗口内容上。
- **RM-VISUAL-003**（Slot Drag 反馈）：通过＝抓住 Slot Drag Handle 后源 Slot 高亮，拖过每个有效目标时出现不遮挡内容的轮廓，悬停的那个目标轮廓更强；拖到浮动窗口或无效区域不出现可投放状态；在无效区域松手后所有轮廓立刻消失、光标恢复、窗口位置不变。
  失败＝把手抓不住或抓错；有效目标没有轮廓；松手后轮廓/高亮残留；或松手后窗口意外重排。
- **RM-VISUAL-001**（Mission Control 替身）：通过＝按 F3 后在目标 Space 能看到替身，其他 Space 看不到。
  失败＝替身出现在不该出现的 Space，或在目标 Space 里看不到；或替身在 F3 里呈现为空白。
- **RM-DISPLAY-005**（双屏把手归属）：通过＝每块有平铺边界的屏只显示自己那套把手，且落在该屏范围内；空 Space 或只有浮窗的屏没有把手。
  失败＝把手出现在错误的屏幕上、或同一套把手在两块屏各画一次；切走一块屏的 Space 时另一块屏的把手跟着消失或移动。
- **RM-VISUAL-004**（Chrome 标签不被拦截）：通过＝把一个标签从 Chrome 拖到另一个 Chrome 窗口，全程不出现 Spool 的把手、源高亮、目标轮廓、抓手光标或旧 Drop Zone 外框，松手后 Chrome 正常完成转移。
  失败＝拖标签时出现任何 Spool 视觉反馈，或标签转移失败/窗口链被改动。
- **RM-STAGE-001**（Stage Manager 暂停）：通过＝开启 Stage Manager 后 `spool status` 显示 `effectiveTilingEnabled=false`、`pauseReason=stageManager`，替身/把手/焦点气泡/拖拽反馈全部不可见且没有窗口被写入；关闭后布局恰好恢复一次，Window Chain / Slot Profile / focus 都保留。
  失败＝暂停期间仍有 Spool 视觉元素或窗口被移动；关闭后布局没有恢复，或恢复后链/profile/focus 丢失，或反复重排不止一次。
- **RM-DISPLAY-002**（物理拔插）：通过＝拔掉副屏后没有窗口滞留在屏外，副屏的窗口不被吸到主屏；插回后 Space 与焦点能恢复。
  失败＝拔掉后窗口卡在不可见区域、或全部被搬到主屏；插回后窗口停在错误 Space。

### 流程教训：probe 修正必须先提交，再跑依赖它的 case

这次真机 block 最大的过程问题不是任何一个 case 失败，而是**先改 probe、后提交**：修正从 18:30 一直留在工作树里，直到 18:47（`4c5d8b3c`）才提交，而所有 case 都在 18:47 之前跑完。结果是 34 次 run 里有 30 次 `dirty=true`。`./scripts/real-machine-regression run` 会从工作树**重新编译** probe，所以那些 run 实际跑的是「`a7964174` + 未提交的 probe 修改」，对产品代码仍然有效，但**没有一次能作为干净 checkout 的证据被引用**——`/scripts/check-doc-contracts` 要求被引用的 run 同时满足 `status: PASS` 与 `dirty: false`。

换句话说：**probe 修正一旦影响 case 结果，就必须先 commit，再跑依赖它的 case。** 否则无论攒到多少 PASS，整个 block 都是不可引用的；而 `dirty` 标记不像 FAIL 那样显眼，它会安静地读成一个绿色的 PASS。本次已按此重跑：在干净 checkout `6c518a1e` 上重跑全部 21 个 PASS case，21 次全部记录 `dirty=false`，每个 case 的 `clean_rerun` 字段给出可引用的 run id。判据不变（仍为 21 PASS / 2 FAIL / 5 BLOCKED），改变的只是 PASS 集合现在可引用。

### 本票未做的事（不得被读成通过）

- 7 个人工观察项一项也没做：owner 不在场，没有 prepare、没有截图、没有 verify。全部保持 `待人工验收`。
- `RM-FAIL-001`、`RM-APP-001`、`RM-RESCUE-001`、`RM-PERF-001` 及未列的 conditional / human case 未执行。
- 没有创建或删除任何 Space；中途自己出现的 Space 8374 未动（不是本 session 创建的）。
- 未触碰显示器排列与系统设置；`init.lua` 的 legacy Lua 警告为既有已知状况（#110 移除 Lua 配置），观察记录，无需动作。
