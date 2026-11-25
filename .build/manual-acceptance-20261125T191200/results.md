# standin-space/03 注入式 fixture — 端到端执行结果

- 时间：2026-11-25 19:12–19:16 CST
- 仓库：`/Users/W/.orca/workspaces/spool/wizard-refresh`（分支 `wxxxcxx/wizard-refresh`，向导提交 `13e2596c`）
- daemon：main 构建、pid 8284，二进制 `/Users/W/.orca/workspaces/spool/rm-two-tickets/.build/product/spool`（本 worktree 没有 `.build/`，CLI 复用同一二进制）
- daemon 环境：`SPOOL_DAEMON_LOG=/tmp/spool-daemon-rm.log`、`SPOOL_DEBUG_POINTER=1`
- 机器：macOS 27.0.1 build 26A434，单显示器 Mi Monitor 1920×1080
- Space：`#1`（受管窗口与替身）、`#3987`（普通 Space，3 个 Ghostty）、`#3794`（原生全屏）
- 证据目录：`.build/manual-acceptance-20261125T191200/`

## 结论

| 项 | 结果 | 说明 |
| --- | --- | --- |
| 注入 fixture（向导 §7 的命令） | **PASS** | worker 回 `started` + `dispatched`，替身被移入 Space #3987，切到 B 后肉眼可见 |
| reconcile 记 mismatch + dismissed | **PASS** | 两个替身各一对 Notice，字段齐全，`rebuildCount=0` |
| B 停留期间不重建 | **PASS** | 停留 6 秒 + 第二次 reconcile，`rebuilt` 行数 = 0 |
| 回 #1 只重建一次（`rebuildCount=1`） | **PASS** | 每个替身各一条 `rebuilt`，`rebuildCount=1`；之后再次 reconcile 不新增 |
| 树仍属 Space #1 | **PASS** | `t:3 window=74`、`t:4 window=98` 仍在 Space #1 的 Window Chain |
| 重建路径无真实窗口写入 | **PASS（运行时支持）** | 重建只 `present` 替身；日志里的 frame 写入是 parked 位置收敛的既有重试，见下 |
| B 全程不出现替身 | **SKIPPED** | 注入式 fixture 下替身本来就被移进 B；该项无法由本 fixture 证明 |

## 实际执行的命令

```sh
# 1) 记录日志起点（向导的 log_mark）
OFF=$(stat -f%z /tmp/spool-daemon-rm.log)

# 2) 注入：与向导 §7 打印的片段逐字相同，SPACE_B=3987
DAEMON_PID=$(pgrep -x spool | head -1)
swift -e 'import CoreGraphics; import Foundation; let pid = Int(CommandLine.arguments[1])!; let space = CommandLine.arguments[2]; let ids = (CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []).filter { ($0[kCGWindowOwnerPID as String] as? Int) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 && ($0[kCGWindowIsOnscreen as String] as? Bool) == true }.compactMap { $0[kCGWindowNumber as String] as? Int }; print("{\"version\":1,\"space\":\(space),\"windows\":\(ids)}")' "$DAEMON_PID" 3987 \
  | .build/product/spool __spool-window-space-worker-v1

# 3) 按向导流程观察
spool space switch 3987
spool reconcile            # 在 B：detected + dismissed，rebuildCount=0
sleep 6 && spool reconcile # 仍在 B：无 rebuilt
spool space switch 1       # 回 A：约 2 秒后每个替身重建一次
spool reconcile            # 再跑一次：不新增 rebuilt
```

注入输出（`inject-run3-output.txt`，run 1/2 相同）：

```json
{"version":1,"event":"started"}
{"version":1,"event":"dispatched"}
```

耗时（`inject-output.txt` / `inject-run2-output.txt`）：

- `swift -e` 发现并拼请求：0.23–0.27 s
- worker 进程（含 1 s linger）：1.26–1.30 s
- `spool reconcile`：0.08 s
- `spool space switch`：约 2 s（产品自身的 2 秒确认序列）

## 三次执行

| 轮次 | 做法 | 结果 |
| --- | --- | --- |
| run 1 | 停在 Space #1 直接 reconcile | detected/dismissed 后 **同一次 reconcile 内立即重建**（56 ms 内），每个替身 `rebuildCount=1` |
| run 2 | 首次验证「切到 B 再 reconcile」流程 | detected/dismissed 时 `rebuildCount=1`（上一轮遗留的 pending 计数未清），B 内 0 次重建；回 A 后各重建一次 |
| run 3 | 先 settle 清掉 pending，再按向导逐字执行 | 干净计数：detected `rebuildCount=0` → 回 A 后 `rebuilt` 行 `rebuildCount=1`，全程只重建一次 |

### run 3 日志（`/tmp/spool-daemon-rm.log`，`log-offset-run3.txt` 之后）

在 B reconcile（19:15:02.495）：

```json
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"0","standinWindow":"194418","window":"74"},"level":"notice","message":"stand-in Space mismatch detected",...}
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"0","standinWindow":"194418","window":"74"},"level":"notice","message":"stand-in Space mismatch dismissed the stand-in",...}
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"0","standinWindow":"194419","window":"98"},"level":"notice","message":"stand-in Space mismatch detected",...}
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"0","standinWindow":"194419","window":"98"},"level":"notice","message":"stand-in Space mismatch dismissed the stand-in",...}
```

B 停留 6 秒 + 第二次 reconcile：`grep -c 'stand-in Space stand-in rebuilt'` = **0**（19:15:09）。

切回 A（switch 命令 19:15:30 返回，重建 19:15:32.30–32.32，约 2.3 s 后）：

```json
{"category":"standin-space","fields":{...,"rebuildCount":"0","standinWindow":"194439","window":"74"},"level":"info","message":"stand-in Space membership unreadable",...}
{"category":"standin-space","fields":{...,"rebuildCount":"0","standinWindow":"194440","window":"98"},"level":"info","message":"stand-in Space membership unreadable",...}
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"1","standinWindow":"194418","window":"74"},"level":"notice","message":"stand-in Space stand-in rebuilt",...}
{"category":"standin-space","fields":{"abandoned":"false","actualSpaces":"3987","expectedSpace":"1","rebuildCount":"1","standinWindow":"194419","window":"98"},"level":"notice","message":"stand-in Space stand-in rebuilt",...}
```

之后再执行一次 `spool reconcile`（19:15:42）：`rebuilt` 行数仍为 **2**，没有重复重建。

### 树与替身状态（`run3-final-dump.txt` / `run3-final-tree.txt`）

```
    2     tiling  yes>#74  #74  Telegram          ... space=#1  standin-real=#74  onscreen=yes  visible=yes
    3     tiling  yes>#98  #98  Activity Monitor  ... space=#1  standin-real=#98  onscreen=yes  visible=yes

Space #1 on E92F715F-... (current)
        t:3 window=74
        t:4 window=98 (focused)
Space #3987 on E92F715F-...
        （无 window 74/98）
```

新替身的 WindowServer 窗口号是 194439/194440（`run3-final-spool-windows.txt`，`onscreen=1`）。

### 真实窗口写入

run 3 中 window 74/98 的非 `standin-space` 事件（`run3-real-window-events.log`）：

- 19:15:30.03 两条 `window facts unreadable`（AX 快照失效，Space 切换的正常噪声）
- 19:15:32.21 / .25、19:15:36.17 / .21、19:15:42.70 / .74 各一对 `window frame not as requested on consecutive passes`
  - `expectedFrame` 的 y=1079（窗口 parked 到屏外），`actualFrame` 的 y=1014/1028——系统按最小尺寸夹住，这是 parked 位置收敛的既有重试（`retryStreak` 6→8），不是重建路径的写入。

重建本身只有 `present`，没有伴随的 frame 写入；确定性测试仍断言重建路径零真实写入。

## 与向导原稿的差异（已同步修正）

1. **在 Space A 直接 reconcile 会当场重建**：目标 Space 可见时，同一次 reconcile 内就 dismiss + rebuild（run 1，56 ms）。向导新增提示，并保留「切到 B 再 reconcile」作为能观察到 B 的流程。
2. **回 A 的重建不是瞬时**：`space switch` 自带 2 秒确认，重建在命令返回后约 2.3 s 出现；向导改为「等 2–3 秒，没出现再执行一次 spool reconcile」。
3. **rebuilt 行报的是旧替身号**：`standinWindow` 是刚被销毁的窗口，新替身号出现在紧随的 `stand-in Space membership unreadable`（Info）行；向导加了说明。
4. **判定口径**：clean run 里 detected 的 `rebuildCount=0`，rebuilt 行才是 `1`；向导的判定标准已按此写明，并把 parked 收敛的 frame 错误排除在「重建路径写入」之外。

## 环境说明与残留

- 本 worktree 没有 `.build/`，`SPOOL_BIN` 用正在运行的 daemon 同一二进制；向导本身仍默认 `<repo>/.build/product/spool`，与文档一致。
- `spool status` 的 `Active System Windows` 全程为 `AX window snapshot is warming is unavailable`（与 2026-11-25 上一轮验收相同），不影响本项判定。
- `log show --last 2m --predicate 'subsystem == "com.spool" AND category == "standin-space"'` 只输出表头、0 条记录（`log-show-empty.txt`），再次确认向导改抓文件日志是必要的。
- 还原：Space 回到 `#1`；窗口 74/98 均为替身态且在 Space #1；focus 仍在 #98（与基线一致）；指针未移动。

## 证据索引

| 内容 | 路径 |
| --- | --- |
| 基线 status/tree/dump | `00-baseline-status.txt`、`00-baseline-tree.txt`、`00-baseline-dump.txt` |
| run 1（A 内立即重建） | `inject-output.txt`、`standin-space-after-inject.log` |
| run 2 注入与 B 内日志 | `inject-run2-output.txt`、`standin-space-in-B.log`、`rebuilt-count-while-B.txt` |
| run 3 注入 | `inject-run3-output.txt`、`log-offset-run3.txt` |
| run 3 B 内检测 | `run3-standin-space-in-B.log`、`run3-reconcile-B.txt`、`run3-reconcile-B2.txt` |
| run 3 回 A 重建 | `run3-switch-A.txt`、`run3-standin-space-back-in-A.log`、`run3-rebuilt.log` |
| run 3 最终状态 | `run3-final-dump.txt`、`run3-final-tree.txt`、`run3-final-status.txt`、`run3-final-spool-windows.txt` |
| 真实窗口事件 | `run3-real-window-events.log` |
| log show 对照 | `log-show-empty.txt` |
