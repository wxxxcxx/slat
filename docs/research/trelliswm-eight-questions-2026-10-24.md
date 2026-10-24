# TrellisWM 八问实证报告

> 对象：TrellisWM 0.9.5（arm64，macOS）
> 方法：REA + Ghidra 12.1.2 反编译 + capstone 交叉引用扫描
> 日期：2026-10-24
> 标注：**【事实】** = 反编译代码可直接读出；**【推断】** = 基于符号和结构的合理推断；**【待证】** = 本轮尚未完成

---

## 0. 速览

| # | 问题 | 结论（一句话） | 状态 |
|---|---|---|---|
| 1 | 标准窗口判定 | 引擎只看 `WindowInfo.dockable`；应用级 = 常规 App + 排除表 | 【事实】（窗口级待证） |
| 2 | 固定尺寸在哪一步识别 | **写 frame 后读回**；<目标 2px 学下限，差 >24px 学上限并记 `MAXIMUM` | 【事实】 |
| 3 | `probedMinimums` 谁写入 | `write(...learn:)` 的完成回调，按**窗口**保存，`lowerMinimum` 仅改引擎内部约束 | 【事实】 |
| 4 | `constrained` 语义 | 用**学到的下限**（不是实际值），把窗口在格子里居中，列宽不变 | 【事实】 |
| 5 | `held=true` 是什么 | 纯引擎记账，**不隐藏窗口**，没有任何 AX 调用 | 【事实】 |
| 6 | 隐藏判定入口 | `realWindowsInPlace` / `checkPlacement`，4px 漂移阈值，超了只记日志 | 【事实】 |
| 7 | min/max 更新后如何刷新 | 事件驱动 + **一次性闩锁**，无 TTL，走 `windowBecameDockable` | 【事实】 |
| 8 | 最小化/隐藏/Space/park 维度 | park 保留 dock spot，只换物理矩形；四维度被压成"矩形 + 标志位" | 【事实】 |

---

## 1. 标准窗口的准确判定条件

### 结论【事实】

**引擎层根本不认识 AX 角色。** `WindowInfo` 结构体只有这些字段：

```
key        String      窗口唯一标识
pid        Int32
appName    String
bundleID   String
title      String
frame      Rect
dockable   Bool        ← 唯一与"能不能进布局"有关的字段
```

反编译 `SpacesEngine.windowAdded(_:held:)` 的分支：

```c
if (info.dockable && <某标志位>) {
    if (!held)  Arrangement.float(...)
    else        Arrangement.redock(...)
} else if (!held) {
    goto float 分支
}
```

### 证据

- 整个二进制里 **只有一个角色字符串**：`AXStandardWindow`（`0x1002219d0`）
- 没有 `AXFloatingWindow`、`AXDialog`、`AXSheet`、`AXSystemDialog` 的任何字符串
- `WindowInfo` 的字段访问器：`0x1000c0e68`(key) `0x1000c0f74`(bundleID) `0x1000c1038`(dockable) …
- 角色判定发生在 **platform 层**，不在 engine 层：
  ```
  TrellisWM.WindowTracker.manageable(NSRunningApplication)   0x100203c0c
  TrellisWM.WindowTracker.accepts(pid:CGRect:)               0x100202a18
  TrellisWM.WindowTracker.recheckDockable(...)               0x1002055fc
  ```

### 对 Spool 的含义

- **不要**在引擎里做 subrole 白名单。角色 → `dockable: Bool` 的转换应该在 tracker 层完成一次，引擎只消费布尔值。
- 你的"四类 subrole 默认可平铺"政策可以保留，但要把它放在**一个函数**里，而不是散落在布局代码中——Trellis 就是这么做的。
- dialog / floating 的处理方式【推断】：不匹配 `AXStandardWindow` → `dockable = false` → 走 `Arrangement.float`，也就是**跟踪但浮动**，不是完全不跟踪。

### 应用级准入（`manageable`，反编译全文）【事实】

```c
manageable(app: NSRunningApplication) -> Bool {
    if (app.processIdentifier == 自己.pid) return false;
    if (app.isTerminated) return false;

    // 按 pid 缓存，缓存键是 activationPolicy 是否为 .regular
    if (cached(pid)) return cachedValue;
    cache[pid] = (app.activationPolicy == .regular);
    if (app.activationPolicy != .regular) return false;   // 后台/辅助 App 一律不要

    // NSUserDefaults 里的 bundle ID 排除表
    if (excludedBundleIDs.contains(app.bundleIdentifier)) return false;

    return true;
}
```

**结论**：应用级只看三件事——不是自己、没退出、`activationPolicy == .regular`，再过一遍用户排除表。
**不看** `level`、`movable`、`resizable`、`native tab`。

窗口级判定不在这里。它发生在 tracker 扫描时，结果写进 `WindowInfo.dockable`。
`windowAdded` 只读这个布尔值。

### 【待证】

窗口级 `dockable` 具体由哪个 AX 属性算出（目前的证据只到"引擎只消费布尔值"，以及"二进制里只有 AXStandardWindow 一个角色字符串"）。

---

## 2. 固定尺寸窗口在哪一步被识别

### 结论【事实】

**在写入 frame 之后，通过读回值比对识别。** 不是写之前读 min/max。

`SpacesEngine.write(_:parking:generation:learn:done:)` 的完成回调（`0x1000582c8` 附近）：

```c
// param_1..4 = 目标矩形；param_5 = 读回结果（4 个 double + 1 个失败标志）
target = (param_1, param_2, param_3, param_4)
actual = (param_5[0], param_5[1], param_5[2], param_5[3])

if (param_5[4] != 1) {                     // 写入成功
    expect(actual)                          // 记录期望值
    window.rect = actual                    // ← 承认物理现实

    if (learn) {
        // 变小超过 2px → 学下限
        if (actual.w >= target.w - 2.0 && actual.h >= target.h - 2.0)
            lowerMinimum(Size(actual.w, actual.h), window);

        // 尺寸差超过 24px → 记一次 refusal
        if (target.w + 24.0 < actual.w)  confirmRefusal(larger: true)
        else if (actual.w + 24.0 < target.w) confirmRefusal(larger: false)
    }
}
```

### 两个阈值【事实】

| 阈值 | 值 | 用途 |
|---|---|---|
| 学下限 | **2.0 px** | 实际比目标小 2px 以上，就把下限降到实际值 |
| 判定 refusal | **24.0 px** | 实际与目标差 24px 以上，计一次"窗口拒绝" |

### 失败路径【事实】

写入失败时（`param_5[4] == 1`）**整段跳过**——不 expect、不学下限、不计 refusal，直接 `done()`。
也就是说：**AX 写入报错 = 静默放弃**，不会退化成浮动。

### refusal 之后发生什么（内层闭包全文）【事实】

```c
confirmRefusal_body(target, generation, larger, window) {
    window.inflight--;                                  // +0x108
    guard 表里查到的对象 == window else return;           // 身份校验

    if (写入失败标志) actual = window.rect;              // 用记录值，不用读回值
    window.rect = actual;                               // 承认物理现实

    if (!larger) {                                      // ← 窗口变"小"了
        if (actual.w < target.w - 24 || actual.h < target.h - 24) {
            cap = (已有 cap) ? window.cap : +INF;        // +0x98 / +0xa0 / +0xa8
            newW = (target.w - 24 <= actual.w) ? cap : actual.w;
            newH = (target.h - 24 <= actual.h) ? cap : actual.h;
            window.cap = (newW, newH);
            window.capValid = true;                     // +0xa8 = 0
            log("MAXIMUM <key> <title> refused <target> → <actual>");
        }
    } else {                                            // ← 窗口变"大"了
        ... 比较 target + 24 与实际、与最小阈值 ...
        log("REFUSED <key> ...");
    }
}
```

**关键：没有 "fixed" 标志，也没有 "累计 N 次才固定"。**
`+0xa8` 的语义是 **"没有学到 cap"（=1）**，不是"固定窗口"。

### 修正：这里学到的是"上限"不是"下限"

`+0x98 / +0xa0 / +0xa8` 是**可达尺寸上限**（日志里写的就是 `MAXIMUM`），
而 `constrained` 用它做 `min(target, cap)` —— 即"目标超过窗口能做到的就按能做到的算"。

**下限**是另一套字段：`+0x80 / +0x88 / +0x90`，由 `lowerMinimum` 写入（见 Q3）。

### 对 Spool 的含义

- 你的 `WidthConstraint` 应该用**约束区间**（写后读回），不是"可写性"。
- 可写性（`AXUIElementIsAttributeSettable`）只能过滤"完全不可写"，但可写 ≠ 会照做（Chrome 最小 400px 就是典型）。
- 24px 这个阈值是"拒绝"的判据，2px 是"学习"的判据——**两个阈值不要合并**，语义不同。

---

## 3. `probedMinimums` 由谁写入

### 结论【事实】

```
lowerMinimum(to:for:) 全程序唯一调用点：
    0x100057f28  SpacesEngine.write(...).done 闭包
```

**写入者是"写 frame 的完成回调"，不是扫描器。**

### 存储粒度【事实】

下限存在 `ManagedWindow` 对象里，**每个窗口一份**：

```
+0x80 / +0x88  学到的下限宽、高（lowerMinimum 写）
+0x90          下限有效标志（1 = 还没学到）
+0x98 / +0xa0  学到的上限宽、高（refusal 路径写，日志叫 MAXIMUM）
+0xa8          上限是否有效（1 = 没有 cap，当作 +INF）
+0xd8..+0xf0   上一次写入的矩形
+0x100         待完成写入计数（write 的哨兵检查）
+0x108         in-flight 计数（发出/回收配对）
```

**两套学习值不要混**：下限来自"写小了"，上限来自"被拒绝"。

### 增长与收缩【事实】

```c
// 变小（超过 2px）→ 学
if (actual < learned - 2.0) {
    learned = min(learned, actual);
    valid = false;
}
```

【推断】变大不会主动提高下限，只有新的写入读回才会重新学。

### `lowerMinimum` 改的是什么【事实】

签名 `lowerMinimum(to: Size, for: ManagedWindow)` —— 只接收 `Size` 和窗口对象，
**没有任何 AX / CGWindow / 系统调用**。它改的是引擎内部约束，然后触发重排（`beginMotion` / `placeWindows`）。
**不会**去改 App 或系统的尺寸约束。

### 对 Spool 的含义

```
Spool.WidthConstraint 接缝应该长这样：
    constraint(window) -> ClosedRange<CGFloat>
    来源：写入读回学习（不是 AX min/max 声明值）
    粒度：每窗口（不是每 App、不是全局）
    更新：每次写后读回
```

---

## 4. `constrained` 的精确语义

### 结论【事实】

```c
// SpacesEngine.constrained(Rect) -> Rect  （逐轴计算）
win  = 查表(key)
min  = win.learnedMin        // +0x98
flag = win.isFixed           // +0xa8

if (flag) return origin;                       // 固定窗口：原样返回，不居中
if (target <= min) min = target;
return origin + (target - min) * 0.5;          // 居中
```

### 逐条回答你的疑问

| 你的疑问 | 答案 |
|---|---|
| 参数 1 是 origin 还是 rect？ | **origin**（`param_1` 是原点坐标，`param_3` 是目标尺寸） |
| 只是居中，还是改格子？ | **只居中**，格子不动 |
| 相邻窗口会不会重叠？ | **不会**（列没变），代价是缝 |
| 居中后是否触发重排？ | 不会立刻触发；`lowerMinimum` 才触发 `beginMotion` + `placeWindows` |
| 最终是"列宽更新"还是"窗口居中"？ | **窗口居中但列不收缩** |

### 关于那段 `min(target, actual)`

反编译里是 `dVar4 = min(param_3, dVar4)`，其中 `dVar4` 来自 `window+0x98`——
**是学到的下限，不是"实际值"**。之前的表述容易误解，这里更正。

### 对 Spool 的含义

用 **"窗口在列中居中，列不收缩"**，不是 effective column width。
如果你要做到"严丝合缝"，Trellis 明确放弃了这条——它选择留缝，而不是让整列缩窄。

---

## 5. `windowAdded(_:held:)` 的 `held` 是什么

### 结论【事实】

**`held` 是引擎内部记账开关，不隐藏窗口。**

`windowAdded` 的完整反编译里：

- ❌ 没有 `orderOut`
- ❌ 没有 `alpha` / `setAlpha`
- ❌ 没有 `AXUIElementSetAttributeValue`
- ❌ 没有 `minimize`
- ✅ 只有 `LayoutDocument` 的读写：`Arrangement.redock` / `Arrangement.float`

```c
held == true  → Arrangement.redock(at:unit:)     // 塞进 dock spot
held == false → Arrangement.float(rect:size:)    // 就地浮动
```

### 调用点【事实】

```
0x10007e454  SpacesEngine.applyChange(include:) 内的闭包
0x100081a88  同上（另一处）
0x100083fe4  同上
0x1000875d0  同上
```

`FUN_1000f7df0`（held 分支里的后续调用）【待证】，但不在 AX 命名空间下。

### 这否定了什么

你怀疑的"held 不保证无闪"——**成立**。
`held` 决定的是"这个窗口要不要进布局"，不是"这个窗口何时可见"。
真正判断"窗口是否已在位"的是 `realWindowsInPlace`（见 Q6/Q8）。

### 对 Spool 的含义

不要把 `held` 建模成 `WindowVisibility` 的一个状态。它是 **`pendingLayoutAssignment`**：
"我还没决定这个窗口放哪"，而不是"我把它藏起来了"。

---

## 6. 隐藏判定链的实际入口

### 结论【事实】

`isParkFrame` 全程序 **4 个调用点**，全是检验型：

```
0x100038af0   SpacesEngine.start(with: WindowInfo[])        启动清点
0x100055374   SpacesEngine.realWindowsInPlace               判断"是否真在位" ← 核心
0x100057694   SpacesEngine.checkPlacement(Rect)             落位后校验
0x100058c08   placeDirect(except:live:) 的谓词               批量落位时跳过
```

### `checkPlacement` 的实际行为【事实】

```c
guard 非交互中 && generation 匹配 && 窗口有待写计数 == 0 else return;

actual = window.rect;  target = 传入的期望矩形;
parked = isParkFrame(actual);

if (|actual - target| 任一轴 > 4.0) {
    log("DRIFT <key> won't <actual> (parked?) target <target>");
    return;                       // ← 只记日志，不纠正
}

if (parked && view.width > 0.05 && restsParked(actual, target)) {
    log("DRIFT <key> : parking again ...");
    window.rect = actual;         // ← 以窗口为准
    writeTargets(...)             // 重新下发这一轮
}
```

### 关键数字【事实】

| 判据 | 阈值 | 行为 |
|---|---|---|
| 漂移 | **4.0 px** | 记日志，**不纠正** |
| 在位 | **1.0 px**（见 Q8） | 认为已到位 |
| "宽度视为零" | **0.05** | 当作停车/隐藏 |
| 停车最小可见宽 | **0.05** | `restsParked` 判定 |

### 状态是推导还是写入【事实】

**两者都有**：

- `parked` 标志存在 `ManagedWindow+0xd0`，是**写入**的
- 但 `checkPlacement` / `realWindowsInPlace` 每次都会**重新用矩形推导**一遍
- 推导结果与标志不一致时，`checkPlacement` 以**物理矩形**为准写回

### 对 Spool 的含义

你需要的不是"degraded/covered"这类新枚举，而是：

```
PhysicalState = 由矩形推导（parked / collapsed / offscreen / visible）
IntentState   = 写入的（用户要求隐藏 / 布局要求停车 / 最小化）
两者不一致时 → 记录 drift，不要立刻覆盖用户意图
```

Trellis 明确的策略是：**4px 以内认为是噪声，超过只记日志**。这是它不跟 App 打架的原因。

---

## 7. min/max 更新后如何刷新

### 结论【事实】

**事件驱动 + 一次性闩锁，没有 TTL，也没有周期性重探。**

`WindowTracker.recheckDockable(_:offers:)`（`0x1002055fc`）反编译全文：

```c
func recheckDockable(tracked: TrackedWindow, offers: Bool) {
    guard offers && tracked.recheckedFlag == 0 else { return }
    tracked.recheckedFlag = 1                      // ← 一次性闩锁，+0x90

    log("DOCKABLE <key> <title> after %8.3fs", now - startTime)

    DispatchQueue.async {                          // 异步，不阻塞扫描
        guard let world = Coordinator.world(holding: tracked.bundleID) else { return }
        world.engine.windowBecameDockable(tracked.key)   // ← 通知引擎重新评估
    }
}
```

### 逐条回答

| 你的疑问 | 答案 |
|---|---|
| 有 TTL 吗？ | **没有** |
| 每次落位前重读吗？ | **不重读** |
| 怎么知道过期？ | 靠 tracker 上报 `offers: true`（窗口"自荐"可停靠） |
| 会重复触发吗？ | **不会**，`+0x90` 闩锁保证每个窗口只处理一次 |
| 固定窗口后来可缩放了会重新 dock 吗？ | **会**，走 `engine.windowBecameDockable(key)` |

### 失败路径

`Coordinator.world(holding: bundleID)` 返回 nil（App 已经不在）→ **静默返回**，不通知引擎。
闩锁已经置位，所以这个窗口**永远不会再被重新评估**——这是一处单向门。

### 对 Spool 的含义

```
WindowCapabilities {
    minSize: CGSize
    fixed: Bool
    probedOnce: Bool        // ← 关键：Trellis 用一次性闩锁
}
```

- 如果你的窗口能力会在运行期变化（比如 App 自己改了 constraints），
  **不要**抄"一次性闩锁"，要加 TTL 或监听 AX 的 `AXWindowResized` / `AXValueChanged` 通知。
- Trellis 之所以敢用一次性闩锁，是因为它把"能力变化"当成**低频事件**（窗口刚创建时布局未定）。
- `windowBecameDockable` 这个入口值得抄：**能力变化要有明确的通知通道**，不要让引擎去轮询。

---

## 8. 最小化 / 隐藏 / Space / park 是不是不同维度

### 结论【事实】

**park 不会把窗口移出布局树。** 它保留 dock spot，只替换物理矩形。

证据（`realWindowsInPlace`，`0x1000552c8`）：

```c
if (表里没有这个 key)        return true;   // 不计入
if (window.parked)           return true;   // 停车视为"在位"
if (view.width < 0.05)       return true;   // 宽度视为零
if (|actual - target| <= 1.0 每轴)  return true;
if (|lastWritten - actual| <= 1.0) return true;
return false;
```

### 四个维度的实际映射

| Spool 的概念 | Trellis 的表示 | 是否独立结构 |
|---|---|---|
| `WindowVisibility`（hidden/minimized） | 窗口仍在 `ManagedWindow` 表里，矩形不变或停车 | 否，靠标志 |
| `ParkedTile` | `isParkFrame(rect)` + `+0xd0` 标志 | 是，但只是矩形谓词 |
| Native Space 可见性 | 引擎不建模（由系统决定，`view` 看不到就 `width < 0.05`） | 否 |
| `LayoutStrip` 成员关系 | `LayoutDocument` 的树结构 | **是**，唯一独立的结构 |

### 关键差异

Trellis **没有** `degraded`/`covered` 这类显式状态。
"被盖住"是通过 `coverIcon` / `appColours` 在渲染层处理的（见文档 §5.2），引擎只看到矩形。

### 对 Spool 的含义

- 你的四维度划分**比 Trellis 更严谨**，不需要为了对齐它而降级。
- 但要注意：Trellis 用"矩形 + 谓词"换来了简单性——所有状态都能从 rect 推出来，不需要维护状态机一致性。
- 如果你保留显式状态，就必须解决 Trellis 回避的问题：**状态与物理现实不一致时谁赢**。它的答案是"4px 内忍着，超过记日志"。

---

## 附录 A 方法与工具

### 交叉引用扫描（本轮新建）

GNU objdump 不认 Mach-O，llvm 太重。改用 capstone 直接扫 `__text`：

```python
# xrefs.py —— 找 bl 调用点
md = Cs(CS_ARCH_ARM64, CS_MODE_ARM)
for insn in md.disasm(code, text_vmaddr):
    if insn.mnemonic in ('bl', 'b'):
        tgt = int(insn.op_str.lstrip('#'), 16)
        if tgt in targets: hits[tgt].append(insn.address)
```

**踩坑**：capstone 的 `op_str` 带 `#` 前缀，不 `lstrip('#')` 会静默得到 0 个结果。

### 反编译

```bash
export PATH=$PATH:$HOME/.npm-global/bin
export GHIDRA_INSTALL_DIR=/nix/store/…-ghidra-12.1.2/lib/ghidra
rea decompile ~/rea-targets/fs/fs_root/TrellisWM.app 0x100057cc4 --format json > out.json
```

每次约 3–5 分钟（每次重新导入二进制），批量必须挂后台。

### 产物路径（worker）

```
~/rea-targets/decompiled/wm-1792824308/     尺寸与布局（6 函数）
~/rea-targets/decompiled/wm-new-1792828583/  新窗口（3 函数）
~/rea-targets/decompiled/wm-linger-1792829483/ 逗留层（3 函数）
~/rea-targets/decompiled/wm-q1q8-1792831301/ 本轮（5 函数）
~/rea-targets/decompiled/wm-q1-1792832758/   本轮补（3 函数）
```

---

## 附录 B 函数地址表

| 符号 | 地址 | 本轮用途 |
|---|---|---|
| `SpacesEngine.realWindowsInPlace` | 0x1000552c8 | Q6/Q8 |
| `SpacesEngine.checkPlacement(Rect)` | 0x1000574d4 | Q6 |
| `SpacesEngine.write(...learn:done:)` 回调 | 0x100057cc4 | Q2/Q3 |
| `SpacesEngine.Arrangement.redock` | 0x100011330 | Q1/Q5 |
| `SpacesEngine.Arrangement.float` | 0x1000144b8 | Q1/Q5 |
| `SpacesEngine.constrained` | 0x1000570a0 | Q4 |
| `SpacesEngine.lowerMinimum` | 0x1000571d4 | Q3 |
| `SpacesEngine.confirmRefusal` | 0x1000582c8 | Q2/Q7 |
| `WindowTracker.manageable` | 0x100203c0c | Q1 |
| `WindowTracker.recheckDockable` | 0x1002055fc | Q7 |
| `WindowTracker.accepts(pid:CGRect:)` | 0x100202a18 | Q1 |
| `SpacesEngine.isParkFrame` | 0x10002a108 | Q6 |
| `SpacesEngine.restsParked` | 0x10002a014 | Q6 |

---

## 附录 C 本轮修正的旧结论

| 旧说法 | 更正 |
|---|---|
| `constrained` 用 `min(target, actual)` | 用的是 `min(target, learnedMin)`，`actual` 只在学习阶段使用 |
| `lowerMinimum` 会去改系统约束 | 只改引擎内部约束，无任何系统调用 |
| `held` 让新窗口"先扣住再显示" | `held` 只决定进不进布局，不涉及可见性 |
| `+0xa8` 是"固定窗口"标志 | 是"没有学到上限"标志；固定窗口没有专门字段 |
| `constrained` 用的是"学到的下限" | 用的是**上限**（`+0x98`），下限另有字段 |
| 停车会把窗口移出布局 | 保留 dock spot，只换物理矩形 |
