# 第二列默认 Deck 真机验收（2026-10-26）

> **状态注记（2026-10-26）**：本记录中的 `Deck` 现称 **Column Tabs**，`DeckNext`/
> `DeckPrevious` 现为 `TabsNext`/`TabsPrevious`。正文保留当时用词，术语映射见
> [ADR 0026](../adr/0026-column-tabs-vs-native-tabs.md)。

## 结论

**PASS。** 在 `main@f7cb0395325dac0ed4a70be3e024ef68bb5fac08` 上直接启动新构建的
`./target/debug/spool service run` 后，Display 2 / Space 1 的 presentation 为
`mode=enabled`、`status=ready`。第二列（zero-based `index=1`，layout
`ordinal=2`）的内容高度为 `1344 > 1041`，三个成员分别 fit、均为
`effective_deck_participant=true` 的 Deck participant，且 desired、presented、
observed 三种 frame 均为完整的 `x=724,y=35,w=1192,h=1041`；未出现旧的负 y
Stack target，也没有 `commit_suspended=true`。

结构化 CLI 没有单独序列化列级 `DeckFill` 枚举。本报告的 PASS 不是基于 CLI
直接输出了 `DeckFill`，而是由同一场景下的结构化条件共同证明：`mode=enabled` /
`status=ready`、严格的 `1344 > 1041` 内容溢出、三个成员全部 eligible /
evidence-complete / `effective_deck_participant=true`、统一且合法的整视口
frame，以及 `deck next` / `deck previous` 对 active item、front representative
和 CG order 的实际改变。截图和完整日志均未用作本报告的 PASS 证据。

## 验收分母与场景

| 项目 | 值 |
| --- | --- |
| 基线 HEAD | `f7cb0395325dac0ed4a70be3e024ef68bb5fac08` |
| Display / Space | `display_id=2` / `space_id=1` |
| 场景 | 四列布局中的第二列，三位 target window 组成一个可切换 Deck |
| 可用视口 | `x=4,y=35,w=1912,h=1041` |
| 第二列 | `index=1`、`ordinal=2`、`kind=stack` |
| 验收分母 | 三窗 `3/3`：eligible、evidence complete、effective Deck participant、整视口 frame、present/on-screen 均须成立 |
| window | Obsidian `28918`、Activity Monitor `28911`、Termius `28917` |

新二进制启动后的实际布局把目标三窗放在 singleton 列 2/3/4。为复现原先待验的
第二列条件，只通过结构化命令执行了两次 `window toggle stack --json`，依次把
Termius `28917`、Activity Monitor `28911` 并入 Obsidian `28918` 所在列；两次
回执均为 `accepted`。本报告验收的是重建后的三窗第二列 Deck。

## 第二列结构化结果

来源：[`layout-presentation-final.json`](evidence/deck-second-column-default-2026-10-26/layout-presentation-final.json)、
[`layout-full-final.json`](evidence/deck-second-column-default-2026-10-26/layout-full-final.json)、
[`window-list-spool-final.json`](evidence/deck-second-column-default-2026-10-26/window-list-spool-final.json)
和三个 `window-spool-*-after-previous-2.json`。

| 项目 | 值 |
| --- | --- |
| presentation | `mode=enabled`, `status=ready` |
| display / viewport | `display_id=2`, `x=4,y=35,w=1912,h=1041` |
| 第二列 | zero-based `index=1`, layout `ordinal=2`, `kind=stack` |
| 列宽 | `1192` |
| content height | `1344 > 1041` |
| scroll offset | `0` |
| blocked / pending | `[]` / `[]` |
| item 顺序 | item `2` → item `4` → item `3` |
| window 顺序 | `28918` → `28911` → `28917` |
| 各 item 状态 | 均 `eligible`、`evidence_pending=false`、`effective_deck_participant=true` |
| DeckFill 判定 | **DeckFill（PASS，由下文不变量和可工作的 deck 切换推断，CLI 未直接输出该枚举）** |

| Window | App | item | desired = presented = observed | native CG bounds | commit_suspended | present/on_screen |
| ---: | --- | ---: | --- | --- | --- | --- |
| 28918 | Obsidian | 2 | `(724,35,1192,1041)` | `(728,39,1184,1033)` | false | true/true |
| 28911 | Activity Monitor | 4 | `(724,35,1192,1041)` | `(728,39,1184,1033)` | false | true/true |
| 28917 | Termius | 3 | `(724,35,1192,1041)` | `(728,39,1184,1033)` | false | true/true |

逐项检查：

- 单独 fit：垂直最小值分别为 `150/384/440`，全部小于视口高 `1041`；水平最小值
  分别为 `200/740/720`，全部小于列宽 `1192`。
- frame 合法：三窗 desired 高均为 `1041`；`y=35` 等于可用视口上沿且不为负；
  `x=724..1916`、`y=35..1076` 均在可用视口内。
- native frame 合法：CG 内容面 `x=728..1912`、`y=39..1072`，相对 envelope
  四边各内缩 4pt。
- 等待 5s 后 `presentation.status=ready`；三窗 `motion=false`，不是瞬态 pending。
- 三个成员与全布局中第二列窗口全部 `commit_suspended=false`；未发现旧 Stack
  负 y roll target。

## Deck next / previous 与 focus/raise

先显式执行 `window focus 28918 --json`，该调用为 `accepted`，等待 5s。CG order
index 越小越靠前。来源：[`structured-assertions.json`](evidence/deck-second-column-default-2026-10-26/structured-assertions.json)
及四个 `cg-order-*.json`。

| 操作 | focused | active item | front representative | CG order（Obsidian / Activity / Termius） |
| --- | ---: | ---: | ---: | --- |
| 起点 focus Obsidian | 28918 | 2 | 28918 | `2 / 6 / 4` |
| `deck next` | 28911 Activity Monitor | 4 | 28911 | `3 / 2 / 5` |
| `deck previous` | 28918 Obsidian | 2 | 28918 | `2 / 3 / 5` |

因此 `next` 确实改变 active/front，`previous` 恢复 active/front；每次变化后三窗
仍为上面的合法三态 frame，仍 `present=true`、`on_screen=true`、
`commit_suspended=false`、`motion=false`，focus/raise 未破坏 Deck 布局。两次
deck 命令回执均为 `accepted`。

## 构建、配置与清理

| 项目 | 结果 |
| --- | --- |
| 构建 | `cargo build -p spool` 成功，6.20s |
| direct service 启动 | `RUST_LOG=info XDG_CONFIG_HOME=$HOME/.config NO_COLOR=1 ./target/debug/spool service run`，PID `89442` |
| 原始直接服务 | PID `75837`，已记录并正常停止；未触碰 LaunchAgent |
| ready | `spool::lifecycle: spool ready` |
| 配置 | `~/.config/spool/init.lua` SHA-256 `b137a9ee7c7cef0ba5262cdf02cd0913030ce8d69a8a1d919da86d093b8f662d`，未改 |
| LaunchAgent | plist SHA-256 `f3abbe7d009fa06727147ad11c59e81c74a7981a72b5bcb50108818e269a692a`，未修改、未 unload/load、未重启；最终 `state = not running` |
| direct service | PID 89442 已停止；`pgrep -x spool` 为空 |
| 源码 | 验收过程未修改源码；结束时 HEAD 仍为 `f7cb0395325dac0ed4a70be3e024ef68bb5fac08`，工作区仍仅有原有 `M src/manager/windows.rs` |

测试早期曾出现一次 Finder focus 查询超时和两个 AX element 取 window id 的
WARN；随后显式 focus 重试成功，结构化 focus 与 CG order 均证明目标在前，不构成
本次验收失败。

## 证据文件

仓库证据目录：[`evidence/deck-second-column-default-2026-10-26/`](evidence/deck-second-column-default-2026-10-26/)。

- 结构化判定：
  [`structured-assertions.json`](evidence/deck-second-column-default-2026-10-26/structured-assertions.json)、
  [`structured-assertions-summary.txt`](evidence/deck-second-column-default-2026-10-26/structured-assertions-summary.txt)
- presentation 与完整 layout：
  [`layout-presentation-final.json`](evidence/deck-second-column-default-2026-10-26/layout-presentation-final.json)、
  [`layout-full-final.json`](evidence/deck-second-column-default-2026-10-26/layout-full-final.json)
- window inspect 与清单：
  [`window-spool-28918-after-previous-2.json`](evidence/deck-second-column-default-2026-10-26/window-spool-28918-after-previous-2.json)、
  [`window-spool-28917-after-previous-2.json`](evidence/deck-second-column-default-2026-10-26/window-spool-28917-after-previous-2.json)、
  [`window-spool-28911-after-previous-2.json`](evidence/deck-second-column-default-2026-10-26/window-spool-28911-after-previous-2.json)、
  [`window-list-spool-final.json`](evidence/deck-second-column-default-2026-10-26/window-list-spool-final.json)
- CG z-order：
  [`cg-order-before-next-explicit-focus.json`](evidence/deck-second-column-default-2026-10-26/cg-order-before-next-explicit-focus.json)、
  [`cg-order-after-next-2.json`](evidence/deck-second-column-default-2026-10-26/cg-order-after-next-2.json)、
  [`cg-order-after-previous-2.json`](evidence/deck-second-column-default-2026-10-26/cg-order-after-previous-2.json)、
  [`cg-order-final.json`](evidence/deck-second-column-default-2026-10-26/cg-order-final.json)
- 命令回执：
  [`deck-next-2-from-28918.json`](evidence/deck-second-column-default-2026-10-26/deck-next-2-from-28918.json)、
  [`deck-previous-2-from-28911.json`](evidence/deck-second-column-default-2026-10-26/deck-previous-2-from-28911.json)、
  [`focus-28918-seq-start.json`](evidence/deck-second-column-default-2026-10-26/focus-28918-seq-start.json)

完整 native inventory、完整服务日志和无关中间文件不归档；本目录只保留支撑上述
结构化结论的最小证据集。
