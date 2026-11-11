# 10 — 复原漏掉两类窗口：无替身的窗口，以及被 minHeight 挡住的窗口

Status: resolved
Blocked by: —

Type: task

## 目标

`spool quit` 之后，**屏幕上看得见的每一个受管窗口都在屏内**，而且日志里不出现"没复原"的假阴性。

## 背景：09 号真机验证发现的两条残留

09 号修好了"原点被尺寸写入弹回"这个问题（三次真机验证，所有有替身的窗口原点都到位）。但它留下了两条：

### 残留一：minHeight 大于复原高度的窗口被报 ⚠️，而它其实回到了屏内

```text
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x584  window=74        ← Telegram，minHeight 550
window did not come back on screen | reason=target (610,305) 700x500,
  actual (610,306) 700x600  window=13611     ← DeepSeek，minHeight 600
```

**原点是 `(610,306)`，正确到位。** 失败的是高度：目标 500，实际 584 / 600。

`gracefulRestore()` 的目标矩形写死 `700×500`：

```swift
let restoreRect = Rect(
    x: screenBounds.midX - 350,
    y: screenBounds.midY - 250,
    width: 700,
    height: 500
)
```

而 `place()` 的判据要求**整帧**落在目标上（`windowLanded`）。窗口的 `minHeight` 不允许它缩到 500，所以永远判失败。

**这是假阴性**：用户已经能看见那个窗口了，日志却说它没回来。假阴性的代价是用户不再相信这条诊断。

### 残留二：没有替身的窗口不在复原名单里

```text
第三次 spool quit 前：
  Zed #5696  700x500 at (1919,819)     ← 在屏外
  spool #13904  455x238 at (1445,565)   ← 这三个替身属于别的窗口
  spool #13906   99x109 at (1682,951)
  spool #13905  218x109 at (1682,823)
```

Zed **没有任何替身窗口**，说明它不是停放态（State 3 / 4）。但它停在 `(1919,819)`。

`gracefulRestore()` 遍历的是：

```swift
for winID in managed.proxiedWindowIDs {    // = presentedRects.keys
```

**只有立过替身的窗口才在名单里。** 没有替身的窗口完全不被复原，也不会进 `unrestored` 计数，所以连 ⚠️ 都没有——**静默漏掉**。

这一条比残留一严重：残留一是"报了不该报的"，残留二是"该报的没报"。

## 需要先查清的事

**Zed 为什么会停在 `(1919,819)`？** 这是这张票的前置问题，不要跳过。

已知：
- 它有 `minHeight=240`、`maxHeight=none`，700×500 完全装得下，所以不是 State 3。
- 它不在 `proxiedWindowIDs` 里，所以布局认为它"在位"。
- `(1919,819)` 的 x = `screenBounds.maxX - 1` = 1919，是**停放矩形的 x**，但 y=819 不是停放矩形的 y。

**这个组合（x 是停车 x、y 不是停车 y）说明它曾经被停放、后来部分被写回。** 可能的路径：
- 它曾是 State 3，后来容器变大，布局把它改回 State 1，`discardProxy` 清了 `presentedRects` 但没把窗口移回来
- 或者某次写入部分失败，只改了 y 没改 x

**先查清楚，再决定修法。** 用 `log show` 追溯它的 `stand-in appeared` 与 `did not come back` 记录，或者用一个受控实验（把窗口摆到该位置，看布局怎么写它）。

## 范围

1. **查清 Zed 那条路径**（见上）。
2. **复原名单要覆盖"所有屏幕外的受管窗口"，不只是有替身的那些。** 判据应该是"这个窗口在屏外"，与 `orphanRescue()` 的几何判据同一套。注意不要因此把 05 号修好的一半弄坏——**05 号之后 `orphanRescue()` 会跳过"自己停的窗口"，但复原流程必须救它们**，两者判据不同：
   - 救援（`orphanRescue`）：跳过自己停的
   - 复原（`gracefulRestore`）：**必须包含**自己停的
3. **`windowLanded` 的判据要按"用户看得见"来定，不是"整帧等于目标"。** 一个窗口只要**完全落在 `visibleFrame` 内**就算复原成功，尺寸对不对是布局的事，不是复原的事。
4. **残留一与残留二都要有测试。**

## 测试

`Tests/SpoolOSTests/`，用假实现：

1. **minHeight 挡住目标的窗口算复原成功**：窗口 `minHeight=550`，目标 `700×500` → 实际落成 `700×584` 但原点正确且在屏内 → `gracefulRestore()` 返回 `0`，无 `error` 诊断。
2. **完全在屏内的窗口不产生诊断**：目标落点尺寸不同但位置在 `visibleFrame` 内 → 无诊断。
3. **屏幕外的窗口即使没有替身也被复原**：`FakeDesktop` 里放一个 `(1919,819)` 的窗口、`presentedRects` 为空 → `gracefulRestore()` 把它移回屏内。
4. **真的没回来的窗口仍然被报**（钉住修复没有把报告关掉）：一个不可移动的窗口 → 恰好一条 `error` + `gracefulRestore()` 返回 `1`。

## 验收

- 上面四条全绿；`swift test` 全绿且声明计数不下降（09 号完成后是 491）。
- 真机验证（写进 `## Answer`），**这是本票的核心**：

  ```text
  spool run → 制造多个 State 3 窗口（含 Telegram 这类 minHeight 大的）
            → spool quit
            → 用 CGWindowListCopyWindowInfo 逐个核对
  ```

  要求：**每一个受管窗口都在 `visibleFrame` 内**；`log show` 里没有 `did not come back` 或 `graceful restore incomplete`。**连跑三次都要成立**（09 号的验证显示它有随机性，单次通过不算）。

## 不在范围

- **停车矩形 `y=1079` 越界被夹到 1048**：那是 `calculateOffscreenRect` 的问题，独立缺陷。本票只处理复原侧的判据与名单。**但如果查证发现残留二是它引起的，那就属于本票**——先查清再决定。
- `orphanRescue()` 的判据（05 号已修）。
- 多个窗口叠到同一块矩形（独立设计）。

## Answer

**两条残留都修了，真机连跑三次通过。** 基 `98e0a91`，分支 `ticket-10`。

### 前置查证：Zed 为什么停在 `(1919,819)`

结论分两栏，**未证的那一栏不要当已证读**。详细探针记录在
`~/.agents/workspace/notes/wxxxcxx--spool/10-diagnosis-notes.md`。

#### 已证（有探针或日志支撑）

1. **停车矩形是 `(1919, 1079)`**：`Sources/SpoolCore/Layout/TilingEvaluator.swift:160-176`，
   `bottomRight` → `x = maxX - 1`、`y = maxY - 1`。AX 把 y 夹成 `visibleFrame.maxY - 1 = 1048`
   （`/tmp/axlab/exp`、`exp2` 实测，与窗口高度无关）。
2. **"改尺寸把原点顶上去"被证伪**：停在 `(1919,1048)` 后把高度从 240 改到 300/400/460，再把尺寸
   改成 `700×500`，原点始终是 `(1919,1048)`（`/tmp/axlab/exp4`）。Zed 的窗口是左上角锚定。
   所以 `y=819` 不是尺寸写入的副产品。
3. **钉原点协议（`pos → size → pos`）在当前 Zed 上每次都按请求落位**：三步全返回 0，读回即目标
   （`/tmp/axlab/exp2` 的 "restore protocol step by step"）。09 号见过的"尺寸写入把原点弹回"在
   这台机器的 Zed 上复现不出来。
4. **`#5696` 这个窗口已经不存在**：现在 Zed 只有 `#14183`（`1880x495 at (20,71)`）。任何再验证
   都不能指望原窗口，所以下面的真机验证是**构造同一形态**，不是回放原窗口。
5. **30 小时统一日志里 `window=5696` 的完整事件序列**（`/tmp/zed5696.log`，36 行）：
   反复 `stand-in appeared` 后约 1s 跟一条 `window frame unconfirmed on consecutive passes`；
   20:33:58 与 20:34:09 三条 `window write refused`（`Window with WindowID(5696) was not found.` 与
   `Failed to set accessibility attribute 'AXPosition' (error code -25200).`）；
   `window rescued from offscreen` 出现 4 次（05 号之前的旧行为）。
   **没有任何一条 `stand-in disappeared`，也没有任何一条 `did not come back`。**

   这一条本身就是残留二的证据：`#5696` 不在复原名单里，所以复原流程连看都没看它——不是"看了但
   判失败"，是**根本没进循环**。

#### 未证

- **`(1919, 819)` 这两个数怎么凑出来的。** 已排除：尺寸变化顶原点（`exp4` 证伪）、停车矩形本身
  （y 应为 1048）、救援矩形（`y ≈ 324`）、居中态。
- 一个可验但成本高的猜测：**当时的 `screenBounds` 不是 1920×1080**。若某次
  `ScreenGeometry.target(...)` 拿到一块 `1920×820` 的显示器（Sidecar／虚拟屏／投屏），则
  `maxX - 1 = 1919`、`maxY - 1 = 819`，两个数同时对上。这台机器现在只有一块屏，当初的显示器
  列表无法回放，**所以按未证写**。
- 数据点：票里记的那次 `#5696` 是 `700×500`，正好是 `gracefulRestore()` 的目标尺寸，说明"复原
  写过尺寸、原点没落"这一形态确实发生过（与 09 号的 `ignoreOrigin` 同形），但它解释不了 `y=819`
  这个具体数值。

#### 对修法的含义

**修法不依赖这条前因。** 判据是"退出时有窗口在屏外、且它是受管窗口，就要被复原"——这正是本票
范围第 2 条。把前因写成未证是诚实的；把修法绑在一条未证的前因上是不诚实的。

### 改了什么

**一、复原名单按几何取，不再按"有没有替身"取**（`Sources/SpoolCore/Runtime/SafetyRestorer.swift:139`）

`gracefulRestore()` 现在走 `restoreCandidates(on:)`，两条来源取并集：

1. `managed.proxiedWindowIDs`（我们停过的那些，原样保留）。这一条保留是必须的：`place` 会先写
   一次再看结果，所以"读不到 frame"的窗口也包含在内——读不到位置不能当作"它在屏内"。
2. 枚举到的、`layer == .normal`、`cgBounds` 真的在屏外的窗口，且 `isWorthRestoring` 为真。

几何判据抽成 `SafetyRestorer.isOffscreen(_:in:)`（`:191`），与 `orphanRescue()` 逐字同一套
（右／下／左三面，5px 容差）。

**没有把两个函数合并。** 救援继续在 `lastAppliedEffect(for:)?.parksRealWindow == true` 时跳过，
复原**必须包含**这些窗口；`SafetyRestorer` 的类型注释里写了为什么这是故意的、以及合并会怎么坏。

**二、`windowLanded` 改成"用户看得见"**（`:286`）

从"整帧等于目标矩形"改成"整帧落在 `visibleFrame` 内"。

这不是放宽标准，是把标准放回它该在的地方：复原只负责"把窗口搬回可见区域"，尺寸合不合容器是布局
的事。真机上 Telegram（`minHeight=584`）的原点正确到位、高度被应用夹住、用户明明看得见，旧判据
却报"没回来"——假阴性的代价是这条诊断以后没人信。

真机上有第二个证据说明旧判据确实太严：run 5 里 Zed 落在 `(610,311)`，目标是
`centered(700×500, in: visibleFrame)` = `(610,305.5)`，差 5.5px。旧判据（`WindowWriteTolerance.origin`）
会判失败并重试三次，最后报一条 `did not come back`；而窗口就在屏幕中央，用户完全看得见。

**三、`.standardAnywhere` → `.anywhereAnyWindow`**（`Sources/SpoolOS/WindowManager/WindowEnumerator.swift:64`）

不只是改名：`standardWindowsOnly` 从 `true` 改成 `false`。

改之前第一次真机验证直接挂住：`spool quit` 迟迟不返回，`sample` 抓到主线程停在
`SafetyRestorer.restoreCandidates` → `SystemDesktop.windows` → `WindowEnumerator.enumerateWindows`
→ `filtered` → `resolveAXElement` → `AXUIElementCopyAttributeValue`（mach_msg 等）。原因是
`standardWindowsOnly: true` 要为**全机每一个窗口**做一次 `AXWindows` 往返，而这台机器上有 978 个
窗口。改后由调用方按 `layer` + `cgBounds` 免费筛，只对少数屏外候选读一次活状态。

**代价实测**（`/tmp/t10probe/rostercost`，同一台机器）：

```text
枚举 + 层/几何筛选：50.6 ms，978 个全量窗口，5 个屏外候选
AX 活状态读取：120.7 ms（5 次 AXWindows 往返）
合计：171.2 ms
```

171ms 是 `spool quit` 多出来的全部开销，可接受。三次真机验证的 `spool quit` 都是
`✅ Spool daemon terminated.` 立刻返回。

**四、真机验证暴露的第三类：系统辅助面不进名单**（`isWorthRestoring`，`:179`）

见下面「第一次真机验证」。

### 测试

`swift test`：**382 条 / 40 套件全绿**。声明计数 **495 → 500**（新增 5 条，无删减）。

`Tests/SpoolOSTests/GracefulRestoreRosterTests.swift`：

1. `a window the application clamps taller than the target still counts as restored`
   （残留一：`minWidth 1200 / minHeight 550` 让布局真的进 State 3，写入被接受但高度被夹到
   `700×584` → `unrestored == 0`，无 `error`）
2. `a window already inside the visible frame is left alone and reported on not at all`
   （钉住"名单放宽"没有变成"看见窗口就搬"：屏内窗口的 `place` 写入次数必须为 0）
3. `an offscreen window with no stand-in is still pulled back`
   （残留二：`(1919,819)`、`presentedRects` 为空 → 移到 `(610,290)`，返回 0，无诊断）
4. `a window the system refuses to move is still reported exactly once`
   （正向对照的反面：可写但被拒 → `unrestored == 1`、恰好一条 `error`）
5. `a system helper window that cannot be addressed is not reported as unrestored`
   （第 4 条的对照组，见下）

**做了反向验证**：临时删掉 `isWorthRestoring` 里的 `if !live.isMovable { return false }` 一行，
第 5 条变红（3 条断言全失败），第 4 条仍绿。恢复后全绿。这证明第 4／5 两条真的在区分
"救不回来"与"没有救的手段"，不是同一件事的两种写法。

`FakeDesktop` 两处支撑：`makeUnaddressable(_:)`（读不到矩形 + 位置不可写，一次改两个读数，因为
生产读取里它们是同一个原因的两个结果）与 `refreshListedBounds(for:to:)`（真机上 `kCGWindowBounds`
跟着窗口走，假枚举结果必须跟着走，否则"按枚举几何判屏外"那条路径在测试里读到的全是过期矩形）。

### 真机验证

环境：macOS 27.0.1，单屏 1920×1080，引擎坐标 `visibleFrame = (0,31) 1920×1049`（`maxY = 1080`），
padding/gap = 12。每次都是 `spool run` → 等布局落到 State 3 → `CGWindowListCopyWindowInfo` 快照
→ `spool quit` → 再快照。

#### 第一次：**失败**，暴露了第三类窗口

```text
03:21:19.081863  Error  spool: [com.spool:engine] window write refused |
  reason=Window with WindowID(10538) was not found. window=10538
03:21:19.081885  Error  spool: [com.spool:engine] graceful restore incomplete |
  reason=1 window(s) stayed offscreen
```

`#10538` 是 `AutoFill`（`com.apple.SafariPlatformSupport.Helper`，pid 70624，
`activationPolicy = .prohibited`）的一块 `312x237 at (1919,1463)` 的 layer-0 窗口。它永远在屏外、
也永远不该被搬：`AXWindows` 里根本没有它（`axWindows=0`，子角色 `nil`），所以 `place` 只能抛
`windowNotFound`。

也就是说名单放宽之后，`spool quit` 会为一类**用户看不见、也无法让它"回来"**的窗口报错，而那条
消息（"窗口没找到"）还是假的——窗口明明还在。这是我在票的范围之外发现并修掉的一类。

修法：`isWorthRestoring` 增加"位置可写"一条（`isMovable` 就是 `AXPosition` 是否 settable）。
同一台机器上另外两个 layer-0 屏外候选（`FlClash #2776`、`DBX #66`）本来就被"隐藏应用不救"挡着，
跳过它们是对的——`NSRunningApplication.isHidden` 都是 `true`。

#### 第二、三、四次：**连跑三次全部通过**

三个受管窗口停在屏外（`Finder #10506` 480×345、`Telegram #74` 535×584——后者 `minHeight = 584`，
正是残留一那条形态），其余三个本来就在屏内：

| 窗口 | quit 前 | quit 后 | 在 `visibleFrame` 内 |
| --- | --- | --- | --- |
| `Telegram #74` | `535x584 at (1919,1048)` | `535x584 at (610,306)` | ✅ |
| `Finder #10506` | `480x345 at (1919,1028)` | `700x500 at (610,306)` | ✅ |
| `Finder #8548` | `480x494 at (970,566)` | 未动 | ✅ |
| `Ghostty #219` | `930x495 at (970,51)` | 未动 | ✅ |
| `Ghostty #2541` | `455x237 at (1445,566)` | 未动 | ✅ |
| `Zed #14183` | `1880x495 at (20,71)` | 未动 | ✅ |

**三次的表完全相同**（运行 2／3／4）。每次的 daemon 退出输出都是：

```text
🛑 Shutting down Spool Daemon...
✅ All parked windows restored to screen.
```

`log show`（每次 47–57 行）里 `did not come back` 与 `graceful restore incomplete` 的计数**都是 0**。

Telegram 仍报 `535x584`：目标 `700×500` 被它的 `minWidth 380 / minHeight 584` 挡住，尺寸没变成
700，但原点是 `(610,306)`——这是 `place` 第一步成功、尺寸被应用拒绝的形态。按**旧**判据这是
失败（会报 ⚠️），按新判据是成功（用户看得见）。这正是残留一。

#### 第五次：定向验证残留二（受管、无替身、被外力停在屏外）

前四次跑的都是"有替身"的那一半，Zed 那种"没有替身"的形态必须单独构造：

```text
$ spool toggle                 # 暂停布局，让它不再与外力抢窗口
✅ Tiling state toggled: Paused
$ /tmp/t10probe/movewin 14183 1919 819    # 外力把 Zed 挪到票里记的那个位置
move #14183 -> (1919,819) err=0 readback=(1919,819)

quit 前：Zed #14183 1880x495 at (1919,819) onscreen=true
$ spool quit
✅ Spool daemon terminated.

quit 后：Zed #14183 pid=10671 700x500 at (610,311) onscreen=true   ← 回到屏内
daemon：✅ All parked windows restored to screen.
日志：did not come back / graceful restore incomplete 计数 = 0
```

**这条是 05 号之后第一次证明"没有替身的屏外窗口也会被复原"。** 旧的
`for winID in managed.proxiedWindowIDs` 在这种场景下循环体一次都不执行，`unrestored` 恒为 0，
而窗口留在 `(1919,819)`——就是残留二的静默漏掉。

#### 验证不到的部分

- **跨 Space 场景无法验证**：这台机器只有一个 Space。
- **`kCGWindowIsOnscreen` 在这台机器上不可靠**：`CGWindowListCopyWindowInfo([.optionAll])`
  一开始只报 2/60 个 `onscreen=true`，把 Zed／Finder／Telegram 各激活一次之后变成 6/60。
  这正是 `spool status` 的 "Active System Windows" 少报窗口的原因，也是复原名单**不能**要求
  这个标志的原因。
- **截图无法作为证据**：`screencapture -x` 报 `could not create image from display`，
  `CGPreflightScreenCaptureAccess()` 对命令行进程为假。所以上面全部用 `CGWindowListCopyWindowInfo`
  的 `kCGWindowBounds` 数字论证。

### 与票不符之处

1. **测试是 5 条，不是 4 条。** 第 5 条（系统辅助面）不在票的清单里，是第一次真机验证暴露的。
   它是第 4 条的必要对照——没有它，"系统拒绝写入"和"根本没有写入手段"会被混成同一件事，
   而后者不该产生诊断。
2. **`.standardAnywhere` 实际叫 `.anywhereAnyWindow`，且 `standardWindowsOnly` 是 `false`。**
   单纯改名不够：`standardWindowsOnly: true` 在 978 个窗口的机器上会把 `spool quit` 卡在
   `AXUIElementCopyAttributeValue` 里几十秒（`sample` 抓到）。这也是为什么"按几何筛"必须由
   调用方做，不能交给过滤器。
3. **`y=819` 的成因写的是"未证"。** 票的要求是"先查清楚再决定修法"，我查到的是"几个候选解释
   被证伪、剩下一个无法回放的猜测"。修法不依赖它，所以这不算跳过前置问题——但也不好意思说
   查清了。

## Comments

### 评审之后：名单又收窄了一次，并修掉多屏幕的连带缺陷（`a2d32c3` 一轮）

上面那份 Answer 写完之后跑了一轮 `w-code-review`，规格轴在"范围"这一条上判了不通过，另外发现本票
的改法引入了一个比原缺陷更严重的连带问题。两处都改了：

- **名单缺"受管"判据。** Answer 里的第 2 条来源是"枚举到、位置真的在屏外的窗口"，没有受管判据，
  于是任何应用自己摆在屏外的窗口都会在 `spool quit` 时被拽到主屏中央。票的范围原文是"所有屏幕外的
  **受管**窗口"，实现取的是超集。现在加 `managed.isOurWindow(_:)`（`classCache` 的成员身份，
  `ManagedWindows.swift:270`）；不能用 `isManaged(_:)`，因为分类器在 `isOnScreen == false` 时直接答
  `.ignored`，会先把候选全排掉。第 1 条来源（`proxiedWindowIDs`，本进程亲手停出去的那批）**刻意豁免**
  这条判据——`invalidate` 会清 `classCache`，而"自己停的必须救"是 05 号的硬约束。
- **屏外判据只认目标那一块屏。** 名单从"有替身的"放宽到"按几何取"之后，`ScreenGeometry.target(...)`
  的单块 `visibleFrame` 就成了缺陷：接上第二块屏时，副屏上的每个窗口都被判成屏外，退出时被搬到主屏
  中央。判据现在对**每一块**屏取（`allSatisfy`，`SafetyRestorer.swift:232`），落点仍然只有目标屏
  中央那一处；单屏时数组退化成一个元素，行为一字不变。三条新用例在
  `Tests/SpoolOSTests/MultiDisplayRestoreTests.swift`，退回单屏实现时实测全红。

另外 `isWorthRestoring` 里那条 `NSRunningApplication(...).isHidden` 违反了 ADR-0008（核心模块绕过
读数端口自己去问系统），已改成 `LiveWindow.isHidden`，由 `WindowEnumerator` 在读数侧填。

**未证的部分维持未证**：`(1919, 819)` 这两个数怎么凑出来的仍然不知道，最强的一条猜测（当时
`screenBounds` 是 `1920×820` 的 Sidecar／虚拟屏）无法回放。修法不依赖它，这一点没有变。
