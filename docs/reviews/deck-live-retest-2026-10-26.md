# Spool Deck 真机复测（2026-10-26）

> **状态注记（2026-10-26）**：本记录中的 `Deck` 现称 **Column Tabs**，`DeckNext`/
> `DeckPrevious` 现为 `TabsNext`/`TabsPrevious`。正文保留当时用词，术语映射见
> [ADR 0026](../adr/0026-column-tabs-vs-native-tabs.md)。

## 结论

**PASS（core 事项全部通过）。** 在 `deck_runtime = "enabled"` 且以前台
`service run` 提供 active session 的条件下，普通 Stack、Deck native frame
commit、列宽 intent/clamp/居中、focus/raise、Deck step/scroll、minimized
成员排除和 pointer target 均通过结构化 inspect 与 `CGWindowList` 验证。

本次复测针对并取代同日早先在 `78fda163e4b7f6a9fc9bbfad76fad7b2c66d65f7`
上记录的 Enabled 阶段失败；当前 `main@e4842de9ce6a88ed03d3a699632301e584e12c06`
未发现阻塞上述 core 行为的产品 bug。内部 repair 次数、native AppKit tabs 和透明
窗口语义仍未获得可判定证据，见[残留 UNVERIFIED](#残留-unverified)。

## 基线与环境

| 项目 | 值 |
| --- | --- |
| 基线 / 开始与结束 HEAD | `e4842de9ce6a88ed03d3a699632301e584e12c06` |
| 分支 | `main` |
| runtime 配置 | `deck_runtime = "enabled"` |
| layout inspect | `mode=enabled`、`status=ready` |
| display / Space | `display_id=2`、`space_id=1` |
| viewport | `1912 x 1041` points |
| active session window | `28886` |
| build | `cargo build -p spool` 成功，15.34s |

Direct service 启动命令：

```sh
RUST_LOG=info XDG_CONFIG_HOME=$HOME/.config NO_COLOR=1 ./target/debug/spool service run
```

现有 `DeckWindows` helper 启动后 PID 为 `54914`，创建了以下测试窗口：

| title | window_id |
| --- | ---: |
| SMALL-MAX | 30293 |
| WIDE-MAX | 30294 |
| FIXED | 30295 |
| TALL-A | 30296 |
| TALL-B | 30297 |
| TALL-C | 30298 |
| OVERSIZE | 30299 |

## 与上一轮失败报告的关系

上一轮 operator 报告 `/tmp/spool-deck-live-20261026/report.md`（SHA-256
`b301c956cd83d357048c6163fd97f0a82415c4f42bab11276d91c538bc3e025f`）记录
`78fda163e4b7f6a9fc9bbfad76fad7b2c66d65f7` 上 Enabled 阶段的阻塞失败。本轮在
`e4842de9` 上对同一组 core 行为复测，结论如下：

| 上一轮阻塞项 | 本轮证据 |
| --- | --- |
| 普通 Stack 与 Deck native frame 停留旧位置，`commit_suspended=true` | 两处 desired == presented == observed，且所有 `commit_suspended=false` |
| focus 状态改变但 Deck 目标未置前 | focus/next/previous/scroll 后目标 CG order 为 `2`，位于其他成员之前 |
| minimized TALL-A 仍进入 presentation | `window_id=30296` 在 presentation 中不存在 |
| `space layout width` accepted 但 intent 未更新 | authored intent 保持 `Absolute(2000.0)`，effective 按列约束 clamp |

因此，本轮复测覆盖并关闭了上一轮报告中的上述 core 失败；上一轮报告里的
LaunchAgent/direct-service 环境差异不是本轮 Deck 产品行为的判定项。

## Core PASS 证据

### 1. 普通 Stack frame commit

将 SMALL-MAX 与 FIXED 合入同一 Stack，等待 5 秒。断言记录同一 presentation
column `index=11`，成员为 `30293, 30295`；两窗的 desired、presented、observed
frame 完全一致，`commit_suspended=false`。

| 窗口 | x | y | width | height |
| --- | ---: | ---: | ---: | ---: |
| SMALL-MAX (`30293`) | 732 | 35 | 428 | 481 |
| FIXED (`30295`) | 732 | 516 | 428 | 560 |

纵向顺序为 `y=35..516`，随后 `y=516..1076`。该 Stack 的 content height 等于
viewport，因此是普通 Stack 而非可切换 Deck；这不影响 native commit 验收。
源报告保留的原始观测文件包括 `layout-current-default.json`、
`stack-small-fixed-layout.json`、`stack-small-inspect.json`、
`stack-fixed-inspect.json` 和 `cg-stack-small-fixed.json`。

### 2. Deck 几何收拢与 native frame commit

TALL-A/B/C 组成 TALL Stack 后，通过 System Events 将三窗分别移动到
`x=80`、`x=600`、`x=1100`，等待 6 秒。三窗的 desired、presented、observed
均一致，`commit_suspended=false`，并全部收拢到 `x=80`：

| 窗口 | CG frame `(x,y,w,h)` | effective / focus eligible / visibility |
| --- | --- | --- |
| TALL-A (`30296`) | `(80,39,380,1033)` | `true / true / none` |
| TALL-B (`30297`) | `(80,231,380,648)` | `true / true / none` |
| TALL-C (`30298`) | `(80,39,380,1033)` | `true / true / none` |

这验证了不同位置的输入不会保留旧 Stack 坐标，Deck presentation 会驱动三窗落到
同一列。源报告保留的原始观测文件包括 `applescript-tall-distinct.txt`、
`cg-tall-before-distinct.json`、`cg-tall-after-distinct-6s.json`、
`tall-stack-after-distinct-6s-layout.json` 和三个 `tall-*-after-distinct.json`。

### 3. 列宽 intent、clamp 与居中

对稳定 layout ordinal `9` 执行 `space layout width --column 9 2000 --json`。
authored intent 保持为 `{"Absolute":2000.0}`，projection 记录
`constrained=true` 且 `effective=428`；`428` 不超过 presentation upper `908`，
也不超过 viewport 宽度。

| 测量项 | 值 |
| --- | --- |
| requested / effective | `2000` / `428` points |
| presentation width range | lower `308`、upper `908` |
| envelope | `x=1060,w=428` |
| native CG window | `x=1064,w=420`（左右各内缩 4pt） |
| desired / presented / observed | 一致，`commit_suspended=false` |

额外以 WIDE-MAX + TALL-B 验证较宽 Stack：authored intent 仍为 `2000`，
projection clamp 到 `effective=908`（TALL-B max width `900` 加水平 padding
`8`），CG frame 为 `x=8,w=900`，位于 envelope `x=4,w=908` 内且三态 frame
一致。`--column` 使用 layout ordinal，不是 presentation array 的 zero-based
index；对 `--column 8` 的错误探测未改变目标 intent，也未作为验收结果。

### 4. 显式 focus 与 z-order

将 TALL-A/B/C 设为同一 frame `x=300,y=200,w=380,h=608` 后，分别显式 focus
目标窗口。较小 CG order index 表示更靠前，结果如下：

| 操作 | focused | CG order |
| --- | --- | --- |
| focus TALL-A | TALL-A | A `2`、C `6`、B `7` |
| focus TALL-B | TALL-B | B `2`、A `3`、C `7` |
| 目标已在前时再次 focus WIDE-MAX | WIDE-MAX | 前后相对顺序不变；WIDE-MAX `2`、TALL-B `3` |

前两次断言证明目标 Deck member 被置于其他重叠成员之前。第三次只证明前后 z-order
稳定，不能证明内部没有额外 repair；对应次数仍是 UNVERIFIED。

### 5. Deck next、previous 与 scroll

从 focused TALL-B 开始，Deck 命令和阈值滚动结果一致：

| 操作 | focused | CG order |
| --- | --- | --- |
| `deck next` | TALL-A | A `2`、B `3`、C `7` |
| `deck previous` | TALL-B | B `2`、A `3`、C `7` |
| `scroll 0.3`，threshold `0.5` | TALL-B | B `2`，未跨阈值 |
| 再 `scroll 0.3`，累计跨阈值 | TALL-A | A `2`、B `3` |

因此 next/previous 的 selection、focus 与 z-order 同步，且累计滚动到阈值时最多切
一步。内部 repair 次数没有可读计数，不据此宣称完全无多余写入。

### 6. minimized 成员排除

通过 AX 最小化 TALL-A 后等待 5 秒，窗口状态为
`minimized=true`、`on_screen=false`、`present=false`。按 `window_id=30296`
检索 presentation 为空，说明 raw layout item 的存在没有被误判为有效 participant；
同一 Deck 中只保留以下有效成员：

| 窗口 | effective | focus eligible | visibility |
| --- | --- | --- | --- |
| TALL-B (`30297`) | `true` | `true` | `none` |
| TALL-C (`30298`) | `true` | `true` | `none` |

### 7. pointer target

以 `CGWarpMouseCursorPosition(450,520)` 合成指针移动后，native session 读回
Cocoa 坐标 `(450,560)`，与目标 CG frame 相交。执行
`deck previous --target pointer` 后，focused 从 TALL-B 迁移到 WIDE-MAX；CG order
为 WIDE-MAX `2`、TALL-B `3`，新目标位于前方。

## 结构化判定

机器可检查断言保存在
[`structured-assertions.json`](evidence/deck-live-retest-2026-10-26/structured-assertions.json)，
完整 operator 报告为 `/tmp/spool-deck-retest-20261026/report.md`。归档的 JSON
是源文件逐字节副本，SHA-256 为
`cce63b2fdfcc2df85495790c0268af5e1891caa57464c377c7577232f6f2560c`；
源报告 SHA-256 为
`ee9d8769ea0281f8a9a11f27f88983825c6286f411bfc7ac95402de13caf7858`。

| 断言组 | 结果 |
| --- | --- |
| baseline HEAD 匹配且 git clean | PASS |
| runtime `enabled` / presentation `ready` | PASS |
| 普通 Stack 与 TALL Deck 的 desired == presented == observed、`commit_suspended=false` | PASS |
| 不同位置输入后 CG frames 收拢到同一列 | PASS |
| authored width intent 保留、effective clamp、native frame 不越界 | PASS |
| focus/next/previous/scroll 后目标 CG order 最前 | PASS |
| minimized TALL-A 不在 presentation participant | PASS |
| pointer previous 后 focus/order 同步 | PASS |
| cleanup hashes、service、processes 与 git 状态 | PASS |

本次运行的整体结构化判定为：

```text
structured assertions: ALL CORE PASS
```

## 残留 UNVERIFIED

| 项目 | 原因与边界 |
| --- | --- |
| 目标已在前时的内部 repair 次数 | 只能确认前后 z-order 稳定；没有可读的内部 repair counter，不能断言零额外写入。 |
| native AppKit tabs | 现有 helper 不创建 native tab group，本轮没有可判定证据。 |
| 透明窗口语义 | 没有可靠的透明窗口 helper；本轮只覆盖普通窗口的数值几何、focus 与 z-order。 |

这些边界不推翻本轮 core PASS，也不能被解释为已经验收。当前产品规则见
[ADR 0023](../adr/0023-axis-fit-and-stack-deck-presentation.md) 与
[ADR 0024](../adr/0024-tiling-eligibility-floating-and-deck-commands.md)，实现背景见
[Deck runtime 接入落地方案](../research/deck-runtime-integration-2026-10-25.md)。

## 清理核对

| 项目 | 最终状态 |
| --- | --- |
| `~/.config/spool/init.lua` | 恢复为原始 SHA-256 `b137a9ee7c7cef0ba5262cdf02cd0913030ce8d69a8a1d919da86d093b8f662d` |
| `~/Library/LaunchAgents/com.wxxxcxx.spool.plist` | 恢复为原始 SHA-256 `f3abbe7d009fa06727147ad11c59e81c74a7981a72b5bcb50108818e269a692a` |
| LaunchAgent | `state = not running` |
| helper / direct service | 进程均已停止，最终进程列表为空 |
| git | HEAD `e4842de9ce6a88ed03d3a699632301e584e12c06`，`git status` clean |

复测没有修改源码、没有提交、merge 或 push，也没有运行 `cargo clean`。原始
JSON 与截图保留在 `/tmp/spool-deck-retest-20261026`；仓库只归档结构化断言，
避免把数 MB 的原始产物和截图带入库。
