# 替身绿点菜单（进入全屏）真机验证（2026-11-25）

> 验证对象：main `17673b79`（`docs: record the band plateau real-machine verification`，含 `edf51f2a` 绿点全屏与菜单）
> 验证方式：真机指针/截图/AX 读取 + `spool dump` / `spool status` / daemon 诊断日志；未改产品代码、未启动 SpoolApp。

## 1. 环境与前置

| 项 | 值 |
| --- | --- |
| 工作区 | `green-menu-verify`（worktree），开工时 `02845e1f` 落后 main 240 个提交，已 `git merge --ff-only main` 到 `17673b79` |
| daemon | `.build/product/spool run`，PID 60766，由同提交（`17673b79`，09:25 构建）的 `band-verify2` worktree 拉起；未重启，避免打断其它会话 |
| 版本 / schema | `0.3.0` / `spool-rpc-v1` |
| 显示器 | Mi Monitor 3840×2160，UI 1920×1080 @2x，单屏；当前 Space #1 |
| 受管窗口 | 7（Terminal #182650、Chrome #156772、Telegram #74、FlClash #2776、Activity Monitor #98、微信 #189081 浮动、#189083） |
| 替身 | Telegram 641.79×318.39 @ (862.14,749.61)；FlClash 392.06×186.24 @ (1515.94,749.61)；Activity 392.06×120.16 @ (1515.95,947.84) |
| 实验窗口 | **FlClash #2776**（全屏能力可用）；**Activity Monitor #98** 作为不可全屏对照；另建两个一次性 fixture 验证 disabled 路径后删除 |
| 指针 | 起点/终点 (60,400)；未触碰微信与 Orca |

AX 能力（`tools/axcaps`，读的是 daemon 同一个 `AXFullScreenButton` / `AXFullScreen`）：

```text
FlClash #2776:   AXFullScreenButton actions=["AXPress","AXZoomWindow","AXShowMenu"] enabled=1
                 AXFullScreen=0  AXFullScreen settable=true
Activity #98:    AXFullScreenButton missing
                 AXFullScreen=0  AXFullScreen settable=false
                 AXZoomButton actions=["AXPress","AXShowMenu"] enabled=1   (按规格不作为全屏依据)
Telegram #74:    AXFullScreenButton ... enabled=1  AXFullScreen settable=true
```

原始输出：`00-ax-flclash-capability.txt`、`00-ax-activity-capability.txt`、`00-ax-telegram-capability.txt`。

## 2. 结论

| # | 项 | 结果 |
| --- | --- | --- |
| 1 | 绿点悬停 320 ms 出现菜单，含「进入全屏」；点击别处消失 | **PASS** |
| 2 | 点「进入全屏」→ 真实窗口原生全屏、菜单消失、替身不残留在全屏 Space | **PASS** |
| 3 | 系统快捷键退出全屏 → 窗口回原 frame，链/布局恢复，替身重建 | **PASS**（焦点见 §5 说明） |
| 4 | 不可全屏窗口：绿点不可用、不可点 | **PASS**（缺失能力按规格隐藏；disabled 置灰路径用等价 fixture 验证，见 §6） |
| 5 | 红/黄启用态与按下态；hover 淡入 < 200 ms | **PASS** |

## 3. 逐项证据

### 项 1：菜单出现 / 关闭 — PASS

- 指针 (1578,766)（FlClash 绿点中心）停留；**105–218 ms 截图为无菜单**（`14-dwell-early-2x.png`），**450–527 ms 截图为菜单出现**（`14-dwell-late-2x.png`），对应默认 dwell 0.32 s。
- 菜单为单行「进入全屏」：`01-hover-green-screen.png`、`01-menu-open-3x.png`（3× 裁切）。
- 菜单几何与 domain 规格一致：宽 180 pt、行高 24 pt、绿钮下方 4 pt；绿钮中心实测 (61.77,16.47)，与 (62,16) 偏差 < 0.5 pt。
- 点击别处 (856,500)（窗口间桌面空隙）后菜单消失：`02-menu-dismissed-screen.png`。
- 说明：菜单是 `addChildWindow` 的 borderless `NSPanel`，不出现在 `CGWindowListCopyWindowInfo` 清单里，因此证据是截图 + 引擎日志，不是窗口清单。

### 项 2：进入全屏 — PASS

操作：绿点悬停 0.55 s → 菜单打开 → 移到菜单行中心 (1668,796) → 单击。

引擎诊断（`/tmp/spool-daemon.log`）：

```json
{"category":"engine","fields":{"action":"press","control":"fullscreen","outcome":"sent","window":"2776"},"level":"notice","message":"standin control action","ts":"1795571478.482501"}
{"category":"engine","fields":{"action":"dispatch","control":"fullscreen","outcome":"sent","window":"2776"},"level":"notice","message":"standin control action","ts":"1795571478.380509"}
{"category":"desktop","fields":{"source":"applicationActivated","window":"2776"},"message":"focus owner adopted","ts":"1795571478.670212"}
{"category":"desktop","fields":{"reasons":"WindowMoved,WindowResized,ApplicationActivated,SpaceChanged"},"message":"engine loop reconcile","ts":"1795571480.826453"}
{"category":"desktop","fields":{"space":"5073"},"message":"space changed","ts":"1795571480.828619"}
```

（`press` 为 MouseDown、`dispatch` 为 MouseUp 派发；两者各 1 次，没有重复派发。）

全屏事实（daemon 读的同一 AX 属性）：

```text
AXFullScreen = 1
AXPosition = (0, 30)   AXSize = 1920 × 1050   → 正好等于 visibleFrame（1080 − 30 pt 菜单栏）
```

`spool dump`（`05b-dump-after-fullscreen-settled.txt`）：

```text
Space #1 ... current=no
    2 tiling yes>#74 ... visible=no
    3 tiling yes>#98 ... layout=1515.94,749.61 392.06x318.39 ... visible=no
    (FlClash #2776 已离开 Space #1 的布局；Activity 补进槽 3)
Space #5073 ... current=yes
    (no managed windows)
```

- 全屏 Space 独占：所有 spool 替身窗口 `onscreen=false`；屏上只剩 FlClash 与 Spool 的 T 层 backdrop（`19xxxxx layer=3 0,0 1920x1080`），没有替身残留。截图 `05b-fullscreen-settled.png`。
- 菜单在派发后消失（全屏截图中无菜单）。
- 动画起点：`04-fullscreen-animating.png`（点击后 0.35 s）显示窗口从替身所在的右下槽位矩形向外扩展，而不是从屏幕外角落出现。

### 项 3：退出全屏 — PASS

操作：系统快捷键 ⌃⌘F（`tools/keys.swift`，真实 CGEvent 键盘事件）。

诊断（`07-daemonlog-after-exit.txt`）：

```json
{"category":"desktop","fields":{"reasons":"WindowMoved,WindowResized,SpaceChanged"},"message":"engine loop reconcile","ts":"1795571533.150940"}
{"category":"desktop","fields":{"space":"1"},"message":"space changed","ts":"1795571533.153107"}
{"category":"standin-space","fields":{"expectedSpace":"1","standinWindow":"191595","window":"2776"},"message":"stand-in Space membership unreadable","ts":"1795571533.336523"}
```

退出后：

```text
AXFullScreen = 0
AXPosition = (1919, 1048)   AXSize = 842 × 400      ← 与进入前完全相同
2.5 s 后 spool dump = 基线（见下）
```

- FlClash 成员对账重新加入槽 3、Activity 回槽 4；树与基线逐项一致（`07-tree-after-exit.txt` / `15-final-tree.txt`）：
  `split horizontal [0.8036,1.0] → split vertical [2.1387,1.0] → split horizontal [1.6180,1.0] → split vertical [1.4999,1.0]`。
- 替身重建：旧替身 191562 转为 offscreen，新替身 191595 出现在 (1515,749) 393×187，hover 时三色控件正常（`15-final-spool-windows.txt`）。
- `15-dump-vs-baseline.diff`：最终 dump 与开工基线**只差** macOS 退出全屏后保留的空 Space #5073（`current=no`、无受管窗口），属于系统行为。
- 说明（焦点）：进入前 Spool Focus Owner 是 #74（Telegram）。点击绿点/菜单项时 reveal-first 的 `activate` 让引擎在派发后 0.29 s 以 `source=applicationActivated` 采纳 #2776 为 Focus Owner（见上方日志）。因此退出后焦点是 #2776，而不是动作前的 #74；这不是卡住或空焦点，而是该动作自身的激活语义。收尾时已用 `spool focus left` 把 Focus Owner 还原为 #74。

### 项 4：不可全屏窗口 — PASS（附口径说明）

- **Activity Monitor #98**：`AXFullScreenButton` 缺失、`AXFullScreen` 不可写，只有 `AXZoomButton`（按规格不得当全屏）。其替身 hover 实测只有红、黄两颗：`08-activity-green-slot-hover.png`，blob 输出 `red=(15.75,16.56) yellow=(38.75,16.54) green=none`。
- 在绿点坐标 (1578,964) 点击：没有 `standin control action` 日志，`AXFullScreen` 仍为 0，仍在 Space #1，只有正常的替身聚焦（Focus Owner 变 #98）。即“不可用 → 不出现、不可点”。
- 一次性 fixture（resizable + `.fullScreenNone` + 超大 min size）同样被系统报为 `AXFullScreenButton missing`，替身 hover 也只有红黄。
- **关键口径**：本机 macOS 27 对“不能全屏”的窗口是**直接不暴露** `AXFullScreenButton`，而不是暴露为 `AXEnabled=false`；规格也因此写的是“缺失 → 隐藏，disabled → 置灰”。所以**字面意义的“灰色绿点”在现有 fixture 上构造不出来**。
- 作为等价验证，另用“挂 sheet 的窗口”（`AXCloseButton enabled=0`）确认了 enabled=false 的控件路径：替身左上角红点被画成**灰色**、hover 无彩色、点击**没有**触发关闭（fixture 窗口仍存活，`standin control action` 计数 0）。截图 `10-fixture-disabled-controls-4x.png`。
- `cargo` 确定性测试 `a_disabled_or_missing_fullscreen_button_never_dispatches` 同时覆盖 missing 与 disabled 两个分支。

### 项 5：红/黄回归 + hover 淡入 — PASS

FlClash 替身（191595），按下后拖出释放取消，**没有真关/真最小化**：

| 状态 | 红中心 rgb | 黄中心 rgb |
| --- | --- | --- |
| hover | (173,64,59)（含 glyph） | (138,102,26)（含 glyph） |
| pressed | (147,54,50)（变暗） | (117,86,22)（变暗） |
| 拖出释放后 | (255,94,87) 基础色 | (254,188,45) 基础色 |

- 取消后 FlClash #2776 仍在 (1919,1048) 842×400，`AXMinimized=0`、`AXFullScreen=0`，无 control action 日志。
- 截图：`12-red-hover.png`、`12-red-pressed.png`、`12-red-cancelled.png`、`12-yellow-hover.png`、`12-yellow-pressed.png`、`12-yellow-cancelled.png`。
- 三色位置实测 `(15.75,16.50) (38.75,16.52) (61.75,16.50)`，期望 `(16,16)/(39,16)/(62,16)`。
- **hover 淡入**：从 idle 移入替身，逐帧抓 60×40 pt 区域（`13-fade-timing.txt`）：

| 帧 | 抓取窗口 | 红中心 rgb | 推算不透明度 |
| --- | --- | --- | --- |
| 1 | 27–104 ms | (158,67,63) | ≈ 57% |
| 2 | 104–181 ms | (255,94,87) | 100% |

→ 最迟在 **181 ms** 内达到完全不透明，满足 < 200 ms。

## 4. 收尾状态

`15-final-status.txt`：

```text
Daemon Active (/tmp/spool.sock)  Version 0.3.0  Schema spool-rpc-v1
User/Effective Tiling: Enabled   Managed Windows: 7   Focused Window: #74
```

- 指针 (60,400)；焦点 #74（Telegram）；树/布局与开工基线一致；三个替身已恢复且 idle（控件全隐藏）。
- 两个 fixture 进程已结束；微信与 Orca 未触碰；daemon 保持运行（未 `quit`，避免影响其它会话）。
- **环境观察**：收尾截图 `15-final-screen.png` 中 Telegram 出现“为了你的账号安全，请重新登录”模态提示（基线 `00-screen-before.png` 没有）。本次只对 Telegram 做过一次 `spool focus`（未点击其内容），该提示应是 Telegram 自身的会话失效弹窗；未代为点击，留给 owner 处理。

## 5. 未覆盖 / 限制

- 只验证了 FlClash（Flutter）与 Activity Monitor；未在 Chrome / Telegram / Notes 上重复全屏矩阵（本任务要求一个无关紧要窗口）。
- 全屏 Space 的切换只发生在单显示器、单 Space 前置状态下；多 Space 跨 Space 可操作性未覆盖。
- “灰色绿点”无法在真机构造（系统不暴露禁用态属性），只有 missing→隐藏 与等价 disabled（红点）实测。
- 菜单 panel 不进 CGWindowList，视觉证据依赖 `screencapture`。
- 未运行 `cargo test --workspace` / `./scripts/test-*` / 真机 regression suite：无代码改动，且不属于本任务验收项；按要求运行了 `swift test --package-path .`（15 tests，PASS）。

## 6. 证据清单

| 文件 | 内容 |
| --- | --- |
| `00-status-before.txt` / `00-dump-before.txt` | 基线 status / dump |
| `00-screen-before.png` | 基线全屏截图 |
| `00-ax-*-capability.txt` | 三个窗口的 AX 控件能力 |
| `01-hover-green-screen.png` / `01-menu-open-3x.png` | 菜单出现（全屏 / 3× 裁切） |
| `02-menu-dismissed-screen.png` | 点击别处菜单消失 |
| `03-menu-open-before-click.png` | 点击菜单项前 |
| `04-fullscreen-animating.png` | 全屏动画从替身矩形开始 |
| `05b-fullscreen-settled.png` / `05b-dump-after-fullscreen-settled.txt` / `05b-ax-flclash.txt` | 全屏事实 |
| `05-daemonlog-after-fullscreen.txt` | 派发/激活/SpaceChanged |
| `07-after-exit-settled.png` / `07-dump-after-exit.txt` / `07-tree-after-exit.txt` / `07-ax-flclash-after-exit.txt` | 退出全屏恢复 |
| `08-activity-green-slot-hover.png` | Activity 无绿点 |
| `09b-dump-with-fixture2.txt` | `.fullScreenNone` fixture 无法全屏 |
| `10-fixture-disabled-controls-4x.png` | enabled=false → 灰色且不可点 |
| `12-*.png` / `12-ax-flclash-after-cancel.txt` | 红黄 pressed/cancel 回归 |
| `13-fade-*.png` / `13-fade-timing.txt` | hover 淡入计时 |
| `14-dwell-*.png` / `14-dwell-timing.txt` | 320 ms dwell 边界 |
| `15-final-*` | 收尾 status/dump/tree/截图与基线 diff |
| `tools/` | `mouse.swift`、`keys.swift`、`axcaps.swift` 等一次性工具源码 |
