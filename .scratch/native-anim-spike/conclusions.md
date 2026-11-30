# spike-133 结论（native-anim spike, w-prototype）

日期：2026-12-01。Owner 指示单轮收敛，以下为第一轮数据的结论。原始日志与截图在本目录；探针源码在 `/tmp/spike-133/`（一次性，不进仓库）。

## 问题 1：真实窗口原生动画与 spool 对账是否打架（echo 战争）

**每 App 一行**（AXEnhancedUserInterface 强制 ON，绕过 guard，spool 同款 size→pos→size 写协议）：

| App | 动画? | 中间帧/时长 | 中途 retarget |
| --- | --- | --- | --- |
| Ghostty | **动** | 12 帧 / 0.27s，单调 ease-out | 平滑重启，0 跳变 |
| Chrome | **动** | 13 帧 / 0.26s，单调 | 1 帧路径弯折后收敛，不 stutter |
| Safari | **动** | 13 帧 / 0.27s，单调 | 平滑重启，0 跳变 |
| Finder（对照） | **动**（仅 5 帧 / 0.11s，短） | 单调 | 4 次位置跳变（tween 太短被截断） |

要点：
- **动画真实存在**：四个 App 全部播 0.1–0.27s 的原生 tween，60Hz 下有 5–13 个中间帧，全程单调（无反弹）。
- **echo 窗口真实存在**：AX 读回在写入后**立即返回目标帧**（echo），而 CG 要 40–270ms 后才 settle。这个差窗就是 spool `LayoutGeometryEcho` 抑制窗口要覆盖的时段。
- **中途 retarget 不跳变**：App 的行为是「从当前位置重启 tween 指向新目标」，不排队、不忽略、不 stutter（Finder 除外，tween 太短会被截断）。
- **Chrome/Ghostty 对「size+位置」组合写的位置部分有选择性忽略**（ landed size 对、position 偏差 30–70pt，见 q1-*.log）；单写位置无此问题。
- **对活 daemon 的 echo mismatch 计数：UNVERIFIED**（单轮指示下未起 daemon 对照；机制在 AX/CG 层已确认——echo 与 tween 并存，若抑制窗口 < tween 时长，每个中间帧都是潜在 mismatch → 重写 → 动画重启）。

## 问题 2：spool 自有 NSWindow 能否原生动画

**每路一行**：

- **(a) AppKit 原生 — 可行**：`setFrame:display:animate:YES` 14 帧平滑 tween（~0.43s 系统时长）；`NSAnimationContext` + `animator()` 15 帧，duration 基本按设定（0.35s→实测 0.42s），easeInOut 可见。
- **(b) AX enhanced UI 打自己 — 不可行**：对自己 app 元素设 `AXEnhancedUserInterface` 返回 `-25208`；AX size 写被拒（`-25200`），只有 position 生效（瞬时，无动画）。此路死。
- **打断语义（附带）**：动画进行中直接 `setFrame` **不会**取消动画（帧继续走向原目标）；开一个**新的** `NSAnimationContext` 动画才会平滑 retarget（路径从当前位置弯向新目标，27 帧无跳变）。

## 推荐方向（一句话）

替身运动走 **(a) AppKit 原生动画**（`animator()`/`NSAnimationContext` 控时长与缓动，`setFrame:display:animate:YES` 兜底）；真实窗口保持 guard 抑制增强 UI 的即时写，**echo 战争在新模型下自然消失**——只要对动画中的替身 retarget 时「先显式取消（`removeAllAnimations`）再起新动画」，就得到干净的 retarget 语义。

## 证据清单

- `q1-{ghostty,ghostty2,chrome,safari,finder}.log` — 60Hz 采样全程 + readback + 三段 retarget
- `q2.log`（dbgq2b）— a/a2/a3/b/b2 五段；`q2-a3.log` — animator 打断 vs 重定向对照
- `shots/ghostty-*.png`、`shots/Chrome-*.png`、`shots/Safari-*.png` — Q1 缓动序列（8 连拍）
- `shots/q2a-*.png` — Q2 替身动画中帧
- `evidence.json` — 结构化结论

## 环境还原

四个 App 窗口已还原到实验前 frame；`AXEnhancedUserInterface` 全部回 false；无残留 daemon/探针进程；fixture 无（直接用既有窗口）。探针 crash 产生于 `String(format:)` 的 `%s` 误用，已修复并清理了 DiagnosticReports。
