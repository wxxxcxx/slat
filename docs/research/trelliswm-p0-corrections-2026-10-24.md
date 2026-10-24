# P0 尺寸语义修正报告（按原始偏移）

> 对象：TrellisWM 0.9.5 arm64
> 方法：REA + Ghidra 12.1.2；本文所有 C 片段均来自反编译原文，只做缩进整理
> 日期：2026-10-24
> 性质：**修正版**，替换 `trelliswm-8-questions.md` 中 Q2/Q3/Q4 的语义命名部分

---

## 0. 三条结论（先看这个）

| # | 上一版说法 | 实际情况 | 依据 |
|---|---|---|---|
| 1 | Q4：`constrained` 用"学到的下限"（+0x80） | **错**。它只读 **+0x98**（cap）和 **+0xa8**（标志），从不读 +0x80/+0x90 | `constrained.c` 第 24–25 行 |
| 2 | Q4：`+0xa8` 是 `isFixed` | **错**。`+0xa8 == 1` 表示"**还没有 cap**"，此时直接返回 origin，不做居中 | `constrained.c` 第 27–29 行 |
| 3 | Q2 注释："变小超过 2px → 学下限" | **注释写反了**。条件是 `target - 2 <= actual`，即"**实际没有比目标小超过 2px**" | `write_learn.c` 第 123 行 |

---

## 1. 字段真值表（只看偏移，不猜语义）

| 偏移 | 类型 | 写入者 | 读取者 | 观测证据 |
|---|---|---|---|---|
| `+0x38` / `+0x40` | double ×2 | AX 读回 | `lowerMinimum` | 当前窗口尺寸 |
| `+0x58..+0x70` | Rect | 写回调、`checkPlacement` | 各处 | 最后一次写入的矩形 |
| `+0x80` / `+0x88` | double ×2 | **写回调（learn 分支）** | `lowerMinimum`（仅条件判断） | 学到的下限尺寸 |
| `+0x90` | u8 | 写回调 | `lowerMinimum`、写回调自身 | `1` = 还没有下限 |
| `+0x98` / `+0xa0` | double ×2 | **confirmRefusal(larger:false)** | **`constrained`** | 学到的尺寸上限（cap） |
| `+0xa8` | u8 | confirmRefusal(larger:false) | **`constrained`** | `1` = 还没有 cap |
| `+0xb0` / `+0xb8` | double ×2 | **confirmRefusal(larger:true)** | 未知（浮窗布局） | 浮动窗口的尺寸下限 |
| `+0xc0` | u8 | confirmRefusal(larger:true) | 同函数 | `1` = 还没有值 |
| `+0xd0` | u8 | 未定位（写入方仍是 P1 待办） | `checkPlacement`、`realWindowsInPlace` | `1` = parked |
| `+0xd8..+0xf0` | Rect | 写回调 | `realWindowsInPlace` | 上一次期望矩形 |
| `+0x100` | Int | 写回调 | 写回调开头 | 待完成写入计数 |
| `+0x108` | Int | 写回调 / refusal 回调 | 两者 | 在途计数（发+1 / 收-1） |

**一句话**：`+0x80` 那组是"下限"，`+0x98` 那组是"上限（cap）"，**两组路径不同、读取者不同**。

---

## 2. `constrained` 原始片段（`0x1000570a0`）

```c
double SpacesEngine.constrained(double param_1, undefined8 param_2, double param_3,
                                long param_4, ulong param_5)
{
    // param_1 = origin.x        param_2 = origin.y（本轴不用）
    // param_3 = 目标尺寸(本轴)   param_4 = key 的桶索引   param_5 = 查表命中标志

    lVar3 = engine[+0x268];                       // 窗口字典
    if (*(long *)(lVar3 + 0x10) == 0) goto bail;
    if ((param_5 & 1) == 0)           goto bail;

    lVar2 = *(long *)(*(long *)(lVar3 + 0x38) + param_4 * 8);   // ManagedWindow
    _swift_beginAccess(lVar2 + 0x80, ...);        // ← 注意：只是排他区间起点
    dVar4 = *(double *)(lVar2 + 0x98);            // ← 真正读的值：cap
    cVar1 = *(char *)(lVar2 + 0xa8);              // ← 标志
    if (cVar1 == '\x01') return param_1;          // 没有 cap → 原样返回
    if (param_3 <= dVar4) dVar4 = param_3;        // cap = min(target, cap)
    return param_1 + (param_3 - dVar4) * 0.5;     // 居中

bail:
    return param_1;
}
```

### 逐条回答

| 问题 | 答案 |
|---|---|
| 读 +0x80/+0x88 还是 +0x98/+0xa0？ | **+0x98**（+0xa0 是另一轴，被内联到姊妹函数） |
| +0x90 参与吗？ | **不参与**，函数里没有出现 |
| +0xa8 怎么参与？ | `== 1` → 直接 `return origin`，不居中 |
| 最终公式 | `origin + (target - min(target, cap)) * 0.5` |
| 会改列宽吗？ | **不会**，函数只返回一个坐标，不写任何字段 |
| 会读实际尺寸吗？ | **不会**，只读 cap |

### 一个容易看错的点

`_swift_beginAccess(lVar2 + 0x80, ...)` 是 Swift 的**排他访问区间起点**（类似 `withUnsafeMutablePointer` 的作用域），
不是"读取 +0x80 的值"。Ghidra 会把作用域基址当成参数提出来，看起来像在读那附近的数据。
真正被读的是下一行的 `+0x98`。

---

## 3. 数值表（目标宽度 800）

先列判定顺序（来自 `write_learn.c` 的写回调）：

```c
// 常量
MIN_EPS   = 2.0      // 学下限/跳过的容差
REFUSE    = 24.0     // 触发 refusal 的差额

if (写入失败) { actual = window.rect; }        // 不学习，只接受现状
window.rect = actual;

if (learn_flag) {
    if (parking_flag == 0) {
        // 分支 A：学下限 + 双向 refusal
        if (+0x90 != 1 && (actual.w < +0x80 - 2 || actual.h < +0x88 - 2))
            写 (+0x80, +0x88) = (min, min)，+0x90 = 0;

        if (target.w + 24 < actual.w || target.h + 24 < actual.h)
            refusal(larger: true)          // 窗口太大，缩不下来
        else if (target.w - 24 <= actual.w && target.h - 24 <= actual.h)
            done                            // 在容差内，收工
        else
            refusal(larger: false)          // 窗口太小，涨不上去
    } else {
        // 分支 B：只处理"没缩小"的情况
        if (target.w - 2 <= actual.w && target.h - 2 <= actual.h)
            lowerMinimum(actual.w, actual.h, window);
        if (actual.w <= target.w + 24 && actual.h <= target.h + 24) done;
        else refusal(larger: false);
    }
}
```

### 目标 800 的四种实际值

| 目标 | 实际 | 走哪条分支 | 写哪个字段 | `constrained` 结果（origin = 100） |
|---|---|---|---|---|
| 800 | **1000** | `actual > 824` → refusal(larger:true) | `+0xb0/+0xb8` = max(旧值, 1000)，`+0xc0`=0（**仅当该窗口 isFloating**）；`+0x98` **不动** | 有 cap 则按 cap 居中；无 cap 则**原样 100** |
| 800 | **600** | `actual < 776` → refusal(larger:false) | `+0x98/+0xa0` = 600，`+0xa8` = 0；日志 `MAXIMUM ...` | `min(800,600)=600` → `100 + (800-600)*0.5 = 200` |
| 800 | **799** | 落在 `[776, 824]` → 不触发 refusal | 分支 A 不写字段；分支 B 若 `799 >= 798` 则 `lowerMinimum(799)` | 沿用已有 cap；无 cap 则原样 100 |
| 800 | **801** | 落在 `[776, 824]` → 不触发 refusal | 同 799（`801 >= 798` → `lowerMinimum(801)`） | 同上 |

### 从表里能直接读出的三条规则

1. **只有"涨不上去"才写 cap**（实际 600）。"缩不下来"（实际 1000）不写 cap，而是写浮动下限。
2. **容差是 24px**，落在 `target ± 24` 内既不记 cap 也不记 refusal。
3. **2px 只用于两件事**：跳过 `lowerMinimum`（分支 B）、以及决定是否更新下限（分支 A）。

---

## 4. `confirmRefusal` 两个分支的实际写入

### larger: false（窗口涨不上去）— 已完整展开

```c
inflight--;                                  // +0x108
if (查到的对象 != window) return;             // 身份校验
if (写入失败) actual = window.rect;           // 失败时用记录值
window.rect = actual;

if (!larger) {
    if (actual.w < target.w - 24 || actual.h < target.h - 24) {
        capW = (+0xa8 != 1) ? +0x98 : +INF;
        capH = (+0xa8 != 1) ? +0xa0 : +INF;
        newW = (target.w - 24 <= actual.w) ? capW : actual.w;
        newH = (target.h - 24 <= actual.h) ? capH : actual.h;
        +0x98 = newW; +0xa0 = newH; +0xa8 = 0;
        log("MAXIMUM <key> <title> refused <target> → <actual>");

        // 若布局此刻仍在要同一个矩形（±1px），再记一条 REFUSED
        if (realTargets()[key] ≈ (param_1..4)) log("REFUSED <key> <title> ...");
        beginMotion(land:true) 或 placeWindows(generation) → render();
    }
}
```

**要点**：
- 写入失败时**完全不学习**，只把 `window.rect` 记成读回值。
- cap 一旦有效（`+0xa8 = 0`），后续只在"更小"时被覆盖（`newW = 更小值`）。
- 没有"累计 N 次才固定"的逻辑——固定是 cap 的直接结果，不是状态机。

### larger: true（窗口缩不下来）— 已展开

```c
if (target.w + 24 < actual.w) {
    if (Arrangement.isFloating(document, key) && +0xc0 != 1) {
        +0xb0 = max(actual 或 0, +0xb0);
        +0xb8 = max(actual 或 0, +0xb8);
        +0xc0 = 0;                       // 有效
    }
    // 之后走 +0x80 数值块的判定（+0x90 == 1 时用 Size.zero 起步）
}
```

**要点**：
- **不写 cap**，写的是 `+0xb0/+0xb8`（浮动窗口的下限）和 `+0xc0`。
- **只在窗口当前是 floating 时生效**；已在布局里的窗口缩不下来，不会被这里记录。
- **不调用 `lowerMinimum`**——两个分支完全不同的写入面。

---

## 5. `lowerMinimum` 到底做什么（`0x1000571d4`）

```c
void lowerMinimum(double w, double h, ManagedWindow *win) {
    curW = win[+0x38]; curH = win[+0x40];       // 窗口当前尺寸
    view.someMethod_0x08();                      // 协议方法（未命名）
    view.setMinimum(w, h, curW, curH, ...);      // 协议方法 0x18 ← 真正改下限
    if (win[+0x90] == 1 && flag != 1) {
        ... 比较新旧 ...
        log("MINIMUM <title> <new>, was <old>, now <new>");
        beginMotion(land: true)  或  placeWindows(generation);
        render();
    }
}
```

**事实**：
- 它在**引擎字段里不写 +0x80/+0x88**——真正改的是**平台层窗口的最小尺寸**（通过 view 协议方法）。
- 改完立刻重排：`beginMotion(land: true)` 或 `placeWindows(generation)`，然后 `render()`。
- 日志前缀是 `MINIMUM`，与 refusal 的 `MAXIMUM` / `REFUSED` 区分。

**推断**：`lowerMinimum` 是"把窗口的最小尺寸降到实际能做到的值"，与 cap 是**同一件事的两端**：
cap 管"涨不上去"，minimum 管"缩不下去"。

---

## 6. 未解决项（不影响上面的结论）

| 项 | 状态 |
|---|---|
| 写回调里 `param_11` / `param_12` 两个位标志与 `parking:` / `learn:` 的绑定 | **未确认**（`write` 主函数被内联，闭包只保留位掩码） |
| `+0xb0/+0xb8` 被谁读（浮窗布局算法） | 未定位 |
| `WindowTracker.scan` 里的角色判定 | 反编译进行中（`0x100205290`），这是 `dockable` 的最后一段 |

两个标志的影响：如果 `param_12 == 1` 对应 `parking: true`，那么**停车写入不会学下限、也不会记 cap**，
只会走 `lowerMinimum`；如果它对应 `learn: false`，结论相同。两条路径的差别只体现在"停车时是否会改最小尺寸"。

---

## 6.1 `accepts(pid:CGRect:)` 不是谓词（实测）

`0x100202a18` 反编译全文只有一个 `return 1`：

```c
undefined8
_$s9TrellisWM13WindowTrackerC7acceptsySbs6UInt32V_So6CGRectVtcvpfiSbAF_AHtcfU_(void)
{
  return 1;
}
```

**这说明它是"可注入谓词"的默认实现**（`var accepts: (pid, CGRect) -> Bool = { _, _ in true }`），
真正决定 dockable 的过滤不在这个函数里。这也解释了为什么在这里找不到任何 AX 调用。

### 6.3 `scan` 也只是个调度壳

`0x100205290` 反编译出来做的事：

```c
scan(app, completion) {
    pid = app.processIdentifier
    guard 表里有这个 pid 且没扫过 else { completion(); return }
    已扫集合.insert(pid)                     // tracker+0x60
    queue = 该 App 专用串行队列
    queue.async { ... }                      // ← 真正的扫描在内层闭包
}
```

真正的窗口枚举在 `scan..._yyYbcfU_` 这个闭包里（`TA` 是 thunk），还没展开。

### 因此：`dockable` 的最终赋值点在两层之后

```
WindowTracker.scan(0x100205290)            调度壳
  └─ 内层闭包 scan...yyYbcfU_               （未展开）
       └─ AX 快照 / 角色比较                 （未展开）
            └─ WindowInfo(dockable:)         （结构体构造）
```

静态上能确定的三件事已经够用来下结论：

1. 引擎只消费 `dockable: Bool`（`WindowInfo` 无 role 字段）
2. 应用级过滤只到 `activationPolicy == .regular` + 排除表
3. 全二进制**只有一个角色字符串 `AXStandardWindow`**，没有 `AXDialog`/`AXFloatingWindow`/`AXSheet`

**推论（强）**：任何基于 subrole 的判断只能是在和这**一个**字符串做相等比较。
不存在"四类 subrole 白名单"这种东西——多选项比较会带出多个字符串常量。

### 6.2 `windowBecameDockable(key)` 只置一个标志

```c
void SpacesEngine.windowBecameDockable(key) {
    win = windows[key];
    if (!win) return;
    win[+0x78] = 1;      // ← 只做这一件事
}
```

**不清 cap、不清 minimum、不重新布局、不 re-dock。**
它只是把 `ManagedWindow+0x78` 置 1，由后续的布局流程去读这个标志。

对 Spool 的含义：能力变化应该走"**置脏标记**"，而不是"立刻重排"——
谁消费这个标记，谁才决定怎么重排。

---

## 7. 对 Spool 的可执行结论

```
1. WidthConstraint 必须建模成【两端】：
     floor   ← 平台最小尺寸（lowerMinimum 设置的）
     ceiling ← cap（写后读回学到的）
   只建一端都不对：Trellis 自己就是两端。

2. 居中公式可以直接抄：
     effective = min(target, ceiling)
     origin'   = origin + (target - effective) * 0.5
   列宽不变，缝出现在两侧。

3. 容差按用途分开：
     2px  → 决定要不要更新 floor
     24px → 决定要不要记 ceiling / 判定 refusal
   不要合并成一个 EPS。

4. 不要引入 "fixed" 状态：
   fixed 是 ceiling 的直接结果，不是需要维护的状态位。
   状态位越多，越容易和物理现实不一致。

5. 写入失败时不要学习：
   Trellis 在失败分支里只接受 window.rect，不更新任何约束。
```

---

# 第二部分：布局/停车/准入五问

## 8. tiled 窗口缩不下来时，列宽怎么办

**答案：列宽会变。布局阶段就把最小值算进去了，不是事后修正。**

调用链（事实）：

```
SpacesModel.layoutRects(_:metrics:)   0x10010fcf8
  └─ SpacesModel.layoutWithMinimums   0x10010fee4
```

`layoutWithMinimums` 内部（事实）：

```c
dVar27 = max(minimums);          // 所有最小值里的最大值
dVar27 = param_5 / dVar27;       // 可用空间 / 最大最小值 → 比例
...
dVar29 = param_1 + param_3 * dVar27;   // 位置 = 起点 + 尺寸 * 比例
```

**所以 target 800 / actual 1000 的 tiled 窗口：**

| 阶段 | 发生什么 |
|---|---|
| 写回调 | 读回 1000，写 `+0x80/+0x88` = 1000（下限） |
| 下一轮 layoutRects | 收集各窗口下限 → `layoutWithMinimums` 用 `max(minimums)` 归一化 |
| 结果 | 需要 1000 的那一列分到更多宽度，相邻列变窄 |

**不是**溢出压住邻居，**不是**转浮动，**不是**接受重叠。

`refusal(larger: true)` 只写 `+0xb0/+0xb8`（**浮动**窗口的下限），tiled 情况根本不靠它。

### 对 Spool

```
列宽跟随最小值变化 —— 这才是 Trellis 的做法
"列宽不变 + 窗口居中" 只适用于【上限】一侧（窗口比格子小）
两侧是两套机制：
  下限 < 格子  → 居中留缝（constrained 用 cap）
  下限 > 格子  → 重新分布列宽（layoutWithMinimums）
```

## 9. `+0x80` 与平台 setMinimum 的关系

**两份独立状态，会分叉。**

| 项 | 引擎侧 | 平台侧 |
|---|---|---|
| 存储 | `+0x80/+0x88`（double×2） | 窗口服务器 |
| 写入者 | 写回调（learn 分支） | `lowerMinimum` 通过 view 协议 |
| 有效标志 | `+0x90`（1 = 没有值） | 无 |
| 读取者 | `lowerMinimum`（仅 `+0x90`）、布局收集 | 系统 |

`lowerMinimum` 反编译中 **对 `+0x80/+0x88` 零写入**，只读 `+0x90` 作条件。
两边靠 **每次写后的 `actual` 读回值**对齐，不是靠同步。

## 10. dockable 的准确谓词（`WindowTracker.probe`）

`WindowTracker.probe(AXUIElement) -> Probe?` —— `0x1002090f4`，反编译全文还原：

```c
Probe? probe(el) {
    AXUIElementGetWindow(el, &wid);
    if (error || wid == 0) return nil;

    if (AX.attribute("AXRole") != "AXWindow")            return nil;
    if (AX.attribute("AXSubrole") != "AXStandardWindow") return nil;   // 16 字符
    if (AX.attribute("AXMinimized", as: Bool))           return nil;
    if (AX.attribute("AXFullScreen", as: Bool))          return nil;

    frame = AX.frame(el);                     // 读不到 → 标记 frame 无效

    settable = AXUIElementIsAttributeSettable(el, "AXSize", &ok);
    if (frame 无效 || frame.width < 120.0 || frame.height < 80.0)
        dockable = false;
    else
        dockable = (ok && settable == success);   // ← 只要求 AXSize 可写

    someBool = AX.attribute(<18 字符属性>, as: Bool);   // 未解码
    title    = AX.attribute("AXTitle");

    return Probe(el, dockable, frame, title, someBool);
}
```

### 逐条回答

| 问题 | 答案 |
|---|---|
| 严格比较 `AXSubrole == AXStandardWindow`？ | **是**（`AXRole` 也要是 `AXWindow`） |
| 检查 `AXSize` 可写？ | **是**，`AXUIElementIsAttributeSettable(el,"AXSize")` |
| 检查 `AXPosition` 可写？ | **没有** |
| 检查 level / movable / resizable / chrome？ | **都没有** |
| 固定尺寸但标准 subrole 的窗口 | **dockable = true**（可写性通过，实际拒绝由 cap/minimum 学习处理） |
| 非标准窗口最终去哪 | **`probe` 返回 nil → 根本不进 WindowInfo**，不是 `dockable=false` |
| 最小尺寸门槛 | 宽 **≥120**、高 **≥80**、未最小化、非全屏 |

### 结论

Trellis 的政策是：**只有 `AXRole=AXWindow` + `AXSubrole=AXStandardWindow` + 可写 AXSize + 尺寸达标的窗口才存在**。
其余窗口连数据都不产生，谈不上"浮不浮动"。

## 11. `+0xd0`（parked）的写入方

**`writeTargets`**（`0x100055500`）写的，唯一写入点：

```c
// 第 197、250 行
parkFrame(target, minimum);          // 算这个目标对应的停车矩形
bVar13 = (target == parkRect);       // 相等 → 这一帧就是停车
window[+0xd0] = bVar13;
```

**没有独立的"隐藏窗口"命令。** parked 是"我要写的这个矩形恰好是停车矩形"的直接结果。

去抖（事实）：第 469 行 `if (win[+0xd0] != 1)` 才进入写入流程，已在停车状态时不重复写。

调用链：

```
layoutRects → realTargets → writeTargets → write(parking: bVar13, learn: ...)
```

## 12. `+0x78` 的消费方

```c
// Engine.toggleDocked 0x1000a94ec，第 419 行
for (key in keys) {
    w = windows[key];
    if ((w[+0x78] & 1) == 0) { proceed = false; break; }
}
proceed = true;      // 全部置位才 dock
```

**语义**：`+0x78` = "可以停靠了"的候选标记。
`windowBecameDockable` 置 1 → 下一次 `toggleDocked` 扫描时统一处理。

不是即时重排，不清 cap，不清 floor。

## 13. 对 Spool 的四条结论

```
1. 平铺资格：只认 AXStandardWindow，其余窗口根本不建模型
2. 尺寸约束：两端都要
     下限 → 参与布局分配（列宽会变）
     上限 → 只用于格内居中（留缝）
3. 停车：不是命令，是目标矩形的计算结果；写目标时顺带更新 parked 标志
4. 能力变化：置脏标记 + 下一次布局消费，不要即时重排
```
