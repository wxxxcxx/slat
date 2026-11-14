# SIP-on WindowServer 私有快速路径规格（读回、批量读取与能力门控写入）

> **Status:** `ready-for-human`
>
> **范围：** 在 SIP 保持开启、不注入 Dock、不要求 root、不引入 SA 的前提下，用私有 WindowServer 读写能力降低布局热路径延迟，并把所有探测、fallback 和原始类型隔离在 `SpoolOS` 内部。私有写入必须先通过真实状态变更测试与稳定性测试；任何需要 SA、Dock 注入或关闭 SIP 的能力，以及动画/代理窗口播放，都不在本规格内。

## 问题陈述

Spool 的布局正确性目前依赖 Accessibility 往返：每趟布局要读多个窗口的实时几何、尺寸约束、Space 与显示器归属，写入后还要通过 AX 读回确认系统是否接受目标 frame。对大部分应用这可行，但对响应慢、异步 resize 或 AX 队列繁忙的应用会产生以下用户可见问题：

1. 写入已经完成，但读回要等目标应用回应，布局收敛被目标应用拖慢。
2. 快速连续布局会重复支付 AX 往返成本，拖拽、切 Space 和批量窗口变化更容易出现延迟。
3. 某些应用在 AX 写入期间启用 enhanced UI，导致移动/缩放被动画化或写入互相覆盖，快路径反复失败后才进入慢路径。
4. 如果直接把 SLS 私有调用写进引擎或公共接口，私有符号缺失、返回成功但不生效、坐标语义变化和版本差异会污染整个代码库，并让测试依赖真实 WindowServer。
5. 只凭私有调用返回值判断成功会把 no-op 当成成功，违反 Spool 已有的“实际几何才是事实”原则。
6. 某些私有写 API 可能在 SIP-on 下真正改变窗口状态，能显著减少 AX 往返；但现有证据也表明大量写函数会返回成功却没有任何效果。不能因为功能类别是“私有写入”就整体禁止，也不能因为函数存在就整体放行。

维护者需要的是一套**先测试、后准入**的私有能力层：读路径可直接采用已证实的 SIP-on 能力；写路径只有改变真实目标状态、可稳定读回、可恢复且失败可回退时才启用。

## 解决方案

在 `SpoolOS` 内部增加可选的 WindowServer 读取后端：

- 对布局所需的窗口几何、批量窗口事实、Space/display 归属等读取，优先尝试 WindowServer 私有快速路径。
- Accessibility 仍是全部写入的基线路径和回退路径；私有写入只有在通过能力准入后才可使用。
- 私有写入准入必须证明 SIP-on、无 SA、无注入条件下确实改变真实窗口状态，并且能与 AX/WindowServer readback、恢复和回退协议共存。
- 未通过准入的私有写 API 不进入生产路径，不得用返回值 `0` 作为可用证据。
- `WindowWriting.place` 默认仍以 AX position/size 为写协议；通过准入的私有写能力可以在 OS 层内部替代部分写入或减少 AX 往返，但最终仍必须用 WindowServer/AX 双路事实确认。
- 写完后优先用 WindowServer frame 验证是否收敛；私有路径缺失或不可信时回退现有 AX readback。
- 写入期间在应用级作用域内处理未文档化的 `AXEnhancedUserInterface`，减少动画、写入合并和慢路径触发；setter 结果只作诊断，实际状态必须 readback。
- 私有符号探测、dlsym、C ABI、CF 对象生命周期、数据校验和 fallback 全部封装在 OS 层。
- 引擎继续只依赖语义 port，不知道 SLS、AX SPI、WindowServer 连接或 fallback 原因。
- 当私有路径不可用、返回异常数据、返回成功但没有实际效果或语义不一致时，行为与当前公开路径完全一致，只是发生一次可诊断的降级。

## 用户故事

1. 作为一个使用 Spool 的用户，我想要窗口布局在 AX 响应慢的应用上仍快速收敛，以便拖动和键盘布局命令不出现明显停顿。
2. 作为一个使用 Spool 的用户，我想要写入后的几何验证不再依赖目标应用及时回答 AX 查询，以便慢应用不会拖住整趟布局。
3. 作为一个使用 Spool 的用户，我想要 enhanced UI 开启时窗口仍尽量立即到位，以便减少可见动画和反复重试。
4. 作为一个使用 Chrome、Electron 或类似应用的用户，我想要 Spool 临时关闭造成动画的 enhanced UI，并在操作后恢复原状态，以便布局正确且不破坏应用的辅助功能状态。
5. 作为一个使用不支持 `AXEnhancedUserInterface` 的应用的用户，我想要 Spool 安静地继续现有 AX 写入协议，以便该属性不可用不会让窗口无法移动。
6. 作为一个使用 Spool 的用户，我想要私有 API 不存在时自动回退到 AX/CG，以便系统升级后不会因为一个符号消失而失去窗口管理能力。
7. 作为一个使用 Spool 的用户，我想要私有 API 返回成功但窗口实际没动时仍被判定为失败，以便不会产生“命令成功但窗口未移动”的假成功。
8. 作为一个使用 Spool 的用户，我想要私有 API 返回 NaN、无穷大、负尺寸或不合理坐标时拒绝结果并回退，以便异常数据不会影响布局计算。
9. 作为一个使用多显示器的用户，我想要窗口和 Space 的归属来自一致的系统事实，以便跨屏布局不会因 AX/CG 坐标差异落到错误显示器。
10. 作为一个使用多个 Space 的用户，我想要窗口在非当前 Space 时仍能被准确识别，以便切换 Space 时不产生错误成员关系或丢失槽位。
11. 作为一个使用 Spool 的用户，我想要批量布局只做一次 WindowServer 快照而不是逐窗口重复往返，以便多窗口时的延迟和 CPU 成本下降。
12. 作为一个使用 Spool 的用户，我想要私有批量读取失败时仍能退回逐窗口公开读取，以便性能增强不牺牲可用性。
13. 作为一个使用 Spool 的用户，我想要写入后的 readback 继续使用现有的 origin/size 容差，以便性能路径不会改变布局收敛判定。
14. 作为一个使用 Spool 的用户，我想要 WindowServer 与 AX 的 frame 语义差异被 OS 层吸收，以便引擎不会出现两套坐标或尺寸规则。
15. 作为一个使用 Spool 的用户，我想要关闭或隐藏的窗口仍能按现有规则处理，以便私有快速路径不会让已消失的窗口继续留在布局中。
16. 作为一个使用 Spool 的用户，我想要窗口约束仍由现有约束读取与四态判定处理，以便性能优化不改变窗口降级策略。
17. 作为一个使用 Spool 的用户，我想要布局 tick 在私有能力不可用时仍保持现有行为，以便快速路径是增强而不是新的正确性前提。
18. 作为一个维护者，我想要 `SpoolCore` 代码中不出现任何 SLS/SkyLight 私有符号，以便引擎无法绕过系统能力边界。
19. 作为一个维护者，我想要私有符号只在 OS 层内部探测一次并缓存能力状态，以便每次读取不需要重复 dlsym。
20. 作为一个维护者，我想要私有读取返回原始类型后立刻转换成不包含 C 指针和 CF 对象的领域值，以便复杂生命周期被限制在一处。
21. 作为一个维护者，我想要私有路径的可用、降级和异常只通过诊断报告观察，以便 Core 不需要理解底层失败原因。
22. 作为一个维护者，我想要诊断在能力状态发生变化时报告一次，而不是每个窗口、每个 tick 重复刷屏，以便日志仍然可读。
23. 作为一个维护者，我想要多个窗口并发操作时按 pid 串行化 enhanced UI 状态切换，以便一个窗口的恢复操作不会打断另一个窗口的写入。
24. 作为一个维护者，我想要恢复 enhanced UI 在成功、抛错和取消路径上都执行，以便 Spool 不会永久改变目标应用的辅助功能状态。
25. 作为一个维护者，我想要测试可以模拟符号缺失、调用成功但 no-op、返回 malformed 数据和 AX 回退，以便快速路径的失败分支不依赖真机。
26. 作为一个维护者，我想要性能验收同时记录 AX 调用次数、私有 fast-path 命中率、写入 readback 延迟和布局收敛时间，以便能证明优化真实存在而不是只换了实现。
27. 作为一个维护者，我想要保留一个内部能力开关用于 A/B 验收，以便同一构建可以比较公开路径与私有快速路径。
28. 作为一个关注隐私的用户，我想要几何读取和写后验证不需要 Screen Recording，以便增强布局性能不会扩大权限范围。
29. 作为一个关注安装成本和安全边界的用户，我想要该功能不要求关闭 SIP、注入 Dock、root helper 或签名 arm64e payload，以便安装和升级保持简单。
30. 作为一个维护者，我想要本轮不改变动画行为，以便先把读写正确性和性能接缝做稳，再单独设计代理窗口动画。
31. 作为一个使用 Spool 的用户，我想要已经被证明能工作的 SIP-on 私有写入被优先使用，以便比纯 AX 更快地完成窗口操作。
32. 作为一个使用 Spool 的用户，我想要私有写入返回成功但目标状态没变时自动回退 AX，以便所谓的能力增强不会产生假成功。
33. 作为一个使用 Spool 的用户，我想要私有写入只改变可恢复的目标状态，以便测试失败后窗口能回到原始状态。
34. 作为一个维护者，我想要每一种私有写入都有独立的能力卡和真机测试结果，以便新增 API 不靠猜测或函数名进入生产。
35. 作为一个维护者，我想要私有写入不能绕过窗口真实语义，以便快速路径不会让 AX、WindowServer 和应用三方状态分叉。

## 实现决策

### 1. 模块边界

- 公共接缝保持为引擎与系统能力层之间的现有语义 port：`DesktopReading`、`WindowWriting`、`WindowObserving` 及其值类型。
- 本轮不改变 `WindowWriting` 的“立即摆放”语义，不把动画、过渡或隐式延迟放进 `place`。
- `SpoolCore` 不得看到 SLS 名称、dlsym、CFArray、iterator、AX SPI 或 WindowServer connection。
- 所有原始私有 API 调用、ABI 声明、对象生命周期和 fallback 只在 `SpoolOS` 内部实现。
- `SystemDesktop`、`SystemWindowWriter` 和 `SystemWindowObserver` 仍是生产装配点；它们向 Core 暴露的仍是既有语义类型。
- 现有 `WindowObserving` 不替换。WindowServer 通知源留到后续规格，本轮不把私有事件接入布局调度。

### 2. 内部能力 seam

OS 层新增一个内部、不可从模块外访问的 `WindowServerAccess` 抽象，用来隔离私有快速路径、写能力卡和测试替身。它只返回语义值，不返回 CF 对象或裸指针。

其职责至少包括：

- 读取单个窗口的当前 frame。
- 批量读取一组窗口的当前 frame 与存活状态。
- 读取窗口所属 Space 与显示器归属。
- 读取尺寸约束（已有能力继续复用）。
- 在有完整层序语义时提供点命中结果；如果只能返回 topmost window，则不得冒充现有 `windowIDs(at:)` 的完整层序契约。
- 管理私有写能力卡和 dispatcher；未准入的写 API 不存在生产调用入口。

生产实现通过 `dlsym` 探测 SkyLight 符号；任一必需符号缺失时，该能力返回 unavailable，并由上层走公开 AX/CG 路径。

测试可注入假后端模拟读取与准入写入：

- 全部符号可用；
- 某个符号缺失；
- 返回空结果；
- 返回合法但过期的 frame；
- 返回 NaN、无穷大或负尺寸；
- 返回 `0` 但实际 frame 未变化；
- 私有写改变状态、稳定 readback 且恢复成功；
- 私有写返回 `0` 但状态不变；
- AX/CG fallback 成功。

该 seam 不允许从 `SpoolCore` 访问。

### 3. 能力探测与数据校验

- 符号探测在进程内缓存，不按窗口或 tick 重复执行。
- 私有调用返回的数据只有在满足以下条件时才可使用：
  - window ID 与请求一致；
  - origin 和 size 都是有限数；
  - size 为正；
  - 坐标处于系统可表示范围内；
  - 与已有 CG/AX 快照的已知事实不出现明显矛盾。
- 一次私有读取失败不得改变窗口、树、成员关系或写入记录。
- 私有读取失败后，本次读取立即回退到现有公开路径；不把 unavailable 留成永久禁用状态，除非符号本身缺失。
- 不建立跨 tick 的几何缓存。缓存只允许用于能力状态和单次批量读取；实时 frame 仍每趟重新获取。

### 4. 批量 live-window 读取

- `DesktopReading` 增加一个语义批量读取方法，返回按 `WindowID` 索引的 `LiveWindow` 集合；缺失窗口不出现在结果中。
- 该方法提供默认实现，逐项调用现有单窗口读取，因此旧测试双胞胎和替代实现不需要同时重写单窗口与批量接口。
- 生产实现覆盖批量方法：先用一次 WindowServer 批量 frame 查询获取几何，再按现有 AX 语义补齐标题、subrole、可移动、可缩放、最小化、全屏和隐藏状态。
- 如果批量私有路径不可用，生产实现退回逐窗口读取。
- `LayoutApplier`、恢复流程和其他按窗口循环的热路径优先使用批量读取；单窗口读取仍是便捷入口，但不再让同一趟布局对每个窗口分别支付一次 WindowServer frame 查询。
- 批量读取不是原子事务。调用方必须把“某个窗口在快照后消失/改变”当作正常竞态，按现有 `nil`、读不到和收敛规则处理。

### 5. 写后 WindowServer readback

- `WindowWriting.place` 的默认写协议仍是 AX position/size；通过准入的私有写能力可以作为 OS 内部快速路径，但不得改变 `place` 的外部语义。
- 私有写入完成后必须同时检查目标状态和回落状态；frame 操作只有在 WindowServer bounds 与实际 AX/app frame 都稳定一致时才算成功，不能出现窗口视觉已移动但应用仍认为旧 frame 的分叉。
- 每次协议写入完成后，优先通过 WindowServer 读取真实 frame，并使用现有 `WindowWriteTolerance.origin` 与 `WindowWriteTolerance.size` 比较。
- WindowServer 路径成功且 frame 收敛时，不再执行同一阶段的 AX position/size readback。
- WindowServer 路径不可用、数据不合法或 frame 未收敛时，回退现有 AX readback、容差判定和慢路径。
- WindowServer frame 与 AX frame 的坐标、装饰边界和取整差异必须在 OS 层归一化；引擎继续看到现有的 `Rect` 与容差语义。
- 私有 readback 返回成功但目标 frame 未变化时，结果必须视为“未确认”，不能视为写入成功。
- `park` 与非夹取 `place` 使用相同的 readback 规则。

### 6. 私有写入准入

私有写入是能力门控功能，不是“找到符号即可调用”。每一种写能力都必须有独立的能力卡和真机结果。

准入必须同时满足：

- SIP 开启，未使用 SA、Dock 注入、root helper 或其它特权进程。
- 对**其他应用的窗口**调用后，目标状态发生可观测变化。
- 变化能用公开或已采用的私有 readback 验证，而不是只看调用返回 `0`。
- 变化在短时间稳定后仍成立，不会被应用立即覆盖或回滚。
- 对 frame 写入，WindowServer 视觉事实与 AX/app frame 最终收敛，不能只移动 compositor surface。
- 操作可以恢复到测试前状态，并在恢复后 readback 一致。
- 连续重复执行不会产生累计偏移、重复图层、状态泄漏或无法清理的私有 tag。
- 私有写入失败、no-op、数据异常或状态分叉时，能安全回退 AX 写入。
- 能力探测和结果按 macOS 版本记录；未验证版本默认回退。

当前已测试的候选与结论：

| 私有写 API | 预期能力 | macOS 27 SIP-on 实测 | 生产准入 |
| --- | --- | --- | --- |
| `SLSMoveWindow` | 移动第三方窗口 | 返回 `0`，CG/AX frame 不变 | 禁止 |
| `SLSMoveWindowWithGroup` | WindowServer 移动窗口组 | 返回 `0`，frame 不变 | 禁止 |
| `SLSSetWindowTransform` | 第三方窗口视觉 transform | 返回 `0`，transform 与 bounds 不变 | 禁止 |
| `SLSSetWindowAlpha` | 第三方窗口 alpha | 返回 `0`，readback alpha 不变 | 禁止 |
| `SLSSetWindowSubLevel` | 第三方窗口 sub-level | 返回 `0`，readback sub-level 不变 | 禁止 |
| `SLSSetWindowTags` / `SLSClearWindowTags` | sticky/shadow 等 tag | 返回 `0`，tag readback 不变 | 禁止 |
| `SLSSetWindowListBrightness` | 列表级亮度/变暗 | 返回 `0`，但没有稳定 readback | 未准入；只有在截图/像素差与恢复都可验证时才可重新评估 |
| `SLSOrderWindow` | 第三方窗口相对排序 | 尚未完成可重复的层序测试 | 待测 |
| `SLSProcessAssignToSpace` / `SLSProcessAssignToAllSpaces` | 进程分配到 Space | 尚未完成多 Space 可逆测试 | 待测；只用于 Space 能力，不用于 frame |
| `SLSBridgedMoveWindowsToManagedSpaceOperation` 路线 | 窗口移动到现有 Space | 上游有 SIP-on 证据，但本机未复测 | 待测；异步且只用于 Space 能力 |
| `_SLPSSetFrontProcessWithOptions` / `SLPSPostEventRecordTo` / `SLSSpaceSetFrontPSN` | 焦点/前台写入 | 尚未针对当前 Spool 需求测试 | 待测；只在场焦点性能证据充分时进入能力卡 |

准入测试还要求：

- 调用前保存原状态，调用后 readback，测试结束在 `defer` 中恢复。
- 每个候选至少重复 20 次，并验证重复调用后的稳定性。
- 写 alpha/sub-level/tags 时通过对应私有 getter 验证；transform 通过 `SLSGetWindowTransform` 验证；frame 通过 WindowServer/CG/AX 三方语义验证；order 通过真实窗口层序验证。
- 亮度能力不能用返回值代替视觉事实；必须截图或像素差验证且能够恢复。
- 写入能力不得在公开 port 上暴露为独立私有开关；Core 只看到 `WindowWriting` 的语义结果。
- 未准入的写 API 保留在能力卡和测试代码中，不进入生产 dispatcher。

### 7. `AXEnhancedUserInterface` 作用域

- 在 AX position/size 写入前读取目标应用的 application-level `AXEnhancedUserInterface`。
- 只有原值可读且为 true 时才尝试写 false。
- 写入 false 后必须 readback 确认；setter 返回 `kAXErrorNotImplemented` 但 readback 已变化时，按生效处理并记录诊断。
- 如果原值不可读、应用不支持该属性或 readback 未变化，不阻断 frame 写入；继续现有 AX 协议并依赖最终几何验证。
- 在成功、抛错和取消路径都恢复原值；恢复后再次 readback。
- 按 pid 串行化 enhanced UI 的读取、切换、frame 写入和恢复，避免多个窗口交错修改同一应用状态。
- 不把 enhanced UI 状态暴露给 Core；Core 仍只表达“把窗口摆到这里”。

### 8. Space、display 与点命中读取

- 现有 Space/display 私有读取保持为 OS 内部实现，并统一经过 `WindowServerAccess` 的能力探测与校验。
- 批量快照可附带窗口 Space membership 与 display 归属，以减少同一趟布局的分散查询。
- `SLSFindWindowAndOwner` 只有在不改变 `windowIDs(at:)` 完整从前到后层序契约时才可使用；若只能提供 topmost window，本轮继续使用现有 CG 层序读取。
- 点命中优化不得改变容器命中、拖拽层序或浮动层判定语义。
- `SLSProcessAssignToSpace` / `SLSProcessAssignToAllSpaces` 与 bridged window-to-Space move 是独立的能力门控写入，必须通过多 Space 可逆测试；它们不改变 `windowIDs(at:)`、frame 快路径或容器树策略。
- 任何需要 SA/关闭 SIP 的 Space 拓扑写入均不引入。

### 9. 诊断与可观测性

- OS 层通过现有 `DiagnosticsReporting` 端口报告：
  - 私有后端首次可用；
  - 从可用降为不可用，或从不可用恢复；
  - 私有符号缺失；
  - 私有数据被拒绝及原因；
  - WindowServer readback 结果回退到 AX；
  - enhanced UI 属性缺失、写入未生效或恢复失败；
  - 私有写能力未准入、运行期 no-op、状态分叉或恢复失败。
- 能力状态变化只报告一次；逐窗口失败只在现有 `debug` 级别开启时报告。
- 诊断字段包含 window ID、pid、能力名、来源和失败原因，不包含用户窗口内容。
- 能力命中率、调用耗时和 readback 延迟只作为内部性能数据，不进入引擎决策。

### 10. 性能验收协议

- 提供一个内部能力覆盖开关用于 A/B：生产默认自动探测；验收时可强制关闭私有路径，以便同一构建比较两条路径。
- 同一工作负载下比较：
  - 每趟布局的 AX position/size 读取次数；
  - WindowServer 私有快照次数；
  - `place` 快路径 readback p50/p95；
  - 从布局开始到全部目标 frame 收敛的 p50/p95；
  - CPU 使用与空闲唤醒次数；
  - 私有 fast-path 命中率与 fallback 率。
- 性能优化的采用条件是：正确性测试不变、无新增动画/闪烁、目标 workload 的布局收敛时间或 AX 往返次数有可重复改善。
- 不承诺固定绝对延迟；不同 macOS、窗口数量、应用响应速度和显示器布局必须分别记录。

### 11. 实施顺序

1. 建立内部 `WindowServerAccess`、写能力卡、能力探测、数据校验和诊断。
2. 接入 WindowServer 单窗口/批量 frame 读取，并让 `WindowWriting.place` 使用私有 readback 与 AX fallback。
3. 增加 `DesktopReading` 批量 live-window 读取，迁移布局热路径。
4. 加入 `AXEnhancedUserInterface` 作用域保护、按 pid 串行化和 readback。
5. 将 Space/display 读取统一到内部能力后端。
6. 运行私有写候选的可逆真机探针；只有通过准入的写 API 才接入 `WindowWriting` 内部 dispatcher。
7. 评估点命中快速路径；只有保持完整层序语义时才接入。
8. 完成 A/B 性能验收和真机验证。

## 测试决策

### 测试 seam

- **主行为 seam：** 现有 engine ↔ system port，即 `DesktopReading`、`WindowWriting`、`WindowObserving`。测试继续用假桌面、假写入和有序事件日志驱动真实引擎流程。
- **内部能力 seam：** `SpoolOS` 内部的 `WindowServerAccess`。只用于 OS 层测试，不进入 Core，也不成为公共 API。
- 不新增第三个业务 seam；私有 API 与 AX/CG fallback 都在 OS 层内部完成。

### 什么算好测试

只断言外部可见行为：

- 窗口最终落在哪个 frame；
- 是否发生回退；
- 是否报告了正确级别的诊断；
- 是否在失败时保持原状态；
- 是否避免了重复写入；
- 是否恢复 enhanced UI；
- 是否保留了现有布局、成员关系和收敛语义。

不要断言具体 dlsym 调用次数、内部指针地址或私有实现细节。

### 必测场景

1. 私有 frame 读取成功时，写入 readback 使用 WindowServer 结果并跳过 AX frame readback。
2. 私有 frame 读取缺失时，`place` 回退 AX readback 并通过现有收敛测试。
3. 私有读取返回 `0` 但窗口 frame 未变化时，判定为未收敛并回退/重试。
4. 私有读取返回 NaN、无穷大、负尺寸或错误 window ID 时，拒绝并回退。
5. 批量 live-window 读取只发起一次 WindowServer frame 快照。
6. 批量读取中一个窗口缺失、一个窗口数据非法时，其余窗口仍按既有规则处理，缺失窗口被当作消失/不可读。
7. 批量接口默认实现仍可让旧测试双胞胎工作。
8. enhanced UI 原值为 false 时不做写入。
9. enhanced UI 原值为 true 且可写时，写入 false、readback 成功、frame 写入、恢复 true。
10. enhanced UI setter 返回 not implemented 但 readback 已变化时，按 readback 处理。
11. enhanced UI 原值不可读、属性不支持或 write 后 readback 未变化时，frame 写入继续，不误报成功恢复。
12. frame 写入抛错时，enhanced UI 仍恢复原值。
13. 同一 pid 的两个并发窗口写入被串行化，另一个窗口不会看到中间 enhanced UI 状态。
14. Space/display 私有读取缺失时回退现有公开读取。
15. 点命中路径只有在保持完整层序时启用；不可保持时现有 CG 层序测试保持不变。
16. 引擎源码扫描阻止 `SLS*`、`CGS*`、`AXEnhancedUserInterface` 和私有 AX 名称进入 Core。
17. 诊断在能力状态变化时只报告一次，逐窗口失败遵守 `debug` 开关。
18. 每个私有写候选都有独立能力测试：保存原状态、调用、readback、恢复、再次 readback。
19. 私有写返回 `0` 但目标状态未变化时，能力卡判定为 failed，生产 dispatcher 不启用。
20. 通过准入的私有写路径在失败时回退 AX，并仍遵守现有布局收敛与未确认停手规则。
21. 私有写测试连续执行至少 20 次，不产生累计 offset、重复 tag、残留图层或状态泄漏。
22. 第三方 frame 写入只有在 WindowServer bounds 与 AX/app frame 最终一致时才算成功。
23. `SLSOrderWindow` 只有真实层序变化且可恢复时才准入。
24. `SLSProcessAssignToSpace` / bridged Space move 只有多 Space 可逆测试通过时才准入，且不改变 frame 写入能力卡。
25. `SLSSetWindowListBrightness` 只有在截图/像素差证明真实视觉变化且恢复成功时才准入。
26. 所有现有布局收敛、四态代理、Space、焦点、拖动与恢复测试继续通过。

### 测试先例

- 使用 `PortTestDoubles` 和有序事件日志验证引擎的读取、写入和替身呈现顺序。
- 使用 `LayoutConvergenceTests` 验证 origin/size 容差与系统夹取行为。
- 使用 `DisplaySpaceTests` 与 Space 相关测试验证语义读取和 unsupported 结果。
- 使用“engine never calls WindowServer's layer API directly”这类源码边界测试阻止私有调用泄漏到 Core。
- 使用 `DiagnosticsTests` 验证级别、字段和去重行为。

### 真机与性能验证

- 最低支持 macOS 14 与当前 macOS 27 至少各做一次 smoke test；若当前机器只能覆盖 27，其余版本标记为未验证，不得写成已支持。
- 覆盖普通窗口、Electron/Chromium、异步 resize 应用、固定尺寸窗口、多显示器、非当前 Space、最小化与隐藏窗口。
- Screen Recording 不授予时，几何读取、写入和 readback 仍必须工作。
- 记录私有路径与强制公开路径的控制组数据；性能结论必须附 OS build、窗口数量、应用版本和工作负载。
- 验收动画/闪烁没有回退；本轮不新增代理动画，因此任何新增可见过渡都视为回归。

## 不在范围内

- 代理窗口动画、截图播放、过渡动画或 `SLSHWCaptureWindowList` 快速截图。
- WindowServer 通知替代 AX observer 或 0.3 秒对账 tick。
- 任何未通过能力准入的第三方窗口 SLS position、resize、transform、alpha、shadow、sticky、sub-level、order 或 brightness 写入。
- 已被本轮实测证伪的 `SLSMoveWindow`、`SLSMoveWindowWithGroup`、`SLSSetWindowTransform`、`SLSSetWindowAlpha`、`SLSSetWindowSubLevel`、`SLSSetWindowTags` / `SLSClearWindowTags`。
- 没有稳定 readback 的 `SLSSetWindowListBrightness`，除非后续视觉验收把它转为已准入能力。
- Space 创建、删除、重排，以及任何需要 SA/关闭 SIP 的 Space 写入。SIP-on 的进程到 Space 分配或 bridged window-to-Space move 只作为待测能力，不属于 frame 快路径。
- Dock 注入、scripting addition、root helper、关闭 SIP、`-arm64e_preview_abi`、payload 签名或特权 helper。
- Screen Recording 权限申请、截图与动画所需的代理窗口呈现。
- 改变现有四态渲染、布局策略、焦点策略、对账频率或用户配置格式。
- 将私有 API 类型、指针、CF 对象、错误码或能力细节暴露给 Core。

## 补充说明

- 本规格的依据包括当前 Spool 的端口架构、ADR-0006、ADR-0008，以及 2026-11-14 对 Paneru 与 yabai 的源码核查。
- 现有 macOS 27 实测表明：private copy/read 路径可以在 SIP-on 普通进程中工作，但 `SLSMoveWindow*`、transform、alpha、sub-level 和 tag 写入对第三方窗口都可能返回成功而 no-op。因此本规格采用“写能力先测试、后准入”：读能力可直接增强，写能力只有独立能力卡通过才进入生产 dispatcher。
- 2026-11-14 的写探针在 SIP enabled、无 SA 的普通进程中测试了 AppKit 目标窗口：alpha 1.0 写入 0.7 后 readback 仍为 1.0；sub-level +1 后仍为原值；sticky tag 置位后 tag 不变；transform 写入后 transform 和 bounds 均不变。所有这些候选都禁止进入生产写路径。
- `AXEnhancedUserInterface` 是未文档化 AX 属性，不是 SkyLight 私有函数，但仍必须像私有 API 一样探测、readback、诊断和恢复。
- 现有 `SkyLightBridge` 的 public 面应在不破坏装配的前提下逐步收紧为 OS 内部实现；Core 只依赖语义 port。
- 本规格不创建实现 ticket；后续 ticket 应从本文件的实施顺序和测试决策派生。
