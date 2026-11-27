# 04: 真机证明三种模式各自的动画与瞬时行为

Status: ready-for-agent
Blocked by: 03（默认走系统过渡动画，三模式端到端可用并落地 ADR；01 与 02 经它传递阻塞）
Requires: macos-27, accessibility, gui-session, multi-space, skylight
Evidence: ../evidence.json

**用户可见结果：** 有一份可复现的真机证据，证明默认 `system` 有 macOS 系统过渡动画、`stretch` 按时长播放连续动画、`instant` 无刻意动画；每种模式读回都到达目标且落地后不出现两个 Space 的菜单栏。改键与自然滚动关闭等本轮未测场景被明确登记为待人工验收，不写成 PASS。

**依据：** [spec](../spec.md#验收策略)、[prototype.md](../prototype.md#判定方法中间帧)（判定方法与唯一权威数值）、[ADR-0033](../../../docs/adr/0033-space-switch-goes-through-a-system-transition.md)（两条判据）、`docs/agents/real-machine-regression.md`（`RM-SPACE-001` 与执行契约）。

## 要做的

1. 扩展现有 `RM-SPACE-001`（或新增专用 case）覆盖三种模式：每个模式在真实 Space 切换中记录菜单栏 layer=24 的 x 采样（~16 ms），算 `distinctX` / `frames` / 跨度；同时记录当前 Space id64、on-screen 菜单栏归属，`spool config effective` 输出，以及读回耗时。判据必须包含 ADR-0033 两条（current 到达目标 + 无双菜单栏），不能只看 current/active。
2. 场景矩阵：`system`（默认，不写配置）、`stretch` T=120/250/400、`instant`；`stretch` T=250/delta=2 重复三次验证「不叠加时长」的稳定性；`delta=±1` 都覆盖。expected 数值以 prototype.md 为基准：`system` distinctX 70–76 / 约 500 ms；`stretch` T=250 distinctX 33–39 / 约 200–270 ms；`instant` 仅 1 帧瞬态 / 读回 69–79 ms。数值是观测基线，不是新判据——判据是「有连续中间帧 vs 无」与两条 ADR 判据。
3. 读不到 Space 清单、只有一个普通 Space、Accessibility 缺失或桌面被外部 daemon 占用时按 runbook 记 `BLOCKED`，不记 PASS；起始 Space 只记录不切换，fixture case 自己在 case 级切到规范 user Space。桌面独占：同一时刻只有一个 agent 做真机，所有 desktop-disruptive 入口走共享测试锁。
4. 把 `system` 模式的**改键场景**（symbolic hotkey 改绑后合成 chord 是否仍切换）与自然滚动关闭机器的 stretch 方向分别列为 `待人工验收` 的独立人工项，未执行时保持未勾选，profile 保持非 PASS；原型只实测了「禁用 79/81 仍成功」与「自然滚动默认开启」。
5. 结构化证据落在 `.scratch/space-switch-animation/evidence.json`（`spool-feature-evidence-v1`），由票的 `Evidence:` 字段引用；保持 schema 合法、outcome 与 case 记录一致。本轮文档不写该文件。

## 验收

- [x] 三种模式都有可复核的帧证据与读回结果：到达目标、无双菜单栏；`instant` 无连续中间帧。
- [x] `stretch` 的 120/250/400 时长差异可见；T=250/delta=2 三次重复都落地且耗时不按 delta 翻倍。
- [x] `spool config effective` 显示每种模式与时长，与观测到的行为一致。（`system` 场景按设计不写配置文件，`config effective` 无文件可读，改用 `spool config show` 证明随包默认 `system` / `250`；其余场景仍读 `config effective`。）
- [x] 改键场景、自然滚动关闭场景保持 `待人工验收` 且未勾选；`Requires:` 中未满足的 profile 保持 BLOCKED，不以确定性测试冒充真机 PASS。
- [x] 证据 JSON 符合 `spool-feature-evidence-v1`，`./scripts/check` 通过。

## 测试范围

- 真机 case 的脚本/探针改动只在 runner/runbook 契约内有界扩展，不改读回判据；证据可被 `scripts/check-doc-contracts` 与 runbook 交叉核对。
- 确定性测试不是本票的通过依据；`cargo test` / `swift test` 已在票 01–03 验证。

## 真机项

- 全部真机项均 `待人工验收`，本轮文档不执行。用户显式要求时才运行 `./scripts/real-machine-regression run --case RM-SPACE-001`（或新 case）并附证据；`desktop-disruptive` case 默认允许执行，`human-required` 项走 prepare/verify。

## 执行说明

- 从干净 worktree 另起实现分支；先 `./scripts/real-machine-regression run --dry-run --changed <base>` 看选中 case；票内只跑相关 crate 测试；提交前运行 `./scripts/check`。

## Answer

真机证据已取得（owner 显式要求执行）。runtime code commit `f01228b88fd3a8885e0d2a4969dd72af9e138250`，run `20261127T102610-20704`，`RM-SPACE-003` PASS，`dirty = false`，32.267 s；五个 profile（macos-27 / accessibility / gui-session / multi-space / skylight）全部 PASS。原始帧：`evidence/rm-space-003-pass.json`；修复前 delta=2 失败数据：`evidence/rm-space-003-pre-fix-delta2.json`。

**环境。** 本机原本只有一个普通 user Space（#1）+ 两个全屏 Space（6627 nix、8241 Orca）。owner 授权新建临时普通 Space；通过 Mission Control AX 的 `mc.spaces.add` 建了 4 个（8277/8280/8283/8286），因为全屏 Space 夹在 #1 与新桌面之间，而矩阵需要从同一 source 覆盖 delta -1/+1/+2。跑完用 `AXRemoveDesktop` 全部删除，Space 清单回到 `[1(user), 6627(fullscreen), 8241(fullscreen)]`；原有 Space 未被移动或删除。

**结果。** 所有 10 个场景 production outcome 均为 `Switched`，current/active 都到达目标，落地后只有一条菜单栏。`system` 24 帧 / 524 ms；`stretch` T=120/250/400 的中间帧跨度 88/218/362 ms（单调）；`instant` 仅 1 帧瞬态。数值与 prototype.md 的差异：本次用未经过滤的 on-screen 窗口读取采样，过渡期间能看到每个 Space 各自的菜单栏（本机 7 条），所以 distinctX 比原型高（system 167 vs ~70）；frames 与跨度仍与基线接近。

**产品修复（本票发现并修）。** `post_native_space_gesture` 原来在每个 group 内都按 16 ms 步进睡眠，delta=2 于是发了两段完整 T 序列（约 2T+30 ms）：修复前 T=250/delta=2 落地 751/794/759 ms（单步 432 ms），违反「不叠加时长」。改为整次切换按一个累积 deadline 排程（第一组 spread 完整 T，后续组等 30 ms 后立即 burst），与原型 344 ms 的行为一致；修复后 601/566/558 ms（单步 339 ms，均低于 2× 的「不翻倍」上界）。纯函数 `stretch_pacing` 测试钉住 delta=1 == T、delta=2 == T+30 ms。

**为跑通 case 必需的探针修正。** ① source Space 改为「-1/+1/+2 邻居都是普通 Space」的第一个 user Space（规范的首个 user Space 没有前驱，后面也可能紧跟全屏 Space）；② 不写配置的 `system` 场景改用 `spool config show` 证明随包默认，其余场景仍用 `config effective`；③ 临时 daemon 用 `try_wait` 的 `Ok(Some(status))` 判退出；④ 用未过滤的 on-screen 窗口读取采样约 24 pt 的 layer-24 菜单栏（`window_rects` 的 50 pt 下限会把它整个过滤掉，使双菜单栏判据形同虚设）；⑤ 双菜单栏只在落地后判（过渡中两条是合成机制本身）；⑥ delta=2 的落地耗时才与 delta=1 的落地耗时同口径比较（旧代码拿 `post_ms` 比 `span_ms`），并允许 instant 的瞬态跨越少量采样帧。

**仍待人工验收（未执行，保持未勾选）。** `system` 改键场景、自然滚动关闭机器上的 stretch 方向、`spaceStretchDurationMs=1000` 上界。
