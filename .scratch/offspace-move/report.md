# 非当前 Space 上的窗口能不能移动：实测报告

> 2026-11-25 21:30–22:05 CST。分支 `wxxxcxx/offspace-move-research`（基 main `66f574d1`）。
> 机器：macOS 27.0.1（26A434），arm64，单显示器 1920×1080，Space `#1`（当前）/`#3987`/`#3794`。
> 目标：自建 scratch 窗口 `OffspaceProbeHelper`（pid 72075，CGWindowID 194731），放到 Space `#3987`，
> 当前 Space 保持 `#1`。全程只操作这个窗口；测试期间 owner 停掉了 `spool` daemon，桌面无引擎参与。
> 证据：本目录 `evidence/`（原始 JSON/文本）、`tools/`（一次性探针源码）、`primary-sources.md`（源码调研）。

## 0. 结论

**能搬。** 前提里「读不到、写不了」只对 `AXWindows` 这一个枚举属性成立；窗口的 AX 元素仍然可以拿到，
而且**对非当前 Space 的窗口写 `AXPosition`/`AXSize` 会被 WindowServer 接受并生效**：

- `AXWindows` 在窗口离开当前 Space 后返回空数组（code 0），这是实测复现的基线；
- 但同一个窗口可以被三种方式拿到元素并写入：
  1. `_AXUIElementCreateWithRemoteToken`（pid + element id 暴力枚举）——**任意窗口**，不需要缓存；
  2. 切走前从 `AXWindows` 缓存的 `AXUIElement`——元素在切走后仍然可读写；
  3. `AXFocusedWindow` / `AXMainWindow`——每个应用只能拿到一个窗口（产品 `locate_window` 已有此回退）。
- 三种方式的写入都返回 `0`，`CGWindowListCopyWindowInfo(.optionAll)` 的 bounds **确实改变**，
  应用自己的 `NSWindow` 也收到 `didMove`/`didResize` 并同步 frame；窗口的 Space 归属不变
  （仍是 `#3987`），不切 Space，不出现、不被拽回（观察数分钟）。
- 因此 **#66（退出时搬回非当前 Space 的 parked 窗口）可以在不切 Space 的情况下实现**。
  推荐 `_AXUIElementCreateWithRemoteToken`；它是唯一能覆盖「一个应用多个窗口」的路径。
- 代价：每窗口约 40–60 ms（扫描 18–37 ms + 两次 AX 写 22–26 ms）；找不到目标时最坏 0.5–1.8 s/app。
  这是私有 API（yabai 7.1.7+、AltTab 都在用），必须用 WindowServer 读回验收，不能信 AX 返回码。

候选 3「先搬进来、再搬回去」也能成功，但**不推荐**：窗口会在当前 Space 可见 2–4.5 秒；
中途失败会把窗口留在当前 Space（已实测），且依赖的 bridged 操作在 macOS 27.3 beta 上被拒（yabai #2853）。

## 1. 关键纠正：问题在枚举，不在窗口

`.scratch/ax-api-survey/axwindows-empty-diagnosis.md` 的结论「`AXWindows` 是当前 Space 的 on-screen
子集」是对的；由此推出「窗口不可达 / 不可写」则不成立。基线实测：

```
current Space = 1, displays spaces = [1, 3987, 3794]
target wid 194731, spaces = [3987], onscreen = false, CG bounds = (400,300,800,500)

AXWindows      code=0 count=0
AXFocusedWindow wid=194731 frame=(400,300,800,500)            # 仍可读
remote token    scan 18.2 ms -> role=AXWindow, subrole=AXStandardWindow,
                title="OFFSPACE-PROBE", settable(position/size)=true
```

证据：`evidence/02-offspace-baseline.txt`、`evidence/16-helper-events.log`。

注意：产品的 `locate_window`（`crates/spool-platform/src/accessibility.rs:273`）在 `AXWindows` 为空时
**已经**会回退到 `AXFocusedWindow`/`AXMainWindow`（`single_window_fallback`，同文件 `:320`）。
所以「完全不可达」在今天也不准确；真正的缺口是**只能拿一个窗口**，以及 quit 策略主动跳过别的 Space。

## 2. 方法与边界

- 目标是一个自建 AppKit 窗口（`tools/helper.swift`，bundle 见运行说明），不是用户窗口。
  它记录自己的 `NSWindow.frame`、`isOnActiveSpace` 与每次 `didMove`/`didResize` 到
  `evidence/16-helper-events.log`，用来判断「应用是否收到移动 / 是否把窗口拽回」。
- Space 归属用 `SLSCopySpacesForWindows(cid, 0x7, [wid])` 读，frame 用
  `CGWindowListCopyWindowInfo(.optionAll)` 读；AX 只作为「元素是否可用」的对照，**不作为验收依据**
  （源码侧同结论：yabai/Hammerspoon 都丢弃 `AXUIElementSetAttributeValue` 的返回码）。
- 把窗口放到 Space `#3987` 用的是产品自己的私有 bridge：
  `spool __spool-window-space-worker-v1`（bridged 路径，`started` + `dispatched`）。
  这是一次性 worker 进程，不是 daemon；daemon 全程未启动。
- 当前 Space 全程保持 `#1`（每条时间线都打印 `current`），没有切 Space。
  合成 `Ctrl+←/→` 与 `Ctrl+数字` 在本机都不触发切换（与仓库既有结论一致：macOS 27 只认 Dock 手势），
  所以「切走再写」的场景用 **Space 归属移动**构造——状态与切 Space 后相同（窗口属于非当前 Space），
  区别只在触发路径，见 §7。

## 3. 结果总表

| # | 手段 | 可行 | 证据（关键值） | 副作用 | 风险 |
|---|---|---|---|---|---|
| 1 | 缓存 `AXUIElement`（切走/移走后写） | **是** | AXWindows 捕获 count=1 → bridge 移走后写入 pos/size err=0，CG `(480,280,700,420)`，仍在 `#3987`，`evidence/04` | 无可见变化 | 需在窗口还可见时持有元素；daemon 不长期持有元素 |
| 1b | `_AXUIElementCreateWithRemoteToken` + 写 | **是** | 扫 43 个 id/18.7 ms，err=0，CG `(320,240,760,460)`，`evidence/03`；Ghostty 三个窗口同样成功，`evidence/15` | 无 | 私有 API；最坏扫描 0.5–1.8 s；个别窗口无法解析（yabai #2833） |
| 1c | `AXFocusedWindow` 单窗口 + 写 | **是** | 元素取自 AXFocusedWindow，err=0，CG `(220,360,640,400)`，`evidence/05` | 无 | 每应用仅一个窗口；`AXWindows` 已有此回退 |
| 2 | `SLSMoveWindow`（main/owner CID） | **否** | 返回 0（假阳性），bounds 不变；owner CID 返回 `0x10000003`；`evidence/08`（off-space）与 `09`（on-space，同样无效） | 无 | 返回码不可信 |
| 2b | `SLSSetWindowTransform` / `CGSSetWindowTransform` | **否** | 返回 0，transform 读回不是写入值，bounds 不变；`evidence/08`、`13` | 无 | 同上；普通进程不能改外部窗口 |
| 2c | `SLSMoveWindowsToManagedSpace`（legacy） | **否** | `void`，0.009 ms 返回，3 s 后归属仍是 `#3987`；`evidence/10` | 无 | macOS 14.5 起已失效 |
| 3 | 移入当前 Space → AX 摆位 → 移回 | **是**（有代价） | 移入 `#1` 后 AXWindows count=1，写入后 CG `(600,320,680,440)`，移回后 frame 保持、归属 `#3987`、未切 Space；`evidence/06` | 窗口在当前 Space **可见约 2.2 s**（0.8 s dwell）到 4.4 s（3 s dwell）；两次 Space 归属变化 | 中途中断 → 窗口留在当前 Space（已实测，`evidence/07`）；bridged 操作 27.3 beta 被拒；目标 Space 为空时可能静默无效（yabai #2789） |
| 3b | 同上，中途失败 | **坏状态** | 移入 + 写入后不执行移回：CG `(520,280,700,420)`，`onscreen=true`，`spaces=[1]`，`evidence/07` | 窗口卡在错误的 Space，用户可见 | 需要持久化意图并在下次启动重试，否则无法自愈 |
| 4 | AppleScript / System Events | **否** | off-space：`count of windows` = 0，`window 1` → `-1719 Invalid index`；on-space：`set position` 成功；`evidence/11`、`12` | 无 | 与 AX 完全等效，受同一 Space 作用域 |
| 5 | 其它（`SLSOrderWindow`+transform 组合等） | **否** | transform 已证明无效；`SLSOrderWindow` 只改层级不改 frame；`_AXUIElementSetWindowFrame` 在 macOS 27 不存在；`evidence/14` | — | — |

## 4. 逐条证据

### 4.1 缓存 AX 元素（候选 1）

同一进程内：先在窗口属于当前 Space 时从 `AXWindows` 取元素，再用 bridge 把窗口移到 `#3987`，
等待 `SLSCopySpacesForWindows` 确认归属，然后对缓存的元素写 position/size：

```json
{"acquisition":"AXWindows(code=0,count=1)",
 "move":{"settled":true,"spaces":[3987],"status":0,
         "stdout":"{\"version\":1,\"event\":\"started\"}\n{\"version\":1,\"event\":\"dispatched\"}\n"},
 "positionError":0,"sizeError":0,"writeMs":22.3,
 "preCgBounds":[320,240,760,460],"cgAfter":[480,280,700,420],
 "cgOnscreen":false,"spaces":[3987],
 "samples":{"distinctFrames":1,"sampleCount":33}}
```

- 写入被接受，CG bounds 立即变成请求值，2 秒 33 次采样没有任何变化。
- 归属始终 `[3987]`，`onscreen=false`（因为该 Space 不是当前 Space），没有切 Space。
- 应用侧：`didMove` / `didResize` 记录了同一 frame（`evidence/16-helper-events.log`），说明不是只改了
  WindowServer 的视觉副本。

### 4.2 Remote token（候选 1 的通用形式，推荐）

Token 布局（yabai `src/window_manager.c:1673`、AltTab/decodism）：20 字节，
`pid @0x0`、`0x636f636f @0x8`、`element_id @0xc`，对 `element_id` 从 0 扫到 `0x7ffe`，
用 `_AXUIElementGetWindow` 匹配目标 CGWindowID。实测：

```json
{"scanned":43,"scanMs":18.7,
 "preAxFrame":[400,300,800,500],"postAxFrame":[320,240,760,460],
 "positionError":0,"sizeError":0,
 "cgAfter":[320,240,760,460],"cgOnscreen":false,"spaces":[3987],
 "samples":{"distinctFrames":1,"sampleCount":35}}
```

验证的不只是 self-built helper：**Ghostty pid 1021 的三个窗口**（全部在 `#3987`，用户当时不在那个 Space）
也用同一路径读到了完整 facts 并写回原 frame：

```
wid 186123 -> scan 28.2 ms / 154 ids, role AXWindow, subrole AXStandardWindow, title "~"
wid 183472 -> scan 35.1 ms / 151 ids
wid 182429 -> scan 33.4 ms / 143 ids
```

（`evidence/15-scan-cost-and-batch.txt`；这三个窗口的 frame 是在测试中先被别的原因改动、再用本路径恢复的，
见 §9。）这说明该路径对第三方应用、多窗口、非前台都成立。

代价：

| 场景 | 实测 |
|---|---|
| 找到窗口（element id < 200） | 18–37 ms |
| 三窗口批量（各自扫描） | ≈ 97 ms |
| 目标不存在（全扫 32767 个 id） | helper 0.49 s；Ghostty 1.84 s |

优化空间很直接：按 pid 分组，一次扫描匹配该 pid 的所有目标 wid，全部找到即停；给每 pid 一个时间预算
（AltTab 用 250 ms），未解析的窗口按 `unrestored` 记录。扫描期间只调用本地 `_AXUIElementGetWindow`，
不触发逐元素 AX 往返，所以比 yabai 的 role 校验版本更快。

### 4.3 `AXFocusedWindow` / `AXMainWindow`（候选 4 的 AX 等价物）

窗口在 `#3987`、应用不在前台时，`AXFocusedWindow` 仍返回该窗口（wid 194731），直接写入成功：

```json
{"acquisition":"AXFocusedWindow","positionError":0,"sizeError":0,"writeMs":25.9,
 "preAxFrame":[480,280,700,420],"postAxFrame":[220,360,640,400],
 "cgAfter":[220,360,640,400],"spaces":[3987],"cgOnscreen":false}
```

产品 `locate_window` 已经实现了这个回退，所以**单窗口应用的非当前 Space 写今天就能工作**；
缺的是多窗口覆盖与 quit 策略。

### 4.4 「先搬进来、再搬回去」（候选 3）

一次完整循环（`evidence/06`）：

| 阶段 | CG bounds | 归属 | onscreen | current Space |
|---|---|---|---|---|
| before | 220,360 640×400 | #3987 | false | #1 |
| after move-in | 220,360 640×400 | #1 | **true** | #1 |
| AX write（AXWindows count=1） | err=0 | #1 | true | #1 |
| after dwell (0.8 s) | **600,320 680×440** | #1 | true | #1 |
| after move-back | 600,320 680×440 | #3987 | false | #1 |
| settled | 600,320 680×440 | #3987 | false | #1 |

- **frame 在移回后保持**（这是候选 3 的关键问题），没有切 Space。
- **可见时长**：`after-move-in` → `after-move-back` 约 2.16 s（0.8 s dwell）；3 s dwell 时约 4.4 s。
  窗口在这段时间里真实显示在当前 Space 上（`onscreen=true`），这就是「闪一下」，而且不是一帧。
  bridge worker 自带 1 s linger，移入/移回各约 1.1 s。
- 多窗口可以在一次 bridge 调用里批量移入/移出（协议上限 1024 个），所以可见时长是「每批」而不是「每窗口」。

**中途失败（必须重点测的那条）**：移入并写入后不执行移回（模拟进程崩溃/被中断）：

```json
{"after-dwell":{"cg":[520,280,700,420],"onscreen":true,"spaces":[1],"current":[1]}}
== state after interrupt ==
{"cg":[520,280,700,420],"onscreen":true,"spaces":[1]}
== state after manual recovery ==
{"cg":[520,280,700,420],"onscreen":false,"spaces":[3987]}
```

窗口**留在当前 Space 且可见**，不会自己回去；需要外部再发一次 move（本例手动恢复到 `#3987`）。
这正是候选 3 的结构性风险：它有两个非原子的跨 Space 副作用，失败点落在中间就会留下坏状态，
而 quit 恰好是「进程马上要消失」的场景，没有下一次重试。

### 4.5 私有 SLS 移动/变换（候选 2）

窗口在 `#3987`（off-space）和 `#1`（on-space）各测一次，结论相同：

```
off-space: SLSMoveWindow(mainCid)      err=0    bounds 不变
           SLSMoveWindow(ownerCid)     err=0x10000003 (268435459)
           SLSSetWindowTransform       err=0    readback=(1,0,0,1,-520,-280)，bounds 不变
on-space:  同上，全部无效
legacy SLSMoveWindowsToManagedSpace    void，0.009 ms 返回，3 s 后归属不变
CGSSetWindowTransform (translate/scale) err=0   bounds 不变
```

`evidence/08`、`09`、`10`、`13`。符号清单见 `evidence/14`：所有 SLS 符号都能 `dlsym`，
但 `SLSPerformAsynchronousBridgedWindowManagementOperation` 未导出（产品用 Mach-O 符号表按
mangled name 解析，`crates/spool-platform/src/window_space_worker/macho.rs`），
`SLSBridgedMoveWindowsToManagedSpaceOperation` 类存在，`_AXUIElementSetWindowFrame` 不存在。

与源码调研一致：`SLSMoveWindow` 在 yabai 里**声明但零调用**；transform/order/tags 只在 Dock 注入的
scripting addition 里使用（`primary-sources.md` §1.5）。返回 `0` 是假阳性，不能作为成功依据。

### 4.6 AppleScript / System Events（候选 4）

窗口在 `#3987`、当前 `#1`：

```
count of windows -> 0
position of window 1 -> error -1719 (Invalid index)
```

窗口移回 `#1` 后同样的 AppleScript 成功（`set position` 后 CG = `(333,244)`）。
所以 System Events 就是 AX 的一层包装，Space 作用域完全相同，**不是替代路径**。
（`evidence/11`、`12`）

### 4.7 没有走通的其它路径

- `_AXUIElementSetWindowFrame`：macOS 27 不存在（`evidence/14`），仓库既有 survey 也确认过。
- `SLSReassociateWindowsSpacesByGeometry`：不是移动原语，返回值不可当状态用（既有 `docs/reference/`）。
- `SLSOrderWindow`：只改 z 序，不改 frame，对「搬回」无意义。
- `SLSProcessAssignToSpace`：改的是进程/Space 归属，不是窗口 frame，且会迁移 Space，方向不对。

## 5. 源码侧对照（详见 `primary-sources.md`）

- AX 枚举受 Space 作用域限制有三份独立源码佐证：AeroSpace `accessibility.swift:272-277`、
  yabai `window_manager.c:1665`（注释原文 “MacOS API does not return AXUIElementRef of windows on
  inactive spaces”）、Hammerspoon `window.lua:69-70`。
- 但 **yabai 自己用 remote token 暴力枚举解决「inactive Space 的元素」**（7.1.7+，daemon 侧、SIP-on，
  不需要 scripting addition）；AltTab 同样实现并缓存，带 250 ms 预算。
- **没有任何 primary source 测过「对已知在非当前 Space 的窗口写 `AXPosition`/`AXSize`」**。
  yabai 是**主动不写**：`view_flush`（`view.c:850-858`）对非可见 Space 只打 `VIEW_IS_DIRTY`，等 Space
  可见后再 flush；AeroSpace 干脆不做跨 Space（虚拟 workspace + 角落停放）。所以「写不进去」是从这两个
  设计推断出来的，不是 OS 事实。本报告的 §4.1/4.2/4.3 正好补上这个空白：**写会生效**。
- 不要信返回码：yabai/Hammerspoon 都丢弃 `AXUIElementSetAttributeValue` 的返回；yabai #2836 记录过
  过期元素返回成功但窗口不动。本报告的验收全部用 CG bounds，且写后多秒采样。
- 跨 Space 移动（候选 3 的 bridge）在 yabai 7.1.25 用同一对 bridged 符号，SIP-on；
  但 macOS 27.3 beta 有被 WindowManager 拒绝的报告（#2853），目标 Space 为空时也可能静默无效（#2789）。

## 6. 对 #66 的直接影响

**结论：退出时可以在不切 Space 的情况下把这些窗口搬回。**

今天的行为（main `66f574d1`）：

- `crates/spool-domain/src/restore.rs:368-384` 对 `SpaceScope::Elsewhere` **直接 `continue`**，
  既不完全搬回，也不计入 `unrestored`；策略理由写在注释里：不想把窗口迁移到别的 Space。
- 即使放开这条策略，`restore.rs:478 place()` → `writer.place` → `locate_window`（`accessibility.rs:273`）
  也只会走 `AXWindows`（加单窗口回退）。多窗口应用里非 focused/main 的窗口仍然 `WindowNotFound`。
- shutdown 的 `unrestored`（`crates/spool-daemon/src/engine_host/shutdown.rs`）因此只在
  Space 不可读等情况下增加，非当前 Space 的 parked 窗口是「静默跳过」。

建议的实现顺序（不改本次代码，仅结论）：

1. **加一个通用的 off-Space 定位器**：`_AXUIElementCreateWithRemoteToken` 扫描，按 pid 分组，
   一次扫描匹配所有目标 wid，`_AXUIElementGetWindow` 校验身份，`AXRole==AXWindow` 校验角色。
   返回元素后可复用现有 `read_facts` / `place` 的写入逻辑；这也是 `axwindows-empty-diagnosis.md` §4.2
   的通用化版本（从「一个窗口」升级到「任意窗口」）。
2. **quit/rescue 策略**：把 `Elsewhere` 从「跳过」改为「只修 frame、不动 Space 归属」。
   实测写入不改变 `SLSCopySpacesForWindows` 的结果，ADR-0032「不跨 Space 迁移」仍然成立。
   恢复目标 rect 必须按**窗口所属 Space 的显示器**计算（`areas.target` 是当前显示器，多屏时会放错屏）。
3. **验收**：写后读 `CGWindowListCopyWindowInfo` / `SLSGetWindowBounds`，不要信 AX 返回码；
   解析失败或写后未落地时计入 `unrestored` 并记诊断（不要退回跨 Space 搬移）。
4. **成本**：每窗口 40–60 ms（典型）；每 pid 最坏 0.5–1.8 s 全扫，应有每 pid 预算并提前退出。
   quit RPC 有 30 s timeout，余量充足；扫描必须放在 worker 线程。

不建议为 #66 用候选 3（移入/移出）：

- 每个被搬回的窗口会在当前 Space **可见数秒**，而且这是 quit 路径，用户正在看着屏幕；
- 中途失败会把窗口留在当前 Space（`evidence/07`），quit 没有下一次重试；
- 依赖的 bridged 操作在 macOS 27.3 beta 已被拒（#2853）；
- 目标 Space 为空时的静默无效（#2789）恰好是「没有窗口的 Space」这种常见情况。

候选 1（缓存元素）也不必用于 #66：daemon 不长期持有 AX 元素，而 remote token 每次都能重新造出来，
且对多窗口应用更完整。

## 7. 未验证与风险

- **私有 API 风险**：`_AXUIElementCreateWithRemoteToken` 未文档化。macOS 27.0.1 上可用；
  yabai 7.1.7+ 与 AltTab（notarized、SIP-on）都在生产使用。必须 `dlsym` 探测 + 缺失时回退到今天的行为。
- **不是所有窗口都能解析**：yabai #2833 报告个别应用/窗口在 Space 被显示前一直解析不到。
  本次 helper 与 Ghostty 都能解析；Antigravity 这类 `-25211 apiDisabled` 的应用不会有 AX 元素。
- **没有测「真实切 Space」后的缓存元素**：本报告的候选 1 用 Space 归属移动构造 off-space 状态
  （产品自己的 move 语义）。元素按 pid+element id 归属，理论上与「怎么离开当前 Space」无关；
  但严格说，「用户按 Ctrl+→ 切走」这条触发路径没有单独测——本机合成 `Ctrl+←/→` 和 `Ctrl+数字`
  都不触发切换（与仓库既有结论一致），而用私有 `SLSManagedDisplaySetCurrentSpace` 切换会留下
  双 Space 合成（`space-restore-bug/diagnosis.md`），所以没有为此冒险。remote token 路径不受此影响。
- **应用可能自己拽回**：本次 helper 与 Ghostty 都没有。长时间/特定应用（会在激活时恢复自己 frame 的）
  未覆盖；写后仍需 CG 读回确认。
- **多显示器**：单屏实测。恢复目标 rect 要按窗口所属 Space 的显示器算，未实测双屏。
- **最小化 / 隐藏应用的窗口**：未测；parked 窗口是正常窗口（不是最小化），不在本次范围。
- **macOS 版本**：只在 27.0.1（26A434）实测；yabai 的版本表把 27 叫 `goldengate`。

## 8. 复现

工具在 `tools/`（一次性，未进 `crates/`）：

```sh
# 1. 编译探针
swiftc -O -swift-version 5 tools/probe.swift -o /tmp/offspace-move/probe
swiftc -O -swift-version 5 tools/helper.swift -o /tmp/offspace-move/ProbeHelper.app/Contents/MacOS/OffspaceProbeHelper
#    bundle 布局：ProbeHelper.app/Contents/{Info.plist,MacOS/OffspaceProbeHelper}；
#    Info.plist 见 tools/ProbeHelper-Info.plist

# 2. 启动 helper（会打印 pid/wid，写入 /tmp/offspace-move/helper-state.json）
open /tmp/offspace-move/ProbeHelper.app

# 3. 把它放到另一个 Space（需要产品构建产物；这里用的是现成的 worker 二进制）
echo '{"version":1,"space":3987,"windows":[<WID>]}' \
  | /path/to/.build/product/spool __spool-window-space-worker-v1

# 4. 逐条验证
/tmp/offspace-move/probe ax <PID>                       # AXWindows=0 / AXFocusedWindow 仍可读
/tmp/offspace-move/probe remote-facts <PID> <WID>       # remote token 读到完整 facts
/tmp/offspace-move/probe remote-write <PID> <WID> 320 240 760 460
/tmp/offspace-move/probe round-trip <PID> <WID> 3987 1 600 320 680 440 800
/tmp/offspace-move/probe round-trip <PID> <WID> 3987 1 520 280 700 420 300 interrupt

# 5. 一键重放全部证据（helper 需已启动且 PID/WID 与脚本一致）
./run-evidence.sh
```

`run-evidence.sh` 里的 `/tmp/offspace-move/*` 二进制需要先按上面编译；worker 路径指向本机已有的
构建产物，仓库内没有 `.build/`。

## 9. 环境副作用与还原

- **测试期间的 Space 切换副作用（已还原）**：在 owner 停 daemon 之前，我为验证「切到目标 Space 后
  窗口还在新位置」切过一次 `#3987`。运行中的 daemon 因此为 `#3987` 建了树并把该 Space 里用户的
  3 个 Ghostty 窗口平铺了（`186123`、`183472`、`182429`）。我用本报告的 remote token 路径把它们的
  frame 写回今天 10:21 诊断记录的基线：
  `12,43 1057×1025` / `1081,43 827×557` / `1081,613 827×456`，并逐窗口读回确认。
  之后 owner 停掉了 daemon，它的 `#3987` 树也不存在了；下次 daemon 启动只会在当前 Space 建树。
  **注意**：切换前我没有单独抓一份快照，基线来自今天的既有诊断记录；如果 owner 在 10:21–21:38 之间
  挪过这三个窗口，恢复用的是更早的位置。
- **结束状态**：当前 Space `#1`；scratch 窗口已关闭（`pgrep -f OffspaceProbeHelper` 为空）；
  daemon 保持 owner 停止时的状态（未启动）；指针未移动；前台应用回到 Activity Monitor。
  唯一残留是 `/tmp/offspace-move/` 下的临时二进制与日志。
- 未修改任何产品代码、票状态或配置。

## 10. 证据索引

| 内容 | 文件 |
|---|---|
| 环境（版本、Space、daemon 状态） | `evidence/00-environment.txt` |
| 移入 `#3987` | `evidence/01-move-to-3987.txt` |
| off-space 基线（AXWindows=0 / focused 可读 / remote facts） | `evidence/02-offspace-baseline.txt` |
| remote token 写入 | `evidence/03-remote-token-write.txt` |
| 缓存元素写入 | `evidence/04-cached-element-write.txt` |
| `AXFocusedWindow` 写入 | `evidence/05-focused-window-write.txt` |
| 候选 3 成功路径 | `evidence/06-round-trip-success.txt` |
| 候选 3 中途失败 + 恢复 | `evidence/07-round-trip-interrupt.txt` |
| SLS move/transform（off-space） | `evidence/08-sls-move-transform-offspace.txt` |
| SLS move/transform（on-space 对照） | `evidence/09-sls-move-transform-onspace.txt` |
| legacy `SLSMoveWindowsToManagedSpace` | `evidence/10-legacy-move.txt` |
| AppleScript off-space / on-space | `evidence/11-applescript-offspace.txt`、`12-applescript-onspace.txt` |
| `CGSSetWindowTransform` | `evidence/13-cgs-transform.txt` |
| 符号清单 | `evidence/14-symbols.txt` |
| 扫描成本与 Ghostty 三窗口批量 | `evidence/15-scan-cost-and-batch.txt` |
| helper 自己的事件日志（didMove/didResize/onActiveSpace） | `evidence/16-helper-events.log` |
| primary source 调研 | `primary-sources.md` |

## 11. 实现状态（2026-11-25，分支 `wxxxcxx/restore-offspace`）

本节记录 §6 建议 1、2、3 落地后的实际形态。基准 `ce27c64c`。

### 11.1 平台定位能力

- `crates/spool-platform/src/accessibility.rs:450` `locate_window_remotely(pid, window_id)`：
  用 `_AXUIElementCreateWithRemoteToken`（`dlsym(RTLD_DEFAULT)`，同 §4.2 的 20 字节 token：
  pid@0 / `0x636f636f`@8 / element id@0x0c）扫描 element id，`_AXUIElementGetWindow` 匹配身份，
  命中后再用 `AXRole == AXWindow` 校验。
- 边界（`accessibility.rs:380`）：每窗口 250 ms 时间预算 + element id ≤ `0x7ffe`；超时返回
  `ReadError::Timeout`，扫完没有返回 `Ok(None)`。命中过的 `(pid, wid) → element id` 缓存
  （`accessibility.rs:402`，上限 256 条），重试时只复核一个 id，缓存项每次都用
  `_AXUIElementGetWindow` 重新证明身份。
- 私有符号缺失时返回 `Ok(None)`，不改变旧行为；`system_window_writer.rs:37`
  `element_for_pid_anywhere(pid, wid, allow_off_space)` 先走 `locate_window`，仅在允许时
  才回退到 remote token。两种定位都失败时返回 `WindowWriteError::Platform`（不是
  `WindowNotFound`）——不能把“定位不到”写成“窗口已消失”。
- 端口（`crates/spool-domain/src/ports.rs:437`）：`WindowWriting::place_off_space`，默认实现
  就是 `place`；`SystemWindowWriter` 在 `system_window_writer.rs:91` 实现，普通 `place` 与
  `place_interactive` **不**启用扫描（布局/指针路径不付这个代价）。

### 11.2 restore 的改变

- `space_scope`（`crates/spool-domain/src/restore.rs:509`）把 `Visible`/`Elsewhere` 合并为
  “可读的成员事实”：`Readable { spaces, visible }`。可读就搬；只有真正读不到 Space 才保守
  （`Unreadable` 仍诊断并按 `unrestored` 计）。这取代了 `9321b491` 的“别的 Space 直接跳过”：
  §4 已证明 AX frame 写入不改变 `SLSCopySpacesForWindows` 的归属，所以不会把窗口迁移进当前 Space。
- `write_frame`（`restore.rs:597`）：背景 Space 的窗口直接走 `place_off_space`；可见 Space 的窗口
  先走普通 `place`，仅当它回答 `WindowNotFound`（`AXWindows` 枚举不到，例如多窗口应用或快照过期）
  才回退到同一个定位器。这样“枚举不到但能定位”不再被算成 `unrestored`。
- 恢复目标 rect 按窗口所属 Space 的显示器计算（`restore.rs:68` `target_for`），不再一律用活动
  显示器；多屏时窗口会落在它自己的 Space 所在的那块屏上。
- 重试的“窗口是否还在”判定改成 WindowServer 与 AX 同时为缺席（`restore.rs:620`
  `window_disappeared`）：背景 Space 的窗口本来就不在 `AXWindows` 里，只看 AX 会错误地终止重试。
- 失败诊断（`restore.rs:709` `report_window_failure`）在原有 `window` + `reason` 上增加
  `spaces` 字段（逗号分隔的 SpaceID），满足“窗口 id + Space”的如实报告；`4c5de3a0` 的
  WindowServer-frame landing 判定不变。

### 11.3 代价与风险

- 每窗口 40–60 ms（命中）/ ≤250 ms（未命中）；退出路径对每个候选最多重试 3 次，因此最坏
  单窗口约 0.75 s 定位 + 写。quit RPC 的 30 s timeout 足够，但候选很多时仍应关注总时长。
- 私有 API：符号缺失或 macOS 行为变化 → 退回旧行为（背景 Space 窗口写失败并计入 `unrestored`，
  或旧版静默跳过），不会误报成功。
- 未覆盖：目标显示器读不到 `spaces` 时 `target_for` 退回活动显示器；最小化/隐藏窗口仍
  `must_leave_alone`；无 AX 元素的应用（如 `-25211 apiDisabled`）仍然定位不到。

### 11.4 确定性测试（本次运行）

- `graceful_restore_restores_a_parked_window_of_a_background_space`：背景 Space + `AXWindows`
  枚举不到 + 定位成功 → 搬回、`unrestored: 0`、Space 归属不变。
- `graceful_restore_uses_the_off_space_locator_when_axwindows_misses_a_visible_window`：
  可见 Space 但枚举不到 → 回退定位并搬回。
- `graceful_restore_counts_a_window_neither_locator_can_find`：两个定位器都失败 →
  `unrestored: 1`，诊断含 `window`/`spaces`/`reason`，窗口不动。
- `graceful_restore_centers_a_background_space_window_on_its_own_display`：双显示器时目标
  rect 落在拥有该 Space 的显示器。
- `graceful_restore_leaves_a_window_alone_when_its_space_is_unreadable`：Space 读不到仍保守。
- `rescue_restores_an_orphan_parked_in_a_background_space` /
  `rescue_counts_an_orphan_neither_locator_can_find`：rescue 同样语义。
- 平台侧 `the_remote_token_carries_pid_marker_and_element_id`、
  `the_off_space_scan_is_bounded`。
- 运行范围：`cargo test -p spool-daemon --lib`（419 passed）、
  `cargo test -p spool-domain -p spool-platform -p spool-testkit`（234 + 149 + 72 + 2 passed）。
  未跑真机、未跑全量 suite/护栏。

### 11.5 真机复验要看什么

1. 把窗口停在非当前 Space（用产品自己的 bridge 或手动切 Space 后 park），`spool quit` 后
   用 `CGWindowListCopyWindowInfo(.optionAll)` 读回该窗口 bounds，确认已回到它所属 Space 的
   显示器内；**不要**信 AX 返回码。
2. 同时用 `SLSCopySpacesForWindows` 确认归属 Space 没有变化，且当前 Space 在 quit 前后不变。
3. 观察 daemon 日志 `subsystem == "com.spool"`：成功时不应有 `window write refused`；
   失败时该事件必须带 `window` 与 `spaces`，且 `reason` 指向 off-Space token。
4. 计时：quit RPC 总时长、单窗口定位耗时（命中约 40–60 ms；未命中应在 250 ms 量级，
   而不是旧报告的 0.5–1.8 s）。
5. 多显示器：把窗口所属 Space 放到另一块屏，确认恢复后落在该屏的 `visibleFrame` 内。
6. 回归：可见 Space 的普通 parked 窗口仍按 `4c5de3a0` 的 WindowServer-frame 判据恢复；
   Space 读不到时仍不写、计入 `unrestored`。
