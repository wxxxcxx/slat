# 原型 108：Space 切换的可调时长动画是否可行

Status: 真机原型完成；结论与参数建议见下。Date: 2026-11-27 01:56–02:22 CST。
Host: Darwin 27.0.0（macOS 27），单显示器 `E92F715F-CCDC-44E8-9CFF-F80F7B16005A` 1920x1080。
Branch: `wxxxcxx/proto-108-space-anim`（一次性实验，不合入 main）。
证据：`.scratch/space-switch-animation/evidence/*.json`（40 份原始帧数据）；日志 `matrix.log` / `matrix-ease.log`。

## 一句话结论

**可行。** 把 `post_native_space_gesture` 的 began→changed→ended 三连发改成「began + N 个带递增 progress 的 changed + ended，持续 T 毫秒」后，macOS 会播放真实可见的 Space 过渡动画；T=120/250/400 ms 分别观测到 13–16 / 33–39 / 51–56 个不同的菜单栏 x 位置（~60 Hz 采样），读回全部 `Switched`、无双菜单栏，最慢一次落地 552 ms（delta=2, T=400, flat）仍在 `SWITCH_DEADLINE`=2 s 内。**关键限制：progress 必须是递增曲线；恒定 0.1（当前产品值）只能得到静止的中间偏移，不是平滑动画。**

## 判定方法（中间帧）

一次性 Swift 工具 `space_gesture_proto.swift`：
- 每 ~16 ms（Thread + `usleep(16_000)`）采一次 `CGWindowListCopyWindowInfo(.optionOnScreenOnly)`；
- 取 owner=`Window Server`、layer=24（每 Space 的菜单栏）的窗口，记录其 `kCGWindowBounds.X`；
- 稳态时只有一条菜单栏且 `x=0`；动画期间窗口被绘制在相对于屏幕的偏移位置（本次实测步长 1984 pt = 屏幕宽 1920 + 间距 64）。
- **中间帧判据**：任意采样帧里出现 `x != 0` 的菜单栏；**平滑度判据**：`distinctX`（整段采样中不同 x 值的数量）与 `frames`（含非零 x 的采样帧数）。`distinctX` 大说明位置连续变化；`distinctX≈4–8` 说明卡在固定偏移。
- 每帧同时读 `SLSCopyManagedDisplaySpaces` 的 `Current Space.id64` 与 `SLSCopySpacesForWindows` 的菜单栏 Space 归属；原始 JSON 保留完整 `samples`（每帧 t/cur/bars/wins）。

## 结果表：T × delta

表内数字为一次代表性试跑；完整 40 次试跑见 evidence 目录与下方生成脚本。
`distinctX` / `frames` 越高越平滑；所有格子的 `Switched=true`、`doubleBar=false`。

| T (ms) | delta | 曲线 | 中间帧? | distinctX / frames / 跨度 | 读回耗时 | Switched | 双菜单栏 |
|---|---|---|---|---|---|---|---|
| 0（基线） | +1 | flat | 仅 1 帧瞬态 | 4 / 1 / 0 ms | 69 ms | ✅ | ❌ |
| 0（基线） | −1 | flat | 仅 1 帧瞬态 | 3 / 1 / 0 ms | 77 ms | ✅ | ❌ |
| 0（基线） | +2 | flat | 仅 1 帧瞬态 | 3 / 1 / 0 ms | 79 ms | ✅ | ❌ |
| 120 | +1 | flat | 有，位置固定 | 6 / 5 / 84 ms | 154 ms | ✅ | ❌ |
| 120 | −1 | flat | 有，位置固定 | 6 / 6 / 103 ms | 158 ms | ✅ | ❌ |
| 120 | +2 | flat | 有，位置固定 | 8 / 8 / 201 ms | 266 ms | ✅ | ❌ |
| 250 | +1 | flat | 有，位置固定 | 4–6 / 12 / 222–232 ms | 289–295 ms | ✅ | ❌ |
| 250 | −1 | flat | 有，位置固定 | 4–6 / 12 / 226–238 ms | 284–295 ms | ✅ | ❌ |
| 250 | +2 | flat | 有，位置固定 | 7 / 12 / 301 ms | 375 ms | ✅ | ❌ |
| 400 | +1 | flat | 有，位置固定 | 4 / 18 / 369 ms | 443–448 ms | ✅ | ❌ |
| 400 | −1 | flat | 有，位置固定 | 4 / 19 / 374 ms | 443 ms | ✅ | ❌ |
| 400 | +2 | flat | 有，位置固定 | 7–8 / 20 / 448–479 ms | 520–552 ms | ✅ | ❌ |
| 120 | +1 | **easeInOut** | **有，连续变化** | **15 / 5 / 91 ms** | 150 ms | ✅ | ❌ |
| 120 | −1 | **easeInOut** | **有，连续变化** | **13–16 / 4–5 / 83–84 ms** | 149–156 ms | ✅ | ❌ |
| 120 | +2 | **easeInOut** | **有，连续变化** | **15 / 5 / 173 ms** | 248 ms | ✅ | ❌ |
| 250 | +1 | **easeInOut** | **有，连续变化** | **33–34 / 11 / 201–216 ms** | 280–287 ms | ✅ | ❌ |
| 250 | −1 | **easeInOut** | **有，连续变化** | **33–36 / 11–12 / 220 ms** | 284–291 ms | ✅ | ❌ |
| 250 | +2 | **easeInOut** | **有，连续变化** | **39 / 13 / 269 ms** | 344 ms | ✅ | ❌ |
| 400 | +1 | **easeInOut** | **有，连续变化** | **52 / 17 / 352 ms** | 442 ms | ✅ | ❌ |
| 400 | −1 | **easeInOut** | **有，连续变化** | **51 / 17 / 355 ms** | 433 ms | ✅ | ❌ |
| 400 | +2 | **easeInOut** | **有，连续变化** | **54–56 / 19–20 / 433–445 ms** | 503–538 ms | ✅ | ❌ |

曲线对照（T=250, delta=+1）：`flat` → 4 个不同 x（静止偏移），`linear` → 37，`easeInOut` → 33–34。linear 与 easeInOut 都能连续变化；easeInOut 的位移更集中于中段（实测 t=43→244 ms 内 x 从 −13 → −1177，前 25 ms 基本不动），手感更接近系统动画。

### 代表性帧轨迹（ease-t250-d1.json, T=250, delta=+1）

```
t=   0  cur=6627  x=[0]                              # 稳态
t=  43  cur=6627  x=[-1997, -13, 1971]                # 动画开始
t=  86  cur=6627  x=[-2098, -114, 1870]
t= 147  cur=6627  x=[-2641, -657, 1327]               # 中段
t= 204  cur=6627  x=[-2977, -993, 991]
t= 244  cur=6627  x=[-3161, -1177, 807]               # 动画末段
t= 289  cur=8241  x=[0]                               # 落地
```

## 系统快捷键通道 vs 拉伸手势（新增对照）

用同一个工具加 `transport=chord` 模式，复刻 `post_animated_space_shortcut`：合成 `Ctrl+Fn+←/→`（keycode 0x7b/0x7c + `.maskControl|.maskSecondaryFn`，`HIDEventTap`），不改产品路径。

| 通道 | delta | distinctX / frames / 跨度 | 总耗时（读到目标 Space） | Switched | 双菜单栏 | 动画性质 |
|---|---|---|---|---|---|---|
| chord | +1 | 76 / 25 / 518 ms | 601 ms | ✅ | ❌ | 连续、约 560 ms 的系统动画 |
| chord | −1 | 73 / 24 / 498 ms | 590 ms | ✅ | ❌ | 同上 |
| chord | +2 | 75 / 25 / 528 ms | 606 ms | ✅ | ❌ | **一段**贯穿两个 Space 的连续动画，不是两段串行 |
| chord | −2 | 72 / 24 / 520 ms | 625 ms | ✅ | ❌ | 同上 |
| 拉伸手势 easeInOut T=250 | +1 | 33 / 11 / 216 ms | 287 ms | ✅ | ❌ | 连续、约 200 ms 动画 |
| 拉伸手势 easeInOut T=250 | +2 | 39 / 13 / 269 ms | 344 ms | ✅ | ❌ | 按 T 计时，不叠加步数 |

**问题 1（可见动画）**：chord 每次切换都有可见动画，中间帧跨度 ~490–530 ms，distinctX 70–76，比拉伸手势平滑一倍以上（每帧位移更小）。

**问题 2（delta=1 vs 2）**：两次 chord 键击紧挨着发（间隔 <1 ms），系统把它们合并成一段动画：delta=2 的总耗时（606/625 ms）与 delta=1（590/601 ms）几乎相同，菜单栏从起点直接滑过两个 Space 的距离（实测 t=43 ms 时目标 Space 菜单栏已在 x=3866，滑到 0 落地）。不是两段串行播放。

**问题 3（读回与双菜单栏）**：4 次 chord 全部 `Switched=true`、落地后只有一条菜单栏。

**问题 4（快捷键禁用/改键）**：临时把 `com.apple.symbolichotkeys` 的 79/81 `enabled` 改为 0（`PlistBuddy` + `killall cfprefsd`，已确认 `defaults read` 读到 0），合成 chord **仍然成功切换**：
- `chord-hotkey-disabled81.json`：81=0，delta=+1 → 603 ms Switched；
- `chord-hotkey-disabled79.json`：79=0/81=0，delta=−1 → 580 ms Switched。
也就是说本机实测**没有**出现「明确失败」；合成 HID 键盘事件绕过了 symbolic hotkey 的 enabled 检查（或 WindowManager 缓存了设置直到重新登录）。这与 ADR-0033「快捷键被关掉时读回失败、按失败处理」的假设不一致——实现票不能依赖读回判据来检测该场景。测试后设置已逐字节还原（`diff` 无差异）。

**问题 5（对比）**：
- 平滑度：chord 最优（70+ distinctX）；拉伸手势 easeInOut 次之（33–56），flat 最差（4–8，静止偏移）。
- 总时长：chord 固定 ~600 ms（且 delta=2 不叠加）；拉伸手势可控、T + 30–140 ms 落地。
- 可靠性：两者 100% 落地、无双菜单栏；但 chord 对系统快捷键设置的依赖在本机不成立（禁用仍切），改键场景未实测（需真机改键后重跑，属于额外人工验收）；拉伸手势只依赖私有 payload 构造，已在 `gesture-landing.md` 验证过 10/10。
- 手感取向：Owner 想要「macOS 自带过渡动画」，chord 的动画曲线确实更顺；但如果要求可调时长且不依赖系统快捷键设置，拉伸手势的 easeInOut 更合适。

## 推荐参数（供实现票直接照做）

- **默认时长**：250 ms（T=250）。理由：中间帧 33–39 个、跨度 ~220 ms，肉眼明显但不拖沓；落地 280–345 ms，比 chord 的 600 ms 快近一倍，且在 2 s deadline 内有充足余量。若 Owner 明确要求系统级顺滑度，可把默认设为 chord，但需先解决快捷键设置依赖问题。
- **progress 曲线**：`easeInOut`：`p(i) = direction * 0.9 * (0.5 - 0.5*cos(π * i/steps))`，i=0..steps，`direction = delta>0 ? -1 : +1`（自然滚动开启）。幅度必须递增到接近 0.9；恒定 0.1 只得到静止偏移。起始不要给 0（实测 0.02 起步也可以，但 0.9 余弦更顺）。
- **事件间隔**：16 ms（~60 Hz），`steps = round(T / 16)`；T=250 用 15 步。先预构建所有事件再发，避免半途失败留下 partial gesture。
- **ended 相位参数**：progress 取最后一步的值（≈0.9 × direction），velocity_x 仍为 `direction * 9999.0`（保留现有 fling，实测正常落地、不黑屏）。不要减小 progress 到 0（原构造里 `1e-4` 会黑屏落地）。
- **delta>1 是否叠加**：**不叠加时长**。每个 Space 各发一组 began+changeds+ended，组间 `usleep(30_000)`；总耗时约 T + 35–100 ms（delta=2, T=250 easeInOut 实测 344 ms，即 T+~60 ms）。若想让它更像 chord 的单段动画，可把两组 changed 交错发送，但本次原型验证了顺序发送即可正确落地。
- **额外处理**：无需改读回判据、无需降级路径；`SWITCH_DEADLINE=2s` 足够。实施时须冒烟测试自然滚动关闭的机器（本原型只测了默认开启）。

## 复现

```shell
swiftc -O -o /tmp/space-switch-animation/space_gesture_proto \
  .scratch/space-switch-animation/space_gesture_proto.swift
# 单个 case（T, delta, auto-target, evidence 路径, 曲线, 标签, transport）
/tmp/space-switch-animation/space_gesture_proto 250 1 auto \
  .scratch/space-switch-animation/evidence/manual.json easeInOut manual gesture
# chord 通道
/tmp/space-switch-animation/space_gesture_proto 0 -1 auto \
  .scratch/space-switch-animation/evidence/manual-chord.json flat manual-chord chord
# 全矩阵
.scratch/space-switch-animation/run-matrix.sh
.scratch/space-switch-animation/run-matrix-ease.sh
```

## 环境问题与限制（如实记录）

- 实验过程中 Space 集合从 `[1, 3987, 6627, 8241]` 变成 `[1, 6627, 8241]`——`3987` 消失（全屏窗口退出全屏），与 gesture-landing.md 记录的现象同类；实验不写 Space 集合。
- 当前 Space 8241 是 type=4 全屏 Space（Orca）；开跑前用 `space_lab27 -1` 连按切回普通 Space 1/6627，跑完切回 8241。
- 两次读到不同 Space（SLS 快照在通知风暴中短暂不一致）；原型以单一时刻的 `displayStates()` 为准计算目标，并在读回时轮询到 deadline。
- 桌面同时有实验 daemon（本 worktree `.build/product/spool run`）管理窗口；实验前后按任务要求 quit 外部 daemon、跑完恢复单实例。
- 未做 delta=2 且 T=250 的 easeInOut 重复三次稳定性跑（只跑一次），实现票可补。

## 使用的 w 技能步骤

- `w-prototype`：一次性代码、明确标记 `prototype:`、从问题出发、不留产品路径。
- `w-research`：按任务必读清单读 `skylight.rs`、`gesture-landing.md`、ADR-0033 与 AGENTS.md，用已有真机 payload 构造而非从头试。
